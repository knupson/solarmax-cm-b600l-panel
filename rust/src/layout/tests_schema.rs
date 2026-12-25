use serde_json::json;

use crate::layout::model::{self, Widget};
use crate::layout::schema::{self, safe_asset_path};

fn minimal_json() -> serde_json::Value {
    json!({
        "version": 1,
        "name": "Test",
        "designed_for": {"width": 320, "height": 1480},
        "panel": {"rotate": 180, "brightness": 100, "fps": 1, "jpeg_quality": 82},
        "fonts": {
            "mono-14": {"family": "Consolas", "size": 14},
            "mono-bold-60": {"family": "Consolas", "size": 60, "bold": true}
        },
        "background": {"type": "solid", "color": "#0F1218"},
        "widgets": [
            {"id": "hdr", "type": "label", "text": "CPU", "x": 24, "y": 230,
             "font": "mono-14", "color": "#898781"},
            {"id": "load", "type": "text", "metric": "cpu.load", "x": 20, "y": 248,
             "font": "mono-bold-60", "color": "#FFFFFF", "format": "{:.1f}%",
             "rules": [{"when": "> 85", "color": "#FF4444"}]},
            {"id": "bar", "type": "bar", "metric": "cpu.load", "x": 24, "y": 316,
             "w": 272, "h": 16, "radius": 5, "fill": "#3987E5", "track": "#242834"}
        ]
    })
}

fn with_widget(w: serde_json::Value) -> serde_json::Value {
    let mut raw = minimal_json();
    raw["widgets"] = json!([w]);
    raw
}

#[test]
fn test_minimal_layout_is_valid() {
    assert_eq!(schema::validate(&minimal_json()), Vec::<String>::new());
}

#[test]
fn test_build_returns_typed_model() {
    let lay = schema::build(&minimal_json()).unwrap();
    assert_eq!(lay.designed_for, model::Size::new(320, 1480));
    assert_eq!(lay.panel.rotate, 180);
    assert!(lay.fonts["mono-bold-60"].bold);
    assert!(matches!(lay.widgets[0], Widget::Label(_)));
    assert!(matches!(lay.widgets[1], Widget::Text(_)));
    assert!(matches!(lay.widgets[2], Widget::Bar(_)));
    if let Widget::Text(ref tw) = lay.widgets[1] {
        assert_eq!(tw.rules[0], model::Rule::new(">", 85.0, "#FF4444"));
    } else {
        panic!("expected text widget");
    }
}

#[test]
fn test_future_version_is_rejected_clearly() {
    let mut raw = minimal_json();
    raw["version"] = json!(schema::SUPPORTED_VERSION + 1);
    let errs = schema::validate(&raw);
    assert!(errs.iter().any(|e| e.contains("version") && e.contains("supported")));
}

#[test]
fn test_unknown_metric_is_named_in_the_error() {
    let raw = with_widget(json!({
        "id": "w", "type": "text", "metric": "cpu.powr", "x": 0, "y": 0,
        "font": "mono-14", "color": "#FFFFFF", "format": "{:.0f}"
    }));
    let errs = schema::validate(&raw);
    assert!(errs.iter().any(|e| e.contains("cpu.powr")));
}

#[test]
fn test_unknown_font_alias_is_named() {
    let raw = with_widget(json!({
        "id": "w", "type": "label", "text": "x", "x": 0, "y": 0,
        "font": "no-existe", "color": "#FFFFFF"
    }));
    let errs = schema::validate(&raw);
    assert!(errs.iter().any(|e| e.contains("no-existe")));
}

#[test]
fn test_duplicate_widget_ids_are_rejected() {
    let mut raw = minimal_json();
    raw["widgets"][1]["id"] = json!("hdr");
    let errs = schema::validate(&raw);
    assert!(errs.iter().any(|e| e.contains("hdr") && e.contains("duplicate")));
}

#[test]
fn test_bad_colors_are_rejected() {
    let raw = with_widget(json!({
        "id": "w", "type": "label", "text": "x", "x": 0, "y": 0,
        "font": "mono-14", "color": "rojo"
    }));
    let errs = schema::validate(&raw);
    assert!(errs.iter().any(|e| e.contains("color")));
}

