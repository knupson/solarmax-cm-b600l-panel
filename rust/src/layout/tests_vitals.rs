use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::layout::loader::{load, save, ProfileStore, Reload};
use crate::layout::model::Widget;
use crate::layout::schema;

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

fn vitals_path() -> PathBuf {
    find_profile("vitals.json")
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        static CNT: AtomicU64 = AtomicU64::new(0);
        let n = CNT.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!("vmax_vitals_{prefix}_{}_{n}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[test]
fn test_profile_is_valid() {
    let text = std::fs::read_to_string(vitals_path()).expect("no se pudo leer vitals.json");
    let raw: serde_json::Value = serde_json::from_str(&text).expect("json inválido");
    assert_eq!(schema::validate(&raw), Vec::<String>::new());
}

#[test]
fn test_profile_only_references_known_metrics() {
    let lay = load(vitals_path()).expect("no se pudo cargar vitals.json");
    for w in &lay.widgets {
        let metric = match w {
            Widget::Text(t) => Some(&t.metric),
            Widget::Bar(b) => Some(&b.metric),
            Widget::Arc(a) => Some(&a.metric),
            Widget::Graph(g) => Some(&g.metric),
            _ => None,
        };
        if let Some(m) = metric {
            assert!(schema::is_metric(m), "métrica desconocida en perfil: {m}");
        }
    }
}

#[test]
fn test_profile_ships_no_bundled_font_files() {
    let lay = load(vitals_path()).expect("no se pudo cargar vitals.json");
    for font in lay.fonts.values() {
        let fam = font.family.to_lowercase();
        assert!(!fam.ends_with(".ttf") && !fam.ends_with(".otf"));
    }
}

#[test]
fn test_profile_uses_no_vendor_artwork() {
    let lay = load(vitals_path()).expect("no se pudo cargar vitals.json");
    assert_eq!(lay.background.type_, "gradient");
    assert!(lay.background.src.is_none());
}

#[test]
#[ignore = "Task 6: necesita el renderer"]
fn test_frame_matches_the_golden_image() {
    let frame = vitals_frame(&vitals_sample());
    let golden = image::open(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/frames-python/vitals.png"),
    ).unwrap().to_rgb8();
    assert_eq!((frame.width(), frame.height()), golden.dimensions());
    let mut total = [0_u64; 3];
    for (a, b) in frame.pixels().iter().zip(golden.pixels()) {
        let a = a.demultiply();
        let a = [a.red(), a.green(), a.blue()];
        for c in 0..3 {
            total[c] += a[c].abs_diff(b[c]) as u64;
        }
    }
    // Se acepta paridad visual: swash y FreeType no producen los mismos píxeles.
    assert!(total.iter().all(|n| *n as f64 / (320.0 * 1480.0) <= 15.0));
}

#[test]
#[ignore = "Task 6: necesita el renderer"]
fn test_unavailable_metrics_render_as_dashes_not_crashes() {
    let mut sample = vitals_sample();
    sample.remove("cpu.temp");
    sample.remove("gpu.hotspot");
    let frame = vitals_frame(&sample);
    assert_eq!((frame.width(), frame.height()), (320, 1480));
}

#[test]
#[ignore = "Task 6: necesita el renderer"]
fn test_end_to_end_frame_fits_the_panel_protocol() {
    let layout = load(vitals_path()).unwrap();
    let data = crate::render::renderer::to_jpeg(
        &vitals_frame(&vitals_sample()), layout.panel.rotate, layout.panel.jpeg_quality,
    );
    assert!(data.starts_with(&[255, 216, 255]) && data.ends_with(&[255, 217]));
    assert!(data.len() < 200_000);
}

fn vitals_sample() -> crate::metrics::Sample {
    use crate::metrics::Value;
    let sample: serde_json::Value = serde_json::from_str(
        include_str!("../../tests/fixtures/frame-sample.json"),
    ).unwrap();
    sample.as_object().unwrap().iter().map(|(k, v)| {
        let value = if let Some(n) = v.as_f64() {
            Value::Num(n)
        } else {
            Value::Text(v.as_str().unwrap().into())
        };
        (k.clone(), value)
    }).collect()
}
fn vitals_frame(sample: &crate::metrics::Sample) -> tiny_skia::Pixmap {
    use crate::render::{fonts::FontResolver, renderer::{Renderer, History}};
    let anchor = crate::paths::Anchor::at(
        Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap(),
    );
    Renderer::new(load(vitals_path()).unwrap(), FontResolver::new(vec![]), &anchor)
        .frame(sample, &History::default(), 0.0)
}

#[test]
fn test_every_section_header_has_a_rule_above_it() {
    let lay = load(vitals_path()).expect("no se pudo cargar vitals.json");
    let rules: Vec<_> = lay
        .widgets
        .iter()
        .filter_map(|w| match w {
            Widget::Rect(r) => Some(r),
            _ => None,
        })
        .collect();
    let headers: Vec<_> = lay
        .widgets
        .iter()
        .filter_map(|w| match w {
            Widget::Label(l) if l.font == "section" => Some(l),
            _ => None,
        })
        .collect();

    assert_eq!(headers.len(), 4);
    assert_eq!(rules.len(), headers.len());

    for h in &headers {
        let above: Vec<_> = rules
            .iter()
            .filter(|r| {
                let diff = h.y - r.y;
                diff > 0 && diff <= 40
            })
            .collect();
        assert_eq!(above.len(), 1, "{} no tiene línea separadora arriba", h.text);
        assert_eq!(above[0].h, 1, "la línea de {} no es hairline de 1px", h.text);
    }
}

#[test]
fn test_the_profile_reads_the_memory_speed_instead_of_hardcoding_it() {
    let lay = load(vitals_path()).expect("no se pudo cargar vitals.json");
    let speed = lay
        .widgets
        .iter()
        .find(|w| w.id() == "mem-speed")
        .expect("no se encontró mem-speed");

    match speed {
        Widget::Text(t) => {
            assert_eq!(t.metric, "mem.speed");
        }
        _ => panic!("mem-speed debería ser widget de tipo text"),
    }

    let hardcoded: Vec<_> = lay
        .widgets
        .iter()
        .filter_map(|w| match w {
            Widget::Label(l) if l.text.trim().chars().all(|c| c.is_ascii_digit()) => Some(l),
            _ => None,
        })
        .collect();
    assert!(hardcoded.is_empty(), "hay labels con números hardcodeados: {:?}", hardcoded);
}

#[test]
fn test_the_shipped_profile_is_not_modified_by_the_test_suite() {
    let text = std::fs::read_to_string(vitals_path()).expect("no se pudo leer vitals.json");
    let raw: serde_json::Value = serde_json::from_str(&text).expect("json inválido");
    assert_eq!(raw["panel"]["fps"], 1);
    assert_eq!(raw["background"]["type"], "gradient");
    assert_eq!(raw["background"]["stops"].as_array().unwrap().len(), 3);
}

// --- Review Focus Tests ---

#[test]
fn perfil_ida_y_vuelta_preserva_orden_y_claves() {
    let perfiles = [
        "apex-es.json",
        "apex.json",
        "embers.json",
        "vitals.json",
    ];

    let tmp = TempDir::new("focus_roundtrip");

    for p in perfiles {
        let p_path = find_profile(p);
        let raw_text = std::fs::read_to_string(&p_path).unwrap();
        let raw_val: serde_json::Value = serde_json::from_str(&raw_text).unwrap();
        assert_eq!(schema::validate(&raw_val), Vec::<String>::new(), "validación falló en {p}");

        let lay = load(&p_path).unwrap_or_else(|e| panic!("error cargando {p}: {e}"));

        let orig_widget_ids: Vec<String> = lay.widgets.iter().map(|w| w.id().to_string()).collect();
        let orig_font_keys: Vec<String> = lay.fonts.keys().map(|k| k.to_string()).collect();

        let out_path = tmp.path.join(p);
        save(&lay, &out_path).unwrap_or_else(|e| panic!("error guardando {p}: {e}"));

        let again = load(&out_path).unwrap_or_else(|e| panic!("error recargando {p}: {e}"));

        let again_widget_ids: Vec<String> = again.widgets.iter().map(|w| w.id().to_string()).collect();
        let again_font_keys: Vec<String> = again.fonts.keys().map(|k| k.to_string()).collect();

        assert_eq!(orig_widget_ids, again_widget_ids, "orden o claves de widgets difieren en {p}");
        assert_eq!(orig_font_keys, again_font_keys, "orden o claves de fonts difieren en {p}");
    }
}

#[test]
fn reload_con_json_truncado_mantiene_el_anterior() {
    let tmp = TempDir::new("focus_truncate");
    let p = tmp.path.join("truncated.json");

    let text = std::fs::read_to_string(vitals_path()).expect("no se pudo leer vitals.json");
    std::fs::write(&p, &text).unwrap();

    let mut store = ProfileStore::new(&p);
    let loaded = store.load_now();
    assert!(loaded.is_ok(), "load_now falló: {:?}", store.errors());
    assert_eq!(store.current().unwrap().name, "Vitals");

    // Escribir solo la mitad de los bytes para simular escritura incompleta
    let half_len = text.len() / 2;
    std::fs::write(&p, &text[..half_len]).unwrap();

    let reload = store.reload_if_changed();
    match reload {
        Reload::Rejected(msg) => {
            assert!(!msg.is_empty());
        }
        other => panic!("esperaba Reload::Rejected, obtuve {:?}", other),
    }

    // current() debe seguir siendo el layout válido previo
    assert_eq!(store.current().unwrap().name, "Vitals");
}
