//! Composición compartida por el motor y la vista previa del editor.

use super::{
    fonts::FontResolver,
    widgets::{self, DrawCtx, TextRasterizer, parse_color},
};
use crate::{
    layout::{model::*, schema::safe_asset_path_in},
    metrics::{Sample, Value},
    paths::Anchor,
};
use std::{
    collections::{BTreeMap, VecDeque},
    path::PathBuf,
};
use tiny_skia::Pixmap;

pub struct History {
    maxlen: usize,
    data: BTreeMap<String, VecDeque<f64>>,
}
impl History {
    pub fn new(len: usize) -> Self {
        Self {
            maxlen: len,
            data: BTreeMap::new(),
        }
    }
    pub fn push(&mut self, sample: &Sample) {
        for (id, value) in sample {
            if let Value::Num(n) = value {
                if n.is_finite() {
                    let series = self.data.entry(id.clone()).or_default();
                    if self.maxlen > 0 {
                        if series.len() == self.maxlen {
                            series.pop_front();
                        }
                        series.push_back(*n);
                    }
                }
            }
        }
    }
    pub fn series(&self, id: &str) -> Vec<f64> {
        self.data
            .get(id)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default()
    }
}
impl Default for History {
    fn default() -> Self {
        Self::new(320)
    }
}

// La Task 7 puede conectar fondos animados sin cambiar el dibujo de widgets.
pub trait FrameSource: Send {
    fn frame(&mut self, t: f64) -> Pixmap;
    fn warnings(&self) -> Vec<String>;
    fn close(&mut self) {}
}

struct StaticBackground {
    frame: Pixmap,
    warnings: Vec<String>,
}
impl FrameSource for StaticBackground {
    fn frame(&mut self, _t: f64) -> Pixmap {
        self.frame.clone()
    }
    fn warnings(&self) -> Vec<String> {
        self.warnings.clone()
    }
}
impl StaticBackground {
    fn new(bg: &Background, size: Size, assets: &std::path::Path) -> Self {
        let mut frame =
            Pixmap::new(size.width as u32, size.height as u32).expect("tamaño de panel inválido");
        let rgb = parse_color(&bg.color);
        frame.fill(tiny_skia::Color::from_rgba8(rgb[0], rgb[1], rgb[2], 255));
        let mut warnings = vec![];
        match bg.type_.as_str() {
            "gradient" => {
                let mut stops = bg.stops.clone();
                stops.sort_by(|a, b| a.at.total_cmp(&b.at));
                if stops.len() >= 2 {
                    let vertical = (45.0..135.0).contains(&bg.angle.rem_euclid(180.0));
                    let n = if vertical { size.height } else { size.width };
                    for y in 0..size.height {
                        for x in 0..size.width {
                            let t = if vertical { y } else { x } as f64 / (n - 1).max(1) as f64;
                            let c = if t <= stops[0].at {
                                parse_color(&stops[0].color)
                            } else if t >= stops.last().unwrap().at {
                                parse_color(&stops.last().unwrap().color)
                            } else {
                                let pair = stops
                                    .windows(2)
                                    .find(|ab| ab[0].at <= t && t <= ab[1].at)
                                    .unwrap();
                                let (a, b) =
                                    (parse_color(&pair[0].color), parse_color(&pair[1].color));
                                let span = pair[1].at - pair[0].at;
                                let k = (t - pair[0].at) / if span == 0.0 { 1.0 } else { span };
                                std::array::from_fn(|i| {
                                    (a[i] as f64 + (b[i] as f64 - a[i] as f64) * k)
                                        .round_ties_even() as u8
                                })
                            };
                            let idx = (y as usize * size.width as usize + x as usize) * 4;
                            frame.data_mut()[idx..idx + 3].copy_from_slice(&c);
                        }
                    }
                }
            }
            "image" => {
                match bg
                    .src
                    .as_deref()
                    .and_then(|src| safe_asset_path_in(src, assets))
                    .and_then(|p| image::open(p).ok())
                {
                    Some(src) => {
                        let (tw, th) = (size.width as u32, size.height as u32);
                        let src = src.to_rgb8();
                        let (w, h) = if bg.fit == "stretch" {
                            (tw, th)
                        } else {
                            let ratios = (
                                tw as f64 / src.width() as f64,
                                th as f64 / src.height() as f64,
                            );
                            let k = if bg.fit == "cover" {
                                ratios.0.max(ratios.1)
                            } else {
                                ratios.0.min(ratios.1)
                            };
                            (
                                (src.width() as f64 * k).round_ties_even().max(1.) as u32,
                                (src.height() as f64 * k).round_ties_even().max(1.) as u32,
                            )
                        };
                        let scaled = image::imageops::resize(
                            &src,
                            w,
                            h,
                            image::imageops::FilterType::Lanczos3,
                        );
                        let (ox, oy) = (
                            (tw as i64 - w as i64).div_euclid(2),
                            (th as i64 - h as i64).div_euclid(2),
                        );
                        for (x, y, c) in scaled.enumerate_pixels() {
                            let (x, y) = (ox + x as i64, oy + y as i64);
                            if x >= 0 && y >= 0 && x < tw as i64 && y < th as i64 {
                                let idx = (y as usize * tw as usize + x as usize) * 4;
                                frame.data_mut()[idx..idx + 3].copy_from_slice(&c.0);
                            }
                        }
                    }
                    None => warnings.push(format!("could not open the background {:?}", bg.src)),
                }
            }
            "solid" => {}
            _ => warnings.push(format!(
                "background {:?}: pendiente de Task 7; se usa color sólido",
                bg.type_
            )),
        }
        Self { frame, warnings }
    }
}

