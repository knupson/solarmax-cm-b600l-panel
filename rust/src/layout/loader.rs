//! Carga, guardado y recarga en caliente de perfiles.
//! Invariante: un layout inválido NUNCA reemplaza al que está corriendo.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use sha2::{Digest, Sha256};
use thiserror::Error;

use super::model::*;
use super::schema;

#[derive(Debug, Clone, Error)]
#[error("{}", errors.join("; "))]
pub struct LayoutError {
    pub errors: Vec<String>,
}

impl LayoutError {
    pub fn new(errors: Vec<String>) -> Self {
        Self { errors }
    }
}

pub fn loads(text: &str) -> Result<Layout, LayoutError> {
    let raw: serde_json::Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(e) => return Err(LayoutError::new(vec![format!("invalid JSON: {e}")])),
    };
    let errors = schema::validate(&raw);
    if !errors.is_empty() {
        return Err(LayoutError::new(errors));
    }
    schema::build(&raw)
}

pub fn load(path: impl AsRef<Path>) -> Result<Layout, LayoutError> {
    let p = path.as_ref();
    let text = match std::fs::read_to_string(p) {
        Ok(s) => s,
        Err(e) => return Err(LayoutError::new(vec![format!("could not read {}: {e}", p.display())])),
    };
    loads(&text)
}

pub fn format_rule_value(value: f64) -> String {
    let s = value.to_string();
    let mut expanded = if s.contains('e') || s.contains('E') {
        let neg = s.starts_with('-');
        let abs_s = if neg { &s[1..] } else { &s[..] };
        let parts: Vec<&str> = abs_s.split(['e', 'E']).collect();
        let mantissa = parts[0];
        let exp: i32 = parts.get(1).and_then(|e| e.parse().ok()).unwrap_or(0);
        let (int_part, frac_part) = match mantissa.split_once('.') {
            Some((i, f)) => (i, f),
            None => (mantissa, ""),
        };
        let body = if exp > 0 {
            let uexp = exp as usize;
            if frac_part.len() <= uexp {
                format!("{}{}{}", int_part, frac_part, "0".repeat(uexp - frac_part.len()))
            } else {
                format!("{}{}.{}", int_part, &frac_part[..uexp], &frac_part[uexp..])
            }
        } else if exp < 0 {
            let shift = (-exp) as usize;
            if int_part.len() <= shift {
                format!("0.{}{}{}", "0".repeat(shift - int_part.len()), int_part, frac_part)
            } else {
                format!("{}.{}{}", &int_part[..int_part.len() - shift], &int_part[int_part.len() - shift..], frac_part)
            }
        } else if frac_part.is_empty() {
            int_part.to_string()
        } else {
            format!("{int_part}.{frac_part}")
        };
        if neg {
            format!("-{body}")
        } else {
            body
        }
    } else {
        s
    };

    if expanded.contains('.') {
        while expanded.ends_with('0') {
            expanded.pop();
        }
        if expanded.ends_with('.') {
            expanded.pop();
        }
    }
    if expanded.is_empty() || expanded == "-0" {
        "0".to_string()
    } else {
        expanded
    }
}

fn background_to_dict(bg: &Background) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    map.insert("type".to_string(), serde_json::json!(bg.type_));

    match bg.type_.as_str() {
        "solid" => {
            map.insert("color".to_string(), serde_json::json!(bg.color));
        }
        "gradient" => {
            map.insert("angle".to_string(), serde_json::json!(bg.angle));
            let stops: Vec<serde_json::Value> = bg
                .stops
                .iter()
                .map(|s| {
                    let mut sm = serde_json::Map::new();
                    sm.insert("at".to_string(), serde_json::json!(s.at));
                    sm.insert("color".to_string(), serde_json::json!(s.color));
                    serde_json::Value::Object(sm)
                })
                .collect();
            map.insert("stops".to_string(), serde_json::Value::Array(stops));
        }
        "image" => {
            map.insert("color".to_string(), serde_json::json!(bg.color));
            map.insert("fit".to_string(), serde_json::json!(bg.fit));
            if let Some(ref src) = bg.src {
                map.insert("src".to_string(), serde_json::json!(src));
            }
        }
        "sequence" => {
            map.insert("color".to_string(), serde_json::json!(bg.color));
            map.insert("fit".to_string(), serde_json::json!(bg.fit));
            map.insert("fps".to_string(), serde_json::json!(bg.fps));
            if let Some(ref src) = bg.src {
                map.insert("src".to_string(), serde_json::json!(src));
            }
        }
        "video" => {
            map.insert("color".to_string(), serde_json::json!(bg.color));
            map.insert("fit".to_string(), serde_json::json!(bg.fit));
            map.insert("fps".to_string(), serde_json::json!(bg.fps));
            if let Some(ref src) = bg.src {
                map.insert("src".to_string(), serde_json::json!(src));
            }
        }
        "procedural" => {
            map.insert("angle".to_string(), serde_json::json!(bg.angle));
            map.insert("color".to_string(), serde_json::json!(bg.color));
            map.insert("name".to_string(), serde_json::json!(bg.name));
            map.insert("period".to_string(), serde_json::json!(bg.period));
            map.insert("speed".to_string(), serde_json::json!(bg.speed));
            let stops: Vec<serde_json::Value> = bg
                .stops
                .iter()
                .map(|s| {
                    let mut sm = serde_json::Map::new();
                    sm.insert("at".to_string(), serde_json::json!(s.at));
                    sm.insert("color".to_string(), serde_json::json!(s.color));
                    serde_json::Value::Object(sm)
                })
                .collect();
            map.insert("stops".to_string(), serde_json::Value::Array(stops));
        }
        _ => {
            map.insert("color".to_string(), serde_json::json!(bg.color));
        }
    }

    serde_json::Value::Object(map)
}

