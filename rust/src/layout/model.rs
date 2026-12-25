//! Modelo tipado de un layout. Puramente declarativo: nada acá ejecuta.

use std::ops::Index;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Size {
    pub width: i32,
    pub height: i32,
}

impl Size {
    pub fn new(width: i32, height: i32) -> Self {
        Self { width, height }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PanelCfg {
    #[serde(default)]
    pub rotate: u16,
    #[serde(default = "default_brightness")]
    pub brightness: u8,
    #[serde(default = "default_fps")]
    pub fps: f64,
    #[serde(default = "default_jpeg_quality")]
    pub jpeg_quality: u8,
}

fn default_brightness() -> u8 {
    100
}
fn default_fps() -> f64 {
    1.0
}
fn default_jpeg_quality() -> u8 {
    82
}

impl Default for PanelCfg {
    fn default() -> Self {
        Self {
            rotate: 0,
            brightness: 100,
            fps: 1.0,
            jpeg_quality: 82,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Font {
    pub family: String,
    pub size: u32,
    #[serde(default)]
    pub bold: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fallbacks: Vec<String>,
}

impl Font {
    pub fn new(family: impl Into<String>, size: u32, bold: bool, fallbacks: Vec<String>) -> Self {
        Self {
            family: family.into(),
            size,
            bold,
            fallbacks,
        }
    }
}

/// Diccionario de fuentes que preserva el orden de inserción de alias.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct FontMap {
    items: Vec<(String, Font)>,
}

impl FontMap {
    pub fn new() -> Self {
        Self { items: Vec::new() }
    }

    pub fn insert(&mut self, key: impl Into<String>, font: Font) {
        let k = key.into();
        if let Some(pos) = self.items.iter().position(|(name, _)| name == &k) {
            self.items[pos].1 = font;
        } else {
            self.items.push((k, font));
        }
    }

    pub fn get(&self, key: &str) -> Option<&Font> {
        self.items.iter().find(|(k, _)| k == key).map(|(_, f)| f)
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut Font> {
        self.items.iter_mut().find(|(k, _)| k == key).map(|(_, f)| f)
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.items.iter().any(|(k, _)| k == key)
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Font)> {
        self.items.iter().map(|(k, f)| (k.as_str(), f))
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.items.iter().map(|(k, _)| k.as_str())
    }

    pub fn values(&self) -> impl Iterator<Item = &Font> {
        self.items.iter().map(|(_, f)| f)
    }
}

impl Index<&str> for FontMap {
    type Output = Font;

    fn index(&self, index: &str) -> &Self::Output {
        self.get(index).unwrap_or_else(|| panic!("unknown font alias: {index}"))
    }
}

impl<K: Into<String>> FromIterator<(K, Font)> for FontMap {
    fn from_iter<T: IntoIterator<Item = (K, Font)>>(iter: T) -> Self {
        let mut map = FontMap::new();
        for (k, v) in iter {
            map.insert(k, v);
        }
        map
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub op: String, // ">" | ">=" | "<" | "<="
    pub value: f64,
    pub color: String,
}

impl Rule {
    pub fn new(op: impl Into<String>, value: f64, color: impl Into<String>) -> Self {
        Self {
            op: op.into(),
            value,
            color: color.into(),
        }
    }

    pub fn matches(&self, v: f64) -> bool {
        match self.op.as_str() {
            ">" => v > self.value,
            ">=" => v >= self.value,
            "<" => v < self.value,
            "<=" => v <= self.value,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GradientStop {
    pub at: f64,
    pub color: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Background {
    #[serde(rename = "type", default = "default_bg_type")]
    pub type_: String,
    #[serde(default = "default_bg_color")]
    pub color: String,
    #[serde(default)]
    pub stops: Vec<GradientStop>,
    #[serde(default = "default_bg_angle")]
    pub angle: f64,
    #[serde(default)]
    pub src: Option<String>,
    #[serde(default = "default_bg_fit")]
    pub fit: String,
    #[serde(default = "default_bg_name")]
    pub name: String,
    #[serde(default = "default_bg_speed")]
    pub speed: f64,
    #[serde(default = "default_bg_period")]
    pub period: f64,
    #[serde(default = "default_bg_fps")]
    pub fps: f64,
}

fn default_bg_type() -> String {
    "solid".to_string()
}
fn default_bg_color() -> String {
    "#000000".to_string()
}
fn default_bg_angle() -> f64 {
    90.0
}
fn default_bg_fit() -> String {
    "cover".to_string()
}
fn default_bg_name() -> String {
    "scroll".to_string()
}
fn default_bg_speed() -> f64 {
    20.0
}
fn default_bg_period() -> f64 {
    6.0
}
fn default_bg_fps() -> f64 {
    10.0
}

impl Default for Background {
    fn default() -> Self {
        Self {
            type_: default_bg_type(),
            color: default_bg_color(),
            stops: Vec::new(),
            angle: default_bg_angle(),
            src: None,
            fit: default_bg_fit(),
            name: default_bg_name(),
            speed: default_bg_speed(),
            period: default_bg_period(),
            fps: default_bg_fps(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextWidget {
    pub id: String,
    pub x: i32,
    pub y: i32,
    #[serde(default)]
    pub metric: String,
    #[serde(default)]
    pub font: String,
    #[serde(default = "default_text_color")]
    pub color: String,
    #[serde(default = "default_text_format")]
    pub format: String,
    #[serde(default = "default_align")]
    pub align: String,
    #[serde(default = "default_humanize")]
    pub humanize: String,
    #[serde(default)]
    pub rules: Vec<Rule>,
}

fn default_text_color() -> String {
    "#FFFFFF".to_string()
}
fn default_text_format() -> String {
    "{}".to_string()
}
fn default_align() -> String {
    "left".to_string()
}
fn default_humanize() -> String {
    "none".to_string()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LabelWidget {
    pub id: String,
    pub x: i32,
    pub y: i32,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub font: String,
    #[serde(default = "default_text_color")]
    pub color: String,
    #[serde(default = "default_align")]
    pub align: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BarWidget {
    pub id: String,
    pub x: i32,
    pub y: i32,
    #[serde(default)]
    pub metric: String,
    #[serde(default)]
    pub w: i32,
    #[serde(default)]
    pub h: i32,
    #[serde(default)]
    pub radius: i32,
    #[serde(default = "default_bar_fill")]
    pub fill: String,
    #[serde(default = "default_track")]
    pub track: String,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
}

fn default_bar_fill() -> String {
    "#3987E5".to_string()
}
fn default_track() -> String {
    "#242834".to_string()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArcWidget {
    pub id: String,
    pub x: i32,
    pub y: i32,
    #[serde(default)]
    pub metric: String,
    #[serde(default)]
    pub r: i32,
    #[serde(default = "default_arc_thickness")]
    pub thickness: i32,
    #[serde(default = "default_arc_start_angle")]
    pub start_angle: f64,
    #[serde(default = "default_arc_sweep")]
    pub sweep: f64,
    #[serde(default = "default_bar_fill")]
    pub fill: String,
    #[serde(default = "default_track")]
    pub track: String,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
}

fn default_arc_thickness() -> i32 {
    8
}
fn default_arc_start_angle() -> f64 {
    135.0
}
fn default_arc_sweep() -> f64 {
    270.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GraphWidget {
    pub id: String,
    pub x: i32,
    pub y: i32,
    #[serde(default)]
    pub metric: String,
    #[serde(default)]
    pub w: i32,
    #[serde(default)]
    pub h: i32,
    #[serde(default = "default_bar_fill")]
    pub color: String,
    #[serde(default = "default_track")]
    pub track: String,
    #[serde(default = "default_graph_samples")]
    pub samples: i32,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
}

fn default_graph_samples() -> i32 {
    120
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageWidget {
    pub id: String,
    pub x: i32,
    pub y: i32,
    #[serde(default)]
    pub src: String,
    #[serde(default)]
    pub w: i32,
    #[serde(default)]
    pub h: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RectWidget {
    pub id: String,
    pub x: i32,
    pub y: i32,
    #[serde(default)]
    pub w: i32,
    #[serde(default)]
    pub h: i32,
    #[serde(default)]
    pub radius: i32,
    #[serde(default)]
    pub fill: Option<String>,
    #[serde(default)]
    pub stroke: Option<String>,
    #[serde(default = "default_rect_stroke_width")]
    pub stroke_width: i32,
}

fn default_rect_stroke_width() -> i32 {
    1
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Widget {
    #[serde(rename = "text")]
    Text(TextWidget),
    #[serde(rename = "label")]
    Label(LabelWidget),
    #[serde(rename = "bar")]
    Bar(BarWidget),
    #[serde(rename = "arc")]
    Arc(ArcWidget),
    #[serde(rename = "graph")]
    Graph(GraphWidget),
    #[serde(rename = "image")]
    Image(ImageWidget),
    #[serde(rename = "rect")]
    Rect(RectWidget),
}

impl Widget {
    pub fn id(&self) -> &str {
        match self {
            Widget::Text(w) => &w.id,
            Widget::Label(w) => &w.id,
            Widget::Bar(w) => &w.id,
            Widget::Arc(w) => &w.id,
            Widget::Graph(w) => &w.id,
            Widget::Image(w) => &w.id,
            Widget::Rect(w) => &w.id,
        }
    }

    pub fn widget_type(&self) -> &'static str {
        match self {
            Widget::Text(_) => "text",
            Widget::Label(_) => "label",
            Widget::Bar(_) => "bar",
            Widget::Arc(_) => "arc",
            Widget::Graph(_) => "graph",
            Widget::Image(_) => "image",
            Widget::Rect(_) => "rect",
        }
    }

    pub fn x(&self) -> i32 {
        match self {
            Widget::Text(w) => w.x,
            Widget::Label(w) => w.x,
            Widget::Bar(w) => w.x,
            Widget::Arc(w) => w.x,
            Widget::Graph(w) => w.x,
            Widget::Image(w) => w.x,
            Widget::Rect(w) => w.x,
        }
    }

    pub fn y(&self) -> i32 {
        match self {
            Widget::Text(w) => w.y,
            Widget::Label(w) => w.y,
            Widget::Bar(w) => w.y,
            Widget::Arc(w) => w.y,
            Widget::Graph(w) => w.y,
            Widget::Image(w) => w.y,
            Widget::Rect(w) => w.y,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    pub version: u32,
    pub name: String,
    pub designed_for: Size,
    pub panel: PanelCfg,
    pub fonts: FontMap,
    pub background: Background,
    pub widgets: Vec<Widget>,
}

impl Layout {
    pub fn font_for(&self, alias: &str) -> &Font {
        &self.fonts[alias]
    }
}
