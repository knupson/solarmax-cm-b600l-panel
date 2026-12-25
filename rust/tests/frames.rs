use std::collections::HashSet;
use std::path::{Path, PathBuf};
use tiny_skia::Pixmap;
use vmaxpanel::{
    layout::{loader, model::*},
    metrics::{Sample, Value},
    paths::Anchor,
    render::{
        fonts::FontResolver,
        renderer::{History, Renderer},
        widgets::{self, DrawCtx, TextRasterizer},
    },
};

const PERFILES: [&str; 4] = ["vitals", "apex", "apex-es", "embers"];
// Diferencia de canal a partir de la cual un píxel cuenta como tinta del widget.
const TINTA: u8 = 12;
const MARGEN: i32 = 6;
const BORDE: i32 = 4;

type Rgb = image::RgbImage;
/// (píxeles con tinta, caja [x0, y0, x1, y1] de esa tinta).
type Ink = (usize, [i32; 4]);

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}
fn sample() -> Sample {
    let raw: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/frame-sample.json")).unwrap();
    raw.as_object()
        .unwrap()
        .iter()
        .filter_map(|(id, v)| {
            let value = if let Some(n) = v.as_f64() {
                Value::Num(n)
            } else if let Some(s) = v.as_str() {
                Value::Text(s.into())
            } else {
                return None;
            };
            Some((id.clone(), value))
        })
        .collect()
}

/// Copia `area` de `frame` a una imagen del mismo tamaño; el resto queda en negro.
fn recorte(frame: &Pixmap, area: [i32; 4]) -> Rgb {
    let mut out = Rgb::new(frame.width(), frame.height());
    let pixels = frame.pixels();
    for y in area[1].max(0)..area[3].min(frame.height() as i32) {
        for x in area[0].max(0)..area[2].min(frame.width() as i32) {
            let p = pixels[(y * frame.width() as i32 + x) as usize].demultiply();
            out.put_pixel(
                x as u32,
                y as u32,
                image::Rgb([p.red(), p.green(), p.blue()]),
            );
        }
    }
    out
}

fn rgb(frame: &Pixmap) -> Rgb {
    recorte(frame, [0, 0, frame.width() as i32, frame.height() as i32])
}

fn distinto(a: &Rgb, b: &Rgb, x: i32, y: i32) -> bool {
    let (p, q) = (
        a.get_pixel(x as u32, y as u32),
        b.get_pixel(x as u32, y as u32),
    );
    (0..3).any(|c| p[c].abs_diff(q[c]) > TINTA)
}

/// Píxeles que pinta un widget, engordados 2 px (el antialias de FreeType y el de swash no
/// coinciden en el borde). Un byte por píxel del frame.
fn huella(img: &Rgb, base: &Rgb, area: [i32; 4]) -> Vec<bool> {
    let (ancho, alto) = (img.width() as i32, img.height() as i32);
    let mut out = vec![false; (ancho * alto) as usize];
    for y in area[1].max(0)..area[3].min(alto) {
        for x in area[0].max(0)..area[2].min(ancho) {
            if distinto(img, base, x, y) {
                for yy in (y - 2).max(0)..(y + 3).min(alto) {
                    for xx in (x - 2).max(0)..(x + 3).min(ancho) {
                        out[(yy * ancho + xx) as usize] = true;
                    }
                }
            }
        }
    }
    out
}

/// `ajeno` excluye los píxeles que son sólo de otros widgets: la caja de un widget roza a
/// sus vecinos y ahí Python y Rust difieren aunque el widget esté bien.
fn ink(img: &Rgb, base: &Rgb, area: [i32; 4], ajeno: impl Fn(i32, i32) -> bool) -> Option<Ink> {
    let (mut n, mut b) = (0, [i32::MAX, i32::MAX, i32::MIN, i32::MIN]);
    for y in area[1].max(0)..area[3].min(img.height() as i32) {
        for x in area[0].max(0)..area[2].min(img.width() as i32) {
            if distinto(img, base, x, y) && !ajeno(x, y) {
                n += 1;
                b = [b[0].min(x), b[1].min(y), b[2].max(x + 1), b[3].max(y + 1)];
            }
        }
    }
    (n > 0).then_some((n, b))
}

