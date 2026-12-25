//! Fondos: sólido, degradé e imagen (estáticos), procedural, secuencia y video (animados).
//! Port de `render/background.py`. El reloj es el `t` que recibe `frame`.

use super::{
    video::VideoSource,
    widgets::parse_color,
};
use crate::{
    layout::{
        model::{Background, GradientStop, Size},
        schema::safe_asset_path,
    },
    paths::Anchor,
};
use image::{GenericImageView, RgbImage, imageops};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tiny_skia::Pixmap;

const FALLBACK: [u8; 3] = [10, 12, 16];
const EXT_CUADROS: [&str; 5] = ["png", "jpg", "jpeg", "bmp", "gif"];
/// Espera del primer cuadro de video dentro del loop: el panel se reinicia a los ~2 s.
const ESPERA_EN_LOOP: Duration = Duration::from_millis(5);
/// Tope de un cuadro de secuencia: se decodifica dentro de `frame()`.
const MAX_PIXELES_CUADRO: u64 = 16_000_000;

pub trait FrameSource: Send {
    fn frame(&mut self, t: f64) -> Pixmap;
    fn warnings(&self) -> Vec<String>;
    fn close(&mut self) {}
}

/// El decoder de un fondo de video, ya arrancado.
pub trait Video: Send {
    fn frame(&mut self) -> Option<Pixmap>;
    fn warnings(&self) -> Vec<String>;
    fn close(&mut self);
}

impl Video for VideoSource {
    fn frame(&mut self) -> Option<Pixmap> {
        VideoSource::frame(self)
    }
    fn warnings(&self) -> Vec<String> {
        VideoSource::warnings(self)
    }
    fn close(&mut self) {
        VideoSource::close(self)
    }
}

/// `(ruta, tamaño, fps)` -> decoder. Se inyecta en los tests.
pub type VideoFactory = Arc<dyn Fn(&Path, Size, f64) -> Box<dyn Video> + Send + Sync>;

/// `espera` es lo que puede bloquear el primer `frame()`; quien dibuja un solo cuadro
/// (`--save`, `--once`) pasa [`super::video::ESPERA_PRIMERO`].
pub fn ffmpeg_factory(lib: PathBuf, espera: Duration) -> VideoFactory {
    Arc::new(move |ruta, size, fps| {
        let mut v = VideoSource::ffmpeg(ruta, size, fps, lib.clone());
        v.espera_primero = espera;
        v.start();
        Box::new(v)
    })
}

pub fn default_video_factory(anchor: &Anchor) -> VideoFactory {
    ffmpeg_factory(anchor.lib_dir(), ESPERA_EN_LOOP)
}

/// "#RRGGBB" -> rgb; cualquier otra cosa devuelve `default` sin protestar.
pub fn parse_hex(color: &str, default: [u8; 3]) -> [u8; 3] {
    let valido = color.len() == 7
        && color.starts_with('#')
        && color[1..].bytes().all(|b| b.is_ascii_hexdigit());
    if valido { parse_color(color) } else { default }
}

pub struct BackgroundSource {
    bg: Background,
    size: Size,
    assets_dir: PathBuf,
    factory: VideoFactory,
    warnings: Vec<String>,
    cache: Option<Pixmap>,
    tira: Option<Pixmap>,
    cuadros: Option<Vec<PathBuf>>,
    video: Option<Box<dyn Video>>,
}

impl BackgroundSource {
    pub fn new(bg: &Background, size: Size, anchor: &Anchor) -> Self {
        Self::with_factory(bg, size, anchor.assets_dir(), default_video_factory(anchor))
    }

    pub fn with_factory(
        bg: &Background,
        size: Size,
        assets_dir: PathBuf,
        factory: VideoFactory,
    ) -> Self {
        let mut out = Self {
            bg: bg.clone(),
            size,
            assets_dir,
            factory,
            warnings: vec![],
            cache: None,
            tira: None,
            cuadros: None,
            video: None,
        };
        // Los estáticos se arman acá y no en el primer frame(): decodificar una imagen
        // grande no entra en el presupuesto del frame, y así el aviso está desde el inicio.
        if !out.animated() {
            out.cache = Some(match out.bg.type_.as_str() {
                "gradient" => out.gradient(),
                "image" => out.image(),
                _ => out.solid(),
            });
        }
        out
    }

