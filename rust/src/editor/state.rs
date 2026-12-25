//! Todo el comportamiento del editor, sin ventana: port de `EditorState` de `editor.py`.
//!
//! Trabaja sobre el JSON crudo y no sobre el modelo tipado, porque el usuario pasa por
//! estados intermedios inválidos (un color a medio tipear) que el modelo no representa.

use std::collections::{BTreeMap, HashMap};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value as Json, json};
use tiny_skia::Pixmap;

use crate::layout::model::{Font, TextWidget};
use crate::layout::{loader, schema};
use crate::metrics::{METRICS, MetricSpec, Sample, Value, group_for, spec_for};
use crate::paths::Anchor;
use crate::providers::build_registry_without_sensors;
use crate::render::background::ffmpeg_factory;
use crate::render::fonts::FontResolver;
use crate::render::renderer::{History, Renderer};
use crate::render::video::{COMO_INSTALAR, ESPERA_PRIMERO, buscar_ffmpeg_en};
use crate::render::widgets::{format_value, ink_size};

// Campos numéricos. Lo demás queda como texto: un rótulo "6000" no puede volverse entero.
const INT_FIELDS: &[&str] = &[
    "x", "y", "w", "h", "r", "radius", "thickness", "samples", "stroke_width", "size", "width",
    "height", "rotate", "brightness", "jpeg_quality",
];
const FLOAT_FIELDS: &[&str] = &["min", "max", "start_angle", "sweep", "fps", "angle", "at"];

/// Plantilla de un widget nuevo: tiene que validar apenas se agrega. `font: null` se
/// completa con el primer alias del layout.
fn plantilla(tipo: &str) -> Option<Json> {
    Some(match tipo {
        "text" => json!({"metric": "cpu.load", "x": 24, "y": 24, "font": null,
                         "color": "#FFFFFF", "format": "{:.0f}%"}),
        "label" => json!({"text": "NEW", "x": 24, "y": 24, "font": null, "color": "#FFFFFF"}),
        "bar" => json!({"metric": "cpu.load", "x": 24, "y": 24, "w": 200, "h": 16,
                        "radius": 4, "fill": "#FF6A1A", "track": "#1C120C"}),
        "arc" => json!({"metric": "cpu.load", "x": 160, "y": 160, "r": 60, "thickness": 8,
                        "fill": "#FF6A1A", "track": "#1C120C"}),
        "graph" => json!({"metric": "cpu.load", "x": 24, "y": 24, "w": 200, "h": 60,
                          "color": "#FF6A1A", "samples": 120}),
        "rect" => json!({"x": 24, "y": 24, "w": 200, "h": 1, "fill": "#382316"}),
        _ => return None,
    })
}

// Valores de demostración a mano: el 42 % del rango daría "RAM used 107.5 G", que se lee
// como un bug. El largo también importa: decide si un valor choca con el de al lado.
fn demo_fijo(mid: &str) -> Option<Value> {
    let texto = |s: &str| Some(Value::Text(s.to_string()));
    let n = |v: f64| Some(Value::Num(v));
    match mid {
        "cpu.name" => texto("INTEL CORE i5-12400F"),
        "cpu.load" => n(55.5),
        "cpu.temp" => n(48.0),
        "cpu.clock" => n(4080.0),
        "cpu.vcore" => n(1.05),
        "cpu.vrm_temp" => n(41.0),
        "cpu.power" => n(65.0),
        "cpu.fan" => n(1250.0),
        "gpu.name" => texto("AMD RADEON RX 6800 XT"),
        "gpu.load" => n(23.0),
        "gpu.temp" => n(51.0),
        "gpu.hotspot" => n(68.0),
        "gpu.clock" => n(1850.0),
        "gpu.power" => n(84.0),
        "gpu.vram" => n(37.0),
        "gpu.vram_used" => n(5.9),
        "gpu.vram_total" => n(16.0),
        "gpu.fan" => n(980.0),
        "mem.load" => n(42.3),
        "mem.used" => n(13.5),
        "mem.total" => n(32.0),
        "mem.speed" => n(5600.0),
        "net.down" => n(1258291.0),
        "net.up" => n(40960.0),
        "net.name" => texto("Ethernet · 1 Gbps"),
        "net.down_total" => n(9437184000.0),
        "net.up_total" => n(1468006400.0),
        "clock.time" => texto("14:32"),
        "clock.date" => texto("LUN 11 AGO"),
        "cpu.name_short" => texto("i5-12400F"),
        "mb.name" => texto("ASUS PRIME B760M-A"),
        "sys.uptime" => n(15480.0),
        "sys.procs" => n(214.0),
        _ => None,
    }
}

fn redondear(v: f64, decimales: i32) -> f64 {
    let k = 10f64.powi(decimales);
    (v * k).round() / k
}

