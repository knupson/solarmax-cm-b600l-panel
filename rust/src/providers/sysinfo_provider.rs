use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Once;
use std::time::{SystemTime, UNIX_EPOCH};

use sysinfo::{CpuRefreshKind, MemoryRefreshKind, Networks, RefreshKind, System};

use crate::metrics::{MetricSpec, Sample, Value, short_cpu_name, slug, spec_for};
use crate::providers::Provider;

// Sigue la configuración regional de Windows vía LC_TIME, sin tablas fijas en castellano.
pub const FORMATO_FECHA: &str = "%a %d %b";

const SERVED: &[&str] = &[
    "cpu.name",
    "cpu.name_short",
    "cpu.load",
    "cpu.clock",
    "mem.load",
    "mem.used",
    "mem.total",
    "net.down",
    "net.up",
    "net.name",
    "net.down_total",
    "net.up_total",
    "clock.time",
    "clock.time_hms",
    "clock.date",
];

#[inline]
fn round_1_decimal(val: f64) -> f64 {
    (val * 10.0).round() / 10.0
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MemorySample {
    pub percent: f64,
    pub used_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NetCounter {
    pub bytes_recv: u64,
    pub bytes_sent: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetIfStat {
    pub is_up: bool,
    pub speed_mbps: u64,
}

pub trait SysinfoSource: Send {
    fn now(&mut self) -> f64;
    fn cpu_name(&mut self) -> String;
    fn cpu_load(&mut self) -> f64;
    fn cpu_clock(&mut self) -> Option<f64>;
    fn memory(&mut self) -> MemorySample;
    fn net_totals(&mut self) -> NetCounter;
    fn net_per_nic(&mut self) -> BTreeMap<String, NetCounter>;
    fn net_if_stats(&mut self) -> Vec<(String, NetIfStat)>;
}

pub struct RealSysinfoSource {
    sys: Option<System>,
    networks: Option<Networks>,
}

impl RealSysinfoSource {
    pub fn new() -> Self {
        let mut sys = System::new_with_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::everything())
                .with_memory(MemoryRefreshKind::everything()),
        )
        .ok();
        // Establece la línea base de carga de CPU como psutil.cpu_percent(interval=None).
        if let Some(ref mut s) = sys {
            let _ = s.refresh_cpu_usage();
        }
        let networks = Networks::new_with_refreshed_list().ok();
        Self { sys, networks }
    }
}

impl Default for RealSysinfoSource {
    fn default() -> Self {
        Self::new()
    }
}

impl SysinfoSource for RealSysinfoSource {
    fn now(&mut self) -> f64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64()
    }

    fn cpu_name(&mut self) -> String {
        std::env::var("PROCESSOR_IDENTIFIER")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.sys
                    .as_ref()
                    .and_then(|s| s.cpus().first())
                    .map(|c| c.brand().trim().to_string())
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_else(|| "CPU".to_string())
    }

    fn cpu_load(&mut self) -> f64 {
        let Some(ref mut s) = self.sys else {
            return 0.0;
        };
        let _ = s.refresh_cpu_usage();
        round_1_decimal((s.global_cpu_usage() as f64).clamp(0.0, 100.0))
    }

    fn cpu_clock(&mut self) -> Option<f64> {
        let s = self.sys.as_mut()?;
        let _ = s.refresh_cpu_specifics(CpuRefreshKind::nothing().with_frequency());
        s.cpus()
            .first()
            .map(|c| c.frequency() as f64)
            .filter(|&f| f > 0.0)
    }

    fn memory(&mut self) -> MemorySample {
        let Some(ref mut s) = self.sys else {
            return MemorySample {
                percent: 0.0,
                used_bytes: 0,
                total_bytes: 0,
            };
        };
        let _ = s.refresh_memory();
        let total = s.total_memory();
        let used = s.used_memory();
        let percent = if total > 0 {
            round_1_decimal((used as f64 / total as f64) * 100.0)
        } else {
            0.0
        };
        MemorySample {
            percent,
            used_bytes: used,
            total_bytes: total,
        }
    }

    fn net_totals(&mut self) -> NetCounter {
        let Some(ref mut nets) = self.networks else {
            return NetCounter::default();
        };
        let _ = nets.refresh(false);
        let mut total = NetCounter::default();
        for (_, data) in nets.iter() {
            total.bytes_recv = total.bytes_recv.saturating_add(data.total_received());
            total.bytes_sent = total.bytes_sent.saturating_add(data.total_transmitted());
        }
        total
    }

    fn net_per_nic(&mut self) -> BTreeMap<String, NetCounter> {
        let Some(ref mut nets) = self.networks else {
            return BTreeMap::new();
        };
        let _ = nets.refresh(false);
        nets.iter()
            .map(|(name, data)| {
                (
                    name.to_string_lossy().into_owned(),
                    NetCounter {
                        bytes_recv: data.total_received(),
                        bytes_sent: data.total_transmitted(),
                    },
                )
            })
            .collect()
    }

    fn net_if_stats(&mut self) -> Vec<(String, NetIfStat)> {
        let win_stats = windows_if_stats();
        let Some(ref nets) = self.networks else {
            return win_stats.into_iter().collect();
        };
        nets.iter()
            .map(|(name, data)| {
                let name_str = name.to_string_lossy().into_owned();
                if let Some(&st) = win_stats.get(&name_str) {
                    (name_str, st)
                } else {
                    let is_up = !data.ip_networks().is_empty()
                        || data.total_received() > 0
                        || data.total_transmitted() > 0;
                    (name_str, NetIfStat { is_up, speed_mbps: 0 })
                }
            })
            .collect()
    }
}