fn num_or_int(v: f64) -> serde_json::Value {
    if v.fract() == 0.0 && v.abs() <= i64::MAX as f64 {
        serde_json::json!(v as i64)
    } else {
        serde_json::json!(v)
    }
}

fn widget_to_dict(widget: &Widget) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    match widget {
        Widget::Text(w) => {
            map.insert("id".to_string(), serde_json::json!(w.id));
            map.insert("type".to_string(), serde_json::json!("text"));
            map.insert("x".to_string(), serde_json::json!(w.x));
            map.insert("y".to_string(), serde_json::json!(w.y));
            map.insert("metric".to_string(), serde_json::json!(w.metric));
            map.insert("font".to_string(), serde_json::json!(w.font));
            map.insert("color".to_string(), serde_json::json!(w.color));
            map.insert("format".to_string(), serde_json::json!(w.format));
            map.insert("align".to_string(), serde_json::json!(w.align));
            map.insert("humanize".to_string(), serde_json::json!(w.humanize));
            let rules: Vec<serde_json::Value> = w
                .rules
                .iter()
                .map(|r| {
                    let mut rm = serde_json::Map::new();
                    rm.insert(
                        "when".to_string(),
                        serde_json::json!(format!("{} {}", r.op, format_rule_value(r.value))),
                    );
                    rm.insert("color".to_string(), serde_json::json!(r.color));
                    serde_json::Value::Object(rm)
                })
                .collect();
            map.insert("rules".to_string(), serde_json::Value::Array(rules));
        }
        Widget::Label(w) => {
            map.insert("id".to_string(), serde_json::json!(w.id));
            map.insert("type".to_string(), serde_json::json!("label"));
            map.insert("x".to_string(), serde_json::json!(w.x));
            map.insert("y".to_string(), serde_json::json!(w.y));
            map.insert("text".to_string(), serde_json::json!(w.text));
            map.insert("font".to_string(), serde_json::json!(w.font));
            map.insert("color".to_string(), serde_json::json!(w.color));
            map.insert("align".to_string(), serde_json::json!(w.align));
        }
        Widget::Bar(w) => {
            map.insert("id".to_string(), serde_json::json!(w.id));
            map.insert("type".to_string(), serde_json::json!("bar"));
            map.insert("x".to_string(), serde_json::json!(w.x));
            map.insert("y".to_string(), serde_json::json!(w.y));
            map.insert("metric".to_string(), serde_json::json!(w.metric));
            map.insert("w".to_string(), serde_json::json!(w.w));
            map.insert("h".to_string(), serde_json::json!(w.h));
            map.insert("radius".to_string(), serde_json::json!(w.radius));
            map.insert("fill".to_string(), serde_json::json!(w.fill));
            map.insert("track".to_string(), serde_json::json!(w.track));
            if let Some(min) = w.min {
                map.insert("min".to_string(), num_or_int(min));
            }
            if let Some(max) = w.max {
                map.insert("max".to_string(), num_or_int(max));
            }
        }
        Widget::Arc(w) => {
            map.insert("id".to_string(), serde_json::json!(w.id));
            map.insert("type".to_string(), serde_json::json!("arc"));
            map.insert("x".to_string(), serde_json::json!(w.x));
            map.insert("y".to_string(), serde_json::json!(w.y));
            map.insert("metric".to_string(), serde_json::json!(w.metric));
            map.insert("r".to_string(), serde_json::json!(w.r));
            map.insert("thickness".to_string(), serde_json::json!(w.thickness));
            map.insert("start_angle".to_string(), num_or_int(w.start_angle));
            map.insert("sweep".to_string(), num_or_int(w.sweep));
            map.insert("fill".to_string(), serde_json::json!(w.fill));
            map.insert("track".to_string(), serde_json::json!(w.track));
            if let Some(min) = w.min {
                map.insert("min".to_string(), num_or_int(min));
            }
            if let Some(max) = w.max {
                map.insert("max".to_string(), num_or_int(max));
            }
        }
        Widget::Graph(w) => {
            map.insert("id".to_string(), serde_json::json!(w.id));
            map.insert("type".to_string(), serde_json::json!("graph"));
            map.insert("x".to_string(), serde_json::json!(w.x));
            map.insert("y".to_string(), serde_json::json!(w.y));
            map.insert("metric".to_string(), serde_json::json!(w.metric));
            map.insert("w".to_string(), serde_json::json!(w.w));
            map.insert("h".to_string(), serde_json::json!(w.h));
            map.insert("color".to_string(), serde_json::json!(w.color));
            map.insert("track".to_string(), serde_json::json!(w.track));
            map.insert("samples".to_string(), serde_json::json!(w.samples));
            if let Some(min) = w.min {
                map.insert("min".to_string(), num_or_int(min));
            }
            if let Some(max) = w.max {
                map.insert("max".to_string(), num_or_int(max));
            }
        }
        Widget::Image(w) => {
            map.insert("id".to_string(), serde_json::json!(w.id));
            map.insert("type".to_string(), serde_json::json!("image"));
            map.insert("x".to_string(), serde_json::json!(w.x));
            map.insert("y".to_string(), serde_json::json!(w.y));
            map.insert("src".to_string(), serde_json::json!(w.src));
            map.insert("w".to_string(), serde_json::json!(w.w));
            map.insert("h".to_string(), serde_json::json!(w.h));
        }
        Widget::Rect(w) => {
            map.insert("id".to_string(), serde_json::json!(w.id));
            map.insert("type".to_string(), serde_json::json!("rect"));
            map.insert("x".to_string(), serde_json::json!(w.x));
            map.insert("y".to_string(), serde_json::json!(w.y));
            map.insert("w".to_string(), serde_json::json!(w.w));
            map.insert("h".to_string(), serde_json::json!(w.h));
            map.insert("radius".to_string(), serde_json::json!(w.radius));
            if let Some(ref fill) = w.fill {
                map.insert("fill".to_string(), serde_json::json!(fill));
            }
            if let Some(ref stroke) = w.stroke {
                map.insert("stroke".to_string(), serde_json::json!(stroke));
            }
            map.insert("stroke_width".to_string(), serde_json::json!(w.stroke_width));
        }
    }
    serde_json::Value::Object(map)
}

