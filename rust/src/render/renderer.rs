//! Composición compartida por el motor y la vista previa del editor.

use super::{
    background::{BackgroundSource, FrameSource, VideoFactory, default_video_factory},
    fonts::FontResolver,
    widgets::{self, DrawCtx, TextRasterizer},
};
use crate::{
    layout::model::*,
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
    video_factory: VideoFactory,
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
            video_factory: default_video_factory(anchor),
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
        Self::with_video(
            layout,
            fonts,
            anchor,
            Some((w, h)),
            default_video_factory(anchor),
        )
    }
    /// Con la fábrica de video ya puesta, para no abrir ffmpeg dos veces.
    pub fn with_video(
        layout: Layout,
        fonts: FontResolver,
        anchor: &Anchor,
        panel: Option<(u32, u32)>,
        factory: VideoFactory,
    ) -> Self {
        let mut out = Self::sin_fondo(layout.clone(), fonts, anchor);
        out.video_factory = factory;
        out.panel_size = panel.map(|(w, h)| Size::new(w as i32, h as i32));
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
        self.background = Some(Box::new(BackgroundSource::with_factory(
            &layout.background,
            self.size,
            self.assets_dir.clone(),
            self.video_factory.clone(),
        )));
        self.layout = layout;
    }
    /// Cambia cómo se abren los fondos de video (tests, o esperar el primer cuadro en
    /// `--save`) y rearma el fondo.
    pub fn set_video_factory(&mut self, factory: VideoFactory) {
        self.video_factory = factory;
        self.set_layout(self.layout.clone());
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

/// El cuadro en RGB, que es lo que guarda Python (PNG y JPEG sin canal alfa).
pub fn a_rgb(img: &Pixmap) -> image::RgbImage {
    let mut rgb = image::RgbImage::new(img.width(), img.height());
    for (i, p) in img.pixels().iter().enumerate() {
        let p = p.demultiply();
        rgb.put_pixel(
            i as u32 % img.width(),
            i as u32 / img.width(),
            image::Rgb([p.red(), p.green(), p.blue()]),
        );
    }
    rgb
}

pub fn to_jpeg(img: &Pixmap, rotate: u16, quality: u8) -> Vec<u8> {
    assert!(
        [0, 90, 180, 270].contains(&rotate),
        "rotación inválida: {rotate}"
    );
    let rgb = a_rgb(img);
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
    como_pillow(&out)
}

/// Reescribe la cabecera con la estructura de Pillow, la única que vio el
/// decodificador del panel: JFIF 1.01, componentes 1,2,3 (jpeg-encoder usa 0,1,2
/// y no deja elegirlos) y SOF0 después de las tablas de cuantización.
fn como_pillow(jpeg: &[u8]) -> Vec<u8> {
    let mut segmentos = vec![];
    let mut pos = 2;
    loop {
        let largo = usize::from(u16::from_be_bytes([jpeg[pos + 2], jpeg[pos + 3]]));
        let mut s = jpeg[pos..pos + 2 + largo].to_vec();
        pos += s.len();
        // Los desplazamientos cuentan desde el FF del marcador.
        match s[1] {
            0xE0 => s[10] = 1,
            0xC0 => (0..usize::from(s[9])).for_each(|i| s[10 + 3 * i] += 1),
            0xDA => (0..usize::from(s[4])).for_each(|i| s[5 + 2 * i] += 1),
            _ => {}
        }
        let fin = s[1] == 0xDA;
        segmentos.push(s);
        if fin {
            break;
        }
    }
    if let Some(sof) = segmentos.iter().position(|s| s[1] == 0xC0) {
        let sof = segmentos.remove(sof);
        let despues = segmentos.iter().rposition(|s| s[1] == 0xDB);
        segmentos.insert(despues.map_or(1, |i| i + 1), sof);
    }
    let mut out = Vec::with_capacity(jpeg.len());
    out.extend_from_slice(&jpeg[..2]);
    segmentos.iter().for_each(|s| out.extend_from_slice(s));
    out.extend_from_slice(&jpeg[pos..]);
    out
}

#[cfg(test)]
#[path = "tests_renderer.rs"]
mod tests;
