//! Formateo de valores para widgets de texto: plantillas, humanizadores y reglas de color.
//! Port de `vmaxpanel/render/text_format.py`.

use crate::layout::model::TextWidget;
use crate::metrics::Value;

pub const DASH: &str = "--";

/// Extrae un número utilizable para reglas o humanizadores.
/// Rechaza valores no numéricos, NaN e infinito para evitar lecturas espurias.
pub fn _num(value: Option<&Value>) -> Option<f64> {
    match value {
        Some(Value::Num(n)) if n.is_finite() => Some(*n),
        _ => None,
    }
}

/// 1258291 -> "1.2 MB/s": formato legible por humanos para tasas por segundo.
pub fn human_rate(bps: f64) -> String {
    if bps >= 1_048_576.0 {
        format!("{:.1} MB/s", bps / 1_048_576.0)
    } else if bps >= 1024.0 {
        format!("{:.0} KB/s", bps / 1024.0)
    } else {
        format!("{:.0} B/s", bps)
    }
}

/// 3221225472 -> "3.0 GiB": unidades binarias de almacenamiento.
pub fn human_bytes(b: f64) -> String {
    for (unit, div) in [("GiB", 1_073_741_824.0), ("MiB", 1_048_576.0), ("KiB", 1024.0)] {
        if b >= div {
            return format!("{:.1} {unit}", b / div);
        }
    }
    format!("{:.0} B", b)
}

/// 33098 -> "9h 11m": duración en tiempo legible con a lo sumo las dos unidades más significativas.
pub fn human_duration(segundos: f64) -> String {
    let s = (segundos.max(0.0)) as u64;
    let d = s / 86400;
    let resto = s % 86400;
    let h = resto / 3600;
    let resto = resto % 3600;
    let m = resto / 60;
    let seg = resto % 60;

    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m}m")
    } else if m > 0 {
        format!("{m}m {seg}s")
    } else {
        format!("{seg}s")
    }
}

/// Aplica el humanizador si corresponde, o la plantilla `w.format`.
pub fn format_value(w: &TextWidget, value: Option<&Value>) -> String {
    match w.humanize.as_str() {
        "rate" => match _num(value) {
            Some(v) => human_rate(v),
            None => DASH.to_string(),
        },
        "bytes" => match _num(value) {
            Some(v) => human_bytes(v),
            None => DASH.to_string(),
        },
        "duration" => match _num(value) {
            Some(v) => human_duration(v),
            None => DASH.to_string(),
        },
        _ => match value {
            None => _dashed(&w.format),
            Some(val) => match try_format(&w.format, val) {
                Some(res) => res,
                None => _dashed(&w.format),
            },
        },
    }
}

/// Reemplaza el campo `{...}` de la plantilla con DASH conservando prefijo y sufijo.
pub fn _dashed(fmt: &str) -> String {
    if let (Some(start), Some(end)) = (fmt.find('{'), fmt.find('}')) {
        if start < end {
            let prefix = &fmt[..start];
            let suffix = &fmt[end + 1..];
            return format!("{prefix}{DASH}{suffix}");
        }
    }
    DASH.to_string()
}

/// Intenta formatear un `Value` según la plantilla de estilo Python.
fn try_format(fmt: &str, val: &Value) -> Option<String> {
    let start = fmt.find('{')?;
    let end = fmt.find('}')?;
    if start >= end {
        return None;
    }
    let prefix = &fmt[..start];
    let suffix = &fmt[end + 1..];
    let inside = &fmt[start + 1..end];
    // "{0:...}" es el mismo campo que "{:...}".
    let inside = inside.strip_prefix('0').unwrap_or(inside);
    let spec = if let Some(stripped) = inside.strip_prefix(':') {
        stripped
    } else {
        inside
    };

    match val {
        Value::Num(n) => {
            if spec.ends_with('f') {
                let prec_str = spec.trim_end_matches('f').trim_start_matches('.');
                let prec: usize = if prec_str.is_empty() {
                    6
                } else {
                    prec_str.parse().ok()?
                };
                let formatted = format!("{n:.prec$}");
                Some(format!("{prefix}{formatted}{suffix}"))
            } else if spec == "d" {
                let formatted = format!("{}", *n as i64);
                Some(format!("{prefix}{formatted}{suffix}"))
            } else if spec.is_empty() || spec == "!s" || spec == "!r" || spec == "s" {
                let formatted = if n.fract() == 0.0 && n.abs() < 1e15 {
                    format!("{:.0}", n)
                } else {
                    format!("{n}")
                };
                Some(format!("{prefix}{formatted}{suffix}"))
            } else {
                None
            }
        }
        Value::Text(s) => {
            if spec.is_empty() || spec == "!s" || spec == "s" {
                Some(format!("{prefix}{s}{suffix}"))
            } else if spec == "!r" {
                Some(format!("{prefix}'{s}'{suffix}"))
            } else {
                // Especificadores numéricos (ej. {:.1f}) fallan con texto en Python
                None
            }
        }
    }
}

/// Determina el color para el widget según las reglas configuradas y el valor medido.
pub fn color_for<'a>(w: &'a TextWidget, value: Option<&Value>) -> &'a str {
    if let Some(v) = _num(value) {
        for rule in &w.rules {
            if rule.matches(v) {
                return &rule.color;
            }
        }
    }
    &w.color
}
