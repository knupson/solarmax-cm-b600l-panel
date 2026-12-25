use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use serde_json::json;

use crate::layout::loader::{
    format_rule_value, load, loads, save, save_raw, to_dict, ProfileStore, Reload,
};
use crate::layout::model::Widget;
use crate::layout::schema;

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        static CNT: AtomicU64 = AtomicU64::new(0);
        let n = CNT.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!("vmax_loader_{prefix}_{}_{n}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn find_profile(name: &str) -> PathBuf {
    let p1 = Path::new("vmaxpanel/profiles").join(name);
    if p1.exists() {
        return p1;
    }
    let p2 = Path::new("../vmaxpanel/profiles").join(name);
    if p2.exists() {
        return p2;
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("vmaxpanel/profiles")
        .join(name)
}

fn minimal() -> serde_json::Value {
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
            {
                "id": "hdr",
                "type": "label",
                "text": "CPU",
                "x": 24, "y": 230,
                "font": "mono-14",
                "color": "#898781"
            },
            {
                "id": "load",
                "type": "text",
                "metric": "cpu.load",
                "x": 20, "y": 248,
                "font": "mono-bold-60",
                "color": "#FFFFFF",
                "format": "{:.1f}%",
                "rules": [{"when": "> 85", "color": "#FF4444"}]
            },
            {
                "id": "bar",
                "type": "bar",
                "metric": "cpu.load",
                "x": 24, "y": 316,
                "w": 272, "h": 16,
                "radius": 5,
                "fill": "#3987E5",
                "track": "#242834"
            }
        ]
    })
}

fn write_json(path: &Path, val: &serde_json::Value) {
    std::fs::write(path, serde_json::to_string_pretty(val).unwrap()).unwrap();
}

#[test]
fn test_format_rule_value_preserva_precision_decimal_minima() {
    assert_eq!(format_rule_value(0.00000000001), "0.00000000001");
    assert_eq!(format_rule_value(1e16), "10000000000000000");
    assert_eq!(format_rule_value(85.0), "85");
    assert_eq!(format_rule_value(-85.5), "-85.5");
}

#[test]
fn test_loads_valid_layout() {
    let lay = loads(&serde_json::to_string(&minimal()).unwrap()).unwrap();
    assert_eq!(lay.name, "Test");
}

#[test]
fn test_loads_invalid_json_raises_with_errors() {
    let err = loads("{no es json").unwrap_err();
    assert!(!err.errors.is_empty());
}

#[test]
fn test_loads_invalid_layout_lists_every_error() {
    let mut bad = minimal();
    bad["version"] = json!(99);
    bad["background"] = json!({"type": "plasma"});
    let err = loads(&serde_json::to_string(&bad).unwrap()).unwrap_err();
    assert!(err.errors.len() >= 2);
}

#[test]
fn test_save_then_load_roundtrips() {
    let tmp = TempDir::new("roundtrip");
    let path = tmp.path.join("out.json");
    let lay = loads(&serde_json::to_string(&minimal()).unwrap()).unwrap();
    save(&lay, &path).unwrap();
    let again = load(&path).unwrap();
    assert_eq!(again.name, "Test");
    if let Widget::Text(t) = &again.widgets[1] {
        assert_eq!(t.rules[0].value, 85.0);
    } else {
        panic!("esperaba widget Text en posicion 1");
    }
    assert_eq!(again.panel.rotate, 180);
}

#[test]
fn test_store_keeps_previous_layout_when_reload_fails() {
    let tmp = TempDir::new("keep_prev");
    let path = tmp.path.join("p.json");
    write_json(&path, &minimal());

    let mut store = ProfileStore::new(&path);
    assert!(store.load_now().is_ok());
    assert_eq!(store.current().unwrap().name, "Test");

    std::fs::write(&path, "{roto").unwrap();
    let reload = store.reload_if_changed();
    assert!(matches!(reload, Reload::Rejected(_)));
    assert!(!store.errors().is_empty());
    assert_eq!(store.current().unwrap().name, "Test");
}

