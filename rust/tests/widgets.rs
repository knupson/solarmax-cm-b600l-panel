mod support;

use serde_json::{Value as Json, json};
use std::sync::OnceLock;
use tiny_skia::Pixmap;
use vmaxpanel::{
    layout::{model::*, schema},
    metrics::Value,
    render::{
        fonts::FontResolver,
        renderer::History,
        widgets::{self, DrawCtx, TextRasterizer},
    },
};

fn widget(kind: &str, extra: Json) -> Widget {
    let mut raw = match kind {
        "text" => {
            json!({"type":"text","id":"w","x":10,"y":10,"metric":"cpu.load","font":"m","format":"{:.1f}%"})
        }
        "label" => {
            json!({"type":"label","id":"l","x":5,"y":5,"text":"CPU","font":"m","color":"#898781"})
        }
        "bar" => json!({"type":"bar","id":"b","x":10,"y":10,"metric":"cpu.load","w":100,"h":16}),
        "arc" => {
            json!({"type":"arc","id":"a","x":100,"y":100,"metric":"cpu.load","r":40,"thickness":8})
        }
        "graph" => {
            json!({"type":"graph","id":"g","x":10,"y":10,"metric":"cpu.load","w":200,"h":60,"samples":10,"track":""})
        }
        "image" => json!({"type":"image","id":"i","x":4,"y":4,"src":"logo.png","w":16,"h":16}),
        "rect" => json!({"type":"rect","id":"r","x":10,"y":20,"w":100,"h":1,"fill":"#FFFFFF"}),
        _ => unreachable!(),
    };
    raw.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    serde_json::from_value(raw).unwrap()
}

fn paint(
    w: Widget,
    value: Option<f64>,
    scale: f64,
    series: &[f64],
    assets: &std::path::Path,
) -> Pixmap {
    static FONTS: OnceLock<FontResolver> = OnceLock::new();
    let layout = schema::build(
        &json!({"version":1,"name":"t","designed_for":{"width":320,"height":1480},
        "panel":{},"background":{"type":"solid","color":"#000000"},
        "fonts":{"m":{"family":"Consolas","size":20}},"widgets":[]}),
    )
    .unwrap();
    let mut image = Pixmap::new(640, 400).unwrap();
    image.fill(tiny_skia::Color::BLACK);
    let mut history = History::new(320);
    let metric = match &w {
        Widget::Graph(g) => g.metric.as_str(),
        _ => "cpu.load",
    };
    for n in series {
        history.push(&[(metric.to_string(), Value::Num(*n))].into());
    }
    let mut raster = TextRasterizer::default();
    let mut ctx = DrawCtx {
        fonts: FONTS.get_or_init(|| FontResolver::new(vec![])),
        layout: &layout,
        scale,
        assets_dir: assets,
        history: &history,
        raster: &mut raster,
    };
    widgets::draw(&mut image, &w, value.map(Value::Num).as_ref(), &mut ctx);
    image
}
fn render(kind: &str, extra: Json, value: Option<f64>) -> Pixmap {
    paint(
        widget(kind, extra),
        value,
        1.0,
        &[],
        std::path::Path::new("."),
    )
}
fn px(im: &Pixmap, x: u32, y: u32) -> [u8; 3] {
    let p = im.pixel(x, y).unwrap().demultiply();
    [p.red(), p.green(), p.blue()]
}
fn bbox(im: &Pixmap) -> Option<(u32, u32, u32, u32)> {
    let mut out: Option<(u32, u32, u32, u32)> = None;
    for y in 0..im.height() {
        for x in 0..im.width() {
            if px(im, x, y) != [0, 0, 0] {
                out = Some(match out {
                    None => (x, y, x + 1, y + 1),
                    Some((a, b, c, d)) => (a.min(x), b.min(y), c.max(x + 1), d.max(y + 1)),
                });
            }
        }
    }
    out
}
const BLUE: [u8; 3] = [57, 135, 229];
const WHITE: [u8; 3] = [255, 255, 255];
fn filled(im: &Pixmap) -> usize {
    (0..im.width()).filter(|x| px(im, *x, 18) == BLUE).count()
}
fn middle_line(series: &[f64]) {
    let im = paint(
        widget("graph", json!({})),
        Some(50.0),
        1.0,
        series,
        std::path::Path::new("."),
    );
    let rows: Vec<_> = (10..71).filter(|y| px(&im, 110, *y) == BLUE).collect();
    assert!(!rows.is_empty());
    let mean = rows.iter().sum::<u32>() as f64 / rows.len() as f64;
    assert!((38.0..=42.0).contains(&mean));
}

