use std::{borrow::Cow, collections::BTreeMap, sync::LazyLock};

// Las familias llevan el índice en el texto; devolver un valor evita filtrar memoria para dar &'static.
pub fn spec_for(id: &str) -> Option<MetricSpec> {
    if let Some(spec) = METRICS.iter().find(|s| s.id == id) {
        return Some(spec.clone());
    }
    // $ en las expresiones de Python también acepta un salto de línea final.
    let parts: Vec<_> = id.strip_suffix('\n').unwrap_or(id).split('.').collect();
    let (label, unit, kind, max) = match parts.as_slice() {
        ["disk", "temp", n] if digits(n) => (
            format!("Disk {n} — temperature"),
            "°C",
            "number",
            Some(100.0),
        ),
        ["disk", "name", n] if digits(n) => (format!("Disk {n} — name"), "", "text", None),
        ["mb", "temp", "name", n] if digits(n) => {
            (format!("Motherboard — sensor {n} name"), "", "text", None)
        }
        ["vol", volume, measure]
            if volume.len() == 1 && volume.as_bytes()[0].is_ascii_uppercase() =>
        {
            let (label, unit, max) = match *measure {
                "free" => ("free", "GiB", None),
                "used" => ("used", "GiB", None),
                "total" => ("total", "GiB", None),
                "load" => ("usage", "%", Some(100.0)),
                _ => return None,
            };
            (format!("{volume}: — {label}"), unit, "number", max)
        }
        ["core", n, measure] if digits(n) => {
            let (label, unit, max) = match *measure {
                "temp" => ("temperature", "°C", 110.0),
                "clock" => ("frequency", "MHz", 6000.0),
                "load" => ("load", "%", 100.0),
                _ => return None,
            };
            (format!("Core {n} — {label}"), unit, "number", Some(max))
        }
        ["fan", n, "rpm"] if digits(n) => (format!("Fan {n}"), "RPM", "number", Some(3000.0)),
        ["mb", "temp", n] if digits(n) => (
            format!("Motherboard — temperature {n}"),
            "°C",
            "number",
            Some(100.0),
        ),
        ["net", adapter, measure] if valid_slug(adapter) => {
            let label = match *measure {
                "down" => "download",
                "up" => "upload",
                _ => return None,
            };
            (format!("{adapter} — {label}"), "B/s", "number", None)
        }
        _ => return None,
    };
    Some(MetricSpec {
        id: Cow::Owned(id.into()),
        label: Cow::Owned(label),
        unit: Cow::Borrowed(unit),
        kind: Cow::Borrowed(kind),
        min: (kind == "number").then_some(0.0),
        max,
    })
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| decimal(c).is_some())
}

fn decimal(c: char) -> Option<usize> {
    // Nd de Unicode, igual que \d de Python; is_numeric también aceptaría fracciones.
    const ZEROS: &[u32] = &[
        0x30, 0x660, 0x6f0, 0x7c0, 0x966, 0x9e6, 0xa66, 0xae6, 0xb66, 0xbe6, 0xc66, 0xce6, 0xd66,
        0xde6, 0xe50, 0xed0, 0xf20, 0x1040, 0x1090, 0x17e0, 0x1810, 0x1946, 0x19d0, 0x1a80, 0x1a90,
        0x1b50, 0x1bb0, 0x1c40, 0x1c50, 0xa620, 0xa8d0, 0xa900, 0xa9d0, 0xa9f0, 0xaa50, 0xabf0,
        0xff10, 0x104a0, 0x10d30, 0x11066, 0x110f0, 0x11136, 0x111d0, 0x112f0, 0x11450, 0x114d0,
        0x11650, 0x116c0, 0x11730, 0x118e0, 0x11950, 0x11c50, 0x11d50, 0x11da0, 0x11f50, 0x16a60,
        0x16ac0, 0x16b50, 0x1d7ce, 0x1d7d8, 0x1d7e2, 0x1d7ec, 0x1d7f6, 0x1e140, 0x1e2f0, 0x1e4f0,
        0x1e950, 0x1fbf0,
    ];
    ZEROS.iter().find_map(|&zero| {
        (c as u32)
            .checked_sub(zero)
            .filter(|&n| n < 10)
            .map(|n| n as usize)
    })
}