/// Una muestra plausible para TODA métrica conocida: la vista previa no puede estar llena
/// de "--" por las que esta máquina no sirve.
pub fn demo_sample() -> Sample {
    let mut out = Sample::new();
    for spec in METRICS.iter() {
        let mid = spec.id.to_string();
        let v = demo_fijo(&mid).unwrap_or_else(|| {
            if spec.kind == "text" {
                Value::Text(mid.rsplit('.').next().unwrap_or_default().to_uppercase())
            } else {
                let lo = spec.min.unwrap_or(0.0);
                let hi = spec.max.unwrap_or(lo + 100.0);
                Value::Num(redondear(lo + (hi - lo) * 0.5, 2))
            }
        });
        out.insert(mid, v);
    }
    // Los patrones no están en METRICS pero los perfiles los usan.
    for (n, letra) in ["C", "D", "E", "F"].iter().enumerate() {
        out.insert(format!("disk.temp.{n}"), Value::Num(34.0 + n as f64));
        out.insert(format!("disk.name.{n}"), Value::Text(format!("{letra}:")));
    }
    // La forma genérica de mb.temp a propósito: es la más ancha.
    for (n, nombre) in ["System1", "PCH", "CPU", "PCIEX16", "VRM MOS", "System2"]
        .iter()
        .enumerate()
    {
        out.insert(format!("mb.temp.name.{n}"), Value::Text(nombre.to_string()));
        out.insert(format!("mb.temp.{n}"), Value::Num(36.0 + n as f64 * 1.5));
    }
    for c in 1..17u32 {
        out.insert(format!("core.{c}.load"), Value::Num((28 + (c * 9) % 55) as f64));
        out.insert(format!("core.{c}.temp"), Value::Num((42 + (c * 3) % 16) as f64));
        out.insert(format!("core.{c}.clock"), Value::Num((3990 + (c % 4) * 100) as f64));
    }
    for (letra, etiqueta, usado, total) in [
        ("C", "Windows (C:)", 312.0, 931.0),
        ("D", "Juegos (D:)", 640.0, 1863.0),
        ("E", "Datos (E:)", 180.0, 465.0),
        ("F", "Backup (F:)", 410.0, 931.0),
    ] {
        let libre = redondear(total - usado, 1);
        let pct = redondear(usado * 100.0 / total, 1);
        out.insert(format!("vol.{letra}.name"), Value::Text(etiqueta.to_string()));
        for (k, v) in [("used", usado), ("free", libre), ("total", total), ("load", pct), ("pct", pct)]
        {
            out.insert(format!("vol.{letra}.{k}"), Value::Num(v));
        }
    }
    for f in 1..7 {
        out.insert(format!("fan.{f}.rpm"), Value::Num((950 + f * 85) as f64));
    }
    out
}

/// Series sintéticas alrededor de la muestra, para que los `graph` muestren curvas.
pub fn demo_history(sample: &Sample, n: usize) -> BTreeMap<String, Vec<f64>> {
    let mut hist = BTreeMap::new();
    for (k, v) in sample {
        let Value::Num(v) = v else { continue };
        let (base, amp) = match k.as_str() {
            "net.down" => (4_200_000.0, 3_200_000.0),
            "net.up" => (750_000.0, 600_000.0),
            _ => (*v, f64::max(1.0, v.abs() * 0.35)),
        };
        let serie = (0..n)
            .map(|i| {
                let i = i as f64;
                f64::max(0.0, base + amp * (0.65 * (i * 0.28).sin() + 0.35 * (i * 0.61).cos()))
            })
            .collect();
        hist.insert(k.clone(), serie);
    }
    hist
}

fn historia(sample: &Sample) -> History {
    let series = demo_history(sample, 60);
    let mut h = History::default();
    for i in 0..60 {
        let punto: Sample = series.iter().map(|(k, s)| (k.clone(), Value::Num(s[i]))).collect();
        h.push(&punto);
    }
    h
}

/// Dibuja el cuadro fijo de la vista previa. Lo comparten `EditorState::preview` y el hilo
/// de la ventana; reutiliza el renderer para no reindexar las fuentes.
pub struct Previewer {
    anchor: Anchor,
    renderer: Option<Renderer>,
}

impl Previewer {
    pub fn new(anchor: Anchor) -> Self {
        Self { anchor, renderer: None }
    }

    /// `None` si el layout no se puede construir o dibujar.
    pub fn render(&mut self, raw: &Json, sample: &Sample) -> Option<Pixmap> {
        let layout = schema::build(raw).ok()?;
        let cuadro = catch_unwind(AssertUnwindSafe(|| {
            match &mut self.renderer {
                Some(r) => r.set_layout(layout),
                None => {
                    // Captura fija: se espera el primer cuadro del video.
                    self.renderer = Some(Renderer::with_video(
                        layout,
                        FontResolver::default(),
                        &self.anchor,
                        None,
                        ffmpeg_factory(self.anchor.lib_dir(), ESPERA_PRIMERO),
                    ));
                }
            }
            let r = self.renderer.as_mut()?;
            let img = r.frame(sample, &historia(sample), 0.0);
            r.close(); // que no quede un ffmpeg corriendo
            Some(img)
        }));
        match cuadro {
            Ok(img) => img,
            Err(_) => {
                self.renderer = None;
                None
            }
        }
    }
}

pub type Catalogo = (BTreeMap<String, MetricSpec>, BTreeMap<String, String>);

/// El catálogo del registro, que es el único que sabe qué dispositivos hay en esta
/// máquina. Sin backend, las métricas registradas con etiquetas genéricas.
pub fn catalogo_de(fabrica: impl FnOnce() -> Option<Catalogo>) -> Catalogo {
    catch_unwind(AssertUnwindSafe(fabrica))
        .ok()
        .flatten()
        .unwrap_or_else(catalogo_generico)
}

pub fn catalogo_generico() -> Catalogo {
    METRICS
        .iter()
        .map(|s| {
            let id = s.id.to_string();
            let grupo = group_for(&id).into_owned();
            ((id.clone(), s.clone()), (id, grupo))
        })
        .unzip()
}

pub fn catalogo_real() -> Option<Catalogo> {
    let mut registry = build_registry_without_sensors();
    let salida = (registry.catalog(), registry.groups());
    registry.close();
    Some(salida)
}

/// Una regla de color partida en las tres piezas que muestran los controles.
#[derive(Debug, Clone, PartialEq)]
pub struct Regla {
    pub op: String,
    pub value: String,
    pub color: String,
}

fn partir_regla(when: &str) -> Option<(String, String)> {
    let s = when.trim();
    let op = [">=", "<=", ">", "<"].into_iter().find(|op| s.starts_with(op))?;
    let num = s[op.len()..].trim_start();
    let digitos = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    let cuerpo = num.strip_prefix('-').unwrap_or(num);
    let valido = match cuerpo.split_once('.') {
        Some((e, d)) => digitos(e) && digitos(d),
        None => digitos(cuerpo),
    };
    valido.then(|| (op.to_string(), num.to_string()))
}