/// La caja que el layout le asigna al widget, con margen.
fn caja(w: &Widget, layout: &Layout, fonts: &FontResolver, sample: &Sample) -> [i32; 4] {
    let texto = |x: i32, y: i32, font: &str, align: &str, s: String| {
        let font = fonts.resolve(layout.font_for(font), 1.0);
        let ancho = font.get_length(&s).ceil() as i32;
        let x0 = match align {
            "right" => x - ancho,
            "center" => x - ancho / 2,
            _ => x,
        };
        [x0, y, x0 + ancho, y + (font.size * 1.35).ceil() as i32]
    };
    let [x0, y0, x1, y1] = match w {
        Widget::Text(w) => texto(
            w.x,
            w.y,
            &w.font,
            &w.align,
            widgets::format_value(w, sample.get(&w.metric)),
        ),
        Widget::Label(w) => texto(w.x, w.y, &w.font, &w.align, w.text.clone()),
        Widget::Bar(w) => [w.x, w.y, w.x + w.w + 1, w.y + w.h + 1],
        Widget::Arc(w) => [w.x - w.r, w.y - w.r, w.x + w.r + 1, w.y + w.r + 1],
        Widget::Graph(w) => [w.x, w.y, w.x + w.w + 1, w.y + w.h + 1],
        Widget::Image(w) => [w.x, w.y, w.x + w.w, w.y + w.h],
        Widget::Rect(w) => [w.x, w.y, w.x + w.w, w.y + w.h],
    };
    [x0 - MARGEN, y0 - MARGEN, x1 + MARGEN, y1 + MARGEN]
}

/// Lo necesario para juzgar un frame de un perfil, widget por widget.
struct Paridad {
    layout: Layout,
    golden: Rgb,
    completo: Pixmap,
    widgets: Vec<Caso>,
    /// Píxeles que pinta algún widget.
    pintados: Vec<bool>,
}

struct Caso {
    id: String,
    area: [i32; 4],
    /// El frame de Rust sin este widget.
    base: Rgb,
    huella: Vec<bool>,
}

impl Paridad {
    fn new(name: &str) -> Self {
        let root = root();
        let anchor = Anchor::at(&root);
        let sample = sample();
        let mut layout = loader::load(anchor.profiles_dir().join(format!("{name}.json"))).unwrap();
        if layout.background.type_ == "video" {
            layout.background.type_ = "solid".into();
            layout.background.src = None;
        }
        let golden =
            image::open(root.join(format!("rust/tests/fixtures/frames-python/{name}.png")))
                .unwrap()
                .to_rgb8();
        let fonts = FontResolver::new(vec![]);
        let mut renderer = Renderer::new(layout.clone(), FontResolver::new(vec![]), &anchor);
        let completo = renderer.frame(&sample, &History::default(), 0.0);
        assert_eq!((completo.width(), completo.height()), golden.dimensions());
        assert_eq!(renderer.scale, 1.0, "{name}: las cajas suponen escala 1");
        let entero = rgb(&completo);

        // Los frames "sin un widget" se componen a mano sobre el fondo, dibujando sólo los
        // vecinos que tocan su caja: rehacer el frame entero por widget tarda minutos.
        let mut vacio = layout.clone();
        vacio.widgets.clear();
        renderer.set_layout(vacio);
        let fondo = renderer.frame(&sample, &History::default(), 0.0);
        let areas: Vec<_> = layout
            .widgets
            .iter()
            .map(|w| caja(w, &layout, &fonts, &sample))
            .collect();
        let assets = anchor.assets_dir();
        let history = History::default();
        let mut raster = TextRasterizer::default();
        let mut componer = |dibujar: &dyn Fn(usize) -> bool| {
            let mut img = fondo.clone();
            let mut ctx = DrawCtx {
                fonts: &fonts,
                layout: &layout,
                scale: 1.0,
                assets_dir: &assets,
                history: &history,
                raster: &mut raster,
            };
            for (j, w) in layout.widgets.iter().enumerate() {
                if dibujar(j) {
                    let metric = match w {
                        Widget::Text(w) => Some(&w.metric),
                        Widget::Bar(w) => Some(&w.metric),
                        Widget::Arc(w) => Some(&w.metric),
                        Widget::Graph(w) => Some(&w.metric),
                        _ => None,
                    };
                    widgets::draw(&mut img, w, metric.and_then(|m| sample.get(m)), &mut ctx);
                }
            }
            img
        };
        assert!(
            componer(&|_| true).data() == completo.data(),
            "{name}: la composición del test no coincide con la del renderer"
        );

        let mut pintados = vec![false; (golden.width() * golden.height()) as usize];
        let widgets = (0..layout.widgets.len())
            .map(|i| {
                let area = areas[i];
                let toca = |j: usize| {
                    let o = areas[j];
                    j != i && o[0] < area[2] && area[0] < o[2] && o[1] < area[3] && area[1] < o[3]
                };
                let base = recorte(&componer(&toca), area);
                let huella = huella(&entero, &base, area);
                pintados.iter_mut().zip(&huella).for_each(|(a, b)| *a |= b);
                Caso {
                    id: layout.widgets[i].id().to_string(),
                    area,
                    base,
                    huella,
                }
            })
            .collect();
        Self {
            layout,
            golden,
            completo,
            widgets,
            pintados,
        }
    }