/// Fuente inyectable para tests deterministas sin depender del hardware ni dormir.
#[derive(Debug, Clone)]
pub struct FakeSysinfoSource {
    pub timestamp: f64,
    pub step_seconds: f64,
    pub processor: String,
    pub load: f64,
    pub clock_mhz: Option<f64>,
    pub mem: MemorySample,
    pub total_net: NetCounter,
    pub step_net: NetCounter,
    pub nics: BTreeMap<String, NetCounter>,
    pub step_nic: NetCounter,
    pub if_stats: Vec<(String, NetIfStat)>,
}

impl Default for FakeSysinfoSource {
    fn default() -> Self {
        let mut nics = BTreeMap::new();
        nics.insert(
            "Ethernet".into(),
            NetCounter {
                bytes_recv: 10_000,
                bytes_sent: 5_000,
            },
        );
        nics.insert(
            "Wi-Fi 2".into(),
            NetCounter {
                bytes_recv: 2_000,
                bytes_sent: 1_000,
            },
        );
        nics.insert(
            "Loopback Pseudo-Interface 1".into(),
            NetCounter {
                bytes_recv: 99_000,
                bytes_sent: 99_000,
            },
        );
        Self {
            timestamp: 1_755_000_000.0,
            step_seconds: 1.0,
            processor: "12th Gen Intel(R) Core(TM) i5-12400F".into(),
            load: 24.5,
            clock_mhz: Some(4080.0),
            mem: MemorySample {
                percent: 42.5,
                used_bytes: 13_600 * 1024 * 1024,
                total_bytes: 32_768 * 1024 * 1024,
            },
            total_net: NetCounter {
                bytes_recv: 12_000,
                bytes_sent: 6_000,
            },
            step_net: NetCounter {
                bytes_recv: 1_024,
                bytes_sent: 512,
            },
            nics,
            step_nic: NetCounter {
                bytes_recv: 500,
                bytes_sent: 250,
            },
            if_stats: vec![
                (
                    "Loopback Pseudo-Interface 1".into(),
                    NetIfStat {
                        is_up: true,
                        speed_mbps: 1000,
                    },
                ),
                (
                    "Ethernet".into(),
                    NetIfStat {
                        is_up: true,
                        speed_mbps: 1000,
                    },
                ),
                (
                    "Wi-Fi 2".into(),
                    NetIfStat {
                        is_up: true,
                        speed_mbps: 300,
                    },
                ),
            ],
        }
    }
}

impl SysinfoSource for FakeSysinfoSource {
    fn now(&mut self) -> f64 {
        let current = self.timestamp;
        self.timestamp += self.step_seconds;
        current
    }

    fn cpu_name(&mut self) -> String {
        self.processor.clone()
    }

    fn cpu_load(&mut self) -> f64 {
        self.load
    }

    fn cpu_clock(&mut self) -> Option<f64> {
        self.clock_mhz
    }