    pub fn animated(&self) -> bool {
        matches!(self.bg.type_.as_str(), "procedural" | "sequence" | "video")
    }

    /// Siempre una copia: quien la recibe dibuja widgets encima.
    pub fn frame(&mut self, t: f64) -> Pixmap {
        match self.bg.type_.as_str() {
            "video" => self.video_frame(),
            "sequence" => self.sequence(t),
            "procedural" => match self.bg.name.as_str() {
                "scroll" => self.scroll(t),
                "pulse" => self.pulse(t),
                name => {
                    let aviso = format!(
                        "unknown procedural generator '{name}'; falling back to a flat colour"
                    );
                    self.avisar(aviso);
                    self.solid()
                }
            },
            _ => self.cache.clone().unwrap_or_else(|| self.solid()),
        }
    }

    pub fn warnings(&self) -> Vec<String> {
        let mut out = self.warnings.clone();
        if let Some(video) = &self.video {
            out.extend(video.warnings().into_iter().filter(|w| !self.warnings.contains(w)));
        }
        out
    }

    /// Se llama en cada recarga en caliente: sin esto quedaría un ffmpeg por guardado.
    pub fn close(&mut self) {
        if let Some(mut video) = self.video.take() {
            video.close();
        }
    }

    // Un fondo animado recalcula hasta 60 veces por segundo: sin dedup la lista crece sola.
    fn avisar(&mut self, texto: String) {
        if !self.warnings.contains(&texto) {
            self.warnings.push(texto);
        }
    }

    fn blank(&self, rgb: [u8; 3]) -> Pixmap {
        let mut p = Pixmap::new(self.size.width as u32, self.size.height as u32)
            .expect("tamaño de panel inválido");
        p.fill(tiny_skia::Color::from_rgba8(rgb[0], rgb[1], rgb[2], 255));
        p
    }

    fn solid(&self) -> Pixmap {
        self.blank(parse_hex(&self.bg.color, FALLBACK))
    }

    /// Degradé lineal. Sólo distingue vertical de horizontal, como el Python.
    fn gradient(&self) -> Pixmap {
        let mut stops = self.bg.stops.clone();
        stops.sort_by(|a, b| a.at.total_cmp(&b.at));
        if stops.len() < 2 {
            return self.solid();
        }
        let vertical = (45.0..135.0).contains(&self.bg.angle.rem_euclid(180.0));
        let (w, h) = (self.size.width as usize, self.size.height as usize);
        let n = if vertical { h } else { w };
        let linea: Vec<[u8; 4]> = (0..n)
            .map(|i| {
                let [r, g, b] = sample(&stops, i as f64 / (n - 1).max(1) as f64);
                [r, g, b, 255]
            })
            .collect();
        let mut frame = self.blank(FALLBACK);
        for (i, px) in frame.data_mut().chunks_exact_mut(4).enumerate() {
            px.copy_from_slice(&linea[if vertical { i / w } else { i % w }]);
        }
        frame
    }

    fn scroll(&mut self, t: f64) -> Pixmap {
        // El degradé y su espejo apilados (doble de alto): así el ciclo cierra sin salto.
        let alto = self.size.height as usize;
        let paso = self.size.width as usize * 4;
        if self.tira.is_none() {
            let base = self.gradient();
            let mut tira = Pixmap::new(self.size.width as u32, self.size.height as u32 * 2)
                .expect("tamaño de panel inválido");
            let (arriba, abajo) = tira.data_mut().split_at_mut(alto * paso);
            arriba.copy_from_slice(base.data());
            for (dst, src) in abajo.chunks_exact_mut(paso).zip(base.data().chunks_exact(paso).rev())
            {
                dst.copy_from_slice(src);
            }
            self.tira = Some(tira);
        }
        let desp = (self.bg.speed * t)
            .round_ties_even()
            .rem_euclid((alto * 2) as f64) as usize;
        let mut out = self.blank(FALLBACK);
        let tira = self.tira.as_ref().expect("tira recién armada").data();
        for (y, fila) in out.data_mut().chunks_exact_mut(paso).enumerate() {
            let origen = (desp + y) % (alto * 2) * paso;
            fila.copy_from_slice(&tira[origen..origen + paso]);
        }
        out
    }

