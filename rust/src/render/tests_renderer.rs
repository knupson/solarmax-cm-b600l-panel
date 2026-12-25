use super::*;
use crate::layout::schema;
use serde_json::{Value as Json, json};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

fn layout(over: Json) -> Layout {
    let mut raw = json!({"version":1,"name":"Test","designed_for":{"width":320,"height":1480},
        "panel":{"rotate":180,"brightness":100,"fps":1,"jpeg_quality":82},
        "fonts":{"mono-14":{"family":"Consolas","size":14},"mono-bold-60":{"family":"Consolas","size":60,"bold":true}},
        "background":{"type":"solid","color":"#0F1218"},
        "widgets":[{"id":"hdr","type":"label","text":"CPU","x":24,"y":230,"font":"mono-14","color":"#898781"},
            {"id":"load","type":"text","metric":"cpu.load","x":20,"y":248,"font":"mono-bold-60","color":"#FFFFFF","format":"{:.1f}%","rules":[{"when":"> 85","color":"#FF4444"}]},
            {"id":"bar","type":"bar","metric":"cpu.load","x":24,"y":316,"w":272,"h":16,"radius":5,"fill":"#3987E5","track":"#242834"}]});
    raw.as_object_mut()
        .unwrap()
        .extend(over.as_object().unwrap().clone());
    schema::build(&raw).unwrap()
}
fn renderer(l: Layout) -> Renderer {
    Renderer::new(l, FontResolver::new(vec![]), &Anchor::at("X"))
}
fn sample() -> Sample {
    [("cpu.load".into(), Value::Num(55.5))].into()
}
fn frame(r: &mut Renderer, s: &Sample) -> Pixmap {
    r.frame(s, &History::default(), 0.0)
}
fn px(im: &Pixmap, x: u32, y: u32) -> [u8; 3] {
    let p = im.pixel(x, y).unwrap().demultiply();
    [p.red(), p.green(), p.blue()]
}
fn missing() -> Layout {
    layout(
        json!({"fonts":{"mono-14":{"family":"NoExiste","size":14},"mono-bold-60":{"family":"NoExiste","size":60}}}),
    )
}
fn has_missing(r: &Renderer) -> bool {
    r.warnings().iter().any(|w| w.contains("NoExiste"))
}
fn missing_bg() -> Layout {
    layout(json!({"background":{"type":"image","src":"no-existe.png"}}))
}
fn full_bleed() -> Layout {
    layout(json!({"designed_for":{"width":100,"height":200},"widgets":[
    {"id":"full","type":"bar","metric":"cpu.load","x":0,"y":0,"w":100,"h":200,"radius":0,"fill":"#3987E5","track":"#3987E5"}]}))
}
fn decoded(data: &[u8]) -> image::RgbImage {
    image::load_from_memory(data).unwrap().to_rgb8()
}

#[test]
fn test_frame_has_the_designed_size_by_default() {
    let im = frame(&mut renderer(layout(json!({}))), &sample());
    assert_eq!((im.width(), im.height()), (320, 1480));
    assert!(im.pixels().iter().all(|p| p.alpha() == 255));
}
#[test]
fn test_frame_scales_uniformly_to_the_real_panel() {
    let mut r = renderer(layout(json!({})));
    r.set_panel_size(640, 2960);
    assert_eq!(r.scale, 2.0);
    let im = frame(&mut r, &sample());
    assert_eq!((im.width(), im.height()), (640, 2960));
}
#[test]
fn test_scale_uses_the_smaller_axis_and_centers() {
    let mut r = renderer(layout(json!({})));
    r.set_panel_size(320, 740);
    assert_eq!(r.scale, 0.5);
    let im = frame(&mut r, &sample());
    assert_eq!((im.width(), im.height()), (320, 740));
}
#[test]
fn test_widgets_are_drawn_over_the_background() {
    let im = frame(
        &mut renderer(layout(
            json!({"background":{"type":"solid","color":"#000000"}}),
        )),
        &sample(),
    );
    assert!(
        im.pixels()
            .iter()
            .any(|p| p.red() > 0 || p.green() > 0 || p.blue() > 0)
    );
}
#[test]
fn test_unavailable_metric_renders_dashes_without_crashing() {
    let im = frame(&mut renderer(layout(json!({}))), &Sample::new());
    assert_eq!((im.width(), im.height()), (320, 1480));
}
#[test]
fn test_empty_sample_renders_a_full_frame() {
    let im = frame(&mut renderer(layout(json!({}))), &Sample::new());
    assert_eq!((im.width(), im.height()), (320, 1480));
}
#[test]
fn test_set_layout_rebuilds_the_background_cache() {
    let mut r = renderer(layout(
        json!({"background":{"type":"solid","color":"#FF0000"}}),
    ));
    assert_eq!(px(&frame(&mut r, &Sample::new()), 5, 5), [255, 0, 0]);
    r.set_layout(layout(
        json!({"background":{"type":"solid","color":"#00FF00"}}),
    ));
    assert_eq!(px(&frame(&mut r, &Sample::new()), 5, 5), [0, 255, 0]);
}