#[test]
fn test_conversiones_en_build_coinciden_con_python() {
    let mut raw = minimal_json();
    raw["fonts"]["mono-14"]["bold"] = json!(1);
    raw["background"] = json!({
        "type": "gradient",
        "stops": [{"at": 0.0, "color": "#000000"}, {"at": 1.0, "color": "#FFFFFF"}],
        "angle": "45"
    });
    let lay = schema::build(&raw).expect("build debe tener éxito");
    assert_eq!(lay.fonts["mono-14"].bold, true, "bold: 1 debe convertirse a true");
    assert_eq!(lay.background.angle, 45.0, "angle: '45' debe convertirse a 45.0");
}

#[test]
fn test_fallbacks_null_es_aceptado_como_en_python() {
    let mut raw = minimal_json();
    raw["fonts"]["mono-14"]["fallbacks"] = json!(null);
    let errs = schema::validate(&raw);
    assert_eq!(errs, Vec::<String>::new(), "fallbacks null debe ser aceptado");
    let lay = schema::build(&raw).expect("fallbacks null debe construir sin error");
    assert!(lay.fonts["mono-14"].fallbacks.is_empty());
}

#[test]
fn test_rules_no_lista_genera_errores_de_python() {
    // 1. "rules": "> 85"
    let raw1 = with_widget(json!({
        "id": "t", "type": "text", "metric": "cpu.load", "font": "mono-14",
        "color": "#FFFFFF", "format": "{}", "x": 0, "y": 0,
        "rules": "> 85"
    }));
    let errs1 = schema::validate(&raw1);
    assert!(
        errs1.iter().any(|e| e.contains("invalid rules[0].when '>'")),
        "rules como string debe dar error de reglas, errs: {errs1:?}"
    );

    // 2. "rules": {"when": "> 85"}
    let raw2 = with_widget(json!({
        "id": "t", "type": "text", "metric": "cpu.load", "font": "mono-14",
        "color": "#FFFFFF", "format": "{}", "x": 0, "y": 0,
        "rules": {"when": "> 85"}
    }));
    let errs2 = schema::validate(&raw2);
    assert!(
        errs2.iter().any(|e| e.contains("invalid rules[0].when 'when'")),
        "rules como objeto debe dar error de reglas, errs: {errs2:?}"
    );
}

#[test]
fn test_numeros_gigantes_no_provocan_panico() {
    let mut raw = minimal_json();
    let big_num: serde_json::Value = serde_json::from_str("10000000000000000000").unwrap();

    // 1. version gigante
    raw["version"] = big_num.clone();
    let errs = schema::validate(&raw);
    assert!(
        errs.iter().any(|e| e.contains("10000000000000000000")),
        "version gigante debe dar error de versión y no panic, errs: {errs:?}"
    );

    // 2. designed_for width / height
    let mut raw2 = minimal_json();
    raw2["designed_for"]["width"] = big_num.clone();
    raw2["designed_for"]["height"] = big_num.clone();
    let errs2 = schema::validate(&raw2);
    assert!(
        !errs2.iter().any(|e| e.contains("designed_for")),
        "designed_for positivo gigante no debe fallar: {errs2:?}"
    );

    // 3. panel brightness y jpeg_quality
    let mut raw3 = minimal_json();
    raw3["panel"]["brightness"] = big_num.clone();
    raw3["panel"]["jpeg_quality"] = big_num.clone();
    let errs3 = schema::validate(&raw3);
    assert!(
        errs3.iter().any(|e| e.contains("brightness")) && errs3.iter().any(|e| e.contains("jpeg_quality")),
        "panel out of range gigante debe dar error sin panic: {errs3:?}"
    );

    // 4. font size
    let mut raw4 = minimal_json();
    raw4["fonts"]["mono-14"]["size"] = big_num.clone();
    let errs4 = schema::validate(&raw4);
    assert!(
        !errs4.iter().any(|e| e.contains("size must be")),
        "font size positivo gigante no debe fallar: {errs4:?}"
    );

    // 5. rect stroke_width y graph samples
    let raw5 = with_widget(json!({
        "id": "r", "type": "rect", "x": 0, "y": 0, "w": 10, "h": 10, "fill": "#ffffff",
        "stroke": "#000000", "stroke_width": big_num.clone()
    }));
    let errs5 = schema::validate(&raw5);
    assert!(
        !errs5.iter().any(|e| e.contains("stroke_width")),
        "stroke_width gigante no debe fallar: {errs5:?}"
    );

    let raw6 = with_widget(json!({
        "id": "g", "type": "graph", "metric": "cpu.load", "x": 0, "y": 0, "w": 10, "h": 10,
        "samples": big_num.clone()
    }));
    let errs6 = schema::validate(&raw6);
    assert!(
        !errs6.iter().any(|e| e.contains("samples")),
        "samples gigante no debe fallar: {errs6:?}"
    );
}

