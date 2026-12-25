//! Validador y constructor de modelos de layout.
//! Devuelve la lista completa de errores en lenguaje claro.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::loader::LayoutError;
use super::model::*;

pub const SUPPORTED_VERSION: u32 = 1;
pub const MAX_FPS: f64 = 60.0;
pub const ROTATIONS: [u16; 4] = [0, 90, 180, 270];

const WIDGET_TYPES: &[&str] = &["arc", "bar", "graph", "image", "label", "rect", "text"];
pub const BACKGROUND_TYPES: &[&str] = &["gradient", "image", "procedural", "sequence", "solid", "video"];
const ALIGNS: &[&str] = &["center", "left", "right"];
pub const FITS: &[&str] = &["contain", "cover", "stretch"];
const HUMANIZE_MODES: &[&str] = &["bytes", "duration", "none", "rate"];
pub const PROCEDURALES: &[&str] = &["pulse", "scroll"];

pub(crate) const PANEL_KEYS: &[&str] = &["brightness", "fps", "jpeg_quality", "rotate"];
pub(crate) const FONT_KEYS: &[&str] = &["bold", "fallbacks", "family", "size"];

const TEXT_KEYS: &[&str] = &["align", "color", "font", "format", "humanize", "id", "metric", "rules", "type", "x", "y"];
const LABEL_KEYS: &[&str] = &["align", "color", "font", "id", "text", "type", "x", "y"];
const BAR_KEYS: &[&str] = &["fill", "h", "id", "max", "metric", "min", "radius", "track", "type", "w", "x", "y"];
const ARC_KEYS: &[&str] = &["fill", "id", "max", "metric", "min", "r", "start_angle", "sweep", "thickness", "track", "type", "x", "y"];
const GRAPH_KEYS: &[&str] = &["color", "h", "id", "max", "metric", "min", "samples", "track", "type", "w", "x", "y"];
const IMAGE_KEYS: &[&str] = &["h", "id", "src", "type", "w", "x", "y"];
const RECT_KEYS: &[&str] = &["fill", "h", "id", "radius", "stroke", "stroke_width", "type", "w", "x", "y"];

const RESERVED_DEVICES: &[&str] = &[
    "con", "prn", "aux", "nul", "conin$", "conout$",
    "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9",
    "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

const STATIC_METRICS: &[&str] = &[
    "cpu.name", "cpu.name_short", "cpu.load", "cpu.temp", "cpu.clock", "cpu.vcore", "cpu.vrm_temp", "cpu.power", "cpu.fan",
    "mb.name",
    "gpu.name", "gpu.load", "gpu.temp", "gpu.hotspot", "gpu.clock", "gpu.power", "gpu.vram", "gpu.vram_used", "gpu.vram_total", "gpu.fan",
    "mem.load", "mem.used", "mem.total", "mem.speed",
    "net.down", "net.up", "net.name", "net.down_total", "net.up_total",
    "clock.time", "clock.time_hms", "clock.date",
    "sys.uptime", "sys.procs",
];

/// Claves que acepta cada tipo de fondo; el editor dibuja sus campos con esto.
pub fn background_keys(tipo: &str) -> &'static [&'static str] {
    match tipo {
        "solid" => &["color", "type"],
        "gradient" => &["angle", "color", "stops", "type"],
        "image" => &["color", "fit", "src", "type"],
        "sequence" => &["color", "fit", "fps", "src", "type"],
        "video" => &["color", "fit", "fps", "src", "type"],
        "procedural" => &["angle", "color", "name", "period", "speed", "stops", "type"],
        _ => &[],
    }
}

pub fn is_metric(mid: &str) -> bool {
    if STATIC_METRICS.contains(&mid) {
        return true;
    }
    if let Some(rest) = mid.strip_prefix("disk.temp.") {
        if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
            return true;
        }
    }
    if let Some(rest) = mid.strip_prefix("disk.name.") {
        if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
            return true;
        }
    }
    if let Some(rest) = mid.strip_prefix("mb.temp.name.") {
        if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
            return true;
        }
    }
    if let Some(rest) = mid.strip_prefix("mb.temp.") {
        if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
            return true;
        }
    }
    if let Some(rest) = mid.strip_prefix("vol.") {
        let parts: Vec<&str> = rest.split('.').collect();
        if parts.len() == 2 {
            let drive = parts[0];
            let measure = parts[1];
            if drive.len() == 1 && drive.chars().next().unwrap().is_ascii_uppercase() {
                if matches!(measure, "free" | "used" | "total" | "load") {
                    return true;
                }
            }
        }
    }
    if let Some(rest) = mid.strip_prefix("core.") {
        let parts: Vec<&str> = rest.split('.').collect();
        if parts.len() == 2 {
            let core_idx = parts[0];
            let measure = parts[1];
            if !core_idx.is_empty() && core_idx.chars().all(|c| c.is_ascii_digit()) {
                if matches!(measure, "temp" | "clock" | "load") {
                    return true;
                }
            }
        }
    }
    if let Some(rest) = mid.strip_prefix("fan.") {
        if let Some(idx) = rest.strip_suffix(".rpm") {
            if !idx.is_empty() && idx.chars().all(|c| c.is_ascii_digit()) {
                return true;
            }
        }
    }
    if let Some(rest) = mid.strip_prefix("net.") {
        let parts: Vec<&str> = rest.split('.').collect();
        if parts.len() == 2 {
            let slug = parts[0];
            let dir = parts[1];
            if !slug.is_empty() {
                let first = slug.chars().next().unwrap();
                if (first.is_ascii_lowercase() || first.is_ascii_digit())
                    && slug.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
                    && matches!(dir, "down" | "up")
                {
                    return true;
                }
            }
        }
    }
    false
}