#[test]
fn test_store_reloads_when_the_file_changes() {
    let tmp = TempDir::new("reloads");
    let path = tmp.path.join("p.json");
    write_json(&path, &minimal());

    let mut store = ProfileStore::new(&path);
    store.load_now().unwrap();

    let mut otro = minimal();
    otro["name"] = json!("Otro");
    write_json(&path, &otro);

    let reload = store.reload_if_changed();
    assert!(matches!(reload, Reload::Changed(_)));
    assert!(store.errors().is_empty());
    assert_eq!(store.current().unwrap().name, "Otro");
}

#[test]
fn test_store_reports_no_change_when_untouched() {
    let tmp = TempDir::new("untouched");
    let path = tmp.path.join("p.json");
    write_json(&path, &minimal());

    let mut store = ProfileStore::new(&path);
    store.load_now().unwrap();
    assert_eq!(store.reload_if_changed(), Reload::Unchanged);
}

#[test]
fn test_store_on_missing_file_reports_error_without_raising() {
    let tmp = TempDir::new("missing");
    let mut store = ProfileStore::new(tmp.path.join("no-existe.json"));
    let res = store.load_now();
    assert!(res.is_err());
    assert!(!store.errors().is_empty());
    assert!(store.current().is_none());
}

#[test]
fn test_rule_thresholds_roundtrip_across_magnitudes() {
    let mut raw = minimal();
    raw["widgets"][1]["rules"] = json!([
        {"when": "> 1234567", "color": "#FF4444"},
        {"when": "< 0.0001", "color": "#4444FF"},
        {"when": ">= -85.5", "color": "#44FF44"},
        {"when": "<= 85", "color": "#FFFFFF"},
    ]);
    let tmp = TempDir::new("magnitudes");
    let path = tmp.path.join("rules.json");
    let lay = loads(&serde_json::to_string(&raw).unwrap()).unwrap();
    save(&lay, &path).unwrap();
    let again = load(&path).unwrap();
    if let Widget::Text(t) = &again.widgets[1] {
        let vals: Vec<f64> = t.rules.iter().map(|r| r.value).collect();
        assert_eq!(vals, vec![1234567.0, 0.0001, -85.5, 85.0]);
    } else {
        panic!("esperaba Text en posicion 1");
    }
}

#[test]
fn test_store_recovers_after_user_fixes_the_file() {
    let tmp = TempDir::new("recovers");
    let path = tmp.path.join("p.json");
    write_json(&path, &minimal());

    let mut store = ProfileStore::new(&path);
    store.load_now().unwrap();
    assert_eq!(store.current().unwrap().name, "Test");

    std::fs::write(&path, "{roto").unwrap();
    let reload = store.reload_if_changed();
    assert!(matches!(reload, Reload::Rejected(_)));
    assert!(!store.errors().is_empty());
    assert_eq!(store.current().unwrap().name, "Test");

    write_json(&path, &minimal());
    let reload2 = store.reload_if_changed();
    assert!(matches!(reload2, Reload::Changed(_)));
    assert!(store.errors().is_empty());
    assert_eq!(store.current().unwrap().name, "Test");
}

#[test]
fn test_the_shipped_profile_survives_a_save_load_roundtrip() {
    let shipped = find_profile("vitals.json");
    let lay = load(&shipped).unwrap();
    let tmp = TempDir::new("shipped_roundtrip");
    let path = tmp.path.join("roundtrip.json");
    save(&lay, &path).unwrap();
    let again = load(&path).unwrap();
    let orig_ids: Vec<String> = lay.widgets.iter().map(|w| w.id().to_string()).collect();
    let again_ids: Vec<String> = again.widgets.iter().map(|w| w.id().to_string()).collect();
    assert_eq!(orig_ids, again_ids);
}