#[test]
fn test_tipos_invalidos_y_valores_por_defecto() {
    // 1. metric: 5
    let raw1 = with_widget(json!({
        "id": "t", "type": "text", "metric": 5, "font": "mono-14", "color": "#FFFFFF", "format": "{}", "x": 0, "y": 0
    }));
    let errs1 = schema::validate(&raw1);
    assert!(
        errs1.iter().any(|e| e.contains("unknown metric 5")),
        "metric 5 debe fallar con 'unknown metric 5', pero dio: {errs1:?}"
    );

    // 2. humanize: null
    let raw2 = with_widget(json!({
        "id": "t", "type": "text", "metric": "cpu.load", "font": "mono-14", "x": 0, "y": 0,
        "humanize": null
    }));
    let errs2 = schema::validate(&raw2);
    assert!(
        errs2.iter().any(|e| e.contains("invalid humanize None")),
        "humanize: null debe fallar con 'invalid humanize None', pero dio: {errs2:?}"
    );

    // 3. fit: 5
    let mut raw3 = minimal_json();
    raw3["background"] = json!({"type": "image", "src": "bg.png", "fit": 5});
    let errs3 = schema::validate(&raw3);
    assert!(
        errs3.iter().any(|e| e.contains("background.fit: invalid 5")),
        "fit: 5 debe fallar con 'background.fit: invalid 5', pero dio: {errs3:?}"
    );

    // 4. procedural name: null
    let mut raw4 = minimal_json();
    raw4["background"] = json!({
        "type": "procedural", "name": null, "stops": [[0, "#000000"], [1, "#FFFFFF"]]
    });
    let errs4 = schema::validate(&raw4);
    assert!(
        errs4.iter().any(|e| e.contains("background.name: None is not a known generator")),
        "procedural name: null debe fallar, pero dio: {errs4:?}"
    );
}

#[test]
fn test_rotate_must_be_a_quarter_turn() {
    let mut raw = minimal_json();
    raw["panel"] = json!({"rotate": 45, "brightness": 100, "fps": 1, "jpeg_quality": 82});
    let errs = schema::validate(&raw);
    assert!(errs.iter().any(|e| e.contains("rotate")));
}

#[test]
fn test_validacion_panel_rotate_coincide_con_python() {
    let mut raw = minimal_json();
    for bad in [json!("180"), json!(45.5), json!(65716), json!(null)] {
        raw["panel"]["rotate"] = bad.clone();
        let errs = schema::validate(&raw);
        assert!(
            errs.iter().any(|e| e.contains("panel.rotate")),
            "Se esperaba error para rotate={bad:?}, pero pasó: {errs:?}"
        );
    }

    raw["panel"]["rotate"] = json!(180.0);
    let errs = schema::validate(&raw);
    assert_eq!(errs, Vec::<String>::new(), "180.0 debe ser válido");
    let lay = schema::build(&raw).expect("180.0 debe construir sin error");
    assert_eq!(lay.panel.rotate, 180, "180.0 debe construirse como 180");
}


#[test]
fn test_brightness_and_quality_ranges() {
    let mut raw = minimal_json();
    raw["panel"] = json!({"rotate": 0, "brightness": 400, "fps": 1, "jpeg_quality": 200});
    let errs = schema::validate(&raw);
    assert!(errs.iter().any(|e| e.contains("brightness")));
    assert!(errs.iter().any(|e| e.contains("jpeg_quality")));
}

#[test]
fn test_format_must_have_exactly_one_field() {
    let fmt = |f: &str| {
        schema::validate(&with_widget(json!({
            "id": "w", "type": "text", "metric": "cpu.load", "x": 0, "y": 0,
            "font": "mono-14", "color": "#FFFFFF", "format": f
        })))
    };

    assert_eq!(fmt("{:.1f}%"), Vec::<String>::new());
    assert!(fmt("no fields").iter().any(|e| e.contains("format")));
    assert!(fmt("{:.0f} {:.0f}").iter().any(|e| e.contains("format")));
    assert!(fmt("{load}").iter().any(|e| e.contains("format")));
    assert!(fmt("{0!r:>{1}}").iter().any(|e| e.contains("format")));
}