fn es_dispositivo(segmento: &str) -> bool {
    let base = segmento.split('.').next().unwrap_or("").trim().to_ascii_lowercase();
    RESERVED_DEVICES.contains(&base.as_str())
}

fn is_unsafe_normalized_path(s: &str) -> bool {
    if s.starts_with('/') || s.contains(':') {
        return true;
    }
    s.split('/').any(|seg| !seg.is_empty() && es_dispositivo(seg))
}

fn posixpath_normpath(s: &str) -> String {
    let mut stack: Vec<&str> = Vec::new();
    for seg in s.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            if let Some(&top) = stack.last() {
                if top != ".." {
                    stack.pop();
                    continue;
                }
            }
            stack.push("..");
        } else {
            stack.push(seg);
        }
    }
    if stack.is_empty() {
        ".".to_string()
    } else {
        stack.join("/")
    }
}

pub fn safe_asset_path(src: &str) -> Option<String> {
    if src.trim().is_empty() {
        return None;
    }
    let s = src.replace('\\', "/");
    if is_unsafe_normalized_path(&s) {
        return None;
    }
    let norm = posixpath_normpath(&s);
    if norm == "." || norm == ".." || norm.starts_with("../") {
        return None;
    }
    if is_unsafe_normalized_path(&norm) {
        return None;
    }
    Some(norm)
}

pub fn safe_asset_path_in(src: &str, assets: &Path) -> Option<PathBuf> {
    safe_asset_path(src).map(|p| assets.join(p))
}

pub fn safe_asset_path_buf(src: &str, assets: &Path) -> Option<PathBuf> {
    safe_asset_path_in(src, assets)
}

fn is_int(v: Option<&serde_json::Value>) -> bool {
    match v {
        Some(serde_json::Value::Number(n)) => n.is_i64() || n.is_u64(),
        _ => false,
    }
}

fn is_num(v: Option<&serde_json::Value>) -> bool {
    match v {
        Some(serde_json::Value::Number(_)) => true,
        _ => false,
    }
}

fn py_str_repr(s: &str) -> String {
    if s.contains('\'') && !s.contains('"') {
        format!("\"{s}\"")
    } else {
        format!("'{s}'")
    }
}

fn py_repr(v: Option<&serde_json::Value>) -> String {
    match v {
        None | Some(serde_json::Value::Null) => "None".to_string(),
        Some(serde_json::Value::Bool(true)) => "True".to_string(),
        Some(serde_json::Value::Bool(false)) => "False".to_string(),
        Some(serde_json::Value::Number(n)) => n.to_string(),
        Some(serde_json::Value::String(s)) => {
            if s.contains('\'') && !s.contains('"') {
                format!("\"{s}\"")
            } else {
                format!("'{s}'")
            }
        }
        Some(serde_json::Value::Array(arr)) => {
            let inner = arr.iter().map(|x| py_repr(Some(x))).collect::<Vec<_>>().join(", ");
            format!("[{inner}]")
        }
        Some(serde_json::Value::Object(_)) => "{...}".to_string(),
    }
}

fn is_valid_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())
}

fn check_color(errs: &mut Vec<String>, where_: &str, v: Option<&serde_json::Value>) {
    match v {
        Some(serde_json::Value::String(s)) if is_valid_color(s) => {}
        _ => {
            errs.push(format!("{where_}: invalid color {}, expected #RRGGBB", py_repr(v)));
        }
    }
}

fn check_fallbacks(errs: &mut Vec<String>, alias: &str, v: Option<&serde_json::Value>) {
    let val = match v {
        None | Some(serde_json::Value::Null) => return,
        Some(v) => v,
    };
    let arr = match val.as_array() {
        Some(a) => a,
        None => {
            errs.push(format!("fonts.{alias}.fallbacks: expected a list of family names"));
            return;
        }
    };
    for (i, fam) in arr.iter().enumerate() {
        match fam.as_str() {
            Some(s) if !s.trim().is_empty() => {}
            _ => {
                errs.push(format!("fonts.{alias}.fallbacks[{i}]: {} is not a family name", py_repr(Some(fam))));
            }
        }
    }
}