    fn memory(&mut self) -> MemorySample {
        self.mem
    }

    fn net_totals(&mut self) -> NetCounter {
        let current = self.total_net;
        self.total_net.bytes_recv = self
            .total_net
            .bytes_recv
            .saturating_add(self.step_net.bytes_recv);
        self.total_net.bytes_sent = self
            .total_net
            .bytes_sent
            .saturating_add(self.step_net.bytes_sent);
        current
    }

    fn net_per_nic(&mut self) -> BTreeMap<String, NetCounter> {
        let current = self.nics.clone();
        for c in self.nics.values_mut() {
            c.bytes_recv = c.bytes_recv.saturating_add(self.step_nic.bytes_recv);
            c.bytes_sent = c.bytes_sent.saturating_add(self.step_nic.bytes_sent);
        }
        current
    }

    fn net_if_stats(&mut self) -> Vec<(String, NetIfStat)> {
        self.if_stats.clone()
    }
}

pub type PsutilProvider = SysinfoProvider;

pub struct SysinfoProvider {
    source: Box<dyn SysinfoSource>,
    date_fmt: Option<String>,
    cpu_name: String,
    prev: (u64, u64, f64),
    nics: BTreeMap<String, String>,
    net_name: String,
    prev_nic: BTreeMap<String, (u64, u64, f64)>,
}

impl SysinfoProvider {
    pub fn new() -> Self {
        Self::with_source_and_date_fmt(RealSysinfoSource::new(), None)
    }

    pub fn fake() -> Self {
        Self::with_source_and_date_fmt(FakeSysinfoSource::default(), None)
    }

    pub fn with_date_fmt(date_fmt: impl Into<String>) -> Self {
        Self::with_source_and_date_fmt(RealSysinfoSource::new(), Some(date_fmt.into()))
    }

    pub fn with_source(source: impl SysinfoSource + 'static) -> Self {
        Self::with_source_and_date_fmt(source, None)
    }

    pub fn with_source_and_date_fmt(
        mut source: impl SysinfoSource + 'static,
        date_fmt: Option<String>,
    ) -> Self {
        ensure_locale();
        let raw_cpu = source.cpu_name();
        let cpu_name = if raw_cpu.trim().is_empty() {
            "CPU".to_string()
        } else {
            raw_cpu
        };
        let c = source.net_totals();
        let t0 = source.now();
        let nics = Self::adaptadores(&mut source);
        let net_name = Self::detectar_red_activa(&mut source);
        let _ = source.cpu_load();
        Self {
            source: Box::new(source),
            date_fmt: date_fmt.filter(|s| !s.is_empty()),
            cpu_name,
            prev: (c.bytes_recv, c.bytes_sent, t0),
            nics,
            net_name,
            prev_nic: BTreeMap::new(),
        }
    }

    pub fn date(&self, timestamp: f64) -> String {
        if let Some(ref fmt) = self.date_fmt {
            strftime_local(fmt, timestamp)
        } else {
            strftime_local(FORMATO_FECHA, timestamp).to_uppercase()
        }
    }

    pub fn _date(&self, timestamp: f64) -> String {
        self.date(timestamp)
    }

    fn adaptadores(source: &mut dyn SysinfoSource) -> BTreeMap<String, String> {
        let contadores = source.net_per_nic();
        let mut out = BTreeMap::new();
        for nombre in contadores.keys() {
            let sl = slug(nombre);
            if !sl.is_empty() && !nombre.to_ascii_lowercase().contains("loopback") {
                out.insert(sl, nombre.clone());
            }
        }
        out
    }

    fn detectar_red_activa(source: &mut dyn SysinfoSource) -> String {
        for (nombre, st) in source.net_if_stats() {
            if !st.is_up || nombre.to_ascii_lowercase().contains("loopback") {
                continue;
            }
            if st.speed_mbps >= 1000 && st.speed_mbps % 1000 == 0 {
                return format!("{nombre} · {} Gbps", st.speed_mbps / 1000);
            }
            if st.speed_mbps > 0 {
                return format!("{nombre} · {} Mbps", st.speed_mbps);
            }
            return nombre;
        }
        "Ethernet".to_string()
    }