pub struct Renderer {
    pub layout: Layout,
    pub scale: f64,
    pub size: Size,
    fonts: FontResolver,
    assets_dir: PathBuf,
    panel_size: Option<Size>,
    content_size: (u32, u32),
    offset: (i32, i32),
    exact_fit: bool,
    background: Option<Box<dyn FrameSource>>,
    background_warnings: Vec<String>,
    raster: TextRasterizer,
}
impl Renderer {
    pub fn new(layout: Layout, fonts: FontResolver, anchor: &Anchor) -> Self {
        let mut out = Self::sin_fondo(layout.clone(), fonts, anchor);
        out.set_layout(layout);
        out
    }
    fn sin_fondo(layout: Layout, fonts: FontResolver, anchor: &Anchor) -> Self {
        Self {
            layout: layout.clone(),
            scale: 1.0,
            size: layout.designed_for,
            fonts,
            assets_dir: anchor.assets_dir(),
            panel_size: None,
            content_size: (1, 1),
            offset: (0, 0),
            exact_fit: true,
            background: None,
            background_warnings: vec![],
            raster: TextRasterizer::default(),
        }
    }
    /// Como `new` pero ya con la geometría del panel: arma el fondo una sola vez.
    pub fn with_panel_size(
        layout: Layout,
        fonts: FontResolver,
        anchor: &Anchor,
        w: u32,
        h: u32,
    ) -> Self {
        let mut out = Self::sin_fondo(layout.clone(), fonts, anchor);
        out.panel_size = Some(Size::new(w as i32, h as i32));
        out.set_layout(layout);
        out
    }
    pub fn set_layout(&mut self, layout: Layout) {
        self.close();
        let d = layout.designed_for;
        self.size = self.panel_size.unwrap_or(d);
        self.scale = (self.size.width as f64 / d.width as f64)
            .min(self.size.height as f64 / d.height as f64);
        let cw = (d.width as f64 * self.scale)
            .round_ties_even()
            .max(1.0)
            .min(self.size.width as f64) as u32;
        let ch = (d.height as f64 * self.scale)
            .round_ties_even()
            .max(1.0)
            .min(self.size.height as f64) as u32;
        self.content_size = (cw, ch);
        self.offset = (
            (self.size.width - cw as i32) / 2,
            (self.size.height - ch as i32) / 2,
        );
        self.exact_fit = (cw as i32, ch as i32) == (self.size.width, self.size.height);
        for font in layout.fonts.values() {
            self.fonts.resolve(font, self.scale as f32);
        }
        self.background_warnings.clear();
        self.background = Some(Box::new(StaticBackground::new(
            &layout.background,
            self.size,
            &self.assets_dir,
        )));
        self.layout = layout;
    }
    pub fn set_panel_size(&mut self, w: u32, h: u32) {
        self.panel_size = Some(Size::new(w as i32, h as i32));
        self.set_layout(self.layout.clone());
    }
    pub fn reset_panel_size(&mut self) {
        self.panel_size = None;
        self.set_layout(self.layout.clone());
    }
    pub fn warnings(&self) -> Vec<String> {
        let mut warnings = self
            .background
            .as_ref()
            .map(|b| b.warnings())
            .unwrap_or_else(|| self.background_warnings.clone());
        let mut missing = BTreeMap::new();
        for font in self.layout.fonts.values() {
            if !self.fonts.is_available(&font.family) {
                missing.entry(font.family.to_lowercase()).or_insert(font);
            }
        }
        let substitutions = self.fonts.substitutions();
        for font in missing.values() {
            let warning = if let Some(used) = substitutions.get(&font.family) {
                format!("font not found: {} (used {used})", font.family)
            } else if !font.fallbacks.is_empty() {
                format!(
                    "font not found: {}, nor {}",
                    font.family,
                    font.fallbacks.join(", ")
                )
            } else {
                format!("font not found: {}", font.family)
            };
            warnings.push(warning);
        }
        let mut dirs: Vec<_> = self.fonts.unreadable_dirs().into_iter().collect();
        dirs.sort();
        warnings.extend(
            dirs.iter()
                .map(|d| format!("unreadable font directory: {}", d.display())),
        );
        warnings
    }
    pub fn frame(&mut self, sample: &Sample, history: &History, t: f64) -> Pixmap {
        let mut img = self.background.as_mut().expect("renderer cerrado").frame(t);
        let mut layer = if self.exact_fit {
            None
        } else {
            Some(Pixmap::new(self.content_size.0, self.content_size.1).unwrap())
        };
        let target = layer.as_mut().unwrap_or(&mut img);
        let mut ctx = DrawCtx {
            fonts: &self.fonts,
            layout: &self.layout,
            scale: self.scale,
            assets_dir: &self.assets_dir,
            history,
            raster: &mut self.raster,
        };
        for w in &self.layout.widgets {
            let metric = match w {
                Widget::Text(w) => Some(&w.metric),
                Widget::Bar(w) => Some(&w.metric),
                Widget::Arc(w) => Some(&w.metric),
                Widget::Graph(w) => Some(&w.metric),
                _ => None,
            };
            widgets::draw(target, w, metric.and_then(|id| sample.get(id)), &mut ctx);
        }
        if let Some(layer) = layer {
            widgets::composite(&mut img, &layer, self.offset.0, self.offset.1)
        }
        img
    }
    pub fn close(&mut self) {
        if let Some(mut bg) = self.background.take() {
            self.background_warnings = bg.warnings();
            bg.close();
        }
    }
}
impl Drop for Renderer {
    fn drop(&mut self) {
        self.close();
    }
}