fn valid_slug(s: &str) -> bool {
    s.as_bytes()
        .first()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

pub fn is_metric(id: &str) -> bool {
    spec_for(id).is_some()
}

pub fn mb_temp_name_index(id: &str) -> Option<usize> {
    let n = id.strip_prefix("mb.temp.name.")?;
    let n = n.strip_suffix('\n').unwrap_or(n);
    if !digits(n) {
        return None;
    }
    n.chars().try_fold(0usize, |acc, c| {
        acc.checked_mul(10)?.checked_add(decimal(c)?)
    })
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("indice de disco invalido: {0}")]
pub struct InvalidDiskIndex(pub i64);

pub fn disk_metric(n: i64) -> Result<String, InvalidDiskIndex> {
    if n < 0 {
        Err(InvalidDiskIndex(n))
    } else {
        Ok(format!("disk.temp.{n}"))
    }
}

pub fn group_for(id: &str) -> Cow<'static, str> {
    let group = match id.split('.').next().unwrap_or_default() {
        "" => "Other",
        "cpu" => "CPU",
        "gpu" => "GPU",
        "mem" => "RAM",
        "net" => "Network",
        "clock" => "Clock",
        "disk" | "vol" => "Disks",
        "sys" => "System",
        "core" => "CPU cores",
        "fan" => "Fans",
        "mb" => "Motherboard",
        other => return Cow::Owned(other.to_uppercase()),
    };
    Cow::Borrowed(group)
}

pub fn slug(name: &str) -> String {
    let mut result = String::new();
    let mut separator = false;
    for c in nfkd(name).chars().filter(char::is_ascii) {
        if c.is_ascii_alphanumeric() {
            if separator && !result.is_empty() {
                result.push('-');
            }
            result.push(c.to_ascii_lowercase());
            separator = false;
        } else {
            separator = true;
        }
    }
    result
}

fn nfkd(text: &str) -> String {
    #[link(name = "Normaliz")]
    unsafe extern "system" {
        fn NormalizeString(form: i32, src: *const u16, len: i32, dest: *mut u16, cap: i32) -> i32;
    }
    let source: Vec<_> = text.encode_utf16().collect();
    if source.is_empty() {
        return String::new();
    }
    let Ok(len) = i32::try_from(source.len()) else {
        return text.into();
    };
    let mut capacity = unsafe { NormalizeString(6, source.as_ptr(), len, std::ptr::null_mut(), 0) };
    loop {
        if capacity <= 0 {
            return text.into();
        }
        let mut dest = vec![0u16; capacity as usize];
        let written =
            unsafe { NormalizeString(6, source.as_ptr(), len, dest.as_mut_ptr(), capacity) };
        if written > 0 {
            return String::from_utf16_lossy(&dest[..written as usize]);
        }
        if written == 0 {
            return text.into();
        }
        capacity = -written;
    }
}

fn replace_word(text: &str, word: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let mut result = String::new();
    let mut start = 0;
    for (pos, _) in lower.match_indices(word) {
        let end = pos + word.len();
        let boundary = |c: char| !(c.is_alphanumeric() || c == '_');
        if text[..pos].chars().next_back().is_none_or(boundary)
            && text[end..].chars().next().is_none_or(boundary)
        {
            result.push_str(&text[start..pos]);
            result.push(' ');
            start = end;
        }
    }
    result.push_str(&text[start..]);
    result
}