    fn net_rate(&mut self, now: f64) -> (f64, f64) {
        let c = self.source.net_totals();
        // Cota inferior de 0,2 s para que una lectura pegada al arranque no dispare tasas absurdas.
        let dt = (now - self.prev.2).max(0.2);
        let down = (c.bytes_recv as f64 - self.prev.0 as f64) / dt;
        let up = (c.bytes_sent as f64 - self.prev.1 as f64) / dt;
        self.prev = (c.bytes_recv, c.bytes_sent, now);
        (down, up)
    }

    fn net_rate_por_adaptador(&mut self, ahora: f64) -> BTreeMap<String, Option<f64>> {
        let contadores = self.source.net_per_nic();
        let mut out = BTreeMap::new();
        for (sl, nombre) in &self.nics {
            let Some(c) = contadores.get(nombre) else {
                out.insert(format!("net.{sl}.down"), None);
                out.insert(format!("net.{sl}.up"), None);
                continue;
            };
            if let Some(&(prev_recv, prev_sent, prev_t)) = self.prev_nic.get(sl) {
                let dt = (ahora - prev_t).max(0.2);
                let down = ((c.bytes_recv as f64 - prev_recv as f64) / dt).max(0.0);
                let up = ((c.bytes_sent as f64 - prev_sent as f64) / dt).max(0.0);
                out.insert(format!("net.{sl}.down"), Some(down));
                out.insert(format!("net.{sl}.up"), Some(up));
            } else {
                out.insert(format!("net.{sl}.down"), Some(0.0));
                out.insert(format!("net.{sl}.up"), Some(0.0));
            }
            self.prev_nic
                .insert(sl.clone(), (c.bytes_recv, c.bytes_sent, ahora));
        }
        out
    }
}

impl Default for SysinfoProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl Provider for SysinfoProvider {
    fn name(&self) -> &str {
        "psutil"
    }

    fn probe(&mut self) -> bool {
        true
    }

    fn metrics(&self) -> Vec<String> {
        let mut ids: BTreeSet<String> = SERVED.iter().map(|&s| s.to_string()).collect();
        for sl in self.nics.keys() {
            ids.insert(format!("net.{sl}.down"));
            ids.insert(format!("net.{sl}.up"));
        }
        ids.into_iter().collect()
    }

    fn read(&mut self) -> Sample {
        let now = self.source.now();
        let vm = self.source.memory();
        let (down, up) = self.net_rate(now);
        let freq = self.source.cpu_clock();
        let cpu_load = self.source.cpu_load();
        let gib = 1024.0_f64.powi(3);

        let mut sample = Sample::new();
        sample.insert("cpu.name".into(), Value::Text(self.cpu_name.to_uppercase()));
        sample.insert(
            "cpu.name_short".into(),
            Value::Text(short_cpu_name(&self.cpu_name).to_uppercase()),
        );
        sample.insert("cpu.load".into(), Value::Num(round_1_decimal(cpu_load)));
        if let Some(mhz) = freq {
            sample.insert("cpu.clock".into(), Value::Num(mhz));
        }
        sample.insert("mem.load".into(), Value::Num(round_1_decimal(vm.percent)));
        sample.insert("mem.used".into(), Value::Num(vm.used_bytes as f64 / gib));
        sample.insert("mem.total".into(), Value::Num(vm.total_bytes as f64 / gib));
        sample.insert("net.down".into(), Value::Num(down));
        sample.insert("net.up".into(), Value::Num(up));
        sample.insert("net.name".into(), Value::Text(self.net_name.clone()));
        sample.insert("net.down_total".into(), Value::Num(self.prev.0 as f64));
        sample.insert("net.up_total".into(), Value::Num(self.prev.1 as f64));
        sample.insert(
            "clock.time".into(),
            Value::Text(strftime_local("%H:%M", now)),
        );
        sample.insert(
            "clock.time_hms".into(),
            Value::Text(strftime_local("%H:%M:%S", now)),
        );
        sample.insert("clock.date".into(), Value::Text(self.date(now)));

        for (mid, val) in self.net_rate_por_adaptador(now) {
            if let Some(v) = val {
                sample.insert(mid, Value::Num(v));
            }
        }
        sample
    }