pub fn to_dict(layout: &Layout) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    map.insert("version".to_string(), serde_json::json!(layout.version));
    map.insert("name".to_string(), serde_json::json!(layout.name));

    let mut df = serde_json::Map::new();
    df.insert("width".to_string(), serde_json::json!(layout.designed_for.width));
    df.insert("height".to_string(), serde_json::json!(layout.designed_for.height));
    map.insert("designed_for".to_string(), serde_json::Value::Object(df));

    let mut panel = serde_json::Map::new();
    panel.insert("rotate".to_string(), serde_json::json!(layout.panel.rotate));
    panel.insert("brightness".to_string(), serde_json::json!(layout.panel.brightness));
    panel.insert("fps".to_string(), serde_json::json!(layout.panel.fps));
    panel.insert("jpeg_quality".to_string(), serde_json::json!(layout.panel.jpeg_quality));
    map.insert("panel".to_string(), serde_json::Value::Object(panel));

    let mut fonts = serde_json::Map::new();
    for (alias, f) in layout.fonts.iter() {
        let mut f_map = serde_json::Map::new();
        f_map.insert("family".to_string(), serde_json::json!(f.family));
        f_map.insert("size".to_string(), serde_json::json!(f.size));
        f_map.insert("bold".to_string(), serde_json::json!(f.bold));
        if !f.fallbacks.is_empty() {
            f_map.insert("fallbacks".to_string(), serde_json::json!(f.fallbacks));
        }
        fonts.insert(alias.to_string(), serde_json::Value::Object(f_map));
    }
    map.insert("fonts".to_string(), serde_json::Value::Object(fonts));

    map.insert("background".to_string(), background_to_dict(&layout.background));

    let widgets: Vec<serde_json::Value> = layout.widgets.iter().map(widget_to_dict).collect();
    map.insert("widgets".to_string(), serde_json::Value::Array(widgets));

    serde_json::Value::Object(map)
}

fn compact_json(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Null => "null".to_string(),
        serde_json::Value::Bool(b) => if *b { "true".to_string() } else { "false".to_string() },
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::String(s) => serde_json::to_string(s).unwrap(),
        serde_json::Value::Array(arr) => {
            let inner = arr.iter().map(compact_json).collect::<Vec<_>>().join(", ");
            format!("[{inner}]")
        }
        serde_json::Value::Object(map) => {
            let inner = map
                .iter()
                .map(|(k, v)| format!("{}: {}", serde_json::to_string(k).unwrap(), compact_json(v)))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{{{inner}}}")
        }
    }
}