#[test]
fn test_optional_fields_that_default_to_none_are_not_emitted() {
    let mut raw = minimal();
    let widgets = raw["widgets"].as_array_mut().unwrap();
    widgets.push(json!({
        "id": "sep", "type": "rect", "x": 24, "y": 164,
        "w": 272, "h": 1, "fill": "#242834"
    }));
    let tmp = TempDir::new("optional_fields");
    let path = tmp.path.join("rect.json");
    let lay = loads(&serde_json::to_string(&raw).unwrap()).unwrap();
    save(&lay, &path).unwrap();

    let written: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let ws = written["widgets"].as_array().unwrap();
    let sep = ws.iter().find(|w| w["id"] == "sep").unwrap();
    assert!(sep.get("stroke").is_none());

    let bar = ws.iter().find(|w| w["id"] == "bar").unwrap();
    assert!(bar.get("min").is_none());

    let again = load(&path).unwrap();
    if let Widget::Rect(r) = again.widgets.last().unwrap() {
        assert_eq!(r.fill, Some("#242834".to_string()));
        assert!(r.stroke.is_none());
    } else {
        panic!("esperaba Rect");
    }
}

#[test]
fn test_reload_detects_a_change_that_lands_in_the_same_filesystem_tick() {
    let tmp = TempDir::new("same_tick");
    let path = tmp.path.join("p.json");
    write_json(&path, &minimal());

    let mut store = ProfileStore::new(&path);
    assert!(store.load_now().is_ok());

    let mut editado = minimal();
    editado["name"] = json!("Editado");
    write_json(&path, &editado);

    let reload = store.reload_if_changed();
    assert!(matches!(reload, Reload::Changed(_)));
    assert!(store.errors().is_empty());
    assert_eq!(store.current().unwrap().name, "Editado");
}

#[test]
fn test_reload_reports_no_change_when_the_file_is_untouched() {
    let tmp = TempDir::new("untouched2");
    let path = tmp.path.join("p.json");
    write_json(&path, &minimal());

    let mut store = ProfileStore::new(&path);
    store.load_now().unwrap();
    assert_eq!(store.reload_if_changed(), Reload::Unchanged);
    assert_eq!(store.reload_if_changed(), Reload::Unchanged);
}

#[test]
fn test_an_animated_background_survives_the_roundtrip() {
    let mut raw = minimal();
    raw["background"] = json!({
        "type": "procedural", "name": "pulse", "period": 8,
        "stops": [{"at": 0.0, "color": "#101725"}, {"at": 1.0, "color": "#141A26"}]
    });
    let tmp = TempDir::new("animado");
    let path = tmp.path.join("animado.json");
    let lay = loads(&serde_json::to_string(&raw).unwrap()).unwrap();
    save(&lay, &path).unwrap();
    let otro = load(&path).unwrap();
    assert_eq!(otro.background.type_, "procedural");
    assert_eq!(otro.background.name, "pulse");
    assert_eq!(otro.background.period, 8.0);
}

#[test]
fn test_two_writers_do_not_share_the_temp_file() {
    let tmp = TempDir::new("two_writers");
    let path = tmp.path.join("p.json");
    write_json(&path, &minimal());

    save_raw(&minimal(), &path).unwrap();
    save_raw(&minimal(), &path).unwrap();

    // La lista es global y los otros tests guardan en paralelo: sólo cuentan los de esta carpeta.
    let vistos: Vec<_> = crate::layout::loader::LAST_TEMP_PATHS
        .lock()
        .unwrap()
        .iter()
        .filter(|p| p.parent() == Some(tmp.path.as_path()))
        .cloned()
        .collect();
    assert_eq!(vistos.len(), 2);
    assert_ne!(vistos[0], vistos[1], "it reused the same temp file: {:?}", vistos);

    let tmp_files: Vec<_> = std::fs::read_dir(&tmp.path)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().contains(".tmp"))
        .collect();
    assert!(tmp_files.is_empty(), "quedaron archivos temporales: {:?}", tmp_files);
}