    /// El brillo del degradé "respira"; el factor nunca baja de 0.55.
    fn pulse(&mut self, t: f64) -> Pixmap {
        if self.cache.is_none() {
            self.cache = Some(self.gradient());
        }
        let periodo = if self.bg.period > 0.0 { self.bg.period } else { 6.0 };
        let fase = t.rem_euclid(periodo) / periodo;
        let k = (0.775 + 0.225 * (2.0 * std::f64::consts::PI * fase).cos()) as f32;
        // Truncado, como ImageEnhance.Brightness.
        let lut: [u8; 256] = std::array::from_fn(|c| (c as f32 * k) as u8);
        let mut out = self.cache.clone().expect("degradé recién armado");
        for px in out.data_mut().chunks_exact_mut(4) {
            for c in &mut px[..3] {
                *c = lut[*c as usize];
            }
        }
        out
    }

    /// El video no usa el reloj: el ritmo lo pone ffmpeg.
    fn video_frame(&mut self) -> Pixmap {
        if self.video.is_none() {
            let src = self.bg.src.as_deref().unwrap_or("");
            let Some(seguro) = safe_asset_path(src) else {
                let aviso = format!(
                    "'video' background with an invalid path, or outside the assets directory: '{src}'"
                );
                self.avisar(aviso);
                return self.solid();
            };
            let ruta = self.assets_dir.join(seguro);
            self.video = Some((self.factory)(&ruta, self.size, self.bg.fps));
        }
        let video = self.video.as_mut().expect("video recién creado");
        let cuadro = video.frame();
        for aviso in video.warnings() {
            self.avisar(aviso);
        }
        match cuadro {
            Some(c) if (c.width(), c.height()) == (self.size.width as u32, self.size.height as u32) => c,
            _ => self.solid(),
        }
    }

    // La lista se lee una sola vez, como los adaptadores de red y los discos.
    fn lista_cuadros(&mut self) -> &[PathBuf] {
        if self.cuadros.is_none() {
            let src = self.bg.src.as_deref().unwrap_or("").to_string();
            let mut cuadros = vec![];
            match safe_asset_path(&src) {
                None => self.avisar(format!(
                    "'sequence' background with an invalid path, or outside the assets directory: '{src}'"
                )),
                Some(seguro) => match std::fs::read_dir(self.assets_dir.join(seguro)) {
                    Err(e) => self.avisar(format!("could not read the sequence '{src}': {e}")),
                    Ok(dir) => {
                        cuadros = dir
                            .flatten()
                            .map(|d| d.path())
                            .filter(|p| {
                                p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                                    EXT_CUADROS.contains(&e.to_ascii_lowercase().as_str())
                                })
                            })
                            .collect();
                        // Como Path en Windows: sin distinguir mayúsculas.
                        cuadros.sort_by_cached_key(|p| p.to_string_lossy().to_lowercase());
                        if cuadros.is_empty() {
                            self.avisar(format!("the sequence '{src}' has no frames"));
                        }
                    }
                },
            }
            self.cuadros = Some(cuadros);
        }
        self.cuadros.as_deref().unwrap_or_default()
    }

    // Sin caché de cuadros decodificados: 60 cuadros a 320x1480 son 85 MB.
    fn sequence(&mut self, t: f64) -> Pixmap {
        let fps = if self.bg.fps > 0.0 { self.bg.fps } else { 10.0 };
        let cuadros = self.lista_cuadros();
        if cuadros.is_empty() {
            return self.solid();
        }
        let idx = ((t * fps) as i64).rem_euclid(cuadros.len() as i64) as usize;
        let ruta = cuadros[idx].clone();
        let abierto = match image::image_dimensions(&ruta) {
            Ok((w, h)) if w as u64 * h as u64 > MAX_PIXELES_CUADRO => {
                Err(format!("too large ({w}x{h})"))
            }
            _ => image::open(&ruta).map_err(|e| e.to_string()),
        };
        match abierto {
            Ok(img) => self.fit(&img.into_rgb8()),
            Err(e) => {
                let nombre = ruta.file_name().unwrap_or_default().to_string_lossy().into_owned();
                self.avisar(format!("could not open frame '{nombre}': {e}"));
                self.solid()
            }
        }
    }

    fn image(&mut self) -> Pixmap {
        let src = self.bg.src.clone().unwrap_or_default();
        if src.is_empty() {
            self.avisar("'image' background with no src".into());
            return self.solid();
        }
        // Se revalida aunque schema::build ya lo hizo: se puede construir a mano.
        let Some(seguro) = safe_asset_path(&src) else {
            self.avisar(format!("'image' background with an invalid path: '{src}'"));
            return self.solid();
        };
        match image::open(self.assets_dir.join(seguro)) {
            Ok(img) => self.fit(&img.into_rgb8()),
            Err(e) => {
                self.avisar(format!("could not open the background '{src}': {e}"));
                self.solid()
            }
        }
    }

    fn fit(&self, src: &RgbImage) -> Pixmap {
        let (tw, th) = (self.size.width as u32, self.size.height as u32);
        let (sw, sh) = src.dimensions();
        let (mut recorte, mut destino) = ((0, 0, sw, sh), (tw, th));
        match self.bg.fit.as_str() {
            "stretch" => {}
            // Se recorta ANTES de escalar: escalar entero un 1x40000 pediría gigas.
            "cover" => {
                if sw as u64 * th as u64 > sh as u64 * tw as u64 {
                    let w = ((sh as f64 * tw as f64 / th as f64).round() as u32).clamp(1, sw);
                    recorte = ((sw - w) / 2, 0, w, sh);
                } else {
                    let h = ((sw as f64 * th as f64 / tw as f64).round() as u32).clamp(1, sh);
                    recorte = (0, (sh - h) / 2, sw, h);
                }
            }
            _ => {
                let k = (tw as f64 / sw as f64).min(th as f64 / sh as f64);
                destino = (
                    ((sw as f64 * k).round_ties_even() as u32).clamp(1, tw),
                    ((sh as f64 * k).round_ties_even() as u32).clamp(1, th),
                );
            }
        }
        let escalada = escalar(src, recorte, destino);
        let fondo = if destino == (tw, th) {
            [0, 0, 0]
        } else {
            parse_hex(&self.bg.color, [0, 0, 0])
        };
        let mut out = self.blank(fondo);
        let (ox, oy) = ((tw - destino.0) / 2, (th - destino.1) / 2);
        for (x, y, c) in escalada.enumerate_pixels() {
            let i = ((oy + y) as usize * tw as usize + (ox + x) as usize) * 4;
            out.data_mut()[i..i + 3].copy_from_slice(&c.0);
        }
        out
    }
}