#[test]
fn test_formato_con_conversion_comportamiento_python() {
    let fmt = |f: &str| {
        schema::validate(&with_widget(json!({
            "id": "w", "type": "text", "metric": "cpu.load", "x": 0, "y": 0,
            "font": "mono-14", "color": "#FFFFFF", "format": f
        })))
    };
    // En Python schema._check_format usa Formatter().parse(), el cual acepta
    // especificadores de conversión de 1 caracter como {!x}, {!r}, {!s}, {!a}.
    // Por ende Python no lo rechaza en la validación del schema.
    assert_eq!(fmt("{!x}"), Vec::<String>::new());
    assert_eq!(fmt("{!r}"), Vec::<String>::new());
    assert_eq!(fmt("{!s}"), Vec::<String>::new());
}

#[test]
fn test_mensajes_de_error_usan_comillas_simples_como_python() {
    let mut raw = minimal_json();
    raw["panel"]["bad_key"] = json!(1);
    let errs = schema::validate(&raw);
    assert!(
        errs.contains(&"panel: unknown key 'bad_key'".to_string()),
        "Se esperaba 'bad_key' con comillas simples, pero dio: {errs:?}"
    );

    let mut raw_font = minimal_json();
    raw_font["fonts"]["mono-14"]["extra"] = json!(1);
    let errs = schema::validate(&raw_font);
    assert!(
        errs.contains(&"fonts.mono-14: unknown key 'extra'".to_string()),
        "Se esperaba 'extra' con comillas simples, pero dio: {errs:?}"
    );

    let mut raw_bg = minimal_json();
    raw_bg["background"]["extra"] = json!(1);
    let errs = schema::validate(&raw_bg);
    assert!(
        errs.contains(&"background: unknown key 'extra' for type='solid'".to_string()),
        "Se esperaba comillas simples en unknown key de background, pero dio: {errs:?}"
    );

    let mut raw_w = minimal_json();
    raw_w["widgets"][0]["extra"] = json!(1);
    let errs = schema::validate(&raw_w);
    assert!(
        errs.contains(&"widget 'hdr': unknown key 'extra'".to_string()),
        "Se esperaba 'extra' con comillas simples en widget, pero dio: {errs:?}"
    );

    let mut raw_font_alias = minimal_json();
    raw_font_alias["widgets"][0]["font"] = json!("no_existe");
    let errs = schema::validate(&raw_font_alias);
    assert!(
        errs.contains(&"widget 'hdr': unknown font alias 'no_existe'".to_string()),
        "Se esperaba 'no_existe' con comillas simples, pero dio: {errs:?}"
    );
}


#[test]
fn test_rule_operator_must_be_a_comparator() {
    let raw = with_widget(json!({
        "id": "w", "type": "text", "metric": "cpu.load", "x": 0, "y": 0,
        "font": "mono-14", "color": "#FFFFFF", "format": "{:.0f}",
        "rules": [{"when": "os.system('calc')", "color": "#FF0000"}]
    }));
    let errs = schema::validate(&raw);
    assert!(errs.iter().any(|e| e.contains("when")));
}

#[test]
fn test_asset_paths_cannot_escape_the_assets_dir() {
    assert_eq!(safe_asset_path("logos/mio.png").as_deref(), Some("logos/mio.png"));
    assert_eq!(safe_asset_path("sub/../ok.png").as_deref(), Some("ok.png"));
    for bad in &[
        "../../windows/system32/config/sam",
        "C:\\Windows\\win.ini",
        "/etc/passwd",
        "\\\\server\\share\\x.png",
        "..",
    ] {
        assert_eq!(safe_asset_path(bad), None, "{bad}");
    }
}

#[test]
fn test_asset_paths_cannot_reveal_a_drive_letter_via_normalization() {
    for bad in &[
        "a/../C:/Windows/win.ini",
        "x/..\\C:\\Windows\\win.ini",
        "a/b/../../C:/x.png",
    ] {
        assert_eq!(safe_asset_path(bad), None, "{bad}");
    }
}

#[test]
fn test_image_widget_with_escaping_src_is_rejected() {
    let raw = with_widget(json!({
        "id": "w", "type": "image", "src": "..\\..\\secreto.png",
        "x": 0, "y": 0, "w": 32, "h": 32
    }));
    let errs = schema::validate(&raw);
    assert!(errs.iter().any(|e| e.contains("src")));
}