#[test]
fn test_every_widget_type_survives_a_roundtrip() {
    let mut raw = minimal();
    let ws = raw["widgets"].as_array_mut().unwrap();
    ws.extend(vec![
        json!({"id": "a", "type": "arc", "metric": "cpu.load", "x": 100, "y": 100,
               "r": 40, "thickness": 6, "start_angle": 135, "sweep": 270,
               "fill": "#3987E5", "track": "#242834"}),
        json!({"id": "g", "type": "graph", "metric": "cpu.load", "x": 10, "y": 10,
               "w": 200, "h": 60, "color": "#3987E5", "samples": 90, "min": 0, "max": 100}),
        json!({"id": "r", "type": "rect", "x": 5, "y": 5, "w": 100, "h": 1,
               "fill": "#242834"}),
        json!({"id": "r2", "type": "rect", "x": 5, "y": 9, "w": 100, "h": 40,
               "radius": 6, "stroke": "#FFFFFF", "stroke_width": 2}),
    ]);
    let tmp = TempDir::new("todos");
    let path = tmp.path.join("todos.json");
    let lay = loads(&serde_json::to_string(&raw).unwrap()).unwrap();
    save(&lay, &path).unwrap();
    let otro = load(&path).unwrap();

    for w in &otro.widgets {
        match w {
            Widget::Arc(a) if a.id == "a" => {
                assert_eq!(a.sweep, 270.0);
                assert_eq!(a.r, 40);
            }
            Widget::Graph(g) if g.id == "g" => {
                assert_eq!(g.samples, 90);
                assert_eq!(g.max, Some(100.0));
            }
            Widget::Rect(r) if r.id == "r" => {
                assert_eq!(r.h, 1);
                assert!(r.stroke.is_none());
            }
            Widget::Rect(r) if r.id == "r2" => {
                assert_eq!(r.stroke, Some("#FFFFFF".to_string()));
                assert_eq!(r.stroke_width, 2);
            }
            _ => {}
        }
    }
}

#[test]
fn test_every_background_type_survives_a_roundtrip() {
    let fondos = vec![
        json!({"type": "solid", "color": "#101010"}),
        json!({"type": "gradient", "angle": 45,
               "stops": [{"at": 0.0, "color": "#101725"}, {"at": 1.0, "color": "#141A26"}]}),
        json!({"type": "image", "src": "fondo.png", "fit": "contain", "color": "#000000"}),
        json!({"type": "sequence", "src": "cuadros", "fps": 12, "fit": "cover"}),
        json!({"type": "procedural", "name": "scroll", "speed": 30, "angle": 90,
               "stops": [{"at": 0.0, "color": "#101725"}, {"at": 1.0, "color": "#141A26"}]}),
    ];

    let tmp = TempDir::new("bgs");
    for (i, fondo) in fondos.into_iter().enumerate() {
        let mut raw = minimal();
        raw["background"] = fondo.clone();
        let path = tmp.path.join(format!("bg{i}.json"));
        let lay = loads(&serde_json::to_string(&raw).unwrap()).unwrap();
        save(&lay, &path).unwrap();
        let otro = load(&path).unwrap();
        let esperado = fondo["type"].as_str().unwrap();
        assert_eq!(otro.background.type_, esperado);
    }
}

#[test]
fn test_font_fallbacks_survive_a_save() {
    let mut raw = minimal();
    raw["fonts"]["mono-14"]["fallbacks"] = json!(["Cascadia Mono", "Courier New"]);
    let tmp = TempDir::new("fallbacks");
    let path = tmp.path.join("p.json");
    save_raw(&raw, &path).unwrap();

    let vuelta: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        vuelta["fonts"]["mono-14"]["fallbacks"],
        json!(["Cascadia Mono", "Courier New"])
    );
    assert_eq!(schema::validate(&vuelta), Vec::<String>::new());
}

