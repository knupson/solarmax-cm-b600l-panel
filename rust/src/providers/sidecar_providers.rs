use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use crate::metrics::{
    MetricSpec, Sample, Value, group_for, mb_temp_name_index, short_cpu_name, spec_for,
};
use crate::providers::Provider;
use crate::providers::sidecar::{STALE_AFTER, SidecarClient};

// Mapeo de entradas de temperatura del SuperIO por modelo de placa (SMBIOS), nunca por chip.
pub const NOMBRES_POR_PLACA: &[(&str, &[&str])] = &[(
    "B760M D3HP",
    &["System1", "PCH", "CPU", "PCIEX16", "VRM MOS", "System2"],
)];

fn es_nombre_generico(s: &str) -> bool {
    let s = s.strip_suffix('\n').unwrap_or(s);
    let Some(rest) = s.strip_prefix("Temperature #") else {
        return false;
    };
    !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit())
}

fn check_and_read_namespace(
    client: &SidecarClient,
    namespace: &str,
    reason: &str,
) -> Result<Sample, String> {
    if !client.fresh() {
        return Err(format!(
            "the sidecar has delivered no data for more than {STALE_AFTER:.0} s"
        ));
    }
    if !client.caps().get(namespace).copied().unwrap_or(false) {
        return Err(reason.to_string());
    }
    let raw = client.namespace(namespace);
    let mut sample = Sample::new();
    if let Some(obj) = raw.as_object() {
        for (k, v) in obj {
            match v {
                serde_json::Value::Number(n) => {
                    if let Some(f) = n.as_f64() {
                        sample.insert(k.clone(), Value::Num(f));
                    }
                }
                serde_json::Value::String(s) => {
                    sample.insert(k.clone(), Value::Text(s.clone()));
                }
                // null en el JSON representa None en Python: la clave existe para metrics(), pero no hay dato en esta muestra.
                _ => {}
            }
        }
    }
    Ok(sample)
}

fn probe_namespace(
    client: &SidecarClient,
    namespace: &str,
    reason: &str,
    out_reason: &mut Option<String>,
) -> bool {
    if !client.caps().get(namespace).copied().unwrap_or(false) {
        *out_reason = Some(reason.to_string());
        false
    } else {
        *out_reason = None;
        true
    }
}

fn dynamic_metrics(client: &SidecarClient, namespace: &str) -> Vec<String> {
    let raw = client.namespace(namespace);
    let Some(obj) = raw.as_object() else {
        return Vec::new();
    };
    let set: BTreeSet<String> = obj.keys().cloned().collect();
    set.into_iter().collect()
}

fn dynamic_catalog(metrics: &[String]) -> BTreeMap<String, MetricSpec> {
    let mut cat = BTreeMap::new();
    for mid in metrics {
        if let Some(base) = spec_for(mid) {
            cat.insert(mid.clone(), base);
        }
    }
    cat
}

fn dynamic_groups(metrics: &[String]) -> BTreeMap<String, String> {
    let mut g = BTreeMap::new();
    for mid in metrics {
        g.insert(mid.clone(), group_for(mid).into_owned());
    }
    g
}

pub struct Gsa1Provider {
    client: SidecarClient,
    unavailable_reason: Option<String>,
}

impl Gsa1Provider {
    pub const REASON: &str =
        "needs a Gigabyte board with the GSA1 ACPI-WMI interface (class GSA1_ACPIMethod)";

    pub fn new(client: impl Into<SidecarClient>) -> Self {
        Self {
            client: client.into(),
            unavailable_reason: None,
        }
    }
}

impl Provider for Gsa1Provider {
    fn name(&self) -> &str {
        "gsa1"
    }

    fn unavailable_reason(&self) -> Option<&str> {
        self.unavailable_reason.as_deref()
    }

    fn probe(&mut self) -> bool {
        probe_namespace(
            &self.client,
            "gsa1",
            Self::REASON,
            &mut self.unavailable_reason,
        )
    }

    fn metrics(&self) -> Vec<String> {
        vec!["cpu.temp".into(), "cpu.vrm_temp".into(), "cpu.vcore".into()]
    }