#[test]
fn test_unknown_widget_key_is_rejected() {
    let raw = with_widget(json!({
        "id": "w", "type": "label", "text": "x", "x": 0, "y": 0,
        "font": "mono-14", "color": "#FFFFFF", "algin": "center"
    }));
    let errs = schema::validate(&raw);
    assert!(errs.iter().any(|e| e.contains("algin")));
}

#[test]
fn test_unknown_panel_key_is_rejected() {
    let mut raw = minimal_json();
    raw["panel"] = json!({
        "rotate": 0, "brightness": 100, "fps": 1, "jpeg_quality": 82,
        "birghtness": 50
    });
    let errs = schema::validate(&raw);
    assert!(errs.iter().any(|e| e.contains("birghtness")));
}

#[test]
fn test_unknown_widget_type_is_rejected() {
    let raw = with_widget(json!({"id": "w", "type": "hologram", "x": 0, "y": 0}));
    let errs = schema::validate(&raw);
    assert!(errs.iter().any(|e| e.contains("hologram")));
}

#[test]
fn test_missing_required_field_is_named() {
    let raw = with_widget(json!({
        "id": "w", "type": "bar", "metric": "cpu.load", "x": 0, "y": 0
    }));
    let errs = schema::validate(&raw);
    assert!(errs.iter().any(|e| e.contains("w")) && errs.iter().any(|e| e.contains("h")));
}

#[test]
fn test_background_types_are_checked() {
    let mut b1 = minimal_json();
    b1["background"] = json!({"type": "plasma"});
    assert!(!schema::validate(&b1).is_empty());

    let mut b2 = minimal_json();
    b2["background"] = json!({
        "type": "gradient",
        "stops": [{"at": 0.0, "color": "#000000"}, {"at": 1.0, "color": "#101418"}],
        "angle": 90
    });
    assert_eq!(schema::validate(&b2), Vec::<String>::new());

    let mut b3 = minimal_json();
    b3["background"] = json!({"type": "image", "src": "../fuera.png"});
    assert!(schema::validate(&b3).iter().any(|e| e.contains("src")));
}

#[test]
fn test_disk_metric_by_index_is_accepted() {
    let raw = with_widget(json!({
        "id": "w", "type": "text", "metric": "disk.temp.2", "x": 0, "y": 0,
        "font": "mono-14", "color": "#FFFFFF", "format": "{:.0f}"
    }));
    assert_eq!(schema::validate(&raw), Vec::<String>::new());
}

#[test]
fn test_errors_accumulate_instead_of_stopping_at_the_first() {
    let mut raw = minimal_json();
    raw["version"] = json!(99);
    raw["background"] = json!({"type": "plasma"});
    raw["widgets"] = json!([{"id": "w", "type": "hologram", "x": 0, "y": 0}]);
    assert!(schema::validate(&raw).len() >= 3);
}

#[test]
fn test_humanize_must_be_a_known_mode() {
    let check = |mode: &str| {
        schema::validate(&with_widget(json!({
            "id": "w", "type": "text", "metric": "net.down", "x": 0, "y": 0,
            "font": "mono-14", "color": "#FFFFFF", "format": "{}",
            "humanize": mode
        })))
    };

    assert_eq!(check("rate"), Vec::<String>::new());
    assert_eq!(check("bytes"), Vec::<String>::new());
    assert_eq!(check("none"), Vec::<String>::new());
    assert!(check("plasma").iter().any(|e| e.contains("humanize")));
}

#[test]
fn test_format_with_a_suffix_is_ignored_by_humanize_and_rejected() {
    let check = |fmt: &str| {
        schema::validate(&with_widget(json!({
            "id": "w", "type": "text", "metric": "net.down", "x": 0, "y": 0,
            "font": "mono-14", "color": "#FFFFFF", "format": fmt,
            "humanize": "rate"
        })))
    };

    assert_eq!(check("{}"), Vec::<String>::new());
    assert_eq!(check("{0}"), Vec::<String>::new());
    assert!(check("{} Mbps").iter().any(|e| e.contains("humanize") && e.contains("format")));
}

fn rect(changes: serde_json::Value) -> serde_json::Value {
    let mut r = json!({
        "id": "sep", "type": "rect", "x": 24, "y": 232, "w": 272, "h": 1,
        "fill": "#242834"
    });
    if let Some(obj) = changes.as_object() {
        for (k, v) in obj {
            r[k] = v.clone();
        }
    }
    with_widget(r)
}

