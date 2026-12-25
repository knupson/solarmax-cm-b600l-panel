//! Port de `tests/test_background_animado.py`. El reloj es el `t` de `frame`.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tiny_skia::Pixmap;
use vmaxpanel::{
    layout::{
        model::{Background, GradientStop, Size},
        schema,
    },
    metrics::Sample,
    paths::Anchor,
    render::{
        background::{BackgroundSource, Video, VideoFactory},
        fonts::FontResolver,
        renderer::{History, Renderer},
    },
};

const TAM: Size = Size { width: 64, height: 200 };

fn bg(type_: &str, name: &str) -> Background {
    Background {
        type_: type_.into(),
        name: name.into(),
        color: "#101010".into(),
        stops: [(0.0, "#101725"), (0.5, "#3987E5"), (1.0, "#141A26")]
            .map(|(at, c)| GradientStop { at, color: c.into() })
            .into(),
        ..Background::default()
    }
}
fn fuente(bg: Background) -> BackgroundSource {
    BackgroundSource::new(&bg, TAM, &Anchor::at("X"))
}
fn difiere(a: &Pixmap, b: &Pixmap) -> bool {
    a.data() != b.data()
}
fn media(im: &Pixmap, canal: usize) -> f64 {
    let suma: u64 = im.data().chunks_exact(4).map(|p| p[canal] as u64).sum();
    suma as f64 / (im.width() * im.height()) as f64
}
fn carpeta(nombre: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("vmax-anim-{}-{nombre}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

// --- procedural: scroll ---

#[test]
fn test_scroll_moves_with_time_and_reports_animated() {
    let mut b = bg("procedural", "scroll");
    b.speed = 40.0;
    let mut s = fuente(b);
    assert!(s.animated());
    assert!(difiere(&s.frame(0.0), &s.frame(0.5)));
    assert!(s.warnings().is_empty());
}

#[test]
fn test_scroll_loops_seamlessly() {
    let mut b = bg("procedural", "scroll");
    b.speed = 100.0;
    let mut s = fuente(b);
    let vuelta = (2 * TAM.height) as f64 / 100.0;
    assert!(!difiere(&s.frame(0.0), &s.frame(vuelta)));
}

#[test]
fn test_scroll_with_speed_zero_is_a_still_gradient() {
    let mut b = bg("procedural", "scroll");
    b.speed = 0.0;
    let mut s = fuente(b);
    assert!(!difiere(&s.frame(0.0), &s.frame(10.0)));
}

// --- procedural: pulse ---

#[test]
fn test_pulse_changes_brightness_over_its_period() {
    let mut b = bg("procedural", "pulse");
    b.period = 4.0;
    let mut s = fuente(b);
    let (claro, oscuro) = (s.frame(0.0), s.frame(2.0));
    let total = |im: &Pixmap| (0..3).map(|c| media(im, c)).sum::<f64>();
    assert!((total(&claro) - total(&oscuro)).abs() > 3.0);
}

#[test]
fn test_pulse_repeats_exactly_each_period() {
    let mut b = bg("procedural", "pulse");
    b.period = 4.0;
    let mut s = fuente(b);
    assert!(!difiere(&s.frame(1.0), &s.frame(5.0)));
}

#[test]
fn test_an_unknown_procedural_name_degrades_with_a_warning() {
    let mut s = fuente(bg("procedural", "inventado"));
    let im = s.frame(0.0);
    s.frame(1.0);
    assert_eq!((im.width(), im.height()), (64, 200));
    assert!(s.warnings().iter().any(|w| w.contains("inventado")));
    assert_eq!(s.warnings().len(), 1);
}

// --- sequence ---

fn secuencia(dir: &Path, src: &str) -> BackgroundSource {
    let mut b = bg("sequence", "scroll");
    b.src = Some(src.into());
    b.fps = 10.0;
    b.fit = "stretch".into();
    let factory: VideoFactory = Arc::new(|_, _, _| unreachable!("no es video"));
    BackgroundSource::with_factory(&b, TAM, dir.into(), factory)
}
fn carpeta_con_frames(dir: &Path) {
    let d = dir.join("cuadros");
    std::fs::create_dir(&d).unwrap();
    for i in 0..3u8 {
        image::RgbImage::from_pixel(32, 100, image::Rgb([10 + i * 60, 20, 30]))
            .save(d.join(format!("{i:03}.png")))
            .unwrap();
    }
}

#[test]
fn test_sequence_advances_through_the_files() {
    let tmp = carpeta("avanza");
    let mut s = secuencia(&tmp, "cuadros");
    carpeta_con_frames(&tmp);
    let mut vistos: Vec<i64> = (0..3)
        .map(|i| media(&s.frame(i as f64 / 10.0), 0).round() as i64)
        .collect();
    vistos.sort();
    vistos.dedup();
    assert_eq!(vistos.len(), 3, "{vistos:?}");
}

#[test]
fn test_sequence_loops() {
    let tmp = carpeta("ciclo");
    carpeta_con_frames(&tmp);
    let mut s = secuencia(&tmp, "cuadros");
    assert!(!difiere(&s.frame(0.0), &s.frame(3.0 / 10.0)));
}

#[test]
fn test_sequence_without_files_degrades_with_a_warning() {
    let tmp = carpeta("vacia");
    std::fs::create_dir(tmp.join("vacia")).unwrap();
    let mut s = secuencia(&tmp, "vacia");
    assert_eq!(s.frame(0.0).width(), 64);
    assert!(s.warnings().iter().any(|w| w.contains("no frames")));
}

#[test]
fn test_sequence_outside_the_assets_dir_is_refused() {
    let mut s = secuencia(&carpeta("afuera"), "../../etc");
    assert_eq!(s.frame(0.0).width(), 64);
    assert!(s.warnings().iter().any(|w| w.contains("path")));
}

#[test]
fn test_static_backgrounds_are_not_animated() {
    for tipo in ["solid", "gradient", "image"] {
        assert!(!fuente(bg(tipo, "scroll")).animated(), "{tipo}");
    }
}

#[test]
fn test_a_frame_is_always_a_copy() {
    let mut b = bg("procedural", "scroll");
    b.speed = 10.0;
    let mut s = fuente(b);
    let (a, c) = (s.frame(0.0), s.frame(0.0));
    assert_ne!(a.data().as_ptr(), c.data().as_ptr());
}

// --- video ---

#[derive(Default)]
struct Registro {
    creados: Vec<(PathBuf, Size, f64)>,
    cierres: usize,
}
struct Falso {
    reg: Arc<Mutex<Registro>>,
    color: Option<[u8; 3]>,
    size: Size,
    warnings: Vec<String>,
}
impl Video for Falso {
    fn frame(&mut self) -> Option<Pixmap> {
        let [r, g, b] = self.color?;
        let mut p = Pixmap::new(self.size.width as u32, self.size.height as u32)?;
        p.fill(tiny_skia::Color::from_rgba8(r, g, b, 255));
        Some(p)
    }
    fn warnings(&self) -> Vec<String> {
        self.warnings.clone()
    }
    fn close(&mut self) {
        self.reg.lock().unwrap().cierres += 1;
    }
}
fn falso(color: Option<[u8; 3]>, aviso: Option<&'static str>) -> (VideoFactory, Arc<Mutex<Registro>>) {
    let reg = Arc::new(Mutex::new(Registro::default()));
    let r = reg.clone();
    let factory: VideoFactory = Arc::new(move |ruta, size, fps| {
        r.lock().unwrap().creados.push((ruta.into(), size, fps));
        Box::new(Falso {
            reg: r.clone(),
            color,
            size,
            warnings: aviso.iter().map(|s| s.to_string()).collect(),
        })
    });
    (factory, reg)
}
fn video(factory: VideoFactory, color: &str, fps: f64) -> BackgroundSource {
    let mut b = bg("video", "scroll");
    b.src = Some("clip.mp4".into());
    b.color = color.into();
    b.fps = fps;
    BackgroundSource::with_factory(&b, TAM, "assets".into(), factory)
}
fn px(im: &Pixmap) -> [u8; 3] {
    let p = im.pixel(0, 0).unwrap().demultiply();
    [p.red(), p.green(), p.blue()]
}

#[test]
fn test_video_uses_the_video_source() {
    let (factory, reg) = falso(Some([7, 8, 9]), None);
    let mut s = video(factory, "#101010", 24.0);
    assert!(s.animated());
    assert_eq!(px(&s.frame(0.0)), [7, 8, 9]);
    s.frame(1.0);
    let reg = reg.lock().unwrap();
    assert_eq!(reg.creados.len(), 1);
    assert_eq!(reg.creados[0].1, TAM);
    assert_eq!(reg.creados[0].2, 24.0);
}

#[test]
fn test_video_falls_back_to_solid_while_there_is_no_frame() {
    let (factory, _) = falso(None, Some("ffmpeg is missing and video backgrounds need it"));
    let mut s = video(factory, "#123456", 10.0);
    let im = s.frame(0.0);
    assert_eq!((im.width(), im.height()), (64, 200));
    assert_eq!(px(&im), [0x12, 0x34, 0x56]);
    assert!(s.warnings().iter().any(|w| w.contains("ffmpeg")));
}

#[test]
fn test_closing_the_background_closes_the_video() {
    let (factory, reg) = falso(None, None);
    let mut s = video(factory, "#101010", 10.0);
    s.frame(0.0);
    s.close();
    drop(s);
    assert_eq!(reg.lock().unwrap().cierres, 1);
}

#[test]
fn test_a_static_background_close_is_harmless() {
    let mut s = fuente(bg("solid", "scroll"));
    s.frame(0.0);
    s.close();
}

#[test]
fn set_layout_no_deja_ffmpeg_huerfano() {
    let layout = schema::build(&serde_json::json!({
        "version":1,"name":"v","designed_for":{"width":64,"height":200},
        "panel":{"rotate":0,"brightness":100,"fps":1,"jpeg_quality":82},
        "fonts":{"m":{"family":"Consolas","size":10}},"background":{"type":"video","src":"clip.mp4"},"widgets":[]
    }))
    .unwrap();
    let (factory, reg) = falso(None, None);
    let mut r = Renderer::new(layout.clone(), FontResolver::new(vec![]), &Anchor::at("X"));
    r.set_video_factory(factory);
    for _ in 0..2 {
        r.frame(&Sample::new(), &History::default(), 0.0);
        r.set_layout(layout.clone());
    }
    let reg = reg.lock().unwrap();
    assert_eq!((reg.creados.len(), reg.cierres), (2, 2));
}