    fn catalog(&self) -> BTreeMap<String, MetricSpec> {
        let mut cat = BTreeMap::new();
        for (sl, nombre) in &self.nics {
            for (medida, texto) in [("down", "bajada"), ("up", "subida")] {
                let mid = format!("net.{sl}.{medida}");
                if let Some(base) = spec_for(&mid) {
                    cat.insert(
                        mid.clone(),
                        MetricSpec {
                            id: Cow::Owned(mid),
                            label: Cow::Owned(format!("{nombre} — {texto}")),
                            unit: base.unit,
                            kind: base.kind,
                            min: base.min,
                            max: base.max,
                        },
                    );
                }
            }
        }
        cat
    }

    fn groups(&self) -> BTreeMap<String, String> {
        let mut g = BTreeMap::new();
        for (sl, nombre) in &self.nics {
            for medida in ["down", "up"] {
                g.insert(format!("net.{sl}.{medida}"), format!("Red — {nombre}"));
            }
        }
        g
    }
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Tm {
    tm_sec: i32,
    tm_min: i32,
    tm_hour: i32,
    tm_mday: i32,
    tm_mon: i32,
    tm_year: i32,
    tm_wday: i32,
    tm_yday: i32,
    tm_isdst: i32,
}

const LC_TIME: i32 = 5;

unsafe extern "C" {
    fn setlocale(category: i32, locale: *const i8) -> *const i8;
    fn _localtime64_s(tm: *mut Tm, time: *const i64) -> i32;
    fn wcsftime(
        buf: *mut u16,
        maxsize: usize,
        format: *const u16,
        timeptr: *const Tm,
    ) -> usize;
}

fn ensure_locale() {
    static INIT: Once = Once::new();
    INIT.call_once(|| unsafe {
        setlocale(LC_TIME, b"\0".as_ptr() as *const i8);
    });
}

pub fn strftime_local(fmt: &str, timestamp: f64) -> String {
    ensure_locale();
    if fmt.is_empty() {
        return String::new();
    }
    let secs = timestamp.max(0.0) as i64;
    let mut tm = Tm::default();
    if unsafe { _localtime64_s(&mut tm, &secs) } != 0 {
        return String::new();
    }
    let mut wide_fmt: Vec<u16> = fmt.encode_utf16().collect();
    wide_fmt.push(0);
    let mut buf = vec![0u16; 256];
    let written = unsafe { wcsftime(buf.as_mut_ptr(), buf.len(), wide_fmt.as_ptr(), &tm) };
    if written == 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..written])
}

#[link(name = "iphlpapi")]
unsafe extern "system" {
    fn GetIfTable2(table: *mut *mut u8) -> u32;
    fn FreeMibTable(memory: *mut u8);
}

fn windows_if_stats() -> BTreeMap<String, NetIfStat> {
    const MIB_IF_ROW2_SIZE: usize = 1352;
    const TABLE_ROWS_OFFSET: usize = 8;
    const ALIAS_OFFSET: usize = 28;
    const ALIAS_LEN: usize = 257;
    const OPER_STATUS_OFFSET: usize = 1156;
    const TX_SPEED_OFFSET: usize = 1192;

    let mut table: *mut u8 = std::ptr::null_mut();
    if unsafe { GetIfTable2(&mut table) } != 0 || table.is_null() {
        return BTreeMap::new();
    }
    let mut out = BTreeMap::new();
    unsafe {
        let num_entries = *(table as *const u32) as usize;
        let rows_base = table.add(TABLE_ROWS_OFFSET);
        for i in 0..num_entries {
            let row = rows_base.add(i * MIB_IF_ROW2_SIZE);
            let alias_ptr = row.add(ALIAS_OFFSET) as *const u16;
            let slice = std::slice::from_raw_parts(alias_ptr, ALIAS_LEN);
            let end = slice.iter().position(|&c| c == 0).unwrap_or(ALIAS_LEN);
            if end == 0 {
                continue;
            }
            let name = String::from_utf16_lossy(&slice[..end]);
            let oper_status = *(row.add(OPER_STATUS_OFFSET) as *const i32);
            let tx_speed = *(row.add(TX_SPEED_OFFSET) as *const u64);
            let speed_mbps = if tx_speed == u64::MAX {
                0
            } else {
                tx_speed / 1_000_000
            };
            out.entry(name).or_insert(NetIfStat {
                is_up: oper_status == 1,
                speed_mbps,
            });
        }
        FreeMibTable(table);
    }
    out
}