#[test]
fn test_draw_text_puts_ink_on_the_canvas() {
    assert!(bbox(&render("text", json!({}), Some(55.5))).is_some());
}
#[test]
fn test_align_shifts_the_text_left() {
    let left = render("text", json!({"x":160,"align":"left"}), Some(55.5));
    let right = render("text", json!({"x":160,"align":"right"}), Some(55.5));
    assert!(bbox(&right).unwrap().0 < bbox(&left).unwrap().0);
}
#[test]
fn test_draw_label_needs_no_metric() {
    assert!(bbox(&render("label", json!({}), None)).is_some());
}
#[test]
fn test_bar_fill_grows_with_the_value() {
    assert!(
        filled(&render("bar", json!({"w":272,"radius":5}), Some(25.0)))
            < filled(&render("bar", json!({"w":272,"radius":5}), Some(75.0)))
    );
}
#[test]
fn test_bar_with_unavailable_draws_only_the_track() {
    let im = render("bar", json!({}), None);
    assert_eq!(filled(&im), 0);
    assert!(bbox(&im).is_some());
}
#[test]
fn test_bar_clamps_out_of_range_values() {
    let im = render("bar", json!({}), Some(500.0));
    assert_eq!(px(&im, 109, 18), BLUE);
    assert_eq!(px(&im, 200, 18), [0; 3]);
}
#[test]
fn test_bar_uses_metric_range_when_min_max_absent() {
    let im = render("bar", json!({"x":0,"metric":"cpu.vcore"}), Some(1.0));
    assert_eq!(px(&im, 40, 18), BLUE);
    assert_ne!(px(&im, 80, 18), BLUE);
}
#[test]
fn test_arc_draws_something() {
    assert!(bbox(&render("arc", json!({}), Some(50.0))).is_some());
}

#[test]
fn geometria_del_arco_respeta_inicio_barrido_radio_y_espesor() {
    let im = render("arc", json!({"start_angle":0,"sweep":180}), Some(50.0));
    assert_eq!(px(&im, 128, 128), BLUE);
    assert_eq!(px(&im, 72, 128), [36, 40, 52]);
    assert_eq!(px(&im, 100, 60), [0; 3]);
    assert_eq!(px(&im, 120, 120), [0; 3]);
    assert_eq!(bbox(&im), Some((60, 100, 141, 141)));
}