pub fn short_cpu_name(name: &str) -> String {
    if name.trim().is_empty() {
        return name.into();
    }
    let mut s = name.to_owned();
    for noise in ["(R)", "(TM)", "(tm)", "(C)", "®", "™", "©"] {
        s = s.replace(noise, " ");
    }
    let trimmed = s.trim_start();
    let number_end = trimmed
        .char_indices()
        .find(|(_, c)| decimal(*c).is_none())
        .map(|(i, _)| i)
        .unwrap_or(trimmed.len());
    if number_end > 0
        && let Some(suffix) = trimmed[number_end..].get(..2)
    {
        let rest = &trimmed[number_end + 2..];
        if ["th", "st", "nd", "rd"]
            .iter()
            .any(|v| suffix.eq_ignore_ascii_case(v))
            && rest.starts_with(char::is_whitespace)
        {
            let rest = rest.trim_start();
            if rest.get(..3).is_some_and(|v| v.eq_ignore_ascii_case("gen"))
                && rest[3..].starts_with(char::is_whitespace)
            {
                s = rest[3..].trim_start().into();
            }
        }
    }
    if let Some(pos) = s.find('@') {
        let prefix = s[..pos].trim_end();
        s = if prefix
            .get(prefix.len().saturating_sub(3)..)
            .is_some_and(|v| v.eq_ignore_ascii_case("cpu"))
            && prefix[..prefix.len() - 3]
                .chars()
                .next_back()
                .is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
        {
            prefix[..prefix.len() - 3].into()
        } else {
            prefix.into()
        };
    }
    let lower = s.to_ascii_lowercase();
    let mut ranges = Vec::new();
    for (pos, _) in lower.match_indices("-core") {
        if s[pos + 5..]
            .chars()
            .next()
            .is_some_and(|c| c.is_alphanumeric() || c == '_')
        {
            continue;
        }
        let start = s[..pos]
            .char_indices()
            .rev()
            .take_while(|(_, c)| decimal(*c).is_some())
            .last()
            .map(|(i, _)| i);
        if let Some(start) = start {
            if s[..start]
                .chars()
                .next_back()
                .is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
            {
                ranges.push(start..pos + 5);
            }
        }
    }
    for range in ranges.into_iter().rev() {
        s.replace_range(range, " ");
    }
    s = replace_word(&s, "processor");
    let lower = s.to_ascii_lowercase();
    let mut ranges = Vec::new();
    for (pos, _) in lower.match_indices("genuine") {
        let remainder = &s[pos + 7..];
        let tail = remainder.trim_start();
        let end = pos + 7 + remainder.len() - tail.len() + 5;
        if tail
            .get(..5)
            .is_some_and(|v| v.eq_ignore_ascii_case("intel"))
            && s[..pos]
                .chars()
                .next_back()
                .is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
            && s[end..]
                .chars()
                .next()
                .is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
        {
            ranges.push(pos..end);
        }
    }
    for range in ranges.into_iter().rev() {
        s.replace_range(range, " ");
    }
    for word in ["intel", "amd", "authenticamd"] {
        s = replace_word(&s, word);
    }
    let clean = s
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches([' ', ',', ';', '-'])
        .to_owned();
    if clean.is_empty() { name.into() } else { clean }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MetricSpec {
    pub id: Cow<'static, str>,
    pub label: Cow<'static, str>,
    pub unit: Cow<'static, str>,
    pub kind: Cow<'static, str>,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum Value {
    Num(f64),
    Text(String),
}
pub type Sample = BTreeMap<String, Value>;

pub static METRICS: LazyLock<Vec<MetricSpec>> = LazyLock::new(|| {
    vec![
        MetricSpec {
            id: Cow::Borrowed("cpu.name"),
            label: Cow::Borrowed("CPU model"),
            unit: Cow::Borrowed(""),
            kind: Cow::Borrowed("text"),
            min: None,
            max: None,
        },
        MetricSpec {
            id: Cow::Borrowed("cpu.name_short"),
            label: Cow::Borrowed("CPU model (short)"),
            unit: Cow::Borrowed(""),
            kind: Cow::Borrowed("text"),
            min: None,
            max: None,
        },
        MetricSpec {
            id: Cow::Borrowed("cpu.load"),
            label: Cow::Borrowed("CPU load"),
            unit: Cow::Borrowed("%"),
            kind: Cow::Borrowed("number"),
            min: Some(0.0),
            max: Some(100.0),
        },
        MetricSpec {
            id: Cow::Borrowed("cpu.temp"),
            label: Cow::Borrowed("CPU temperature"),
            unit: Cow::Borrowed("°C"),
            kind: Cow::Borrowed("number"),
            min: Some(0.0),
            max: Some(110.0),
        },
        MetricSpec {
            id: Cow::Borrowed("cpu.clock"),
            label: Cow::Borrowed("CPU clock"),
            unit: Cow::Borrowed("MHz"),
            kind: Cow::Borrowed("number"),
            min: Some(0.0),
            max: Some(6000.0),
        },
        MetricSpec {
            id: Cow::Borrowed("cpu.vcore"),
            label: Cow::Borrowed("VCore"),
            unit: Cow::Borrowed("V"),
            kind: Cow::Borrowed("number"),
            min: Some(0.0),
            max: Some(2.0),
        },
        MetricSpec {
            id: Cow::Borrowed("cpu.vrm_temp"),
            label: Cow::Borrowed("VRM temperature"),
            unit: Cow::Borrowed("°C"),
            kind: Cow::Borrowed("number"),
            min: Some(0.0),
            max: Some(120.0),
        },
        MetricSpec {
            id: Cow::Borrowed("cpu.power"),
            label: Cow::Borrowed("CPU power"),
            unit: Cow::Borrowed("W"),
            kind: Cow::Borrowed("number"),
            min: Some(0.0),
            max: Some(300.0),
        },
        MetricSpec {
            id: Cow::Borrowed("cpu.fan"),
            label: Cow::Borrowed("CPU fan"),
            unit: Cow::Borrowed("RPM"),
            kind: Cow::Borrowed("number"),
            min: Some(0.0),
            max: Some(3000.0),
        },
        MetricSpec {
            id: Cow::Borrowed("mb.name"),
            label: Cow::Borrowed("Motherboard model"),
            unit: Cow::Borrowed(""),
            kind: Cow::Borrowed("text"),
            min: None,
            max: None,
        },
        MetricSpec {
            id: Cow::Borrowed("gpu.name"),
            label: Cow::Borrowed("GPU model"),
            unit: Cow::Borrowed(""),
            kind: Cow::Borrowed("text"),
            min: None,
            max: None,
        },
        MetricSpec {
            id: Cow::Borrowed("gpu.load"),
            label: Cow::Borrowed("GPU load"),
            unit: Cow::Borrowed("%"),
            kind: Cow::Borrowed("number"),
            min: Some(0.0),
            max: Some(100.0),
        },
        MetricSpec {
            id: Cow::Borrowed("gpu.temp"),
            label: Cow::Borrowed("GPU temperature"),
            unit: Cow::Borrowed("°C"),
            kind: Cow::Borrowed("number"),
            min: Some(0.0),
            max: Some(110.0),
        },
        MetricSpec {
            id: Cow::Borrowed("gpu.hotspot"),
            label: Cow::Borrowed("GPU hot spot"),
            unit: Cow::Borrowed("°C"),
            kind: Cow::Borrowed("number"),
            min: Some(0.0),
            max: Some(130.0),
        },
        MetricSpec {
            id: Cow::Borrowed("gpu.clock"),
            label: Cow::Borrowed("GPU clock"),
            unit: Cow::Borrowed("MHz"),
            kind: Cow::Borrowed("number"),
            min: Some(0.0),
            max: Some(4000.0),
        },
        MetricSpec {
            id: Cow::Borrowed("gpu.power"),
            label: Cow::Borrowed("GPU power"),
            unit: Cow::Borrowed("W"),
            kind: Cow::Borrowed("number"),
            min: Some(0.0),
            max: Some(600.0),
        },
        MetricSpec {
            id: Cow::Borrowed("gpu.vram"),
            label: Cow::Borrowed("VRAM used"),
            unit: Cow::Borrowed("%"),
            kind: Cow::Borrowed("number"),
            min: Some(0.0),
            max: Some(100.0),
        },
        MetricSpec {
            id: Cow::Borrowed("gpu.vram_used"),
            label: Cow::Borrowed("VRAM used (GiB)"),
            unit: Cow::Borrowed("GiB"),
            kind: Cow::Borrowed("number"),
            min: Some(0.0),
            max: Some(64.0),
        },
        MetricSpec {
            id: Cow::Borrowed("gpu.vram_total"),
            label: Cow::Borrowed("VRAM total"),
            unit: Cow::Borrowed("GiB"),
            kind: Cow::Borrowed("number"),
            min: Some(0.0),
            max: Some(64.0),
        },
        MetricSpec {
            id: Cow::Borrowed("gpu.fan"),
            label: Cow::Borrowed("GPU fan"),
            unit: Cow::Borrowed("RPM"),
            kind: Cow::Borrowed("number"),
            min: Some(0.0),
            max: Some(4000.0),
        },
        MetricSpec {
            id: Cow::Borrowed("mem.load"),
            label: Cow::Borrowed("RAM usage"),
            unit: Cow::Borrowed("%"),
            kind: Cow::Borrowed("number"),
            min: Some(0.0),
            max: Some(100.0),
        },
        MetricSpec {
            id: Cow::Borrowed("mem.used"),
            label: Cow::Borrowed("RAM used"),
            unit: Cow::Borrowed("GiB"),
            kind: Cow::Borrowed("number"),
            min: Some(0.0),
            max: Some(256.0),
        },
        MetricSpec {
            id: Cow::Borrowed("mem.total"),
            label: Cow::Borrowed("RAM total"),
            unit: Cow::Borrowed("GiB"),
            kind: Cow::Borrowed("number"),
            min: Some(0.0),
            max: Some(256.0),
        },
        MetricSpec {
            id: Cow::Borrowed("mem.speed"),
            label: Cow::Borrowed("RAM speed"),
            unit: Cow::Borrowed("MT/s"),
            kind: Cow::Borrowed("number"),
            min: Some(0.0),
            max: Some(12000.0),
        },
        MetricSpec {
            id: Cow::Borrowed("net.down"),
            label: Cow::Borrowed("Download"),
            unit: Cow::Borrowed("B/s"),
            kind: Cow::Borrowed("number"),
            min: Some(0.0),
            max: None,
        },
        MetricSpec {
            id: Cow::Borrowed("net.up"),
            label: Cow::Borrowed("Upload"),
            unit: Cow::Borrowed("B/s"),
            kind: Cow::Borrowed("number"),
            min: Some(0.0),
            max: None,
        },
        MetricSpec {
            id: Cow::Borrowed("net.name"),
            label: Cow::Borrowed("Active network adapter"),
            unit: Cow::Borrowed(""),
            kind: Cow::Borrowed("text"),
            min: None,
            max: None,
        },
        MetricSpec {
            id: Cow::Borrowed("net.down_total"),
            label: Cow::Borrowed("Session download"),
            unit: Cow::Borrowed("B"),
            kind: Cow::Borrowed("number"),
            min: Some(0.0),
            max: None,
        },
        MetricSpec {
            id: Cow::Borrowed("net.up_total"),
            label: Cow::Borrowed("Session upload"),
            unit: Cow::Borrowed("B"),
            kind: Cow::Borrowed("number"),
            min: Some(0.0),
            max: None,
        },
        MetricSpec {
            id: Cow::Borrowed("clock.time"),
            label: Cow::Borrowed("Time"),
            unit: Cow::Borrowed(""),
            kind: Cow::Borrowed("text"),
            min: None,
            max: None,
        },
        MetricSpec {
            id: Cow::Borrowed("clock.time_hms"),
            label: Cow::Borrowed("Time with seconds"),
            unit: Cow::Borrowed(""),
            kind: Cow::Borrowed("text"),
            min: None,
            max: None,
        },
        MetricSpec {
            id: Cow::Borrowed("clock.date"),
            label: Cow::Borrowed("Date"),
            unit: Cow::Borrowed(""),
            kind: Cow::Borrowed("text"),
            min: None,
            max: None,
        },
        MetricSpec {
            id: Cow::Borrowed("sys.uptime"),
            label: Cow::Borrowed("Uptime"),
            unit: Cow::Borrowed("s"),
            kind: Cow::Borrowed("number"),
            min: Some(0.0),
            max: None,
        },
        MetricSpec {
            id: Cow::Borrowed("sys.procs"),
            label: Cow::Borrowed("Processes"),
            unit: Cow::Borrowed(""),
            kind: Cow::Borrowed("number"),
            min: Some(0.0),
            max: None,
        },
    ]
});