#[test]
fn test_rect_widget_is_valid_without_metric_or_font() {
    assert_eq!(schema::validate(&rect(json!({}))), Vec::<String>::new());
}

#[test]
fn test_build_returns_a_rect_widget() {
    let lay = schema::build(&rect(json!({"stroke": "#FFFFFF", "stroke_width": 2, "radius": 4}))).unwrap();
    if let Widget::Rect(ref w) = lay.widgets[0] {
        assert_eq!((w.w, w.h, w.radius), (272, 1, 4));
        assert_eq!(
            (w.fill.as_deref(), w.stroke.as_deref(), w.stroke_width),
            (Some("#242834"), Some("#FFFFFF"), 2)
        );
    } else {
        panic!("expected rect widget");
    }
}

#[test]
fn test_rect_defaults_have_no_stroke() {
    let lay = schema::build(&rect(json!({}))).unwrap();
    if let Widget::Rect(ref w) = lay.widgets[0] {
        assert!(w.stroke.is_none());
        assert_eq!(w.radius, 0);
    } else {
        panic!("expected rect widget");
    }
}

#[test]
fn test_rect_requires_w_and_h() {
    let mut r = json!({
        "id": "sep", "type": "rect", "x": 24, "y": 232, "w": 272, "fill": "#242834"
    });
    r.as_object_mut().unwrap().remove("h");
    let errs = schema::validate(&with_widget(r));
    assert!(errs.iter().any(|e| e.contains("'h'")));
}

#[test]
fn test_rect_without_fill_or_stroke_is_rejected() {
    let mut r = json!({
        "id": "sep", "type": "rect", "x": 24, "y": 232, "w": 272, "h": 1
    });
    r.as_object_mut().unwrap().remove("fill");
    let errs = schema::validate(&with_widget(r));
    assert!(errs.iter().any(|e| e.contains("fill") && e.contains("stroke")));
}

#[test]
fn test_rect_rejects_an_invalid_stroke_color() {
    let errs = schema::validate(&rect(json!({"stroke": "rojo"})));
    assert!(errs.iter().any(|e| e.contains("invalid color")));
}

#[test]
fn test_rect_rejects_a_null_fill() {
    let errs = schema::validate(&rect(json!({"fill": null, "stroke": "#FFFFFF"})));
    assert!(errs.iter().any(|e| e.contains("invalid color")));
}

#[test]
fn test_rect_rejects_a_non_integer_stroke_width() {
    let errs = schema::validate(&rect(json!({"stroke": "#FFFFFF", "stroke_width": 1.5})));
    assert!(errs.iter().any(|e| e.contains("stroke_width")));
}

#[test]
fn test_rect_rejects_an_unknown_key() {
    let errs = schema::validate(&rect(json!({"metric": "cpu.load"})));
    assert!(errs.iter().any(|e| e.contains("unknown") && e.contains("metric")));
}

#[test]
fn test_rect_rejects_a_stroke_width_below_one() {
    let errs = schema::validate(&rect(json!({"stroke": "#FFFFFF", "stroke_width": 0})));
    assert!(errs.iter().any(|e| e.contains("stroke_width")));
}

fn bar(changes: serde_json::Value) -> serde_json::Value {
    let mut b = json!({
        "id": "b", "type": "bar", "metric": "cpu.load", "x": 24, "y": 316,
        "w": 272, "h": 16, "fill": "#3987E5", "track": "#242834"
    });
    if let Some(obj) = changes.as_object() {
        for (k, v) in obj {
            b[k] = v.clone();
        }
    }
    with_widget(b)
}

#[test]
fn test_bar_rejects_a_non_numeric_min_or_max() {
    assert!(schema::validate(&bar(json!({"min": "0"}))).iter().any(|e| e.contains("min")));
    assert!(schema::validate(&bar(json!({"max": [100]}))).iter().any(|e| e.contains("max")));
}

#[test]
fn test_bar_rejects_a_max_that_is_not_above_min() {
    assert!(schema::validate(&bar(json!({"min": 80, "max": 20}))).iter().any(|e| e.contains("max")));
}

#[test]
fn test_arc_rejects_a_non_numeric_angle() {
    let arc = json!({
        "id": "a", "type": "arc", "metric": "cpu.load", "x": 100, "y": 100,
        "r": 40, "fill": "#3987E5", "track": "#242834"
    });
    let mut a1 = arc.clone();
    a1["start_angle"] = json!("x");
    assert!(schema::validate(&with_widget(a1)).iter().any(|e| e.contains("start_angle")));

    let mut a2 = arc;
    a2["sweep"] = json!(null);
    assert!(schema::validate(&with_widget(a2)).iter().any(|e| e.contains("sweep")));
}

