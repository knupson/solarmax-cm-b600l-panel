//! Dibujo de widgets con las cajas y el escalado de la versión Python.

use super::text_format::_num;
pub use super::text_format::{color_for, format_value, human_bytes, human_duration, human_rate};
use super::{
    fonts::{FontResolver, Resolved},
    renderer::History,
};
use crate::{
    layout::{model::*, schema::safe_asset_path_in},
    metrics::{Value, spec_for},
};
use std::path::Path;
use swash::scale::{Render, ScaleContext, Source};
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform};

pub struct DrawCtx<'a> {
    pub fonts: &'a FontResolver,
    pub layout: &'a Layout,
    pub scale: f64,
    pub assets_dir: &'a Path,
    pub history: &'a History,
    pub raster: &'a mut TextRasterizer,
}

#[derive(Default)]
pub struct TextRasterizer {
    scaler: ScaleContext,
}

impl TextRasterizer {
    fn draw(
        &mut self,
        img: &mut Pixmap,
        font: &Resolved,
        text: &str,
        x: i32,
        y: i32,
        align: &str,
        color: &str,
    ) {
        let data = font.data();
        let Some(face) = swash::FontRef::from_index(&data, font.cara.index as usize) else {
            return;
        };
        let metrics = face.metrics(&[]).scale(font.size);
        let glyphs = face.glyph_metrics(&[]).scale(font.size);
        let charmap = face.charmap();
        // Pillow usa avance entero por glifo y ancla vertical en el ascendente.
        let width: f32 = text
            .chars()
            .map(|ch| glyphs.advance_width(charmap.map(ch)).round())
            .sum();
        let mut pen = x as f32
            - match align {
                "right" => width,
                "center" => width / 2.0,
                _ => 0.0,
            };
        let baseline = y + metrics.ascent.ceil() as i32;
        let mut scaler = self.scaler.builder(face).size(font.size).hint(true).build();
        let rgb = parse_color(color);
        for ch in text.chars() {
            let id = charmap.map(ch);
            if let Some(mask) = Render::new(&[Source::Outline])
                .format(swash::zeno::Format::Alpha)
                .render(&mut scaler, id)
            {
                let ox = pen.round() as i32 + mask.placement.left;
                let oy = baseline - mask.placement.top;
                if let Some(mut glyph) = Pixmap::new(mask.placement.width, mask.placement.height) {
                    for (pixel, a) in glyph.data_mut().chunks_exact_mut(4).zip(mask.data.iter()) {
                        premultiply(pixel, rgb, *a);
                    }
                    composite(img, &glyph, ox, oy);
                }
            }
            pen += glyphs.advance_width(id).round();
        }
    }
}

fn premultiply(dst: &mut [u8], rgb: [u8; 3], a: u8) {
    for c in 0..3 {
        dst[c] = ((rgb[c] as u32 * a as u32 + 127) / 255) as u8;
    }
    dst[3] = a;
}

/// Ancho y alto de la tinta de `text`, con la misma geometría que `draw`. Para las cajas
/// del editor (`getbbox` de Pillow).
pub fn ink_size(font: &Resolved, text: &str) -> Option<(i32, i32)> {
    let data = font.data();
    let face = swash::FontRef::from_index(&data, font.cara.index as usize)?;
    let glyphs = face.glyph_metrics(&[]).scale(font.size);
    let charmap = face.charmap();
    let mut context = ScaleContext::new();
    let mut scaler = context.builder(face).size(font.size).hint(true).build();
    let mut pen = 0.0_f32;
    let mut caja: Option<(i32, i32, i32, i32)> = None;
    for ch in text.chars() {
        let id = charmap.map(ch);
        if let Some(mask) = Render::new(&[Source::Outline])
            .format(swash::zeno::Format::Alpha)
            .render(&mut scaler, id)
        {
            let p = mask.placement;
            if p.width > 0 && p.height > 0 {
                let x0 = pen.round() as i32 + p.left;
                let y0 = -p.top;
                let (x1, y1) = (x0 + p.width as i32, y0 + p.height as i32);
                caja = Some(match caja {
                    Some(c) => (c.0.min(x0), c.1.min(y0), c.2.max(x1), c.3.max(y1)),
                    None => (x0, y0, x1, y1),
                });
            }
        }
        pen += glyphs.advance_width(id).round();
    }
    Some(caja.map_or((0, 0), |c| (c.2 - c.0, c.3 - c.1)))
}