#[test]
fn geometria_de_barra_preserva_caja_inclusiva_y_umbral_de_relleno() {
    let im = render("bar", json!({"w":100,"radius":0}), Some(50.0));
    assert_eq!(bbox(&im), Some((10, 10, 111, 27)));
    assert_eq!(px(&im, 60, 18), BLUE);
    assert_eq!(px(&im, 61, 18), [36, 40, 52]);
    assert_eq!(filled(&render("bar", json!({}), Some(2.0))), 0);
    assert_eq!(filled(&render("bar", json!({}), Some(3.0))), 4);
}
#[test]
fn test_graph_uses_history() {
    assert!(
        bbox(&paint(
            widget("graph", json!({})),
            Some(50.0),
            1.0,
            &[10., 30., 90., 20., 60.],
            std::path::Path::new(".")
        ))
        .is_some()
    );
}
#[test]
fn test_graph_without_history_falls_back_to_the_current_value() {
    middle_line(&[]);
}
#[test]
fn test_graph_with_a_single_sample_draws_a_flat_line() {
    middle_line(&[50.0]);
}
#[test]
fn test_graph_with_empty_history_does_not_crash() {
    assert!(bbox(&render("graph", json!({}), None)).is_none());
}
#[test]
fn test_image_widget_is_skipped_when_the_asset_is_missing() {
    let tmp = support::TempDir::new();
    assert!(
        bbox(&paint(
            widget("image", json!({"src":"no-existe.png"})),
            None,
            1.,
            &[],
            tmp.path()
        ))
        .is_none()
    );
}
#[test]
fn test_image_widget_draws_an_existing_asset() {
    let tmp = support::TempDir::new();
    image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255]))
        .save(tmp.path().join("logo.png"))
        .unwrap();
    let im = paint(widget("image", json!({})), None, 1., &[], tmp.path());
    assert_eq!(bbox(&im), Some((4, 4, 20, 20)));
    assert_eq!(px(&im, 10, 10), [255, 0, 0]);
}
#[test]
fn test_scale_moves_and_grows_a_bar() {
    let im = paint(
        widget("bar", json!({})),
        Some(100.),
        2.,
        &[],
        std::path::Path::new("."),
    );
    assert_eq!(px(&im, 150, 36), BLUE);
}
#[test]
fn test_bar_never_fills_for_a_non_finite_value() {
    for n in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(filled(&render("bar", json!({}), Some(n))), 0);
    }
}
#[test]
fn test_bar_on_an_unbounded_metric_stays_empty_without_an_explicit_max() {
    let im = render("bar", json!({"metric":"net.down"}), Some(5_000_000.));
    assert_eq!(filled(&im), 0);
    assert!(bbox(&im).is_some());
}
#[test]
fn test_bar_on_an_unbounded_metric_fills_once_the_widget_sets_a_max() {
    assert_eq!(
        px(
            &render(
                "bar",
                json!({"metric":"net.down","max":10_000_000.}),
                Some(5_000_000.)
            ),
            40,
            18
        ),
        BLUE
    );
}
#[test]
fn test_graph_on_an_unbounded_metric_without_a_max_does_not_crash() {
    let im = paint(
        widget("graph", json!({"metric":"net.down"})),
        Some(500.),
        1.,
        &[100., 200., 300.],
        std::path::Path::new("."),
    );
    assert!(bbox(&im).is_none());
}
#[test]
fn test_bar_with_negative_dimensions_does_not_crash() {
    render("bar", json!({"w":-50,"h":-10,"radius":-5}), Some(50.));
}
#[test]
fn test_arc_with_negative_radius_does_not_crash() {
    render("arc", json!({"r":-40}), Some(50.));
}
#[test]
fn test_graph_with_negative_dimensions_does_not_crash() {
    paint(
        widget("graph", json!({"w":-200,"h":-60})),
        Some(50.),
        1.,
        &[10., 30., 90.],
        std::path::Path::new("."),
    );
}
#[test]
fn test_rect_fill_paints_exactly_w_by_h_pixels() {
    let im = render("rect", json!({}), None);
    assert_eq!(bbox(&im), Some((10, 20, 110, 21)));
    assert_eq!(px(&im, 10, 20), WHITE);
    assert_eq!(px(&im, 109, 20), WHITE);
}
#[test]
fn test_rect_stroke_only_leaves_the_interior_untouched() {
    let im = render(
        "rect",
        json!({"w":50,"h":40,"fill":null,"stroke":"#FFFFFF"}),
        None,
    );
    assert_eq!(px(&im, 10, 20), WHITE);
    assert_eq!(px(&im, 59, 59), WHITE);
    assert_eq!(px(&im, 35, 40), [0; 3]);
}
#[test]
fn test_rect_draws_fill_and_stroke_together() {
    let im = render(
        "rect",
        json!({"w":50,"h":40,"fill":"#3987E5","stroke":"#FFFFFF"}),
        None,
    );
    assert_eq!(px(&im, 10, 20), WHITE);
    assert_eq!(px(&im, 35, 40), BLUE);
}
#[test]
fn test_rect_stroke_width_thickens_the_border_inward() {
    let im = render(
        "rect",
        json!({"w":50,"h":40,"fill":"#3987E5","stroke":"#FFFFFF","stroke_width":3}),
        None,
    );
    assert_eq!(px(&im, 12, 22), WHITE);
    assert_eq!(px(&im, 13, 23), BLUE);
}
#[test]
fn test_rect_scales_with_the_context() {
    let im = paint(
        widget("rect", json!({})),
        None,
        2.,
        &[],
        std::path::Path::new("."),
    );
    assert_eq!(bbox(&im), Some((20, 40, 220, 42)));
}
#[test]
fn test_rect_hairline_survives_a_downscale() {
    assert!(
        bbox(&paint(
            widget("rect", json!({})),
            None,
            0.5,
            &[],
            std::path::Path::new(".")
        ))
        .is_some()
    );
}
#[test]
fn test_rect_with_negative_dimensions_does_not_crash() {
    assert!(bbox(&render("rect", json!({"w":-50,"h":-10}), None)).is_none());
}
#[test]
fn test_rect_radius_larger_than_the_box_does_not_crash() {
    assert!(bbox(&render("rect", json!({"w":20,"h":4,"radius":50}), None)).is_some());
}
#[test]
fn test_rect_without_fill_or_stroke_draws_nothing() {
    assert!(bbox(&render("rect", json!({"fill":null}), None)).is_none());
}