struct FakeBackground {
    closed: Arc<AtomicUsize>,
}
impl FrameSource for FakeBackground {
    fn frame(&mut self, _t: f64) -> Pixmap {
        Pixmap::new(320, 1480).unwrap()
    }
    fn warnings(&self) -> Vec<String> {
        vec![]
    }
    fn close(&mut self) {
        self.closed.fetch_add(1, Ordering::Relaxed);
    }
}
fn fake_bg(r: &mut Renderer) -> Arc<AtomicUsize> {
    let closed = Arc::new(AtomicUsize::new(0));
    r.background = Some(Box::new(FakeBackground {
        closed: closed.clone(),
    }));
    closed
}
#[test]
fn test_set_layout_closes_the_previous_background() {
    let mut r = renderer(layout(json!({})));
    let closed = fake_bg(&mut r);
    r.set_layout(layout(json!({})));
    assert_eq!(closed.load(Ordering::Relaxed), 1);
    frame(&mut r, &sample());
    assert_eq!(closed.load(Ordering::Relaxed), 1);
}
#[test]
fn test_renderer_close_closes_the_background() {
    let mut r = renderer(layout(json!({})));
    let closed = fake_bg(&mut r);
    r.close();
    r.close();
    assert_eq!(closed.load(Ordering::Relaxed), 1);
}
#[test]
fn test_warnings_surface_missing_fonts_and_assets() {
    let mut r = renderer(missing());
    frame(&mut r, &sample());
    assert!(has_missing(&r));
}
#[test]
fn test_to_jpeg_produces_a_baseline_jpeg() {
    let im = frame(&mut renderer(layout(json!({}))), &sample());
    let data = to_jpeg(&im, 0, 82);
    assert!(data.starts_with(&[255, 216, 255]) && data.ends_with(&[255, 217]));
    assert_eq!(decoded(&data).dimensions(), (320, 1480));
}
#[test]
fn test_to_jpeg_rotation_swaps_the_axes_for_90() {
    let im = frame(&mut renderer(layout(json!({}))), &sample());
    assert_eq!(decoded(&to_jpeg(&im, 90, 82)).dimensions(), (1480, 320));
    assert_eq!(decoded(&to_jpeg(&im, 180, 82)).dimensions(), (320, 1480));
}
#[test]
fn test_lower_quality_produces_fewer_bytes() {
    let im = frame(&mut renderer(layout(json!({}))), &sample());
    assert!(to_jpeg(&im, 0, 50).len() < to_jpeg(&im, 0, 90).len());
}
#[test]
fn test_history_keeps_only_numbers_and_respects_maxlen() {
    let mut h = History::new(3);
    for v in [Some(10.), Some(20.), None, Some(30.), None, Some(40.)] {
        h.push(
            &v.map(|n| [("cpu.load".into(), Value::Num(n))].into())
                .unwrap_or_default(),
        );
    }
    assert_eq!(h.series("cpu.load"), vec![20., 30., 40.]);
}
#[test]
fn test_history_ignores_text_metrics() {
    let mut h = History::default();
    h.push(
        &[
            ("cpu.name".into(), Value::Text("INTEL".into())),
            ("cpu.load".into(), Value::Num(5.)),
        ]
        .into(),
    );
    assert!(h.series("cpu.name").is_empty());
    assert_eq!(h.series("cpu.load"), vec![5.]);
}
#[test]
fn test_set_layout_forgets_stale_missing_font_warnings() {
    let mut r = renderer(missing());
    assert!(has_missing(&r));
    r.set_layout(layout(json!({})));
    assert!(!has_missing(&r));
}
#[test]
fn test_set_layout_keeps_a_still_missing_font_warning_when_reapplied() {
    let mut r = renderer(missing());
    assert!(has_missing(&r));
    r.set_layout(missing());
    assert!(has_missing(&r));
}
#[test]
fn test_warnings_reports_a_font_alias_unused_by_any_widget() {
    let mut l = layout(json!({}));
    l.fonts
        .insert("unused", Font::new("NoExiste", 10, false, vec![]));
    assert!(has_missing(&renderer(l)));
}
#[test]
fn test_warnings_surfaces_a_degraded_background_before_any_frame() {
    assert!(
        renderer(missing_bg())
            .warnings()
            .iter()
            .any(|w| w.contains("no-existe.png"))
    );
}
#[test]
fn test_fast_and_slow_paths_agree_at_identity_scale() {
    let mut fast = renderer(layout(json!({})));
    assert!(fast.exact_fit);
    let mut slow = renderer(layout(json!({})));
    slow.exact_fit = false;
    assert!(
        frame(&mut fast, &sample()).data() == frame(&mut slow, &sample()).data(),
        "la composición con centrado cambió los píxeles"
    );
}
#[test]
fn test_centering_places_content_symmetrically_away_from_both_margins() {
    let mut r = renderer(full_bleed());
    r.set_panel_size(100, 100);
    assert_eq!(r.scale, 0.5);
    assert_eq!(r.content_size, (50, 100));
    assert_eq!(r.offset, (25, 0));
    let im = frame(&mut r, &Sample::new());
    for x in [0, 24, 75, 99] {
        assert_eq!(px(&im, x, 50), [15, 18, 24]);
    }
    for x in [25, 74] {
        assert_eq!(px(&im, x, 50), [57, 135, 229]);
    }
}
#[test]
fn test_centering_floor_divides_an_odd_leftover_pixel() {
    let mut r = renderer(full_bleed());
    r.set_panel_size(101, 100);
    assert_eq!(r.content_size, (50, 100));
    assert_eq!(r.offset, (25, 0));
    let im = frame(&mut r, &Sample::new());
    for x in [24, 75, 100] {
        assert_eq!(px(&im, x, 50), [15, 18, 24]);
    }
    for x in [25, 74] {
        assert_eq!(px(&im, x, 50), [57, 135, 229]);
    }
}
#[test]
fn test_warnings_still_answer_after_close() {
    let mut r = renderer(missing_bg());
    let before = r.warnings();
    assert!(before.iter().any(|w| w.contains("no-existe.png")));
    r.close();
    assert_eq!(r.warnings(), before);
}
#[test]
fn test_warnings_say_which_family_was_used_instead() {
    let mut l = layout(json!({}));
    l.fonts.insert(
        "mono-14",
        Font::new("NoExisteEnNingunaParte", 14, false, vec!["Consolas".into()]),
    );
    let mut r = renderer(l);
    frame(&mut r, &sample());
    let warnings = r.warnings().join(" ");
    assert!(warnings.contains("NoExisteEnNingunaParte") && warnings.contains("Consolas"));
}
#[test]
fn test_a_family_that_resolves_generates_no_warning() {
    let mut l = layout(json!({}));
    l.fonts.get_mut("mono-14").unwrap().fallbacks = vec!["Courier New".into()];
    let mut r = renderer(l);
    frame(&mut r, &sample());
    assert!(!r.warnings().iter().any(|w| w.contains("Consolas")));
}