fn check_format(errs: &mut Vec<String>, where_: &str, v: Option<&serde_json::Value>) {
    let s = match v.and_then(|x| x.as_str()) {
        Some(s) => s,
        None => {
            errs.push(format!("{where_}: format must be text"));
            return;
        }
    };

    let repr = py_repr(v);
    let mut fields = Vec::new();
    let mut has_nested = false;
    let bytes = s.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'{' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'{' {
                i += 2;
                continue;
            }
            let mut j = i + 1;
            let mut found = false;
            while j < bytes.len() {
                if bytes[j] == b'}' {
                    found = true;
                    break;
                }
                j += 1;
            }
            if !found {
                errs.push(format!("{where_}: invalid format {repr}: Expected '}}' before end of string"));
                return;
            }
            let content = &s[i + 1..j];
            let (field_part, spec_part) = match content.split_once(':') {
                Some((f, sp)) => (f, Some(sp)),
                None => (content, None),
            };
            if let Some(spec) = spec_part {
                if spec.contains('{') {
                    has_nested = true;
                }
            }
            let field_name = match field_part.split_once('!') {
                Some((f, _)) => f,
                None => field_part,
            };
            fields.push(field_name);
            i = j + 1;
        } else if bytes[i] == b'}' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'}' {
                i += 2;
                continue;
            }
            errs.push(format!("{where_}: invalid format {repr}: Single '}}' encountered in format string"));
            return;
        } else {
            i += 1;
        }
    }

    if has_nested {
        errs.push(format!("{where_}: format {repr} cannot nest another replacement field inside the format_spec"));
    }
    if fields.len() != 1 {
        errs.push(format!("{where_}: format {repr} must have exactly one field, it has {}", fields.len()));
    } else if fields[0] != "" && fields[0] != "0" {
        errs.push(format!("{where_}: format {repr} cannot name the field ({}); use {{}} or {{0}}", py_str_repr(fields[0])));
    }
}

pub fn parse_rule(raw: &serde_json::Value) -> Option<Rule> {
    let obj = raw.as_object()?;
    let when = obj.get("when")?.as_str()?.trim();

    let (op, rest) = if let Some(stripped) = when.strip_prefix(">=") {
        (">=", stripped)
    } else if let Some(stripped) = when.strip_prefix("<=") {
        ("<=", stripped)
    } else if let Some(stripped) = when.strip_prefix('>') {
        (">", stripped)
    } else if let Some(stripped) = when.strip_prefix('<') {
        ("<", stripped)
    } else {
        return None;
    };

    let rest = rest.trim();
    if rest.is_empty() {
        return None;
    }

    let s = if let Some(stripped) = rest.strip_prefix('-') {
        stripped
    } else {
        rest
    };

    if s.is_empty() {
        return None;
    }

    if let Some((int_part, frac_part)) = s.split_once('.') {
        if int_part.is_empty() || !int_part.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        if frac_part.is_empty() || !frac_part.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
    } else if !s.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }

    let value: f64 = rest.parse().ok()?;
    let color = obj.get("color").and_then(|v| v.as_str()).unwrap_or("#FFFFFF").to_string();
    Some(Rule::new(op, value, color))
}

fn errores_de_stops(stops: &[serde_json::Value]) -> Vec<String> {
    let mut errs = Vec::new();
    for (i, s) in stops.iter().enumerate() {
        let obj = s.as_object();
        let at = obj.and_then(|o| o.get("at"));
        if !is_num(at) {
            errs.push(format!("background.stops[{i}]: missing numeric at"));
        } else if let Some(val) = at.and_then(|v| v.as_f64()) {
            if !(0.0..=1.0).contains(&val) {
                errs.push(format!("background.stops[{i}]: at out of 0..1"));
            }
        }
        check_color(&mut errs, &format!("background.stops[{i}]"), obj.and_then(|o| o.get("color")));
    }
    errs
}

