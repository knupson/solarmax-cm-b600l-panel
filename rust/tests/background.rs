//! Port de `tests/test_background.py`.

use std::{
    path::Path,
    time::{Duration, Instant},
};
use tiny_skia::Pixmap;
use vmaxpanel::{
    layout::model::{Background, GradientStop, Size},
    paths::Anchor,
    render::{
        background::{BackgroundSource, ffmpeg_factory},
        video::{COMO_INSTALAR, VideoSource, spawner_ffmpeg},
    },
};

const SIZE: Size = Size { width: 64, height: 200 };

fn bg(type_: &str) -> Background {
    Background { type_: type_.into(), ..Background::default() }
}
fn src(bg: Background, assets: &Path) -> BackgroundSource {
    BackgroundSource::with_factory(&bg, SIZE, assets.into(), ffmpeg_factory("X".into(), Duration::ZERO))
}
fn px(im: &Pixmap, x: u32, y: u32) -> [u8; 3] {
    let p = im.pixel(x, y).unwrap().demultiply();
    [p.red(), p.green(), p.blue()]
}
fn suma(c: [u8; 3]) -> u32 {
    c.iter().map(|&v| v as u32).sum()
}
fn gradiente(angle: f64, stops: &[(f64, &str)]) -> Pixmap {
    let mut b = bg("gradient");
    b.angle = angle;
    b.stops = stops.iter().map(|(at, c)| GradientStop { at: *at, color: (*c).into() }).collect();
    src(b, Path::new(".")).frame(0.0)
}
fn carpeta(nombre: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("vmax-bg-{}-{nombre}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}
fn png(path: &Path, w: u32, h: u32, c: [u8; 3]) {
    image::RgbImage::from_pixel(w, h, image::Rgb(c)).save(path).unwrap();
}
fn imagen(src_: &str, fit: &str) -> Background {
    let mut b = bg("image");
    b.src = Some(src_.into());
    b.fit = fit.into();
    b
}

#[test]
fn test_solid_fills_the_whole_frame() {
    let mut b = bg("solid");
    b.color = "#0F1218".into();
    let im = src(b, Path::new(".")).frame(0.0);
    assert_eq!((im.width(), im.height()), (64, 200));
    assert_eq!(px(&im, 0, 0), [15, 18, 24]);
    assert_eq!(px(&im, 63, 199), [15, 18, 24]);
}

#[test]
fn test_gradient_changes_along_the_axis() {
    let im = gradiente(90.0, &[(0.0, "#000000"), (1.0, "#FFFFFF")]);
    assert!(suma(px(&im, 32, 0)) < suma(px(&im, 32, 199)));
    assert_eq!(px(&im, 0, 100), px(&im, 63, 100));
}

#[test]
fn test_gradient_at_zero_degrees_is_horizontal() {
    let im = gradiente(0.0, &[(0.0, "#000000"), (1.0, "#FFFFFF")]);
    assert!(suma(px(&im, 0, 100)) < suma(px(&im, 63, 100)));
    assert_eq!(px(&im, 32, 0), px(&im, 32, 199));
}

#[test]
fn test_gradient_honours_intermediate_stops() {
    let im = gradiente(90.0, &[(0.0, "#000000"), (0.5, "#FF0000"), (1.0, "#000000")]);
    assert!(px(&im, 32, 100)[0] > 200);
    assert!(px(&im, 32, 0)[0] < 20);
}

#[test]
fn test_gradient_duplicate_stops_at_the_same_at_do_not_crash() {
    let im = gradiente(90.0, &[(0.5, "#FF0000"), (0.5, "#00FF00")]);
    assert_eq!((im.width(), im.height()), (64, 200));
}

#[test]
fn test_gradient_stops_not_spanning_0_to_1_clamp_at_the_ends() {
    let im = gradiente(90.0, &[(0.2, "#000000"), (0.8, "#FFFFFF")]);
    assert_eq!(px(&im, 32, 0), [0, 0, 0]);
    assert_eq!(px(&im, 32, 199), [255, 255, 255]);
}

#[test]
fn test_image_cover_fills_without_letterboxing() {
    let d = carpeta("cover");
    png(&d.join("b.png"), 10, 10, [200, 40, 40]);
    let im = src(imagen("b.png", "cover"), &d).frame(0.0);
    assert_eq!((im.width(), im.height()), (64, 200));
    assert_eq!(px(&im, 0, 0), [200, 40, 40]);
}

#[test]
fn test_image_cover_has_no_rounding_gap_at_the_far_edge() {
    let d = carpeta("redondeo");
    png(&d.join("b.png"), 32, 97, [200, 40, 40]);
    let im = src(imagen("b.png", "cover"), &d).frame(0.0);
    assert_eq!(px(&im, 32, 199), [200, 40, 40]);
}

#[test]
fn test_image_contain_letterboxes() {
    let d = carpeta("contain");
    png(&d.join("b.png"), 10, 10, [200, 40, 40]);
    let im = src(imagen("b.png", "contain"), &d).frame(0.0);
    assert_eq!(px(&im, 32, 0), [0, 0, 0]);
    assert_eq!(px(&im, 32, 100), [200, 40, 40]);
}

#[test]
fn imagen_de_1x40000_no_pide_mas_que_unos_paneles() {
    let d = carpeta("alta");
    png(&d.join("b.png"), 1, 40000, [200, 40, 40]);
    png(&d.join("c.png"), 40000, 1, [200, 40, 40]);
    for nombre in ["b.png", "c.png"] {
        for fit in ["cover", "contain", "stretch"] {
            let mut s = src(imagen(nombre, fit), &d);
            let im = s.frame(0.0);
            assert_eq!((im.width(), im.height()), (64, 200), "{nombre} {fit}");
            assert!(s.warnings().is_empty());
            if fit != "contain" {
                assert_eq!(px(&im, 0, 0), [200, 40, 40], "{nombre} {fit}");
            }
        }
    }
}

#[test]
fn test_missing_image_degrades_to_solid_with_a_warning() {
    let mut s = src(imagen("no-existe.png", "cover"), &carpeta("falta"));
    assert_eq!(s.frame(0.0).width(), 64);
    assert!(s.warnings().iter().any(|w| w.contains("no-existe.png")));
}

#[test]
fn test_image_path_traversal_degrades_safely_instead_of_escaping() {
    let d = carpeta("escape");
    let assets = d.join("assets");
    std::fs::create_dir(&assets).unwrap();
    png(&d.join("secret.png"), 10, 10, [9, 9, 9]);
    let mut s = src(imagen("../secret.png", "cover"), &assets);
    let im = s.frame(0.0);
    assert_eq!((im.width(), im.height()), (64, 200));
    assert_ne!(px(&im, 0, 0), [9, 9, 9]);
    assert!(s.warnings().iter().any(|w| w.contains("invalid")));
}

#[test]
fn test_video_without_ffmpeg_degrades_and_says_how_to_fix_it() {
    let mut b = bg("video");
    b.src = Some("x.mp4".into());
    b.color = "#0A0B0C".into();
    // En esta máquina puede haber ffmpeg: se fuerza "no encontrado" en el spawner.
    let factory: vmaxpanel::render::background::VideoFactory =
        std::sync::Arc::new(|ruta, size, fps| {
            let mut v = VideoSource::new(ruta, size, spawner_ffmpeg(None, ruta, size, fps));
            v.start();
            Box::new(v)
        });
    let mut s = BackgroundSource::with_factory(&b, SIZE, "assets".into(), factory);
    assert_eq!(px(&s.frame(0.0), 0, 0), [10, 11, 12]);
    let limite = Instant::now() + Duration::from_secs(5);
    while Instant::now() < limite && s.warnings().is_empty() {
        s.frame(0.0);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(s.warnings().iter().any(|w| w.contains(COMO_INSTALAR)), "{:?}", s.warnings());
    s.close();
}

#[test]
fn test_frame_is_cached_and_returns_a_copy() {
    let mut b = bg("solid");
    b.color = "#101010".into();
    let mut s = BackgroundSource::new(&b, SIZE, &Anchor::at("X"));
    let (a, c) = (s.frame(0.0), s.frame(0.0));
    assert_ne!(a.data().as_ptr(), c.data().as_ptr());
    assert_eq!(a.data(), c.data());
}

#[test]
fn test_repeated_frame_calls_do_not_multiply_warnings() {
    let mut s = src(imagen("no-existe.png", "cover"), &carpeta("repetido"));
    for _ in 0..3 {
        s.frame(0.0);
    }
    assert_eq!(s.warnings().len(), 1);
}

#[test]
fn test_animated_is_false_in_phase_one() {
    assert!(!src(bg("solid"), Path::new(".")).animated());
}