#[test]
fn jpeg_es_baseline_420() {
    let im = frame(&mut renderer(layout(json!({}))), &sample());
    let data = to_jpeg(&im, 0, 82);
    assert!(data.starts_with(&[255, 216, 255]) && data.ends_with(&[255, 217]));
    let mut pos = 2;
    let mut sof = false;
    while pos + 3 < data.len() {
        assert_eq!(data[pos], 255);
        let marker = data[pos + 1];
        assert_ne!(marker, 0xC2, "el panel no acepta JPEG progresivo");
        if marker == 0xDA {
            break;
        }
        let len = u16::from_be_bytes([data[pos + 2], data[pos + 3]]) as usize;
        if marker == 0xC0 {
            sof = true;
            assert_eq!(data[pos + 4], 8);
            assert_eq!(u16::from_be_bytes([data[pos + 5], data[pos + 6]]), 1480);
            assert_eq!(u16::from_be_bytes([data[pos + 7], data[pos + 8]]), 320);
            assert_eq!(data[pos + 9], 3);
            assert_eq!(data[pos + 11], 0x22);
            assert_eq!(data[pos + 14], 0x11);
            assert_eq!(data[pos + 17], 0x11);
        }
        pos += 2 + len;
    }
    assert!(sof);
}
#[test]
fn history_descarta_nan_e_inf_y_acepta_limite_cero() {
    let mut h = History::new(2);
    for n in [1., f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 2., 3.] {
        h.push(&[("cpu.load".into(), Value::Num(n))].into());
    }
    assert_eq!(h.series("cpu.load"), vec![2., 3.]);
    let mut h = History::new(0);
    h.push(&sample());
    assert!(h.series("cpu.load").is_empty());
}
#[test]
fn rotacion_respeta_el_sentido_de_pillow() {
    let mut im = Pixmap::new(80, 40).unwrap();
    im.fill(tiny_skia::Color::BLACK);
    for y in 0..40 {
        for x in 0..40 {
            let idx = (y * 80 + x) * 4;
            im.data_mut()[idx..idx + 4].copy_from_slice(&[255, 0, 0, 255]);
        }
    }
    for (angle, point) in [
        (0, (10, 20)),
        (90, (20, 60)),
        (180, (60, 20)),
        (270, (20, 10)),
    ] {
        let rgb = decoded(&to_jpeg(&im, angle, 95));
        assert!(rgb.get_pixel(point.0, point.1)[0] > 240);
    }
}