#[test]
fn texto_se_dibuja_aunque_el_archivo_de_fuente_se_borre_despues_de_resolver() {
    let tmp = support::TempDir::new();
    let copia = tmp.path().join("copia.ttf");
    let consolas = FontResolver::default().index()["consolas"]["regular"]
        .path
        .clone();
    std::fs::copy(consolas, &copia).unwrap();
    let fonts = FontResolver::new(vec![tmp.path().to_path_buf()]);
    let layout = schema::build(
        &json!({"version":1,"name":"t","designed_for":{"width":320,"height":1480},
        "panel":{},"background":{"type":"solid","color":"#000000"},
        "fonts":{"m":{"family":"Consolas","size":20}},"widgets":[]}),
    )
    .unwrap();
    assert_eq!(fonts.resolve(layout.font_for("m"), 1.0).cara.path, copia);
    std::fs::remove_file(&copia).unwrap();

    let mut image = Pixmap::new(320, 100).unwrap();
    image.fill(tiny_skia::Color::BLACK);
    let history = History::new(1);
    let mut raster = TextRasterizer::default();
    let mut ctx = DrawCtx {
        fonts: &fonts,
        layout: &layout,
        scale: 1.0,
        assets_dir: tmp.path(),
        history: &history,
        raster: &mut raster,
    };
    widgets::draw(&mut image, &widget("label", json!({})), None, &mut ctx);
    assert!(bbox(&image).is_some());
}

#[test]
fn test_image_resize_premultiplies_alpha_like_pillow() {
    // Fila 16 de Pillow: 8x8, mitad roja opaca y mitad verde transparente, a 32x32
    // con LANCZOS y pegado sobre negro. El verde nunca aparece.
    const ROJO: [u8; 32] = [
        255, 255, 255, 255, 255, 255, 255, 251, 247, 250, 255, 255, 255, 255, 232, 166, 89, 23, 0,
        0, 0, 0, 5, 8, 4, 0, 0, 0, 0, 0, 0, 0,
    ];
    let tmp = support::TempDir::new();
    image::RgbaImage::from_fn(8, 8, |x, _| {
        image::Rgba(if x < 4 {
            [255, 0, 0, 255]
        } else {
            [0, 255, 0, 0]
        })
    })
    .save(tmp.path().join("logo.png"))
    .unwrap();
    let im = paint(
        widget("image", json!({"x":0,"y":0,"w":32,"h":32})),
        None,
        1.,
        &[],
        tmp.path(),
    );
    for (x, rojo) in ROJO.iter().enumerate() {
        let p = px(&im, x as u32, 16);
        assert!(
            p[0].abs_diff(*rojo) <= 2 && p[1] <= 2 && p[2] == 0,
            "x={x}: {p:?}, Pillow da ({rojo}, 0, 0)"
        );
    }
}

#[test]
fn imagen_mayor_que_cuatro_paneles_no_se_dibuja() {
    let tmp = support::TempDir::new();
    image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255]))
        .save(tmp.path().join("logo.png"))
        .unwrap();
    // El lienzo es de 640x400: 4000x4000 pasa de cuatro veces su área.
    for side in [4_000, 100_000, i32::MAX] {
        let im = paint(
            widget("image", json!({"w":side,"h":side})),
            None,
            1.,
            &[],
            tmp.path(),
        );
        assert!(bbox(&im).is_none(), "lado {side}");
    }
}

#[test]
fn arco_con_radio_enorme_termina_rapido() {
    let started = std::time::Instant::now();
    for extra in [
        json!({"r":1_000_000_000}),
        json!({"r":1_000_000_000,"thickness":i32::MAX}),
        json!({"r":i32::MAX,"sweep":359}),
    ] {
        render("arc", extra, Some(50.0));
    }
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
}

#[test]
fn imagen_en_tira_desmesurada_no_se_dibuja() {
    let tmp = support::TempDir::new();
    image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255]))
        .save(tmp.path().join("logo.png"))
        .unwrap();
    let im = paint(
        widget("image", json!({"w":1,"h":500_000})),
        None,
        1.,
        &[],
        tmp.path(),
    );
    assert!(bbox(&im).is_none());
}