pub fn to_jpeg(img: &Pixmap, rotate: u16, quality: u8) -> Vec<u8> {
    assert!(
        [0, 90, 180, 270].contains(&rotate),
        "rotación inválida: {rotate}"
    );
    let mut rgb = image::RgbImage::new(img.width(), img.height());
    for (i, p) in img.pixels().iter().enumerate() {
        let p = p.demultiply();
        rgb.put_pixel(
            i as u32 % img.width(),
            i as u32 / img.width(),
            image::Rgb([p.red(), p.green(), p.blue()]),
        );
    }
    // Las rotaciones de Pillow son antihorarias; image las define horarias.
    let rgb = match rotate {
        90 => image::imageops::rotate270(&rgb),
        180 => image::imageops::rotate180(&rgb),
        270 => image::imageops::rotate90(&rgb),
        _ => rgb,
    };
    let mut out = vec![];
    let mut encoder = jpeg_encoder::Encoder::new(&mut out, quality);
    encoder.set_sampling_factor(jpeg_encoder::SamplingFactor::F_2_2);
    encoder.set_progressive(false);
    // Promediar el color como libjpeg (Pillow); por defecto toma un solo píxel.
    encoder.set_chroma_subsampling_method(jpeg_encoder::ChromaSubsamplingMethod::Average);
    encoder
        .encode(
            rgb.as_raw(),
            rgb.width().try_into().expect("ancho JPEG inválido"),
            rgb.height().try_into().expect("alto JPEG inválido"),
            jpeg_encoder::ColorType::Rgb,
        )
        .expect("no se pudo codificar JPEG");
    out
}

#[cfg(test)]
#[path = "tests_renderer.rs"]
mod tests;