pub(crate) fn parse_color(s: &str) -> [u8; 3] {
    if s.len() == 7 && s.is_ascii() && s.starts_with('#') {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&s[1..3], 16),
            u8::from_str_radix(&s[3..5], 16),
            u8::from_str_radix(&s[5..7], 16),
        ) {
            return [r, g, b];
        }
    }
    [10, 12, 16]
}

fn paint(color: &str) -> Paint<'static> {
    let rgb = parse_color(color);
    let mut p = Paint::default();
    p.set_color_rgba8(rgb[0], rgb[1], rgb[2], 255);
    p.anti_alias = false;
    p
}
fn s(scale: f64, v: i32) -> i32 {
    (v as f64 * scale).round_ties_even() as i32
}
fn size(scale: f64, v: i32) -> i32 {
    s(scale, v).max(0)
}
fn span(scale: f64, v: i32) -> i32 {
    if v <= 0 { 0 } else { s(scale, v).max(1) }
}

pub fn numeric_range(
    metric: &str,
    min: Option<f64>,
    max: Option<f64>,
) -> (Option<f64>, Option<f64>) {
    if min.is_none() || max.is_none() {
        if let Some(spec) = spec_for(metric) {
            return (min.or(spec.min), max.or(spec.max));
        }
    }
    (Some(min.unwrap_or(0.0)), Some(max.unwrap_or(100.0)))
}
fn fraction(
    metric: &str,
    min: Option<f64>,
    max: Option<f64>,
    value: Option<&Value>,
) -> Option<f64> {
    let value = _num(value)?;
    let (Some(lo), Some(hi)) = numeric_range(metric, min, max) else {
        return None;
    };
    if hi <= lo {
        return None;
    }
    Some(((value - lo) / (hi - lo)).clamp(0.0, 1.0))
}