#[test]
fn test_to_dict_keeps_the_fallback_chain() {
    let mut raw = minimal();
    raw["fonts"]["mono-14"]["fallbacks"] = json!(["Courier New"]);
    let built = schema::build(&raw).unwrap();
    let d = to_dict(&built);
    assert_eq!(
        d["fonts"]["mono-14"]["fallbacks"],
        json!(["Courier New"])
    );
    assert!(d["fonts"]["mono-bold-60"].get("fallbacks").is_none());
    assert_eq!(schema::validate(&d), Vec::<String>::new());
}

fn con_partes(widgets: Option<serde_json::Value>, background: Option<serde_json::Value>) -> serde_json::Value {
    let mut raw = minimal();
    if let Some(w) = widgets {
        raw["widgets"] = w;
    }
    if let Some(b) = background {
        raw["background"] = b;
    }
    raw
}

#[test]
fn test_every_widget_type_survives_a_round_trip() {
    let widgets = json!([
        {"id": "a", "type": "arc", "metric": "cpu.load", "x": 40, "y": 40, "r": 30,
         "start_angle": 135.0, "sweep": 270.0, "fill": "#FF4D00",
         "track": "#241812", "thickness": 8, "min": 0.0, "max": 100.0},
        {"id": "g", "type": "graph", "metric": "cpu.load", "x": 10, "y": 100,
         "w": 200, "h": 40, "color": "#FF4D00", "track": "#241812", "samples": 60,
         "min": 0.0, "max": 100.0},
        {"id": "i", "type": "image", "src": "logo.png", "x": 5, "y": 5,
         "w": 32, "h": 32},
        {"id": "r", "type": "rect", "x": 0, "y": 200, "w": 100, "h": 2,
         "fill": "#3A2418"},
    ]);
    let raw = con_partes(Some(widgets.clone()), None);
    assert_eq!(schema::validate(&raw), Vec::<String>::new());

    let tmp = TempDir::new("every_widget");
    let p = tmp.path.join("p.json");
    save_raw(&raw, &p).unwrap();

    let vuelta: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    assert_eq!(schema::validate(&vuelta), Vec::<String>::new());

    let ws = widgets.as_array().unwrap();
    let vuelta_ws = vuelta["widgets"].as_array().unwrap();
    for orig in ws {
        let oid = orig["id"].as_str().unwrap();
        let guardado = vuelta_ws.iter().find(|w| w["id"] == oid).unwrap();
        for (k, v) in orig.as_object().unwrap() {
            assert_eq!(&guardado[k], v, "{oid}.{k}");
        }
    }
}

#[test]
fn test_every_background_type_survives_a_round_trip() {
    let fondos = vec![
        json!({"type": "solid", "color": "#0A0705"}),
        json!({"type": "gradient", "angle": 90,
               "stops": [{"at": 0.0, "color": "#000000"}, {"at": 1.0, "color": "#FFFFFF"}]}),
        json!({"type": "image", "src": "back.png", "fit": "cover", "color": "#000000"}),
        json!({"type": "sequence", "src": "cuadros", "fit": "cover", "fps": 12.5,
               "color": "#000000"}),
        json!({"type": "video", "src": "loop.mp4", "fit": "contain", "fps": 30,
               "color": "#07080B"}),
        json!({"type": "procedural", "name": "scroll", "speed": 150, "angle": 90,
               "stops": [{"at": 0.0, "color": "#0A0705"}, {"at": 1.0, "color": "#6B2408"}]}),
    ];

    let tmp = TempDir::new("every_bg");
    for fondo in fondos {
        let bg_type = fondo["type"].as_str().unwrap();
        let raw = con_partes(None, Some(fondo.clone()));
        assert_eq!(schema::validate(&raw), Vec::<String>::new(), "{bg_type}");

        let p = tmp.path.join(format!("{bg_type}.json"));
        save_raw(&raw, &p).unwrap();

        let vuelta: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(&vuelta["background"], &fondo, "{bg_type}");

        let built = schema::build(&raw).unwrap();
        let del_modelo = &to_dict(&built)["background"];
        for (k, v) in fondo.as_object().unwrap() {
            let m_val = &del_modelo[k];
            if let (Some(a), Some(b)) = (m_val.as_f64(), v.as_f64()) {
                assert_eq!(a, b, "{bg_type}.{k} se perdió o cambió");
            } else {
                assert_eq!(m_val, v, "{bg_type}.{k} se perdió o cambió");
            }
        }
        assert_eq!(
            schema::validate(&con_partes(None, Some(del_modelo.clone()))),
            Vec::<String>::new(),
            "{bg_type}"
        );
    }
}