/// Texto de un valor JSON como lo muestra un campo (`""` para null).
pub fn texto_de(v: &Json) -> String {
    match v {
        Json::Null => String::new(),
        Json::String(s) => s.clone(),
        Json::Bool(true) => "True".to_string(),
        Json::Bool(false) => "False".to_string(),
        otro => otro.to_string(),
    }
}

fn entero(v: Option<&Json>) -> Option<i64> {
    let v = v?;
    v.as_i64()
        .or_else(|| v.as_f64().map(|f| f as i64))
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

fn finito(s: &str) -> Option<f64> {
    s.parse::<f64>().ok().filter(|f| f.is_finite())
}

/// Convierte lo que sale de un control al tipo que el esquema espera para esa clave.
fn coerce(key: &str, value: Json) -> Json {
    if value.is_number() {
        return value;
    }
    let s = texto_de(&value).trim().to_string();
    if INT_FIELDS.contains(&key) {
        if let Ok(n) = s.parse::<i64>() {
            return json!(n);
        }
        return finito(&s).map_or(Json::String(s), |f| json!(f.trunc() as i64));
    }
    if FLOAT_FIELDS.contains(&key) {
        if s.is_empty() {
            return Json::Null; // un extremo abierto (min/max sin fijar)
        }
        return finito(&s).map_or(Json::String(s), |f| json!(f));
    }
    Json::String(s)
}

// Como `coerce`: `fps` del fondo admite decimales y el del panel no.
fn coerce_fondo(key: &str, value: &str) -> Json {
    let s = value.trim().to_string();
    if matches!(key, "angle" | "speed" | "period" | "fps") {
        if s.is_empty() {
            return Json::Null;
        }
        return finito(&s).map_or(Json::String(s), |f| json!(f));
    }
    Json::String(s)
}

fn es_verdadero(s: &str) -> bool {
    matches!(s.trim().to_lowercase().as_str(), "1" | "true" | "si" | "sí" | "yes")
}

// El objeto en `raw[clave]`, creándolo (o reemplazando lo que no sea objeto).
fn objeto<'a>(raw: &'a mut Json, clave: &str) -> &'a mut Map<String, Json> {
    if !raw.is_object() {
        *raw = json!({});
    }
    let hijo = &mut raw[clave];
    if !hijo.is_object() {
        *hijo = json!({});
    }
    hijo.as_object_mut().expect("recién creado")
}

fn lista<'a>(obj: &'a mut Map<String, Json>, clave: &str) -> &'a mut Vec<Json> {
    let hijo = obj.entry(clave.to_string()).or_insert_with(|| json!([]));
    if !hijo.is_array() {
        *hijo = json!([]);
    }
    hijo.as_array_mut().expect("recién creado")
}

fn id_de(w: &Json) -> Option<&str> {
    w.get("id").and_then(Json::as_str)
}

const ANIMADO: &str = "Animated background: the preview shows a single frame, so it looks frozen \
                       here. On the panel it animates. Raising the panel fps (Panel tab) makes it \
                       more visible.";

/// La pista de un tipo de fondo, o "" si no hace falta.
pub fn pista_fondo(tipo: &str, hay_ffmpeg: impl FnOnce() -> bool) -> String {
    match tipo {
        "procedural" => ANIMADO.to_string(),
        "sequence" => {
            format!("{ANIMADO} src is a folder of images, relative to vmaxpanel/assets.")
        }
        "video" if !hay_ffmpeg() => format!("{ANIMADO} {COMO_INSTALAR}"),
        "video" => format!(
            "{ANIMADO} src is a video relative to vmaxpanel/assets: mp4, webm, mkv, gif, \
             whatever ffmpeg can open."
        ),
        _ => String::new(),
    }
}

pub fn hay_ffmpeg(anchor: &Anchor) -> bool {
    buscar_ffmpeg_en(&anchor.lib_dir(), std::env::var_os("PATH")).is_some()
}

// Zoom a mano: el techo es 4x (ubicar al píxel) y el piso deja ver todo el panel.
pub const ZOOM_MIN: f64 = 0.05;
pub const ZOOM_MAX: f64 = 4.0;
pub const ZOOM_PASO: f64 = 1.15;
/// Escala antes de que la ventana tenga geometría.
pub const PREVIEW_SCALE: f64 = 0.36;
pub const GRILLA_FINA: i32 = 20;
pub const GRILLA_GRUESA: i32 = 100;

/// La escala tras un paso de rueda, acotada. Multiplicativa a propósito.
pub fn zoom_step(escala: f64, hacia_arriba: bool) -> f64 {
    let k = escala * if hacia_arriba { ZOOM_PASO } else { 1.0 / ZOOM_PASO };
    k.clamp(ZOOM_MIN, ZOOM_MAX)
}

/// Fracción de scroll que deja `punto_panel` bajo el puntero después del zoom.
pub fn vista_tras_zoom(punto_panel: f64, escala: f64, puntero: f64, total: f64) -> f64 {
    if total <= 0.0 {
        return 0.0;
    }
    ((punto_panel * escala - puntero) / total).clamp(0.0, 1.0)
}

/// (xs verticales, ys horizontales) de la grilla, en coordenadas de panel.
pub fn lineas_grilla(ancho: i32, alto: i32, paso: i32) -> (Vec<i32>, Vec<i32>) {
    if paso <= 0 {
        return (vec![], vec![]);
    }
    (
        (0..=ancho).step_by(paso as usize).collect(),
        (0..=alto).step_by(paso as usize).collect(),
    )
}

/// El layout en edición: JSON crudo + validación + vista previa. `errors` dice si lo que
/// hay ahora valida; `preview()` sigue devolviendo el último cuadro válido mientras no.
pub struct EditorState {
    pub path: PathBuf,
    pub raw: Json,
    pub errors: Vec<String>,
    pub dirty: bool,
    pub sample: Sample,
    anchor: Anchor,
    previewer: Previewer,
    last_good: Option<Pixmap>,
    catalogo: Option<Catalogo>,
    fabrica: Box<dyn Fn() -> Option<Catalogo>>,
    fuentes: Option<FontResolver>,
    /// La ventana indexa las fuentes en otro hilo; hasta que llegan, las cajas se estiman.
    fuentes_en_camino: bool,
    drag: Option<(String, i64, i64)>,
    historial: Vec<Json>,
}