pub fn validate(raw: &serde_json::Value) -> Vec<String> {
    let mut errs = Vec::new();
    let map = match raw.as_object() {
        Some(m) => m,
        None => return vec!["the layout must be a JSON object".to_string()],
    };

    let v = map.get("version");
    if !is_int(v) {
        errs.push("version: missing or not an integer".to_string());
    } else {
        match v.and_then(|x| x.as_i64()) {
            Some(ver) => {
                if ver > SUPPORTED_VERSION as i64 {
                    errs.push(format!("version {ver} is newer than the supported one ({SUPPORTED_VERSION}); update VMax Panel"));
                } else if ver < 1 {
                    errs.push(format!("invalid version {ver}"));
                }
            }
            None => {
                errs.push(format!("version {} is newer than the supported one ({SUPPORTED_VERSION}); update VMax Panel", py_repr(v)));
            }
        }
    }

    match map.get("name").and_then(|x| x.as_str()) {
        Some(s) if !s.is_empty() => {}
        _ => errs.push("name: missing or empty".to_string()),
    }

    let df = map.get("designed_for");
    let df_obj = df.and_then(|x| x.as_object());
    let w_val = df_obj.and_then(|o| o.get("width"));
    let h_val = df_obj.and_then(|o| o.get("height"));
    if !is_int(w_val) || !is_int(h_val) {
        errs.push("designed_for: expected integer width and height".to_string());
    } else {
        let w_pos = match w_val.and_then(|x| x.as_i64()) {
            Some(w) => w > 0,
            None => w_val.map_or(false, |x| x.as_u64().is_some()),
        };
        let h_pos = match h_val.and_then(|x| x.as_i64()) {
            Some(h) => h > 0,
            None => h_val.map_or(false, |x| x.as_u64().is_some()),
        };
        if !w_pos || !h_pos {
            errs.push("designed_for: width and height must be positive".to_string());
        }
    }

    let p = map.get("panel");
    match p.and_then(|x| x.as_object()) {
        None => errs.push("panel: missing".to_string()),
        Some(p_obj) => {
            for k in p_obj.keys() {
                if !PANEL_KEYS.contains(&k.as_str()) {
                    errs.push(format!("panel: unknown key {}", py_str_repr(k)));
                }
            }
            let rot_valid = match p_obj.get("rotate") {
                None => true,
                Some(Value::Number(n)) => {
                    if let Some(i) = n.as_i64() {
                        i == 0 || i == 90 || i == 180 || i == 270
                    } else if let Some(f) = n.as_f64() {
                        (f == 0.0 || f == 90.0 || f == 180.0 || f == 270.0) && f.fract() == 0.0
                    } else {
                        false
                    }
                }
                _ => false,
            };
            if !rot_valid {
                errs.push(format!("panel.rotate: {} is invalid, expected 0, 90, 180 or 270", py_repr(p_obj.get("rotate"))));
            }
            let b = p_obj.get("brightness");
            if let Some(bv) = b {
                let in_range = bv.as_i64().map_or(false, |val| (0..=100).contains(&val));
                if !is_int(Some(bv)) || !in_range {
                    errs.push(format!("panel.brightness: {} out of 0..100", py_repr(Some(bv))));
                }
            }
            let f = p_obj.get("fps");
            if let Some(fv) = f {
                let in_range = fv.as_f64().map_or(false, |val| val >= 0.1 && val <= MAX_FPS);
                if !is_num(Some(fv)) || !in_range {
                    errs.push(format!("panel.fps: {} out of 0.1..{MAX_FPS:.0} (the panel refreshes at {MAX_FPS:.0} Hz)", py_repr(Some(fv))));
                }
            }
            let q = p_obj.get("jpeg_quality");
            if let Some(qv) = q {
                let in_range = qv.as_i64().map_or(false, |val| (30..=95).contains(&val));
                if !is_int(Some(qv)) || !in_range {
                    errs.push(format!("panel.jpeg_quality: {} out of 30..95", py_repr(Some(qv))));
                }
            }
        }
    }

    let fonts = map.get("fonts");
    let fonts_obj = fonts.and_then(|x| x.as_object());
    let mut known_font_aliases = HashSet::new();
    match fonts_obj {
        None => {
            errs.push("fonts: the font alias table is missing".to_string());
        }
        Some(f_map) if f_map.is_empty() => {
            errs.push("fonts: the font alias table is missing".to_string());
        }
        Some(f_map) => {
            for (alias, spec) in f_map {
                known_font_aliases.insert(alias.clone());
                match spec.as_object() {
                    None => {
                        errs.push(format!("fonts.{alias}: family is missing"));
                    }
                    Some(s_obj) => {
                        if !s_obj.get("family").map_or(false, |v| v.is_string()) {
                            errs.push(format!("fonts.{alias}: family is missing"));
                        }
                        let size_val = s_obj.get("size");
                        let is_pos_int = match size_val {
                            Some(v) => match v.as_i64() {
                                Some(i) => i > 0,
                                None => v.as_u64().map_or(false, |u| u > 0),
                            },
                            None => false,
                        };
                        if !is_pos_int {
                            errs.push(format!("fonts.{alias}: size must be a positive integer"));
                        }
                        for k in s_obj.keys() {
                            if !FONT_KEYS.contains(&k.as_str()) {
                                errs.push(format!("fonts.{alias}: unknown key {}", py_str_repr(k)));
                            }
                        }
                        check_fallbacks(&mut errs, alias, s_obj.get("fallbacks"));
                    }
                }
            }
        }
    }

    let bg = map.get("background");
    let bg_obj = bg.and_then(|x| x.as_object());
    let bg_type = bg_obj.and_then(|o| o.get("type")).and_then(|v| v.as_str());
    if bg_obj.is_none() || bg_type.map_or(true, |t| !BACKGROUND_TYPES.contains(&t)) {
        let type_repr = match bg_obj {
            Some(o) => py_repr(o.get("type")),
            None => py_repr(bg),
        };
        errs.push(format!("background.type: {type_repr} is invalid, expected one of ['gradient', 'image', 'procedural', 'sequence', 'solid', 'video']"));
    } else {
        let bg_obj = bg_obj.unwrap();
        let t = bg_type.unwrap();
        let allowed_keys = background_keys(t);
        for k in bg_obj.keys() {
            if !allowed_keys.contains(&k.as_str()) {
                errs.push(format!("background: unknown key {} for type={}", py_str_repr(k), py_str_repr(t)));
            }
        }

        if bg_obj.contains_key("color") {
            check_color(&mut errs, "background", bg_obj.get("color"));
        }

        match t {
            "solid" => {
                check_color(&mut errs, "background", bg_obj.get("color"));
            }
            "gradient" => {
                match bg_obj.get("stops").and_then(|v| v.as_array()) {
                    Some(stops) if stops.len() >= 2 => {
                        errs.extend(errores_de_stops(stops));
                    }
                    _ => {
                        errs.push("background.stops: at least two stops are expected".to_string());
                    }
                }
            }
            "procedural" => {
                let name_valid = match bg_obj.get("name") {
                    None => true,
                    Some(Value::String(s)) => PROCEDURALES.contains(&s.as_str()),
                    _ => false,
                };
                if !name_valid {
                    errs.push(format!("background.name: {} is not a known generator, expected one of ['pulse', 'scroll']", py_repr(bg_obj.get("name"))));
                }
                match bg_obj.get("stops").and_then(|v| v.as_array()) {
                    Some(stops) if stops.len() >= 2 => {
                        errs.extend(errores_de_stops(stops));
                    }
                    _ => {
                        errs.push("background.stops: at least two stops are expected".to_string());
                    }
                }
                if let Some(spd) = bg_obj.get("speed") {
                    let valid = spd.as_f64().map_or(false, |val| val >= 0.0);
                    if !is_num(Some(spd)) || !valid {
                        errs.push(format!("background.speed: {} is invalid, expected a number >= 0", py_repr(Some(spd))));
                    }
                }
                if let Some(per) = bg_obj.get("period") {
                    let valid = per.as_f64().map_or(false, |val| val > 0.0);
                    if !is_num(Some(per)) || !valid {
                        errs.push(format!("background.period: {} is invalid, expected a number > 0", py_repr(Some(per))));
                    }
                }
            }
            "image" | "sequence" | "video" => {
                let src_str = bg_obj.get("src").and_then(|v| v.as_str());
                if src_str.and_then(safe_asset_path).is_none() {
                    errs.push(format!("background.src: invalid path, or outside the assets directory: {}", py_repr(bg_obj.get("src"))));
                }
                let fit_valid = match bg_obj.get("fit") {
                    None => true,
                    Some(Value::String(s)) => FITS.contains(&s.as_str()),
                    _ => false,
                };
                if !fit_valid {
                    errs.push(format!("background.fit: invalid {}", py_repr(bg_obj.get("fit"))));
                }
                let fps_val = bg_obj.get("fps");
                if let Some(fv) = fps_val {
                    let valid = fv.as_f64().map_or(false, |val| val >= 0.1 && val <= MAX_FPS);
                    if !is_num(Some(fv)) || !valid {
                        errs.push(format!("background.fps: {} out of 0.1..{MAX_FPS:.0} (the panel refreshes at {MAX_FPS:.0} Hz)", py_repr(Some(fv))));
                    }
                }
            }
            _ => {}
        }
    }

    let widgets = match map.get("widgets") {
        Some(serde_json::Value::Array(arr)) => arr,
        _ => {
            errs.push("widgets: a list is expected".to_string());
            return errs;
        }
    };

    let mut seen_ids = HashSet::new();
    for (i, w) in widgets.iter().enumerate() {
        validate_widget(&mut errs, w, i, &known_font_aliases, &mut seen_ids);
    }

    errs
}