#[test]
fn test_guardado_coincide_byte_a_byte_con_python() {
    let vitals_path = find_profile("vitals.json");
    let layout = load(&vitals_path).expect("debe cargar vitals.json");

    let tmp = TempDir::new("save_byte_cmp");
    let out_path = tmp.path.join("vitals_saved_rust.json");
    save(&layout, &out_path).expect("debe guardar vitals.json");

    let rust_bytes = std::fs::read(&out_path).expect("debe leer archivo guardado por rust");

    let fixture_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/vitals_saved_by_python.json");
    let py_bytes = std::fs::read(&fixture_path).expect("debe leer fixture de python");

    if rust_bytes != py_bytes {
        let rust_str = String::from_utf8_lossy(&rust_bytes);
        let py_str = String::from_utf8_lossy(&py_bytes);
        // Mostrar primera diferencia para diagnóstico
        for (i, (r, p)) in rust_str.lines().zip(py_str.lines()).enumerate() {
            if r != p {
                panic!("Diferencia en línea {}:\nRust:   {:?}\nPython: {:?}", i + 1, r, p);
            }
        }
        if rust_bytes.len() != py_bytes.len() {
            panic!(
                "Longitudes distintas: Rust {} bytes vs Python {} bytes (líneas: Rust {} vs Python {})",
                rust_bytes.len(),
                py_bytes.len(),
                rust_str.lines().count(),
                py_str.lines().count()
            );
        }
    }

    assert_eq!(rust_bytes, py_bytes);
}

#[test]
fn test_guardado_mantiene_enteros_en_min_max_angulos() {
    let mut raw = minimal();
    let widgets = raw.get_mut("widgets").unwrap().as_array_mut().unwrap();
    widgets.push(json!({
        "id": "a",
        "type": "arc",
        "metric": "cpu.load",
        "x": 100,
        "y": 100,
        "r": 40,
        "thickness": 6,
        "start_angle": 135,
        "sweep": 270,
        "fill": "#3987E5",
        "track": "#242834",
        "min": 0,
        "max": 100
    }));
    widgets.push(json!({
        "id": "g",
        "type": "graph",
        "metric": "cpu.load",
        "x": 10,
        "y": 10,
        "w": 200,
        "h": 60,
        "color": "#3987E5",
        "track": "#242834",
        "samples": 90,
        "min": 0,
        "max": 100
    }));

    let layout = schema::build(&raw).unwrap();
    let tmp = TempDir::new("save_ints");
    let out_path = tmp.path.join("ints.json");
    save(&layout, &out_path).unwrap();
    let file_text = std::fs::read_to_string(&out_path).unwrap();

    assert!(file_text.contains(r#""start_angle": 135"#));
    assert!(file_text.contains(r#""sweep": 270"#));
    assert!(file_text.contains(r#""min": 0"#));
    assert!(file_text.contains(r#""max": 100"#));
    assert!(!file_text.contains(r#""start_angle": 135.0"#));
    assert!(!file_text.contains(r#""sweep": 270.0"#));
    assert!(!file_text.contains(r#""min": 0.0"#));
    assert!(!file_text.contains(r#""max": 100.0"#));
}