#[test]
fn test_label_rejects_a_non_string_text() {
    let lbl = json!({
        "id": "l", "type": "label", "text": 7, "x": 24, "y": 198,
        "font": "mono-14", "color": "#FFFFFF"
    });
    assert!(schema::validate(&with_widget(lbl)).iter().any(|e| e.contains("text")));
}

#[test]
fn test_a_non_string_font_alias_is_rejected() {
    let lbl = json!({
        "id": "l", "type": "label", "text": "CPU", "x": 24, "y": 198,
        "font": 3, "color": "#FFFFFF"
    });
    assert!(schema::validate(&with_widget(lbl)).iter().any(|e| e.contains("font")));
}

#[test]
fn test_graph_rejects_samples_below_one() {
    let g = json!({
        "id": "g", "type": "graph", "metric": "cpu.load", "x": 10, "y": 10,
        "w": 200, "h": 60, "color": "#3987E5"
    });
    let mut g1 = g.clone();
    g1["samples"] = json!(0);
    assert!(schema::validate(&with_widget(g1)).iter().any(|e| e.contains("samples")));

    let mut g2 = g.clone();
    g2["samples"] = json!(-5);
    assert!(schema::validate(&with_widget(g2)).iter().any(|e| e.contains("samples")));

    let mut g3 = g;
    g3["samples"] = json!(120);
    assert_eq!(schema::validate(&with_widget(g3)), Vec::<String>::new());
}

#[test]
fn test_fps_accepts_up_to_the_panel_refresh_rate() {
    let con_fps = |v: serde_json::Value| {
        let mut raw = minimal_json();
        raw["panel"] = json!({"rotate": 180, "brightness": 100, "fps": v, "jpeg_quality": 82});
        raw
    };

    assert_eq!(schema::validate(&con_fps(json!(60))), Vec::<String>::new());
    assert_eq!(schema::validate(&con_fps(json!(30))), Vec::<String>::new());
    assert_eq!(schema::validate(&con_fps(json!(0.5))), Vec::<String>::new());

    assert!(schema::validate(&con_fps(json!(61))).iter().any(|e| e.contains("fps")));
    assert!(schema::validate(&con_fps(json!(120))).iter().any(|e| e.contains("fps")));
    assert!(schema::validate(&con_fps(json!(0))).iter().any(|e| e.contains("fps")));
}

fn con_fondo(bg: serde_json::Value) -> serde_json::Value {
    let mut raw = minimal_json();
    raw["background"] = bg;
    raw
}

fn stops_ok() -> serde_json::Value {
    json!([{"at": 0.0, "color": "#101725"}, {"at": 1.0, "color": "#141A26"}])
}

#[test]
fn test_procedural_scroll_and_pulse_are_valid() {
    assert_eq!(
        schema::validate(&con_fondo(json!({
            "type": "procedural", "name": "scroll", "stops": stops_ok(), "speed": 20
        }))),
        Vec::<String>::new()
    );
    assert_eq!(
        schema::validate(&con_fondo(json!({
            "type": "procedural", "name": "pulse", "stops": stops_ok(), "period": 6
        }))),
        Vec::<String>::new()
    );
}

#[test]
fn test_procedural_needs_a_known_generator() {
    let errs = schema::validate(&con_fondo(json!({
        "type": "procedural", "name": "inventado", "stops": stops_ok()
    })));
    assert!(errs.iter().any(|e| e.contains("name")));
}

#[test]
fn test_procedural_needs_stops_like_a_gradient() {
    let errs = schema::validate(&con_fondo(json!({
        "type": "procedural", "name": "scroll"
    })));
    assert!(errs.iter().any(|e| e.contains("stops")));
}

#[test]
fn test_procedural_rejects_a_negative_speed_or_period() {
    let e1 = schema::validate(&con_fondo(json!({
        "type": "procedural", "name": "scroll", "stops": stops_ok(), "speed": -5
    })));
    assert!(e1.iter().any(|e| e.contains("speed")));

    let e2 = schema::validate(&con_fondo(json!({
        "type": "procedural", "name": "pulse", "stops": stops_ok(), "period": 0
    })));
    assert!(e2.iter().any(|e| e.contains("period")));
}