fn validate_widget(
    errs: &mut Vec<String>,
    w: &serde_json::Value,
    i: usize,
    fonts: &HashSet<String>,
    seen: &mut HashSet<String>,
) {
    let obj = match w.as_object() {
        Some(o) => o,
        None => {
            errs.push(format!("widgets[{i}]: an object is expected"));
            return;
        }
    };

    let wid = obj.get("id").and_then(|v| v.as_str());
    let where_ = match wid {
        Some(id) if !id.is_empty() => format!("widget '{id}'"),
        _ => format!("widgets[{i}]"),
    };

    match wid {
        None | Some("") => errs.push(format!("widgets[{i}]: id is missing")),
        Some(id) => {
            if seen.contains(id) {
                errs.push(format!("{where_}: duplicate id"));
            } else {
                seen.insert(id.to_string());
            }
        }
    }

    for k in &["x", "y"] {
        if !is_int(obj.get(*k)) {
            errs.push(format!("{where_}: {k} must be an integer"));
        }
    }

    let t = obj.get("type").and_then(|v| v.as_str());
    let t_str = match t {
        Some(t) if WIDGET_TYPES.contains(&t) => t,
        _ => {
            let repr = py_repr(obj.get("type"));
            errs.push(format!("{where_}: unknown type {repr}, expected one of ['arc', 'bar', 'graph', 'image', 'label', 'rect', 'text']"));
            return;
        }
    };

    let (allowed_keys, required_keys): (&[&str], &[&str]) = match t_str {
        "text" => (TEXT_KEYS, &["color", "font", "format", "metric"]),
        "label" => (LABEL_KEYS, &["color", "font", "text"]),
        "bar" => (BAR_KEYS, &["h", "metric", "w"]),
        "arc" => (ARC_KEYS, &["metric", "r"]),
        "graph" => (GRAPH_KEYS, &["h", "metric", "w"]),
        "image" => (IMAGE_KEYS, &["h", "src", "w"]),
        "rect" => (RECT_KEYS, &["h", "w"]),
        _ => (&[], &[]),
    };

    for k in obj.keys() {
        if !allowed_keys.contains(&k.as_str()) {
            errs.push(format!("{where_}: unknown key {}", py_str_repr(k)));
        }
    }

    for req in required_keys {
        if !obj.contains_key(*req) {
            errs.push(format!("{where_}: required field '{req}' is missing"));
        }
    }

    if required_keys.contains(&"metric") && obj.contains_key("metric") {
        let is_ok = match obj.get("metric") {
            Some(Value::String(s)) => is_metric(s),
            _ => false,
        };
        if !is_ok {
            errs.push(format!("{where_}: unknown metric {}", py_repr(obj.get("metric"))));
        }
    }

    if required_keys.contains(&"font") && obj.contains_key("font") {
        match obj.get("font") {
            Some(serde_json::Value::String(f_str)) => {
                if !fonts.contains(f_str) {
                    errs.push(format!("{where_}: unknown font alias {}", py_str_repr(f_str)));
                }
            }
            Some(other) => {
                errs.push(format!("{where_}: font must be the name of an alias in the fonts table, it is {}", py_repr(Some(other))));
            }
            None => {}
        }
    }

    if t_str == "label" && obj.contains_key("text") {
        if !obj.get("text").map_or(false, |v| v.is_string()) {
            errs.push(format!("{where_}: text must be a string, it is {}", py_repr(obj.get("text"))));
        }
    }

    for k in &["color", "fill", "track", "stroke"] {
        if obj.contains_key(*k) {
            check_color(errs, &where_, obj.get(*k));
        }
    }

    if let Some(al) = obj.get("align") {
        let al_str = al.as_str().unwrap_or("");
        if !ALIGNS.contains(&al_str) {
            errs.push(format!("{where_}: invalid align {}", py_repr(Some(al))));
        }
    }

    if t_str == "text" {
        let humanize_val = obj.get("humanize");
        let humanize_valid = match humanize_val {
            None => true,
            Some(Value::String(s)) => HUMANIZE_MODES.contains(&s.as_str()),
            _ => false,
        };
        if !humanize_valid {
            errs.push(format!("{where_}: invalid humanize {}, expected one of ['bytes', 'duration', 'none', 'rate']", py_repr(humanize_val)));
        } else {
            let humanize_mode = humanize_val.and_then(|v| v.as_str()).unwrap_or("none");
            if humanize_mode != "none" {
                if let Some(fmt_str) = obj.get("format").and_then(|v| v.as_str()) {
                    if fmt_str != "{}" && fmt_str != "{0}" {
                        errs.push(format!("{where_}: format {} has no effect with humanize={}; use '{{}}' or drop humanize", py_str_repr(fmt_str), py_str_repr(humanize_mode)));
                    }
                }
            }
        }

        if obj.contains_key("format") {
            check_format(errs, &where_, obj.get("format"));
        }

        let rules_list: Vec<Value> = match obj.get("rules") {
            Some(Value::Array(arr)) => arr.clone(),
            Some(Value::String(s)) => s.chars().map(|c| Value::String(c.to_string())).collect(),
            Some(Value::Object(map)) => map.keys().map(|k| Value::String(k.clone())).collect(),
            _ => Vec::new(),
        };
        for (j, r) in rules_list.iter().enumerate() {
            if parse_rule(r).is_none() {
                let when_repr = match r.as_object() {
                    Some(ro) => py_repr(ro.get("when")),
                    None => py_repr(Some(r)),
                };
                errs.push(format!("{where_}: invalid rules[{j}].when {when_repr}; expected a comparison like '> 85'"));
            } else if let Some(ro) = r.as_object() {
                check_color(errs, &format!("{where_} rules[{j}]"), ro.get("color"));
            }
        }
    }

    if t_str == "rect" {
        let has_fill = obj.get("fill").map_or(false, |v| !v.is_null());
        let has_stroke = obj.get("stroke").map_or(false, |v| !v.is_null());
        if !has_fill && !has_stroke {
            errs.push(format!("{where_}: a rect needs 'fill', 'stroke' or both; with neither it draws nothing"));
        }
        let sw = obj.get("stroke_width");
        if let Some(sw_val) = sw {
            let is_ge_1 = match sw_val.as_i64() {
                Some(i) => i >= 1,
                None => sw_val.as_u64().map_or(false, |u| u >= 1),
            };
            if !is_int(Some(sw_val)) || !is_ge_1 {
                errs.push(format!("{where_}: stroke_width must be an integer >= 1, it is {}", py_repr(Some(sw_val))));
            }
        }
    }

    for k in &["w", "h", "r", "thickness", "radius", "samples"] {
        if obj.contains_key(*k) && !is_int(obj.get(*k)) {
            errs.push(format!("{where_}: {k} must be an integer"));
        }
    }

    for k in &["min", "max"] {
        if let Some(v) = obj.get(*k) {
            if !v.is_null() && !is_num(Some(v)) {
                errs.push(format!("{where_}: {k} must be a number, it is {}", py_repr(Some(v))));
            }
        }
    }

    for k in &["start_angle", "sweep"] {
        if let Some(v) = obj.get(*k) {
            if !is_num(Some(v)) {
                errs.push(format!("{where_}: {k} must be a number, it is {}", py_repr(Some(v))));
            }
        }
    }

    let lo = obj.get("min").and_then(|v| v.as_f64());
    let hi = obj.get("max").and_then(|v| v.as_f64());
    if let (Some(lo_val), Some(hi_val)) = (lo, hi) {
        if hi_val <= lo_val {
            let hi_s = py_repr(obj.get("max"));
            let lo_s = py_repr(obj.get("min"));
            errs.push(format!("{where_}: max ({hi_s}) has to be greater than min ({lo_s}); otherwise the widget is empty for every value"));
        }
    }

    if let Some(smp) = obj.get("samples") {
        let is_lt_1 = match smp.as_i64() {
            Some(i) => i < 1,
            None => !smp.as_u64().map_or(false, |u| u >= 1),
        };
        if is_int(Some(smp)) && is_lt_1 {
            errs.push(format!("{where_}: samples must be >= 1, it is {}", py_repr(Some(smp))));
        }
    }

    if t_str == "image" {
        if let Some(src_str) = obj.get("src").and_then(|v| v.as_str()) {
            if safe_asset_path(src_str).is_none() {
                errs.push(format!("{where_}: src is invalid or outside the assets directory: {}", py_str_repr(src_str)));
            }
        }
    }
}