pub fn dumps_layout(raw: &serde_json::Value) -> String {
    let map = match raw.as_object() {
        Some(m) => m,
        None => return compact_json(raw) + "\n",
    };

    let mut lineas = vec!["{".to_string()];
    let items: Vec<_> = map.iter().collect();
    for (i, (clave, valor)) in items.iter().enumerate() {
        let coma = if i < items.len() - 1 { "," } else { "" };
        if *clave == "widgets" && valor.is_array() {
            lineas.push("  \"widgets\": [".to_string());
            let widgets = valor.as_array().unwrap();
            for (j, w) in widgets.iter().enumerate() {
                let w_coma = if j < widgets.len() - 1 { "," } else { "" };
                lineas.push(format!("    {}{}", compact_json(w), w_coma));
            }
            lineas.push(format!("  ]{coma}"));
        } else if *clave == "fonts" && valor.is_object() {
            lineas.push("  \"fonts\": {".to_string());
            let fonts = valor.as_object().unwrap();
            let f_items: Vec<_> = fonts.iter().collect();
            for (j, (alias, spec)) in f_items.iter().enumerate() {
                let f_coma = if j < f_items.len() - 1 { "," } else { "" };
                lineas.push(format!(
                    "    {}: {}{}",
                    serde_json::to_string(*alias).unwrap(),
                    compact_json(spec),
                    f_coma
                ));
            }
            lineas.push(format!("  }}{coma}"));
        } else {
            lineas.push(format!(
                "  {}: {}{}",
                serde_json::to_string(*clave).unwrap(),
                compact_json(valor),
                coma
            ));
        }
    }
    lineas.push("}".to_string());
    lineas.join("\n") + "\n"
}

static SERIE_TMP: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
pub(crate) static LAST_TEMP_PATHS: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

pub fn make_temp_path(p: &Path) -> PathBuf {
    let pid = std::process::id();
    let seq = SERIE_TMP.fetch_add(1, Ordering::SeqCst) + 1;
    PathBuf::from(format!("{}.{}.{}.tmp", p.display(), pid, seq))
}

pub fn save_raw(raw: &serde_json::Value, path: impl AsRef<Path>) -> std::io::Result<()> {
    let p = path.as_ref();
    let tmp = make_temp_path(p);
    #[cfg(test)]
    if let Ok(mut lock) = LAST_TEMP_PATHS.lock() {
        lock.push(tmp.clone());
    }

    let content = dumps_layout(raw);
    #[cfg(windows)]
    let content = content.replace("\r\n", "\n").replace('\n', "\r\n");
    if let Err(e) = std::fs::write(&tmp, content) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }

    if let Err(e) = std::fs::rename(&tmp, p) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }

    Ok(())
}

pub fn save(layout: &Layout, path: impl AsRef<Path>) -> std::io::Result<()> {
    let raw = to_dict(layout);
    save_raw(&raw, path)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Reload {
    Unchanged,
    Changed(Layout),
    Rejected(String),
}

fn file_fingerprint(path: &Path) -> Option<[u8; 32]> {
    let data = std::fs::read(path).ok()?;
    let mut hasher = Sha256::new();
    hasher.update(&data);
    Some(hasher.finalize().into())
}

pub struct ProfileStore {
    path: PathBuf,
    current: Option<Layout>,
    errors: Vec<String>,
    fp: Option<[u8; 32]>,
}

impl ProfileStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            current: None,
            errors: Vec::new(),
            fp: None,
        }
    }

    pub fn current(&self) -> Option<&Layout> {
        self.current.as_ref()
    }

    pub fn errors(&self) -> &[String] {
        &self.errors
    }

    pub fn load_now(&mut self) -> Result<Layout, LayoutError> {
        self.fp = file_fingerprint(&self.path);
        match load(&self.path) {
            Ok(layout) => {
                self.errors.clear();
                self.current = Some(layout.clone());
                Ok(layout)
            }
            Err(e) => {
                self.errors = e.errors.clone();
                Err(e)
            }
        }
    }

    pub fn reload_if_changed(&mut self) -> Reload {
        let new_fp = file_fingerprint(&self.path);
        if new_fp == self.fp {
            return Reload::Unchanged;
        }
        self.fp = new_fp;
        match load(&self.path) {
            Ok(new_layout) => {
                self.errors.clear();
                self.current = Some(new_layout.clone());
                Reload::Changed(new_layout)
            }
            Err(e) => {
                self.errors = e.errors.clone();
                Reload::Rejected(e.to_string())
            }
        }
    }
}
