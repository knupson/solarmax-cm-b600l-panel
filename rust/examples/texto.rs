use std::fs;
use std::path::Path;

const TEXT: &str = "CPU 58 °C";
const SIZES: &[f32] = &[14.0, 28.0, 72.0];

struct Measurement {
    advance: f32,
    ink_w: u32,
    ink_h: u32,
}

struct Canvas {
    w: usize,
    h: usize,
    pixels: Vec<u8>,
}

impl Canvas {
    fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            pixels: vec![0; w * h],
        }
    }

    fn blend_pixel(&mut self, x: i32, y: i32, alpha: u8) {
        if alpha == 0 || x < 0 || y < 0 {
            return;
        }
        let ux = x as usize;
        let uy = y as usize;
        if ux >= self.w || uy >= self.h {
            return;
        }
        let idx = uy * self.w + ux;
        self.pixels[idx] = self.pixels[idx].max(alpha);
    }

    fn ink_bbox(&self) -> (u32, u32) {
        let mut min_x = usize::MAX;
        let mut max_x = 0;
        let mut min_y = usize::MAX;
        let mut max_y = 0;

        for y in 0..self.h {
            for x in 0..self.w {
                if self.pixels[y * self.w + x] > 0 {
                    if x < min_x { min_x = x; }
                    if x > max_x { max_x = x; }
                    if y < min_y { min_y = y; }
                    if y > max_y { max_y = y; }
                }
            }
        }

        if min_x > max_x {
            (0, 0)
        } else {
            ((max_x - min_x + 1) as u32, (max_y - min_y + 1) as u32)
        }
    }
}

// 1. fontdue
fn measure_fontdue(data: &[u8], size: f32) -> Measurement {
    use fontdue::{Font, FontSettings};
    let font = Font::from_bytes(data, FontSettings::default()).expect("fontdue: parse font");

    let mut canvas = Canvas::new(1200, 400);
    let mut cursor_x = 100.0f32;
    let baseline_y = 200.0f32;
    let mut total_advance = 0.0f32;

    for ch in TEXT.chars() {
        let (metrics, bitmap) = font.rasterize(ch, size);
        let gx = (cursor_x + metrics.xmin as f32).round() as i32;
        let gy = (baseline_y - metrics.height as f32 - metrics.ymin as f32).round() as i32;

        for row in 0..metrics.height {
            for col in 0..metrics.width {
                let a = bitmap[row * metrics.width + col];
                canvas.blend_pixel(gx + col as i32, gy + row as i32, a);
            }
        }

        cursor_x += metrics.advance_width;
        total_advance += metrics.advance_width;
    }

    let (ink_w, ink_h) = canvas.ink_bbox();
    Measurement {
        advance: total_advance,
        ink_w,
        ink_h,
    }
}

// 2. ab_glyph
fn measure_ab_glyph(data: &[u8], size: f32) -> Measurement {
    use ab_glyph::{Font, FontRef, ScaleFont};
    let font = FontRef::try_from_slice(data).expect("ab_glyph: parse font");
    let scaled = font.as_scaled(size);

    let mut canvas = Canvas::new(1200, 400);
    let mut cursor_x = 100.0f32;
    let baseline_y = 200.0f32;
    let mut total_advance = 0.0f32;
    let mut prev_glyph = None;

    for ch in TEXT.chars() {
        let id = scaled.glyph_id(ch);
        if let Some(prev) = prev_glyph {
            let kern = scaled.kern(prev, id);
            cursor_x += kern;
            total_advance += kern;
        }
        let advance = scaled.h_advance(id);
        let glyph = id.with_scale_and_position(size, ab_glyph::point(cursor_x, baseline_y));
        if let Some(outlined) = font.outline_glyph(glyph) {
            outlined.draw(|x, y, c| {
                let alpha = (c * 255.0).round() as u8;
                let b = outlined.px_bounds();
                canvas.blend_pixel((b.min.x as i32) + x as i32, (b.min.y as i32) + y as i32, alpha);
            });
        }
        cursor_x += advance;
        total_advance += advance;
        prev_glyph = Some(id);
    }

    let (ink_w, ink_h) = canvas.ink_bbox();
    Measurement {
        advance: total_advance,
        ink_w,
        ink_h,
    }
}