#[test]
fn test_sequence_is_valid_with_a_folder_and_an_fps() {
    assert_eq!(
        schema::validate(&con_fondo(json!({
            "type": "sequence", "src": "fondos/lluvia", "fps": 12, "fit": "cover"
        }))),
        Vec::<String>::new()
    );
}

#[test]
fn test_sequence_rejects_an_fps_the_panel_cannot_show() {
    let errs = schema::validate(&con_fondo(json!({
        "type": "sequence", "src": "x", "fps": 120
    })));
    assert!(errs.iter().any(|e| e.contains("fps")));
}

#[test]
fn test_sequence_rejects_a_path_outside_the_assets_dir() {
    let errs = schema::validate(&con_fondo(json!({
        "type": "sequence", "src": "../../etc"
    })));
    assert!(errs.iter().any(|e| e.contains("src")));
}

#[test]
fn test_reserved_device_names_are_refused_as_asset_paths() {
    for nombre in &[
        "CON", "con", "NUL", "PRN", "AUX", "COM1", "com9", "LPT1",
        "CON.png", "fondos/NUL", "NUL.jpg", "COM1.txt",
    ] {
        assert_eq!(safe_asset_path(nombre), None, "{nombre}");
    }
}

#[test]
fn test_normal_names_that_only_start_like_a_device_are_allowed() {
    for nombre in &[
        "consola.ttf", "CONSOLAS.png", "nulo.png", "com.png",
        "auxiliar/fondo.png", "printer.png", "lpt.png",
    ] {
        assert!(safe_asset_path(nombre).is_some(), "{nombre}");
    }
}

#[test]
fn test_panel_and_font_keys_come_from_the_model() {
    // En Rust, PANEL_KEYS y FONT_KEYS reflejan los campos de PanelCfg y Font.
    assert_eq!(schema::PANEL_KEYS, &["brightness", "fps", "jpeg_quality", "rotate"]);
    assert_eq!(schema::FONT_KEYS, &["bold", "fallbacks", "family", "size"]);
}

#[test]
fn test_an_unknown_widget_type_still_reports_its_bad_coordinates() {
    let errs = schema::validate(&with_widget(json!({
        "id": "raro", "type": "inventado", "x": "here", "y": null
    })));
    assert!(errs.iter().any(|e| e.contains("unknown type")));
    assert!(errs.iter().any(|e| e.contains("x must be an integer")));
    assert!(errs.iter().any(|e| e.contains("y must be an integer")));
}

#[test]
fn test_a_missing_required_field_is_named_precisely() {
    let b = json!({"id": "b", "type": "bar", "metric": "cpu.load", "x": 1, "y": 1, "h": 4});
    let errs = schema::validate(&with_widget(b));
    assert!(errs.iter().any(|e| e.contains("required field 'w' is missing")));
    assert!(!errs.iter().any(|e| e.contains("required field 'h' is missing")));
}

#[test]
fn test_a_font_can_declare_fallbacks() {
    let mut raw = minimal_json();
    raw["fonts"]["mono-14"]["fallbacks"] = json!(["Cascadia Mono", "Courier New"]);
    assert_eq!(schema::validate(&raw), Vec::<String>::new());
    let lay = schema::build(&raw).unwrap();
    assert_eq!(lay.fonts["mono-14"].fallbacks, vec!["Cascadia Mono", "Courier New"]);
}

#[test]
fn test_fallbacks_must_be_a_list_of_names() {
    let mut raw1 = minimal_json();
    raw1["fonts"]["mono-14"]["fallbacks"] = json!("Courier New");
    assert!(schema::validate(&raw1).iter().any(|e| e.contains("fallbacks")));

    let mut raw2 = minimal_json();
    raw2["fonts"]["mono-14"]["fallbacks"] = json!([1, 2]);
    assert!(schema::validate(&raw2).iter().any(|e| e.contains("fallbacks")));

    let mut raw3 = minimal_json();
    raw3["fonts"]["mono-14"]["fallbacks"] = json!(["  "]);
    assert!(schema::validate(&raw3).iter().any(|e| e.contains("fallbacks")));
}

#[test]
fn test_a_font_without_fallbacks_still_builds() {
    let lay = schema::build(&minimal_json()).unwrap();
    assert_eq!(lay.fonts["mono-14"].fallbacks, Vec::<String>::new());
}