pub fn build(raw: &serde_json::Value) -> Result<Layout, LayoutError> {
    let errs = validate(raw);
    if !errs.is_empty() {
        return Err(LayoutError::new(errs));
    }

    let map = raw.as_object().unwrap();

    let mut fonts = FontMap::new();
    if let Some(f_map) = map.get("fonts").and_then(|v| v.as_object()) {
        for (alias, spec) in f_map {
            let s = spec.as_object().unwrap();
            let family = s.get("family").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let size = s.get("size").and_then(|v| v.as_u64()).unwrap_or(14) as u32;
            let bold = match s.get("bold") {
                Some(Value::Bool(b)) => *b,
                Some(Value::Number(n)) => n.as_i64().map_or(false, |i| i != 0) || n.as_f64().map_or(false, |f| f != 0.0),
                Some(Value::String(st)) => !st.is_empty(),
                _ => false,
            };
            let fallbacks = s
                .get("fallbacks")
                .and_then(|v| v.as_array())
                .map(|arr| arr.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                .unwrap_or_default();
            fonts.insert(alias, Font::new(family, size, bold, fallbacks));
        }
    }

    let bgr = map.get("background").unwrap().as_object().unwrap();
    let bg_type = bgr.get("type").and_then(|v| v.as_str()).unwrap_or("solid").to_string();
    let bg_color = bgr.get("color").and_then(|v| v.as_str()).unwrap_or("#000000").to_string();
    let bg_stops = bgr
        .get("stops")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|s| {
                    let so = s.as_object()?;
                    Some(GradientStop {
                        at: so.get("at")?.as_f64()?,
                        color: so.get("color")?.as_str()?.to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let bg_angle = match bgr.get("angle") {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(90.0),
        Some(Value::String(st)) => st.trim().parse::<f64>().unwrap_or(90.0),
        _ => 90.0,
    };
    let bg_src = bgr.get("src").and_then(|v| v.as_str()).and_then(safe_asset_path);
    let bg_fit = bgr.get("fit").and_then(|v| v.as_str()).unwrap_or("cover").to_string();
    let bg_name = bgr.get("name").and_then(|v| v.as_str()).unwrap_or("scroll").to_string();
    let bg_speed = bgr.get("speed").and_then(|v| v.as_f64()).unwrap_or(20.0);
    let bg_period = bgr.get("period").and_then(|v| v.as_f64()).unwrap_or(6.0);
    let bg_fps = bgr.get("fps").and_then(|v| v.as_f64()).unwrap_or(10.0);

    let background = Background {
        type_: bg_type,
        color: bg_color,
        stops: bg_stops,
        angle: bg_angle,
        src: bg_src,
        fit: bg_fit,
        name: bg_name,
        speed: bg_speed,
        period: bg_period,
        fps: bg_fps,
    };

    let mut widgets = Vec::new();
    if let Some(w_arr) = map.get("widgets").and_then(|v| v.as_array()) {
        for w in w_arr {
            let wo = w.as_object().unwrap();
            let id = wo.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let x = wo.get("x").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let y = wo.get("y").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let t = wo.get("type").and_then(|v| v.as_str()).unwrap_or("");

            match t {
                "text" => {
                    let metric = wo.get("metric").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let font = wo.get("font").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let color = wo.get("color").and_then(|v| v.as_str()).unwrap_or("#FFFFFF").to_string();
                    let format = wo.get("format").and_then(|v| v.as_str()).unwrap_or("{}").to_string();
                    let align = wo.get("align").and_then(|v| v.as_str()).unwrap_or("left").to_string();
                    let humanize = wo.get("humanize").and_then(|v| v.as_str()).unwrap_or("none").to_string();
                    let rules = wo
                        .get("rules")
                        .and_then(|v| v.as_array())
                        .map(|arr| arr.iter().filter_map(parse_rule).collect())
                        .unwrap_or_default();
                    widgets.push(Widget::Text(TextWidget {
                        id,
                        x,
                        y,
                        metric,
                        font,
                        color,
                        format,
                        align,
                        humanize,
                        rules,
                    }));
                }
                "label" => {
                    let text = wo.get("text").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let font = wo.get("font").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let color = wo.get("color").and_then(|v| v.as_str()).unwrap_or("#FFFFFF").to_string();
                    let align = wo.get("align").and_then(|v| v.as_str()).unwrap_or("left").to_string();
                    widgets.push(Widget::Label(LabelWidget {
                        id,
                        x,
                        y,
                        text,
                        font,
                        color,
                        align,
                    }));
                }
                "bar" => {
                    let metric = wo.get("metric").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let w = wo.get("w").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    let h = wo.get("h").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    let radius = wo.get("radius").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    let fill = wo.get("fill").and_then(|v| v.as_str()).unwrap_or("#3987E5").to_string();
                    let track = wo.get("track").and_then(|v| v.as_str()).unwrap_or("#242834").to_string();
                    let min = wo.get("min").and_then(|v| v.as_f64());
                    let max = wo.get("max").and_then(|v| v.as_f64());
                    widgets.push(Widget::Bar(BarWidget {
                        id,
                        x,
                        y,
                        metric,
                        w,
                        h,
                        radius,
                        fill,
                        track,
                        min,
                        max,
                    }));
                }
                "arc" => {
                    let metric = wo.get("metric").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let r = wo.get("r").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    let thickness = wo.get("thickness").and_then(|v| v.as_i64()).unwrap_or(8) as i32;
                    let start_angle = wo.get("start_angle").and_then(|v| v.as_f64()).unwrap_or(135.0);
                    let sweep = wo.get("sweep").and_then(|v| v.as_f64()).unwrap_or(270.0);
                    let fill = wo.get("fill").and_then(|v| v.as_str()).unwrap_or("#3987E5").to_string();
                    let track = wo.get("track").and_then(|v| v.as_str()).unwrap_or("#242834").to_string();
                    let min = wo.get("min").and_then(|v| v.as_f64());
                    let max = wo.get("max").and_then(|v| v.as_f64());
                    widgets.push(Widget::Arc(ArcWidget {
                        id,
                        x,
                        y,
                        metric,
                        r,
                        thickness,
                        start_angle,
                        sweep,
                        fill,
                        track,
                        min,
                        max,
                    }));
                }
                "graph" => {
                    let metric = wo.get("metric").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let w = wo.get("w").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    let h = wo.get("h").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    let color = wo.get("color").and_then(|v| v.as_str()).unwrap_or("#3987E5").to_string();
                    let track = wo.get("track").and_then(|v| v.as_str()).unwrap_or("#242834").to_string();
                    let samples = wo.get("samples").and_then(|v| v.as_i64()).unwrap_or(120) as i32;
                    let min = wo.get("min").and_then(|v| v.as_f64());
                    let max = wo.get("max").and_then(|v| v.as_f64());
                    widgets.push(Widget::Graph(GraphWidget {
                        id,
                        x,
                        y,
                        metric,
                        w,
                        h,
                        color,
                        track,
                        samples,
                        min,
                        max,
                    }));
                }
                "image" => {
                    let src = wo.get("src").and_then(|v| v.as_str()).and_then(safe_asset_path).unwrap_or_default();
                    let w = wo.get("w").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    let h = wo.get("h").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    widgets.push(Widget::Image(ImageWidget { id, x, y, src, w, h }));
                }
                "rect" => {
                    let w = wo.get("w").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    let h = wo.get("h").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    let radius = wo.get("radius").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    let fill = wo.get("fill").and_then(|v| v.as_str()).map(String::from);
                    let stroke = wo.get("stroke").and_then(|v| v.as_str()).map(String::from);
                    let stroke_width = wo.get("stroke_width").and_then(|v| v.as_i64()).unwrap_or(1) as i32;
                    widgets.push(Widget::Rect(RectWidget {
                        id,
                        x,
                        y,
                        w,
                        h,
                        radius,
                        fill,
                        stroke,
                        stroke_width,
                    }));
                }
                _ => {}
            }
        }
    }

    let p = map.get("panel").unwrap().as_object().unwrap();
    let panel = PanelCfg {
        rotate: p.get("rotate").and_then(|v| {
            v.as_u64().or_else(|| v.as_f64().map(|f| f as u64))
        }).unwrap_or(0) as u16,
        brightness: p.get("brightness").and_then(|v| v.as_u64()).unwrap_or(100) as u8,
        fps: p.get("fps").and_then(|v| v.as_f64()).unwrap_or(1.0),
        jpeg_quality: p.get("jpeg_quality").and_then(|v| v.as_u64()).unwrap_or(82) as u8,
    };

    let df = map.get("designed_for").unwrap().as_object().unwrap();
    let designed_for = Size::new(
        df.get("width").and_then(|v| v.as_i64()).unwrap_or(320) as i32,
        df.get("height").and_then(|v| v.as_i64()).unwrap_or(1480) as i32,
    );

    Ok(Layout {
        version: map.get("version").and_then(|v| v.as_u64()).unwrap_or(1) as u32,
        name: map.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        designed_for,
        panel,
        fonts,
        background,
        widgets,
    })
}