    fn read(&mut self) -> Sample {
        self.try_read().unwrap_or_else(|e| panic!("{e}"))
    }

    fn try_read(&mut self) -> Result<Sample, String> {
        check_and_read_namespace(&self.client, "gsa1", Self::REASON)
    }
}

pub struct PdhProvider {
    client: SidecarClient,
    unavailable_reason: Option<String>,
}

impl PdhProvider {
    pub const REASON: &str = "could not read the PDH counter % Processor Performance";

    pub fn new(client: impl Into<SidecarClient>) -> Self {
        Self {
            client: client.into(),
            unavailable_reason: None,
        }
    }
}

impl Provider for PdhProvider {
    fn name(&self) -> &str {
        "pdh"
    }

    fn unavailable_reason(&self) -> Option<&str> {
        self.unavailable_reason.as_deref()
    }

    fn probe(&mut self) -> bool {
        probe_namespace(
            &self.client,
            "pdh",
            Self::REASON,
            &mut self.unavailable_reason,
        )
    }

    fn metrics(&self) -> Vec<String> {
        vec![
            "cpu.clock".into(),
            "cpu.name".into(),
            "cpu.name_short".into(),
        ]
    }

    fn read(&mut self) -> Sample {
        self.try_read().unwrap_or_else(|e| panic!("{e}"))
    }

    fn try_read(&mut self) -> Result<Sample, String> {
        let mut muestra = check_and_read_namespace(&self.client, "pdh", Self::REASON)?;
        if let Some(Value::Text(nombre)) = muestra.get("cpu.name").cloned() {
            muestra.insert(
                "cpu.name_short".into(),
                Value::Text(short_cpu_name(&nombre)),
            );
        }
        Ok(muestra)
    }
}

pub struct SmbiosProvider {
    client: SidecarClient,
    unavailable_reason: Option<String>,
}

impl SmbiosProvider {
    pub const REASON: &str = "could not read Win32_PhysicalMemory";

    pub fn new(client: impl Into<SidecarClient>) -> Self {
        Self {
            client: client.into(),
            unavailable_reason: None,
        }
    }
}

impl Provider for SmbiosProvider {
    fn name(&self) -> &str {
        "smbios"
    }

    fn unavailable_reason(&self) -> Option<&str> {
        self.unavailable_reason.as_deref()
    }

    fn probe(&mut self) -> bool {
        probe_namespace(
            &self.client,
            "smbios",
            Self::REASON,
            &mut self.unavailable_reason,
        )
    }

    fn metrics(&self) -> Vec<String> {
        vec!["mem.speed".into(), "mb.name".into()]
    }

    fn read(&mut self) -> Sample {
        self.try_read().unwrap_or_else(|e| panic!("{e}"))
    }

    fn try_read(&mut self) -> Result<Sample, String> {
        check_and_read_namespace(&self.client, "smbios", Self::REASON)
    }
}

pub struct CpuLhmProvider {
    client: SidecarClient,
    unavailable_reason: Option<String>,
}

impl CpuLhmProvider {
    pub const REASON: &str = "LibreHardwareMonitor exposed no CPU sensors";

    pub fn new(client: impl Into<SidecarClient>) -> Self {
        Self {
            client: client.into(),
            unavailable_reason: None,
        }
    }
}

impl Provider for CpuLhmProvider {
    fn name(&self) -> &str {
        "cpulhm"
    }

    fn unavailable_reason(&self) -> Option<&str> {
        self.unavailable_reason.as_deref()
    }

    fn probe(&mut self) -> bool {
        probe_namespace(
            &self.client,
            "cpulhm",
            Self::REASON,
            &mut self.unavailable_reason,
        )
    }

    fn metrics(&self) -> Vec<String> {
        dynamic_metrics(&self.client, "cpulhm")
    }

    fn read(&mut self) -> Sample {
        self.try_read().unwrap_or_else(|e| panic!("{e}"))
    }

    fn try_read(&mut self) -> Result<Sample, String> {
        check_and_read_namespace(&self.client, "cpulhm", Self::REASON)
    }

    fn catalog(&self) -> BTreeMap<String, MetricSpec> {
        dynamic_catalog(&self.metrics())
    }