    /// La tinta de Python y la de `frame` para un widget, si no coinciden.
    fn falla(&self, w: &Caso, frame: &Rgb) -> Option<(String, Option<Ink>, Option<Ink>)> {
        let ajeno = |x: i32, y: i32| {
            let i = (y * self.golden.width() as i32 + x) as usize;
            self.pintados[i] && !w.huella[i]
        };
        let py = ink(&self.golden, &w.base, w.area, ajeno);
        let rs = ink(frame, &w.base, w.area, ajeno);
        let igual = match (py, rs) {
            (Some((n, a)), Some((m, b))) => {
                a.iter().zip(b).all(|(p, q)| (p - q).abs() <= BORDE)
                    && n.abs_diff(m) as f64 <= 0.25 * n as f64
            }
            (None, None) => true,
            _ => false,
        };
        (!igual).then(|| (w.id.clone(), py, rs))
    }

    fn fallas(&self, frame: &Pixmap) -> Vec<(String, Option<Ink>, Option<Ink>)> {
        let frame = rgb(frame);
        self.widgets
            .iter()
            .filter_map(|w| self.falla(w, &frame))
            .collect()
    }

    fn medias(&self, frame: &Pixmap) -> [f64; 3] {
        let mut sums = [0_u64; 3];
        for (a, b) in rgb(frame).pixels().zip(self.golden.pixels()) {
            for c in 0..3 {
                sums[c] += a[c].abs_diff(b[c]) as u64;
            }
        }
        sums.map(|s| s as f64 / (frame.width() * frame.height()) as f64)
    }
}

#[test]
fn generar_frames_de_paridad() {
    let out = root().join("rust/target/frames-rust");
    std::fs::create_dir_all(&out).unwrap();
    let resolver = FontResolver::new(vec![]);
    for name in PERFILES {
        let p = Paridad::new(name);
        // Los frames de Python se dibujaron con las fuentes de esta PC (Franklin Gothic
        // Cond viene con Office). Sin ellas el fallback cambia cada glifo y comparar
        // píxeles no dice nada: pasa en el runner de CI.
        let faltan: Vec<&str> = p
            .layout
            .fonts
            .values()
            .map(|f| f.family.as_str())
            .filter(|f| !resolver.is_available(f))
            .collect();
        if !faltan.is_empty() {
            eprintln!("{name}: se saltea la paridad de píxeles, faltan fuentes {faltan:?}");
            continue;
        }
        // El PNG se guarda sin rotación, como --save en Python.
        p.completo
            .save_png(out.join(format!("{name}.png")))
            .unwrap();
        let means = p.medias(&p.completo);
        assert!(
            means.iter().all(|m| *m <= 15.0),
            "{name}: diferencia media por canal {means:?}"
        );
        let fallas = p.fallas(&p.completo);
        assert!(fallas.is_empty(), "{name}: (id, python, rust) {fallas:?}");
    }
}

#[test]
fn el_control_de_paridad_rechaza_frames_con_widgets_de_menos() {
    let anchor = Anchor::at(&root());
    let sample = sample();
    for name in PERFILES {
        let p = Paridad::new(name);
        let mut renderer = Renderer::new(p.layout.clone(), FontResolver::new(vec![]), &anchor);
        let mut render_sin = |quitar: fn(&Widget) -> bool| {
            let mut layout = p.layout.clone();
            layout.widgets.retain(|w| !quitar(w));
            renderer.set_layout(layout);
            renderer.frame(&sample, &History::default(), 0.0)
        };

        // Sólo el fondo: la media por canal lo aprueba, las cajas no.
        let vacio = render_sin(|_| true);
        let detectados = p.fallas(&vacio).len();
        assert!(
            detectados > p.layout.widgets.len() / 2,
            "{name}: el frame sin widgets sólo falla en {detectados}"
        );

        // Falta una clase entera de widgets: se señala cada una de las barras.
        let sin_barras = render_sin(|w| matches!(w, Widget::Bar(_)));
        let detectados: HashSet<String> = p.fallas(&sin_barras).into_iter().map(|f| f.0).collect();
        for w in &p.layout.widgets {
            if matches!(w, Widget::Bar(_)) {
                assert!(detectados.contains(w.id()), "{name}: no detecta {}", w.id());
            }
        }

        // Falta uno solo, cualquiera: `base` es justamente el render sin él.
        for w in &p.widgets {
            assert!(
                p.falla(w, &w.base).is_some(),
                "{name}: no detecta que falta {}",
                w.id
            );
        }
    }
}