pub const DECORATION: &str = "Decoration";
pub const MAX_UNDO: usize = 60;
pub const RULE_OPERATORS: [&str; 4] = [">", ">=", "<", "<="];
const ORDEN_FONDO: [&str; 8] =
    ["name", "color", "angle", "speed", "period", "src", "fit", "fps"];

fn fuente_default() -> Json {
    json!({"family": "Consolas", "size": 20, "bold": false})
}

fn default_fondo(clave: &str) -> Option<Json> {
    Some(match clave {
        "color" => json!("#140D09"),
        "angle" => json!(90.0),
        "fit" => json!("cover"),
        "src" => json!("fondos"),
        "name" => json!("scroll"),
        "speed" => json!(20.0),
        "period" => json!(6.0),
        "fps" => json!(10.0),
        _ => return None,
    })
}

fn stops_default() -> Vec<Json> {
    vec![
        json!({"at": 0.0, "color": "#2E1D14"}),
        json!({"at": 1.0, "color": "#140C08"}),
    ]
}

impl EditorState {
    pub fn new(path: impl Into<PathBuf>, anchor: Anchor) -> Self {
        let mut st = Self {
            path: path.into(),
            raw: json!({}),
            errors: vec![],
            dirty: false,
            sample: demo_sample(),
            previewer: Previewer::new(anchor.clone()),
            anchor,
            last_good: None,
            catalogo: None,
            fabrica: Box::new(catalogo_real),
            fuentes: None,
            fuentes_en_camino: false,
            drag: None,
            historial: vec![],
        };
        st.reload();
        st
    }

    pub fn anchor(&self) -> &Anchor {
        &self.anchor
    }

    /// Cambia de dónde sale el catálogo de métricas (tests, o la ventana).
    pub fn set_fabrica_catalogo(&mut self, fabrica: impl Fn() -> Option<Catalogo> + 'static) {
        self.fabrica = Box::new(fabrica);
        self.catalogo = None;
    }

    pub fn set_catalogo(&mut self, catalogo: Catalogo) {
        self.catalogo = Some(catalogo);
    }

    pub fn esperar_fuentes(&mut self) {
        self.fuentes_en_camino = true;
    }

    pub fn set_fuentes(&mut self, fuentes: FontResolver) {
        self.fuentes = Some(fuentes);
        self.fuentes_en_camino = false;
    }