    fn groups(&self) -> BTreeMap<String, String> {
        dynamic_groups(&self.metrics())
    }
}

pub struct MoboProvider {
    client: SidecarClient,
    unavailable_reason: Option<String>,
}

impl MoboProvider {
    pub const REASON: &str = "could not read the board SuperIO";

    pub fn new(client: impl Into<SidecarClient>) -> Self {
        Self {
            client: client.into(),
            unavailable_reason: None,
        }
    }
}

impl Provider for MoboProvider {
    fn name(&self) -> &str {
        "mobo"
    }

    fn unavailable_reason(&self) -> Option<&str> {
        self.unavailable_reason.as_deref()
    }

    fn probe(&mut self) -> bool {
        probe_namespace(
            &self.client,
            "mobo",
            Self::REASON,
            &mut self.unavailable_reason,
        )
    }

    fn metrics(&self) -> Vec<String> {
        dynamic_metrics(&self.client, "mobo")
    }

    fn read(&mut self) -> Sample {
        self.try_read().unwrap_or_else(|e| panic!("{e}"))
    }

    fn try_read(&mut self) -> Result<Sample, String> {
        let mut muestra = check_and_read_namespace(&self.client, "mobo", Self::REASON)?;
        let smbios = self.client.namespace("smbios");
        let placa = smbios
            .get("mb.name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        let Some(&(_, nombres)) = NOMBRES_POR_PLACA.iter().find(|&&(p, _)| p == placa) else {
            return Ok(muestra);
        };
        for (mid, valor) in muestra.iter_mut() {
            if let Some(n) = mb_temp_name_index(mid)
                && n < nombres.len()
                && let Value::Text(s) = valor
                && es_nombre_generico(s)
            {
                *valor = Value::Text(nombres[n].to_string());
            }
        }
        Ok(muestra)
    }

    fn catalog(&self) -> BTreeMap<String, MetricSpec> {
        let mut cat = dynamic_catalog(&self.metrics());
        if let Some(base) = cat.get_mut("cpu.fan") {
            base.label = Cow::Borrowed("CPU fan (header 1)");
        }
        cat
    }

    fn groups(&self) -> BTreeMap<String, String> {
        dynamic_groups(&self.metrics())
    }
}

pub struct LhmProvider {
    client: SidecarClient,
    unavailable_reason: Option<String>,
}

impl LhmProvider {
    pub const REASON: &str = "could not open LibreHardwareMonitor (LibreHardwareMonitorLib.dll or HidSharp.dll is missing beside it)";

    const FIXED: &[&str] = &[
        "gpu.name",
        "gpu.load",
        "gpu.temp",
        "gpu.hotspot",
        "gpu.clock",
        "gpu.power",
        "gpu.vram",
        "gpu.vram_used",
        "gpu.vram_total",
        "gpu.fan",
    ];

    pub fn new(client: impl Into<SidecarClient>) -> Self {
        Self {
            client: client.into(),
            unavailable_reason: None,
        }
    }
}

impl Provider for LhmProvider {
    fn name(&self) -> &str {
        "lhm"
    }

    fn unavailable_reason(&self) -> Option<&str> {
        self.unavailable_reason.as_deref()
    }

    fn probe(&mut self) -> bool {
        probe_namespace(
            &self.client,
            "lhm",
            Self::REASON,
            &mut self.unavailable_reason,
        )
    }

    fn metrics(&self) -> Vec<String> {
        let mut set: BTreeSet<String> = Self::FIXED.iter().map(|&s| s.to_string()).collect();
        if let Some(obj) = self.client.namespace("lhm").as_object() {
            for k in obj.keys() {
                if k.starts_with("disk.temp.") || k.starts_with("disk.name.") {
                    set.insert(k.clone());
                }
            }
        }
        set.into_iter().collect()
    }

    fn read(&mut self) -> Sample {
        self.try_read().unwrap_or_else(|e| panic!("{e}"))
    }

    fn try_read(&mut self) -> Result<Sample, String> {
        check_and_read_namespace(&self.client, "lhm", Self::REASON)
    }
}