// 3. swash
fn measure_swash(data: &[u8], size: f32) -> Measurement {
    use swash::FontRef;
    use swash::scale::{ScaleContext, Render, Source, StrikeWith};
    use swash::zeno::Format;

    let font = FontRef::from_index(data, 0).expect("swash: parse font");
    let mut context = ScaleContext::new();
    let mut scaler = context.builder(font)
        .size(size)
        .hint(true)
        .build();

    let mut canvas = Canvas::new(1200, 400);
    let mut cursor_x = 100.0f32;
    let baseline_y = 200.0f32;
    let mut total_advance = 0.0f32;

    let charmap = font.charmap();

    for ch in TEXT.chars() {
        let gid = charmap.map(ch);
        let advance = font.glyph_metrics(&[]).advance_width(gid) * (size / font.metrics(&[]).units_per_em as f32);

        let image = Render::new(&[
            Source::ColorOutline(0),
            Source::ColorBitmap(StrikeWith::BestFit),
            Source::Outline,
        ])
        .format(Format::Alpha)
        .render(&mut scaler, gid);

        if let Some(image) = image {
            let gx = (cursor_x + image.placement.left as f32).round() as i32;
            let gy = (baseline_y - image.placement.top as f32).round() as i32;

            for row in 0..image.placement.height as usize {
                for col in 0..image.placement.width as usize {
                    let a = image.data[row * image.placement.width as usize + col];
                    canvas.blend_pixel(gx + col as i32, gy + row as i32, a);
                }
            }
        }

        cursor_x += advance;
        total_advance += advance;
    }

    let (ink_w, ink_h) = canvas.ink_bbox();
    Measurement {
        advance: total_advance,
        ink_w,
        ink_h,
    }
}

// Valores de referencia medidos con Pillow (rust/tools/texto_pillow.py)
fn pillow_reference(name: &str, sz: f32) -> Option<(&'static str, u32, u32)> {
    match (name, sz as u32) {
        ("Franklin Gothic Cond", 14) => Some(("56.00", 56, 9)),
        ("Franklin Gothic Cond", 28) => Some(("111.00", 110, 19)),
        ("Franklin Gothic Cond", 72) => Some(("288.00", 285, 50)),
        ("Consolas", 14) => Some(("72.00", 71, 10)),
        ("Consolas", 28) => Some(("135.00", 133, 20)),
        ("Consolas", 72) => Some(("360.00", 352, 52)),
        ("Segoe UI", 14) => Some(("65.00", 64, 10)),
        ("Segoe UI", 28) => Some(("126.00", 124, 20)),
        ("Segoe UI", 72) => Some(("324.00", 317, 52)),
        _ => None,
    }
}

fn main() {
    let font_candidates = [
        ("Franklin Gothic Cond", r"C:\Windows\Fonts\framdcn.ttf"),
        ("Consolas", r"C:\Windows\Fonts\consola.ttf"),
        ("Segoe UI", r"C:\Windows\Fonts\segoeui.ttf"),
    ];

    println!("{:<20} {:<5} {:<10} {:<14} {:<14} {:<14}",
        "Fuente", "Tam", "Motor", "Avance", "Tinta Ancho", "Tinta Alto");
    println!("{}", "-".repeat(80));

    for (name, path_str) in font_candidates {
        let path = Path::new(path_str);
        if !path.exists() {
            eprintln!("Aviso: {} no existe en {}", name, path_str);
            continue;
        }
        let data = fs::read(path).expect("leer fuente");

        for &sz in SIZES {
            if let Some((p_adv, p_w, p_h)) = pillow_reference(name, sz) {
                println!("{:<20} {:<5.0} {:<10} {:<14} {:<14} {:<14}",
                    name, sz, "Pillow", p_adv, p_w, p_h);
            }

            let m_fontdue = measure_fontdue(&data, sz);
            let m_ab_glyph = measure_ab_glyph(&data, sz);
            let m_swash = measure_swash(&data, sz);

            println!("{:<20} {:<5.0} {:<10} {:<14.2} {:<14} {:<14}",
                name, sz, "swash", m_swash.advance, m_swash.ink_w, m_swash.ink_h);
            println!("{:<20} {:<5.0} {:<10} {:<14.2} {:<14} {:<14}",
                name, sz, "fontdue", m_fontdue.advance, m_fontdue.ink_w, m_fontdue.ink_h);
            println!("{:<20} {:<5.0} {:<10} {:<14.2} {:<14} {:<14}",
                name, sz, "ab_glyph", m_ab_glyph.advance, m_ab_glyph.ink_w, m_ab_glyph.ink_h);
            println!("{}", "-".repeat(80));
        }
    }
}