    pub fn reload(&mut self) {
        let leido = std::fs::read_to_string(&self.path)
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str::<Json>(&t).map_err(|e| e.to_string()));
        match leido {
            Ok(raw) => {
                self.errors = schema::validate(&raw);
                self.raw = raw;
                self.historial.clear(); // lo que está en disco es el nuevo cero
            }
            Err(e) => {
                self.raw = json!({});
                self.errors = vec![format!("could not read the profile: {e}")];
            }
        }
        self.dirty = false;
    }

    /// Guarda sólo si valida. Devuelve lo que lo impidió. Se guarda el crudo y no el
    /// modelo para conservar el formato de un perfil que también se edita a mano.
    pub fn save(&mut self) -> Vec<String> {
        self.errors = schema::validate(&self.raw);
        if !self.errors.is_empty() {
            return self.errors.clone();
        }
        if let Err(e) = loader::save_raw(&self.raw, &self.path) {
            return vec![format!("could not save: {e}")];
        }
        self.dirty = false;
        vec![]
    }

    // --- consulta ---

    fn widgets(&self) -> &[Json] {
        self.raw.get("widgets").and_then(Json::as_array).map_or(&[], Vec::as_slice)
    }

    pub fn widget_ids(&self) -> Vec<String> {
        self.widgets().iter().filter_map(id_de).map(str::to_string).collect()
    }

    pub fn widget(&self, wid: &str) -> Option<&Json> {
        self.widgets().iter().find(|w| id_de(w) == Some(wid))
    }

    fn widget_mut(&mut self, wid: &str) -> Option<&mut Map<String, Json>> {
        self.raw
            .get_mut("widgets")?
            .as_array_mut()?
            .iter_mut()
            .find(|w| id_de(w) == Some(wid))?
            .as_object_mut()
    }

    pub fn fonts(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .raw
            .get("fonts")
            .and_then(Json::as_object)
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        v.sort();
        v
    }

    /// `{grupo: [(id, etiqueta)]}` para el selector. Suma las métricas que el perfil ya
    /// usa: si no, cambiar una haría imposible volver a elegirla.
    pub fn metric_groups(&mut self) -> BTreeMap<String, Vec<(String, String)>> {
        if self.catalogo.is_none() {
            self.catalogo = Some(catalogo_de(&self.fabrica));
        }
        let (mut catalogo, mut grupos) = self.catalogo.clone().expect("recién cargado");
        for w in self.widgets() {
            let Some(mid) = w.get("metric").and_then(Json::as_str).filter(|m| !m.is_empty()) else {
                continue;
            };
            if !catalogo.contains_key(mid)
                && let Some(base) = spec_for(mid)
            {
                catalogo.insert(mid.to_string(), base);
                grupos.entry(mid.to_string()).or_insert_with(|| group_for(mid).into_owned());
            }
        }
        let mut salida: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
        for (mid, base) in catalogo {
            let etiqueta = if base.label.is_empty() { mid.clone() } else { base.label.to_string() };
            let grupo = grupos.get(&mid).cloned().unwrap_or_else(|| "Other".to_string());
            salida.entry(grupo).or_default().push((mid, etiqueta));
        }
        for entradas in salida.values_mut() {
            entradas.sort_by_key(|par| par.1.to_lowercase());
        }
        salida
    }

    /// `[(grupo, [(id, fila)])]` para la lista: agrupada por lo que mide cada widget, con
    /// nombre legible e id, y el orden del perfil dentro de cada grupo.
    pub fn widget_tree(&mut self) -> Vec<(String, Vec<(String, String)>)> {
        let mut etiquetas: HashMap<String, (String, String)> = HashMap::new();
        for (grupo, filas) in self.metric_groups() {
            for (mid, etiqueta) in filas {
                etiquetas.insert(mid, (grupo.clone(), etiqueta));
            }
        }
        let mut salida: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
        for w in self.widgets() {
            let Some(wid) = id_de(w).filter(|i| !i.is_empty()) else { continue };
            let (grupo, nombre) = match w.get("metric").and_then(Json::as_str) {
                Some(mid) if !mid.is_empty() => match etiquetas.get(mid) {
                    Some((g, e)) => (g.clone(), e.clone()),
                    None => (group_for(mid).into_owned(), mid.to_string()),
                },
                _ => {
                    let tipo = w.get("type").and_then(Json::as_str).unwrap_or("widget");
                    let texto = w.get("text").and_then(Json::as_str).unwrap_or("").trim();
                    let nombre = match tipo {
                        // Un rótulo se reconoce en el panel por lo que dice.
                        "label" if !texto.is_empty() => texto.to_string(),
                        "label" => "Label".to_string(),
                        "rect" => "Rectangle".to_string(),
                        "image" => "Image".to_string(),
                        otro => {
                            let mut c = otro.chars();
                            c.next().map_or_else(String::new, |p| {
                                p.to_uppercase().chain(c.flat_map(char::to_lowercase)).collect()
                            })
                        }
                    };
                    (DECORATION.to_string(), nombre)
                }
            };
            salida.entry(grupo).or_default().push((wid.to_string(), format!("{nombre} ({wid})")));
        }
        // La decoración al final: es andamiaje.
        let decoracion = salida.remove(DECORATION);
        let mut arbol: Vec<_> = salida.into_iter().collect();
        arbol.extend(decoracion.map(|d| (DECORATION.to_string(), d)));
        arbol
    }

    // --- deshacer ---
    // Se copia el layout entero antes de cada cambio: es chico y no hay que razonar cómo
    // revertir cada operación.

    fn snapshot(&mut self) {
        self.historial.push(self.raw.clone());
        if self.historial.len() > MAX_UNDO {
            self.historial.remove(0);
        }
    }

    pub fn history_len(&self) -> usize {
        self.historial.len()
    }

    pub fn undo(&mut self) -> bool {
        let Some(previo) = self.historial.pop() else { return false };
        self.raw = previo;
        self.dirty = true;
        self.errors = schema::validate(&self.raw);
        true
    }

    fn cambiado(&mut self) -> Vec<String> {
        self.dirty = true;
        self.errors = schema::validate(&self.raw);
        self.errors.clone()
    }

    // --- edición ---

    pub fn set_field(&mut self, wid: &str, key: &str, value: impl Into<Json>) -> Vec<String> {
        if self.widget(wid).is_none() {
            return vec![format!("there is no widget '{wid}'")];
        }
        self.snapshot();
        let value = coerce(key, value.into());
        if let Some(w) = self.widget_mut(wid) {
            w.insert(key.to_string(), value);
        }
        self.cambiado()
    }

    pub fn add_widget(&mut self, tipo: &str, wid: &str) -> Vec<String> {
        let Some(Json::Object(base)) = plantilla(tipo) else {
            return vec![format!("tipo desconocido '{tipo}'")];
        };
        if self.widget(wid).is_some() {
            return vec![format!("there is already a widget with id '{wid}'")];
        }
        let mut nuevo = Map::new();
        nuevo.insert("id".into(), json!(wid));
        nuevo.insert("type".into(), json!(tipo));
        nuevo.extend(base);
        if nuevo.get("font").is_some_and(Json::is_null) {
            let Some(alias) = self.fonts().into_iter().next() else {
                return vec!["the layout defines no fonts at all".to_string()];
            };
            nuevo.insert("font".into(), json!(alias));
        }
        self.snapshot();
        if !self.raw.is_object() {
            self.raw = json!({});
        }
        if let Some(raiz) = self.raw.as_object_mut() {
            lista(raiz, "widgets").push(Json::Object(nuevo));
        }
        self.cambiado()
    }

    pub fn remove_widget(&mut self, wid: &str) -> Vec<String> {
        self.snapshot();
        if let Some(ws) = self.raw.get_mut("widgets").and_then(Json::as_array_mut) {
            ws.retain(|w| id_de(w) != Some(wid));
        }
        self.cambiado()
    }

    pub fn move_widget(&mut self, wid: &str, dx: i64, dy: i64) -> Vec<String> {
        let Some(w) = self.widget(wid) else {
            return vec![format!("there is no widget '{wid}'")];
        };
        let x = entero(w.get("x")).unwrap_or(0).saturating_add(dx);
        let y = entero(w.get("y")).unwrap_or(0).saturating_add(dy);
        self.snapshot();
        if let Some(w) = self.widget_mut(wid) {
            w.insert("x".into(), json!(x));
            w.insert("y".into(), json!(y));
        }
        self.cambiado()
    }

    // --- fuentes ---

    pub fn font_fields(&self) -> [&'static str; 3] {
        ["family", "size", "bold"]
    }

    /// Familias instaladas: tipearla a mano es como se escribe una que no existe.
    pub fn font_families(&mut self) -> Vec<String> {
        let resolver = self.fuentes.get_or_insert_with(FontResolver::default);
        let mut v: Vec<String> = resolver.index().into_keys().collect();
        v.sort();
        v
    }

    fn fuente_de(&self, alias: &str) -> Option<&Json> {
        self.raw.get("fonts")?.get(alias)
    }

    pub fn set_font_field(&mut self, alias: &str, clave: &str, valor: &str) -> Vec<String> {
        if self.fuente_de(alias).is_none() {
            return vec![format!("there is no font alias '{alias}'")];
        }
        self.snapshot();
        let valor = match clave {
            "size" => coerce("size", json!(valor)),
            "bold" => json!(es_verdadero(valor)),
            _ => json!(valor.trim()),
        };
        objeto(&mut self.raw["fonts"], alias).insert(clave.to_string(), valor);
        self.cambiado()
    }

    pub fn add_font(&mut self, alias: &str) -> Vec<String> {
        let alias = alias.trim();
        if alias.is_empty() {
            return vec!["the alias cannot be empty".to_string()];
        }
        if self.fuente_de(alias).is_some() {
            return vec![format!("the alias '{alias}' already exists")];
        }
        self.snapshot();
        objeto(&mut self.raw, "fonts").insert(alias.to_string(), fuente_default());
        self.cambiado()
    }

    pub fn font_users(&self, alias: &str) -> Vec<String> {
        self.widgets()
            .iter()
            .filter(|w| w.get("font").and_then(Json::as_str) == Some(alias))
            .map(|w| id_de(w).unwrap_or("?").to_string())
            .collect()
    }

    /// Se niega si algún widget lo usa: borrarlo dejaría el layout inválido.
    pub fn remove_font(&mut self, alias: &str) -> Vec<String> {
        let usuarios = self.font_users(alias);
        if !usuarios.is_empty() {
            let primeros = usuarios.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
            let mas = if usuarios.len() > 3 { "..." } else { "" };
            return vec![format!(
                "font '{alias}' is used by {} widgets ({primeros}{mas})",
                usuarios.len()
            )];
        }
        let Some(fuentes) = self.raw.get("fonts").and_then(Json::as_object) else {
            return vec![format!("there is no alias '{alias}'")];
        };
        if !fuentes.contains_key(alias) {
            return vec![format!("there is no alias '{alias}'")];
        }
        if fuentes.len() <= 1 {
            return vec!["the layout needs at least one font".to_string()];
        }
        self.snapshot();
        objeto(&mut self.raw, "fonts").shift_remove(alias);
        self.cambiado()
    }

    // --- cajas, hit test y arrastre ---
    // Todo en coordenadas de PANEL, no de la vista previa.

    pub fn canvas(&self) -> (i64, i64) {
        let d = self.raw.get("designed_for");
        let lado = |k: &str, def: i64| {
            entero(d.and_then(|d| d.get(k))).filter(|v| *v != 0).unwrap_or(def)
        };
        (lado("width", 320), lado("height", 1480))
    }

    /// (x0, y0, x1, y1). El texto se MIDE con el valor de demostración: un reloj de 74 px
    /// y un rótulo de 14 no pueden tener la misma zona de agarre.
    pub fn widget_bbox(&mut self, wid: &str) -> Option<(i64, i64, i64, i64)> {
        let w = self.widget(wid)?.clone();
        let n = |k: &str, def: i64| entero(w.get(k)).unwrap_or(def);
        let (x, y) = (n("x", 0), n("y", 0));
        Some(match w.get("type").and_then(Json::as_str) {
            Some("bar" | "graph" | "rect" | "image") => {
                (x, y, x.saturating_add(n("w", 1).max(1)), y.saturating_add(n("h", 1).max(1)))
            }
            Some("arc") => {
                let r = n("r", 1).max(1);
                (x - r, y - r, x + r, y + r)
            }
            _ => {
                let (ancho, alto) = self.medir_texto(&w);
                // Ancla "la"/"ma"/"ra": el alto cuelga hacia abajo.
                let x0 = match w.get("align").and_then(Json::as_str) {
                    Some("center") => x - ancho / 2,
                    Some("right") => x - ancho,
                    _ => x,
                };
                (x0, y, x0 + ancho.max(6), y + alto.max(6))
            }
        })
    }

    fn medir_texto(&mut self, w: &Json) -> (i64, i64) {
        let cadena = |k: &str, def: &str| {
            w.get(k).and_then(Json::as_str).unwrap_or(def).to_string()
        };
        let alias = cadena("font", "");
        let spec = self.fuente_de(&alias);
        let familia = spec
            .and_then(|s| s.get("family"))
            .and_then(Json::as_str)
            .unwrap_or("Consolas")
            .to_string();
        let tam = entero(spec.and_then(|s| s.get("size"))).unwrap_or(14).clamp(1, 2000);
        let bold = spec.and_then(|s| s.get("bold")).and_then(Json::as_bool).unwrap_or(false);
        let texto = if w.get("type").and_then(Json::as_str) == Some("label") {
            w.get("text").map(texto_de).unwrap_or_default()
        } else {
            let metric = cadena("metric", "");
            let tw = TextWidget {
                id: cadena("id", "?"),
                x: 0,
                y: 0,
                metric: metric.clone(),
                font: alias,
                color: "#FFFFFF".to_string(),
                format: cadena("format", "{}"),
                align: "left".to_string(),
                humanize: cadena("humanize", "none"),
                rules: vec![],
            };
            format_value(&tw, self.sample.get(&metric))
        };
        let estimado = ((texto.chars().count() as i64 * tam / 2).max(6), tam);
        if texto.is_empty() || (self.fuentes.is_none() && self.fuentes_en_camino) {
            return estimado;
        }
        let resolver = self.fuentes.get_or_insert_with(FontResolver::default);
        let fuente = Font::new(familia, tam as u32, bold, vec![]);
        match catch_unwind(AssertUnwindSafe(|| {
            ink_size(&resolver.resolve(&fuente, 1.0), &texto)
        })) {
            Ok(Some((a, h))) => (i64::from(a).max(1), i64::from(h).max(1)),
            _ => estimado,
        }
    }

    /// El id bajo el punto. Recorre al revés: el último dibujado es el que se ve arriba.
    pub fn hit_test(&mut self, x: i64, y: i64) -> Option<String> {
        for wid in self.widget_ids().into_iter().rev() {
            if let Some(c) = self.widget_bbox(&wid)
                && (c.0..=c.2).contains(&x)
                && (c.1..=c.3).contains(&y)
            {
                return Some(wid);
            }
        }
        None
    }

    /// Guarda el desplazamiento dentro del widget para moverlo por delta.
    pub fn begin_drag(&mut self, wid: &str, x: i64, y: i64) {
        let Some(w) = self.widget(wid) else { return };
        let dx = x - entero(w.get("x")).unwrap_or(0);
        let dy = y - entero(w.get("y")).unwrap_or(0);
        // Acá y no en drag_to: todo el gesto es UN paso de deshacer.
        self.snapshot();
        self.drag = Some((wid.to_string(), dx, dy));
    }

    pub fn drag_to(&mut self, x: i64, y: i64) -> Vec<String> {
        let Some((wid, dx, dy)) = self.drag.clone() else { return vec![] };
        let (ancho, alto) = self.canvas();
        let Some(w) = self.widget_mut(&wid) else { return vec![] };
        // Acotado: un widget fuera del lienzo ya no se puede agarrar.
        w.insert("x".into(), json!((x - dx).min(ancho - 1).max(0)));
        w.insert("y".into(), json!((y - dy).min(alto - 1).max(0)));
        self.cambiado()
    }

    pub fn end_drag(&mut self) {
        self.drag = None;
    }

    // --- reglas de color ---
    // En el JSON la regla es {"when": "> 90", "color": ...}; acá se parte y se rearma.

    pub fn rules(&self, wid: &str) -> Vec<Regla> {
        self.widget(wid)
            .and_then(|w| w.get("rules"))
            .and_then(Json::as_array)
            .map(|rs| {
                rs.iter()
                    .map(|r| {
                        let when = r.get("when").map(texto_de).unwrap_or_default();
                        let (op, value) = partir_regla(&when)
                            .unwrap_or_else(|| (">".to_string(), String::new()));
                        let color =
                            r.get("color").map(texto_de).unwrap_or_else(|| "#FFFFFF".into());
                        Regla { op, value, color }
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// El umbral por defecto es el 85 % del máximo de la métrica: un "> 90" sobre un
    /// voltaje de 1.05 V no se dispara nunca.
    pub fn add_rule(&mut self, wid: &str) -> Vec<String> {
        let Some(w) = self.widget(wid) else {
            return vec![format!("there is no widget '{wid}'")];
        };
        let techo = spec_for(w.get("metric").and_then(Json::as_str).unwrap_or(""))
            .and_then(|s| s.max)
            .filter(|m| *m != 0.0)
            .unwrap_or(100.0);
        let umbral = loader::format_rule_value(redondear(techo * 0.85, 2));
        self.snapshot();
        if let Some(w) = self.widget_mut(wid) {
            lista(w, "rules").push(json!({"when": format!("> {umbral}"), "color": "#FF8A1F"}));
        }
        self.cambiado()
    }

    fn reglas_mut(&mut self, wid: &str) -> Option<&mut Vec<Json>> {
        self.widget_mut(wid)?.get_mut("rules")?.as_array_mut()
    }

    pub fn remove_rule(&mut self, wid: &str, i: usize) -> Vec<String> {
        if i >= self.rules(wid).len() {
            return vec![format!("there is no rule {i}")];
        }
        self.snapshot();
        if let Some(r) = self.reglas_mut(wid) {
            r.remove(i);
        }
        self.cambiado()
    }

    /// Cambia una pieza. No escribe si el resultado es inválido: una regla rota hace que
    /// el validador rechace el layout entero.
    pub fn set_rule(&mut self, wid: &str, i: usize, campo: &str, valor: &str) -> Vec<String> {
        let Some(mut nueva) = self.rules(wid).get(i).cloned() else {
            return vec![format!("there is no rule {i}")];
        };
        let valor = valor.trim().to_string();
        match campo {
            "op" => nueva.op = valor,
            "value" => nueva.value = valor,
            _ => nueva.color = valor,
        }
        let candidata =
            json!({"when": format!("{} {}", nueva.op, nueva.value), "color": nueva.color});
        let Some(anterior) = self.reglas_mut(wid).map(|r| std::mem::replace(&mut r[i], candidata))
        else {
            return vec![format!("there is no rule {i}")];
        };
        let errores = schema::validate(&self.raw);
        let candidata = self
            .reglas_mut(wid)
            .map(|r| std::mem::replace(&mut r[i], anterior))
            .expect("la regla estaba");
        if !errores.is_empty() {
            self.errors = schema::validate(&self.raw);
            return errores;
        }
        self.snapshot(); // con la regla anterior puesta
        if let Some(r) = self.reglas_mut(wid) {
            r[i] = candidata;
        }
        self.cambiado()
    }

    // --- fondo ---

    pub fn background_type(&self) -> String {
        self.raw
            .get("background")
            .and_then(|b| b.get("type"))
            .and_then(Json::as_str)
            .unwrap_or("solid")
            .to_string()
    }

    /// Los campos escalares que admite el tipo, en orden fijo. `stops` va aparte.
    pub fn background_fields(&self, tipo: Option<&str>) -> Vec<&'static str> {
        let tipo = tipo.map_or_else(|| self.background_type(), str::to_string);
        let mut permitidas = schema::background_keys(&tipo);
        if permitidas.is_empty() {
            permitidas = &["type", "color"];
        }
        ORDEN_FONDO.into_iter().filter(|c| permitidas.contains(c)).collect()
    }

    pub fn background_types(&self) -> &'static [&'static str] {
        schema::BACKGROUND_TYPES
    }

    pub fn has_stops(&self, tipo: Option<&str>) -> bool {
        let tipo = tipo.map_or_else(|| self.background_type(), str::to_string);
        schema::background_keys(&tipo).contains(&"stops")
    }

    /// Cambia el tipo y completa lo que necesita, conservando lo que el nuevo también
    /// acepta (pasar de gradient a procedural no pierde el degradado).
    pub fn set_background_type(&mut self, tipo: &str) -> Vec<String> {
        self.snapshot();
        let viejo = objeto(&mut self.raw, "background").clone();
        let mut permitidas = schema::background_keys(tipo);
        if permitidas.is_empty() {
            permitidas = &["type", "color"];
        }
        let mut nuevo = Map::new();
        nuevo.insert("type".into(), json!(tipo));
        for clave in ORDEN_FONDO.into_iter().chain(["stops"]) {
            if !permitidas.contains(&clave) {
                continue;
            }
            let valor = if clave == "stops" {
                let previos = viejo.get("stops").filter(|s| s.as_array().is_some_and(|a| a.len() >= 2));
                Some(previos.cloned().unwrap_or_else(|| Json::Array(stops_default())))
            } else {
                viejo.get(clave).cloned().or_else(|| default_fondo(clave))
            };
            if let Some(v) = valor {
                nuevo.insert(clave.into(), v);
            }
        }
        self.raw["background"] = Json::Object(nuevo);
        self.cambiado()
    }

    pub fn set_background_field(&mut self, clave: &str, valor: &str) -> Vec<String> {
        self.snapshot();
        objeto(&mut self.raw, "background").insert(clave.to_string(), coerce_fondo(clave, valor));
        self.cambiado()
    }

    // --- paradas del degradado ---

    pub fn stops(&self) -> Vec<Json> {
        self.raw
            .get("background")
            .and_then(|b| b.get("stops"))
            .and_then(Json::as_array)
            .cloned()
            .unwrap_or_default()
    }

    /// Agrega una parada en el medio del hueco más grande: encima de otra no se vería.
    pub fn add_stop(&mut self) -> Vec<String> {
        self.snapshot();
        let stops = lista(objeto(&mut self.raw, "background"), "stops");
        if stops.len() < 2 {
            *stops = stops_default();
        } else {
            let at = |s: &Json| s.get("at").and_then(Json::as_f64).unwrap_or(0.0);
            let mut orden: Vec<f64> = stops.iter().map(at).collect();
            orden.sort_by(f64::total_cmp);
            let (mut hueco, mut donde) = (-1.0, 0.5);
            for par in orden.windows(2) {
                if par[1] - par[0] > hueco {
                    hueco = par[1] - par[0];
                    donde = (par[0] + par[1]) / 2.0;
                }
            }
            stops.push(json!({"at": redondear(donde, 3), "color": "#3987E5"}));
        }
        self.cambiado()
    }

    /// Nunca deja menos de dos.
    pub fn remove_stop(&mut self, i: usize) -> Vec<String> {
        let n = self.stops().len();
        if n <= 2 {
            return vec!["a gradient needs at least two stops".to_string()];
        }
        if i >= n {
            return vec![format!("there is no stop {i}")];
        }
        self.snapshot();
        lista(objeto(&mut self.raw, "background"), "stops").remove(i);
        self.cambiado()
    }

    pub fn set_stop(&mut self, i: usize, clave: &str, valor: &str) -> Vec<String> {
        if i >= self.stops().len() {
            return vec![format!("there is no stop {i}")];
        }
        let valor = valor.trim();
        let valor = if clave == "at" {
            match finito(valor) {
                Some(f) => json!(f),
                None => return vec![format!("could not convert string to float: '{valor}'")],
            }
        } else {
            json!(valor)
        };
        self.snapshot();
        let stops = lista(objeto(&mut self.raw, "background"), "stops");
        if let Some(s) = stops[i].as_object_mut() {
            s.insert(clave.to_string(), valor);
        }
        self.cambiado()
    }

    // --- panel ---

    pub fn panel_fields(&self) -> [&'static str; 4] {
        ["fps", "brightness", "rotate", "jpeg_quality"]
    }

    pub fn set_panel_field(&mut self, clave: &str, valor: &str) -> Vec<String> {
        self.snapshot();
        let valor = coerce(clave, json!(valor));
        objeto(&mut self.raw, "panel").insert(clave.to_string(), valor);
        self.cambiado()
    }

    // --- vista previa ---

    /// El cuadro como lo vería el panel. Con un layout inválido, el último válido (o un
    /// lienzo negro si nunca hubo).
    pub fn preview(&mut self) -> Pixmap {
        if self.errors.is_empty()
            && let Some(img) = self.previewer.render(&self.raw, &self.sample)
        {
            self.last_good = Some(img);
        }
        self.last_good.clone().unwrap_or_else(|| {
            let mut negro = Pixmap::new(320, 1480).expect("tamaño fijo");
            negro.fill(tiny_skia::Color::BLACK);
            negro
        })
    }
}

/// Mismo contenido: tamaño y después bytes, de a bloques; en carpetas alcanza con nombres
/// y tamaños.
pub fn mismo_contenido(a: &Path, b: &Path) -> std::io::Result<bool> {
    use std::io::Read;
    if a.is_dir() != b.is_dir() {
        return Ok(false);
    }
    if a.is_dir() {
        fn censo(raiz: &Path, dir: &Path, out: &mut Vec<(PathBuf, u64)>) -> std::io::Result<()> {
            for e in std::fs::read_dir(dir)? {
                let p = e?.path();
                if p.is_dir() {
                    censo(raiz, &p, out)?;
                } else {
                    let rel = p.strip_prefix(raiz).unwrap_or(&p).to_path_buf();
                    out.push((rel, p.metadata()?.len()));
                }
            }
            Ok(())
        }
        let (mut ca, mut cb) = (vec![], vec![]);
        censo(a, a, &mut ca)?;
        censo(b, b, &mut cb)?;
        ca.sort();
        cb.sort();
        return Ok(ca == cb);
    }
    if a.metadata()?.len() != b.metadata()?.len() {
        return Ok(false);
    }
    let (mut fa, mut fb) = (std::fs::File::open(a)?, std::fs::File::open(b)?);
    let (mut ta, mut tb) = (vec![0u8; 1 << 20], vec![0u8; 1 << 20]);
    loop {
        let n = fa.read(&mut ta)?;
        if n == 0 {
            return Ok(true);
        }
        fb.read_exact(&mut tb[..n])?;
        if ta[..n] != tb[..n] {
            return Ok(false);
        }
    }
}