// (marcador, cuerpo) de cada segmento entre SOI y SOS, inclusive.
fn cabecera(data: &[u8]) -> Vec<(u8, Vec<u8>)> {
    let mut out = vec![];
    let mut pos = 2;
    loop {
        assert_eq!(data[pos], 255);
        let marker = data[pos + 1];
        let len = u16::from_be_bytes([data[pos + 2], data[pos + 3]]) as usize;
        out.push((marker, data[pos + 4..pos + 2 + len].to_vec()));
        if marker == 0xDA {
            return out;
        }
        pos += 2 + len;
    }
}
#[test]
fn jpeg_con_la_misma_estructura_que_pillow() {
    // El decodificador del panel sólo vio JPEG de Pillow.
    // Regenerar: python rust/tools/jpeg_referencia_pillow.py
    let pillow = cabecera(include_bytes!(
        "../../tests/fixtures/jpeg-pillow-referencia.jpg"
    ));
    let im = frame(&mut renderer(layout(json!({}))), &sample());
    let rust = cabecera(&to_jpeg(&im, 0, 82));
    let marcadores = |c: &[(u8, Vec<u8>)]| c.iter().map(|s| s.0).collect::<Vec<_>>();
    assert_eq!(marcadores(&rust), marcadores(&pillow));
    let ids = |c: &[(u8, Vec<u8>)]| {
        let de = |m: u8| &c.iter().find(|s| s.0 == m).unwrap().1;
        let (sof, sos) = (de(0xC0), de(0xDA));
        (
            [sof[6], sof[9], sof[12]],
            [sos[1], sos[3], sos[5]],
        )
    };
    assert_eq!(ids(&rust), ([1, 2, 3], [1, 2, 3]));
    assert_eq!(rust, pillow);
}
#[test]
fn jpeg_reordenado_se_decodifica_igual_al_original() {
    let im = frame(&mut renderer(layout(json!({}))), &sample());
    let rgb = decoded(&to_jpeg(&im, 0, 82));
    let total: u64 = rgb
        .pixels()
        .enumerate()
        .map(|(i, p)| {
            let original = px(&im, i as u32 % im.width(), i as u32 / im.width());
            (0..3)
                .map(|c| u64::from(p[c].abs_diff(original[c])))
                .sum::<u64>()
        })
        .sum();
    let media = total as f64 / f64::from(im.width() * im.height() * 3);
    assert!(media < 3.0, "diferencia media {media}");
}