fn rounded_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = r.max(0.0).min(w / 2.0).min(h / 2.0);
    let mut p = PathBuilder::new();
    if r == 0.0 {
        p.push_rect(tiny_skia::Rect::from_xywh(x, y, w, h)?)
    } else {
        let k = 0.5522848 * r;
        p.move_to(x + r, y);
        p.line_to(x + w - r, y);
        p.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
        p.line_to(x + w, y + h - r);
        p.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
        p.line_to(x + r, y + h);
        p.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
        p.line_to(x, y + r);
        p.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
        p.close();
    }
    p.finish()
}
fn box_fill(img: &mut Pixmap, x: i32, y: i32, w: i32, h: i32, r: i32, color: &str) {
    if let Some(path) = rounded_path(x as f32, y as f32, w as f32, h as f32, r as f32) {
        img.fill_path(
            &path,
            &paint(color),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}
fn rectangle(img: &mut Pixmap, w: &RectWidget, scale: f64) {
    let (ww, hh) = (span(scale, w.w), span(scale, w.h));
    if ww == 0 || hh == 0 {
        return;
    }
    let (x, y) = (s(scale, w.x), s(scale, w.y));
    let r = size(scale, w.radius).min(ww.min(hh) / 2);
    if let Some(fill) = &w.fill {
        box_fill(img, x, y, ww, hh, r, fill)
    }
    if let Some(stroke) = &w.stroke {
        let t = s(scale, w.stroke_width).max(1);
        // El borde de Pillow crece hacia adentro; un stroke centrado agrandaría la caja.
        let mut path = PathBuilder::new();
        if let Some(outer) = rounded_path(x as f32, y as f32, ww as f32, hh as f32, r as f32) {
            path.push_path(&outer);
        }
        if let Some(inner) = rounded_path(
            (x + t) as f32,
            (y + t) as f32,
            (ww - 2 * t) as f32,
            (hh - 2 * t) as f32,
            (r - t).max(0) as f32,
        ) {
            path.push_path(&inner);
        }
        if let Some(path) = path.finish() {
            img.fill_path(
                &path,
                &paint(stroke),
                FillRule::EvenOdd,
                Transform::identity(),
                None,
            );
        }
    }
}

/// Un segmento por píxel de arco, con tope: el radio viene del perfil y sin él un número
/// enorme pide gigabytes.
fn arc_steps(sweep: f64, outer: f64) -> usize {
    (sweep.to_radians() * outer).ceil().clamp(1.0, 4096.0) as usize
}

fn arc(
    img: &mut Pixmap,
    cx: i32,
    cy: i32,
    r: i32,
    thickness: i32,
    start: f64,
    sweep: f64,
    color: &str,
) {
    if r <= 0 || sweep == 0.0 {
        return;
    }
    // Pillow recorre ángulos en sentido horario y mete todo el espesor dentro del radio.
    let sweep = if sweep >= 360.0 {
        360.0
    } else {
        sweep.rem_euclid(360.0)
    };
    if sweep == 0.0 {
        return;
    }
    let outer = r as f64 + 0.5;
    let inner = (outer - thickness as f64).max(0.0);
    let steps = arc_steps(sweep, outer);
    let mut p = PathBuilder::new();
    let point = |i: usize, r: f64| {
        let a = (start + sweep * i as f64 / steps as f64).to_radians();
        (
            (cx as f64 + 0.5 + r * a.cos()) as f32,
            (cy as f64 + 0.5 + r * a.sin()) as f32,
        )
    };
    let (x, y) = point(0, outer);
    p.move_to(x, y);
    for i in 1..=steps {
        let (x, y) = point(i, outer);
        p.line_to(x, y);
    }
    for i in (0..=steps).rev() {
        let (x, y) = point(i, inner);
        p.line_to(x, y);
    }
    p.close();
    if let Some(path) = p.finish() {
        img.fill_path(
            &path,
            &paint(color),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
    if sweep < 360.0 {
        // Pillow incluye los dos extremos; el relleno de un path excluye su borde inferior.
        for i in [0, steps] {
            let (x0, y0) = point(i, inner);
            let (x1, y1) = point(i, outer);
            let mut edge = PathBuilder::new();
            edge.move_to(x0, y0);
            edge.line_to(x1, y1);
            if let Some(edge) = edge.finish() {
                img.stroke_path(
                    &edge,
                    &paint(color),
                    &Stroke {
                        width: 1.0,
                        ..Default::default()
                    },
                    Transform::identity(),
                    None,
                );
            }
        }
    }
}

fn graph(img: &mut Pixmap, w: &GraphWidget, value: Option<&Value>, ctx: &DrawCtx<'_>) {
    let (x, y) = (s(ctx.scale, w.x), s(ctx.scale, w.y));
    let (ww, hh) = (size(ctx.scale, w.w), size(ctx.scale, w.h));
    if !w.track.is_empty() {
        box_fill(img, x, y, ww.saturating_add(1), hh.saturating_add(1), 0, &w.track)
    }
    let mut series = ctx.history.series(&w.metric);
    if w.samples > 0 && series.len() > w.samples as usize {
        series.drain(..series.len() - w.samples as usize);
    }
    if series.is_empty() {
        if let Some(v) = _num(value) {
            series.push(v)
        } else {
            return;
        }
    }
    if series.len() == 1 {
        series.push(series[0]);
    }
    let (Some(lo), Some(hi)) = numeric_range(&w.metric, w.min, w.max) else {
        return;
    };
    if hi <= lo {
        return;
    }
    let step = ww as f64 / (series.len() - 1) as f64;
    let mut p = PathBuilder::new();
    for (i, v) in series.iter().enumerate() {
        let f = if v.is_finite() {
            ((v - lo) / (hi - lo)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let px = x as f64 + i as f64 * step;
        let py = y as f64 + hh as f64 - f * hh as f64;
        if i == 0 {
            p.move_to(px as f32 + 0.5, py as f32 + 0.5)
        } else {
            p.line_to(px as f32 + 0.5, py as f32 + 0.5)
        }
    }
    if let Some(path) = p.finish() {
        img.stroke_path(
            &path,
            &paint(&w.color),
            &Stroke {
                width: s(ctx.scale, 2).max(1) as f32,
                ..Default::default()
            },
            Transform::identity(),
            None,
        );
    }
}

fn image(img: &mut Pixmap, w: &ImageWidget, ctx: &DrawCtx<'_>) {
    let Some(path) = safe_asset_path_in(&w.src, ctx.assets_dir) else {
        return;
    };
    let (tw, th) = (
        s(ctx.scale, w.w).max(1) as u32,
        s(ctx.scale, w.h).max(1) as u32,
    );
    // Tope de memoria: ni más de cuatro lienzos de área, ni un lado que no entre en cuatro
    // veces el lado mayor (una tira de 1 x millones también infla el remuestreo).
    let side = 4 * img.width().max(img.height()) as u64;
    let area = 4 * img.width() as u64 * img.height() as u64;
    if tw as u64 > side || th as u64 > side || tw as u64 * th as u64 > area {
        return;
    }
    let Ok(asset) = image::open(path) else { return };
    // Pillow remuestrea con el alfa premultiplicado: sin eso el color de los píxeles
    // transparentes se filtra en los bordes.
    let mut asset = asset.to_rgba8();
    for p in asset.pixels_mut() {
        let a = p[3] as u32;
        for c in 0..3 {
            p[c] = ((p[c] as u32 * a + 127) / 255) as u8;
        }
    }
    let asset = image::imageops::resize(&asset, tw, th, image::imageops::FilterType::Lanczos3);
    let (x, y) = (s(ctx.scale, w.x), s(ctx.scale, w.y));
    let Some(mut layer) = Pixmap::new(tw, th) else {
        return;
    };
    for (dst, p) in layer.data_mut().chunks_exact_mut(4).zip(asset.pixels()) {
        let a = p[3] as u32;
        let rgb = std::array::from_fn(|c| (p[c] as u32 * 255 / a.max(1)).min(255) as u8);
        premultiply(dst, rgb, p[3]);
    }
    composite(img, &layer, x, y);
}

pub fn draw(img: &mut Pixmap, w: &Widget, value: Option<&Value>, ctx: &mut DrawCtx<'_>) {
    match w {
        Widget::Text(w) => {
            let font = ctx
                .fonts
                .resolve(ctx.layout.font_for(&w.font), ctx.scale as f32);
            ctx.raster.draw(
                img,
                &font,
                &format_value(w, value),
                s(ctx.scale, w.x),
                s(ctx.scale, w.y),
                &w.align,
                color_for(w, value),
            );
        }
        Widget::Label(w) => {
            let font = ctx
                .fonts
                .resolve(ctx.layout.font_for(&w.font), ctx.scale as f32);
            ctx.raster.draw(
                img,
                &font,
                &w.text,
                s(ctx.scale, w.x),
                s(ctx.scale, w.y),
                &w.align,
                &w.color,
            );
        }
        Widget::Bar(w) => {
            let (x, y) = (s(ctx.scale, w.x), s(ctx.scale, w.y));
            let (ww, hh, r) = (
                size(ctx.scale, w.w),
                size(ctx.scale, w.h),
                size(ctx.scale, w.radius),
            );
            box_fill(img, x, y, ww.saturating_add(1), hh.saturating_add(1), r, &w.track);
            if let Some(f) = fraction(&w.metric, w.min, w.max, value) {
                let fw = (ww as f64 * f) as i32;
                if fw > 2 {
                    box_fill(img, x, y, fw.saturating_add(1), hh.saturating_add(1), r, &w.fill)
                }
            }
        }
        Widget::Arc(w) => {
            let (x, y, r, t) = (
                s(ctx.scale, w.x),
                s(ctx.scale, w.y),
                size(ctx.scale, w.r),
                s(ctx.scale, w.thickness).max(1),
            );
            arc(img, x, y, r, t, w.start_angle, w.sweep, &w.track);
            if let Some(f) = fraction(&w.metric, w.min, w.max, value) {
                if f > 0.0 {
                    arc(img, x, y, r, t, w.start_angle, w.sweep * f, &w.fill)
                }
            }
        }
        Widget::Graph(w) => graph(img, w, value, ctx),
        Widget::Image(w) => image(img, w, ctx),
        Widget::Rect(w) => rectangle(img, w, ctx.scale),
    }
}

pub(crate) fn composite(dst: &mut Pixmap, src: &Pixmap, x: i32, y: i32) {
    dst.draw_pixmap(
        x,
        y,
        src.as_ref(),
        &PixmapPaint::default(),
        Transform::identity(),
        None,
    );
}

#[cfg(test)]
mod tests {
    #[test]
    fn los_segmentos_del_arco_tienen_tope() {
        assert_eq!(super::arc_steps(360.0, 1e9), 4096);
        assert_eq!(super::arc_steps(90.0, 40.0), 63);
    }
}