/// Lanczos de `recorte` a `destino` sin pedir nunca más de 4 paneles de píxeles: `resize` arma
/// un intermedio de ancho_origen x alto_destino, así que un origen grande se reduce antes.
fn escalar(src: &RgbImage, (x, y, w, h): (u32, u32, u32, u32), (dw, dh): (u32, u32)) -> RgbImage {
    let vista = src.view(x, y, w, h);
    let lanczos = imageops::FilterType::Lanczos3;
    if w <= dw.saturating_mul(2) && h <= dh.saturating_mul(2) {
        return imageops::resize(&*vista, dw, dh, lanczos);
    }
    let chica = imageops::thumbnail(&*vista, w.min(dw * 2), h.min(dh * 2));
    imageops::resize(&chica, dw, dh, lanczos)
}

fn sample(stops: &[GradientStop], t: f64) -> [u8; 3] {
    let color = |s: &GradientStop| parse_hex(&s.color, FALLBACK);
    let ultimo = &stops[stops.len() - 1];
    if t <= stops[0].at {
        return color(&stops[0]);
    }
    if t >= ultimo.at {
        return color(ultimo);
    }
    for par in stops.windows(2) {
        let (a, b) = (&par[0], &par[1]);
        if a.at <= t && t <= b.at {
            let span = b.at - a.at;
            let k = (t - a.at) / if span == 0.0 { 1.0 } else { span };
            let (ca, cb) = (color(a), color(b));
            return std::array::from_fn(|i| {
                (ca[i] as f64 + (cb[i] as f64 - ca[i] as f64) * k).round_ties_even() as u8
            });
        }
    }
    color(ultimo)
}

impl FrameSource for BackgroundSource {
    fn frame(&mut self, t: f64) -> Pixmap {
        BackgroundSource::frame(self, t)
    }
    fn warnings(&self) -> Vec<String> {
        BackgroundSource::warnings(self)
    }
    fn close(&mut self) {
        BackgroundSource::close(self)
    }
}

impl Drop for BackgroundSource {
    fn drop(&mut self) {
        self.close();
    }
}
