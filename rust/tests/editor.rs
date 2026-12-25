//! Port de `tests/test_editor.py`: `EditorState` sin ventana.

#[path = "support/editor.rs"]
mod perfil;
mod support;

use perfil::{en_disco, estado, widget};
use serde_json::{Value, json};
use vmaxpanel::editor::state::{
    DECORATION, MAX_UNDO, ZOOM_MAX, ZOOM_MIN, lineas_grilla, pista_fondo, vista_tras_zoom,
    zoom_step,
};
use vmaxpanel::editor::{EditorState, demo_sample};
use vmaxpanel::metrics::METRICS;
use vmaxpanel::paths::Anchor;

fn x(st: &EditorState, id: &str) -> i64 {
    st.widget(id).unwrap()["x"].as_i64().unwrap()
}

fn y(st: &EditorState, id: &str) -> i64 {
    st.widget(id).unwrap()["y"].as_i64().unwrap()
}

fn ids(v: &Value) -> Vec<&str> {
    v["widgets"].as_array().unwrap().iter().map(|w| w["id"].as_str().unwrap()).collect()
}

fn claves(v: &Value) -> Vec<&String> {
    v.as_object().unwrap().keys().collect()
}

fn etiquetas(st: &mut EditorState) -> Vec<(String, String)> {
    st.metric_groups().into_values().flatten().collect()
}

#[test]
fn loads_the_profile_without_errors() {
    let (_t, st) = estado();
    assert!(st.errors.is_empty(), "{:?}", st.errors);
    assert!(st.widget_ids().contains(&"cpu-load".to_string()));
    assert!(!st.dirty);
}

#[test]
fn demo_sample_covers_every_metric() {
    let sample = demo_sample();
    for m in METRICS.iter() {
        assert!(sample.contains_key(m.id.as_ref()), "{}", m.id);
    }
}

#[test]
fn moving_a_widget_changes_the_preview() {
    let (_t, mut st) = estado();
    let antes = st.preview();
    st.set_field("cpu-load", "x", "120");
    let despues = st.preview();
    assert!(antes.data() != despues.data());
    assert!(st.dirty);
}

#[test]
fn numeric_fields_are_coerced_not_stored_as_text() {
    let (_t, mut st) = estado();
    st.set_field("cpu-load", "x", "120");
    assert_eq!(st.widget("cpu-load").unwrap()["x"], json!(120));
    st.set_field("cpu-bar", "min", "10.5");
    assert_eq!(st.widget("cpu-bar").unwrap()["min"], json!(10.5));
}

#[test]
fn text_fields_stay_text_even_when_they_look_numeric() {
    let (_t, mut st) = estado();
    st.set_field("cpu-hdr", "text", "6000");
    assert_eq!(st.widget("cpu-hdr").unwrap()["text"], json!("6000"));
    assert!(st.errors.is_empty());
}

#[test]
fn an_invalid_value_reports_the_error_and_blocks_the_save() {
    let (_t, mut st) = estado();
    let errores = st.set_field("cpu-load", "color", "rojo");
    assert!(errores.iter().any(|e| e.contains("color")));
    assert_eq!(st.save(), errores);
    assert_ne!(widget(&en_disco(&st), "cpu-load")["color"], "rojo");
}

#[test]
fn a_valid_edit_saves_and_roundtrips() {
    let (t, mut st) = estado();
    st.set_field("cpu-load", "color", "#00FF00");
    assert!(st.save().is_empty());
    assert!(!st.dirty);
    let otro = EditorState::new(&st.path, Anchor::at(t.path()));
    assert!(otro.errors.is_empty());
    assert_eq!(otro.widget("cpu-load").unwrap()["color"], "#00FF00");
}

#[test]
fn preview_keeps_working_while_the_layout_is_invalid() {
    let (_t, mut st) = estado();
    let bueno = st.preview();
    st.set_field("cpu-load", "color", "#00FF0"); // a medio tipear
    assert!(!st.errors.is_empty());
    assert!(bueno.data() == st.preview().data());
}

#[test]
fn reload_discards_the_unsaved_changes() {
    let (_t, mut st) = estado();
    let original = st.widget("cpu-load").unwrap()["color"].clone();
    st.set_field("cpu-load", "color", "#00FF00");
    st.reload();
    assert_eq!(st.widget("cpu-load").unwrap()["color"], original);
    assert!(!st.dirty);
}

#[test]
fn adding_and_removing_a_widget() {
    let (_t, mut st) = estado();
    let n = st.widget_ids().len();
    assert!(st.add_widget("rect", "sep-nuevo").is_empty());
    assert!(st.widget_ids().contains(&"sep-nuevo".to_string()));
    assert_eq!(st.widget_ids().len(), n + 1);
    st.remove_widget("sep-nuevo");
    assert!(!st.widget_ids().contains(&"sep-nuevo".to_string()));
    assert_eq!(st.widget_ids().len(), n);
}

#[test]
fn a_new_widget_is_valid_out_of_the_box() {
    let (_t, mut st) = estado();
    for tipo in ["text", "label", "bar", "arc", "graph", "rect"] {
        assert!(st.add_widget(tipo, &format!("nuevo-{tipo}")).is_empty(), "{tipo}");
    }
    assert!(st.errors.is_empty());
    assert!(st.save().is_empty());
}

#[test]
fn duplicate_ids_are_rejected() {
    let (_t, mut st) = estado();
    assert!(!st.add_widget("rect", "cpu-load").is_empty());
    assert_eq!(st.widget("cpu-load").unwrap()["type"], "text");
}

#[test]
fn saving_preserves_the_raw_json_structure() {
    let (_t, mut st) = estado();
    let antes = en_disco(&st);
    st.set_field("cpu-load", "color", "#00FF00");
    assert!(st.save().is_empty());
    let despues = en_disco(&st);
    assert_eq!(claves(&despues), claves(&antes));
    assert_eq!(ids(&despues), ids(&antes));
    let (uno, viejo) = (widget(&despues, "cpu-load"), widget(&antes, "cpu-load"));
    assert_eq!(claves(uno), claves(viejo));
    assert_eq!(uno["color"], "#00FF00");
}

#[test]
fn saving_does_not_bloat_the_file() {
    let (_t, mut st) = estado();
    let lineas = |st: &EditorState| std::fs::read_to_string(&st.path).unwrap().lines().count();
    let antes = lineas(&st);
    st.set_field("cpu-load", "color", "#00FF00");
    st.save();
    let despues = lineas(&st);
    assert!(despues as f64 <= antes as f64 * 1.2, "{antes} -> {despues} lineas");
}

// --- el catálogo de métricas ---

#[test]
fn the_state_exposes_metrics_grouped_by_device() {
    let (_t, mut st) = estado();
    let grupos = st.metric_groups();
    assert!(!grupos.is_empty());
    for (nombre, entradas) in grupos {
        assert!(!nombre.is_empty());
        assert!(entradas.iter().all(|(_, e)| !e.is_empty()));
        let orden: Vec<String> = entradas.iter().map(|e| e.1.to_lowercase()).collect();
        let mut ordenado = orden.clone();
        ordenado.sort();
        assert_eq!(orden, ordenado);
    }
}

#[test]
fn the_catalog_includes_the_metrics_the_profile_already_uses() {
    let (_t, mut st) = estado();
    let todas: Vec<String> = etiquetas(&mut st).into_iter().map(|p| p.0).collect();
    for w in st.raw["widgets"].as_array().unwrap() {
        if let Some(m) = w["metric"].as_str() {
            assert!(todas.iter().any(|t| t == m), "{m}");
        }
    }
}

#[test]
fn the_catalog_works_without_any_sensor_backend() {
    let (_t, mut st) = estado();
    st.set_fabrica_catalogo(|| None);
    let todas: Vec<String> = etiquetas(&mut st).into_iter().map(|p| p.0).collect();
    assert!(todas.iter().any(|m| m == "cpu.load"));
    assert!(todas.iter().any(|m| m == "clock.time"));
}

#[test]
fn friendly_labels_win_over_the_generic_ones() {
    let (_t, mut st) = estado();
    for (mid, etiqueta) in etiquetas(&mut st) {
        if let Some(resto) = mid.strip_prefix("vol.") {
            let letra = resto.split('.').next().unwrap();
            assert!(etiqueta.contains(&format!("{letra}:")), "{mid} {etiqueta}");
        }
    }
}

#[test]
fn no_two_metrics_share_a_label_in_the_picker() {
    let (_t, mut st) = estado();
    let mut vistas = std::collections::HashMap::new();
    for (mid, etiqueta) in etiquetas(&mut st) {
        if let Some(otra) = vistas.insert(etiqueta.clone(), mid.clone()) {
            panic!("{mid} y {otra} comparten la etiqueta {etiqueta:?}");
        }
    }
}

// --- fondo y panel ---

#[test]
fn switching_background_type_leaves_it_valid() {
    let (_t, mut st) = estado();
    for tipo in ["solid", "gradient", "procedural", "sequence", "image"] {
        let errores = st.set_background_type(tipo);
        assert!(errores.is_empty(), "{tipo}: {errores:?}");
        assert_eq!(st.raw["background"]["type"], tipo);
    }
}

#[test]
fn switching_to_procedural_keeps_the_existing_stops() {
    let (_t, mut st) = estado();
    let antes = st.raw["background"]["stops"].clone();
    st.set_background_type("procedural");
    assert_eq!(st.raw["background"]["stops"], antes);
}

#[test]
fn background_fields_are_coerced() {
    let (_t, mut st) = estado();
    st.set_background_type("procedural");
    assert!(st.set_background_field("speed", "45").is_empty());
    assert_eq!(st.raw["background"]["speed"], json!(45.0));
    assert!(st.set_background_field("name", "pulse").is_empty());
    assert_eq!(st.raw["background"]["name"], "pulse");
}

#[test]
fn an_invalid_background_field_reports_and_does_not_save() {
    let (_t, mut st) = estado();
    let errores = st.set_background_field("color", "verde");
    assert!(!errores.is_empty());
    assert_eq!(st.save(), errores);
}

#[test]
fn stops_can_be_added_edited_and_removed() {
    let (_t, mut st) = estado();
    let n = st.stops().len();
    assert!(st.add_stop().is_empty());
    assert_eq!(st.stops().len(), n + 1);
    assert!(st.set_stop(0, "color", "#FF0000").is_empty());
    assert_eq!(st.stops()[0]["color"], "#FF0000");
    assert!(st.set_stop(0, "at", "0.25").is_empty());
    assert_eq!(st.stops()[0]["at"], json!(0.25));
    assert!(st.remove_stop(0).is_empty());
    assert_eq!(st.stops().len(), n);
}

#[test]
fn a_gradient_cannot_be_left_with_one_stop() {
    let (_t, mut st) = estado();
    while st.stops().len() > 2 {
        st.remove_stop(0);
    }
    assert!(!st.remove_stop(0).is_empty());
    assert_eq!(st.stops().len(), 2);
}

#[test]
fn panel_fields_are_editable_and_validated() {
    let (_t, mut st) = estado();
    assert!(st.set_panel_field("fps", "30").is_empty());
    assert_eq!(st.raw["panel"]["fps"].as_f64(), Some(30.0)); // fps se guarda como float, igual que Python
    assert!(st.set_panel_field("brightness", "70").is_empty());
    assert!(st.set_panel_field("fps", "120").iter().any(|e| e.contains("fps")));
}

#[test]
fn the_editor_publishes_the_background_fields_for_each_type() {
    let (_t, st) = estado();
    assert_eq!(st.background_fields(Some("solid")), ["color"]);
    let p = st.background_fields(Some("procedural"));
    assert!(["name", "speed", "period", "angle"].iter().all(|c| p.contains(c)));
    let s = st.background_fields(Some("sequence"));
    assert!(["src", "fps", "fit"].iter().all(|c| s.contains(c)));
    assert!(!s.contains(&"speed"));
}

// --- cajas y arrastre ---

#[test]
fn every_widget_has_a_bounding_box() {
    let (_t, mut st) = estado();
    for wid in st.widget_ids() {
        let c = st.widget_bbox(&wid).unwrap_or_else(|| panic!("{wid}"));
        assert!(c.2 > c.0 && c.3 > c.1, "{wid} {c:?}");
    }
}

#[test]
fn a_text_box_follows_the_rendered_text() {
    let (_t, mut st) = estado();
    let reloj = st.widget_bbox("clock").unwrap();
    let etiqueta = st.widget_bbox("cpu-temp-tag").unwrap();
    assert!(reloj.3 - reloj.1 > (etiqueta.3 - etiqueta.1) * 2, "{reloj:?} {etiqueta:?}");
}

#[test]
fn a_bar_box_is_its_declared_size() {
    let (_t, mut st) = estado();
    let barra = st.widget("cpu-bar").unwrap().clone();
    let c = st.widget_bbox("cpu-bar").unwrap();
    assert_eq!((c.0, c.1), (x(&st, "cpu-bar"), y(&st, "cpu-bar")));
    assert_eq!((c.2 - c.0, c.3 - c.1), (barra["w"].as_i64().unwrap(), barra["h"].as_i64().unwrap()));
}

#[test]
fn hit_test_finds_the_widget_under_the_point() {
    let (_t, mut st) = estado();
    let barra = st.widget("cpu-bar").unwrap().clone();
    let cx = x(&st, "cpu-bar") + barra["w"].as_i64().unwrap() / 2;
    let cy = y(&st, "cpu-bar") + barra["h"].as_i64().unwrap() / 2;
    assert_eq!(st.hit_test(cx, cy).as_deref(), Some("cpu-bar"));
}

#[test]
fn hit_test_returns_none_on_empty_space() {
    let (_t, mut st) = estado();
    assert_eq!(st.hit_test(300, 1460), None);
}

#[test]
fn hit_test_prefers_the_one_drawn_last() {
    let (_t, mut st) = estado();
    st.add_widget("rect", "tapa");
    for (k, v) in [("x", "24"), ("y", "316"), ("w", "272"), ("h", "16")] {
        st.set_field("tapa", k, v);
    }
    assert_eq!(st.hit_test(100, 320).as_deref(), Some("tapa"));
}

#[test]
fn dragging_moves_the_widget_to_the_point() {
    let (_t, mut st) = estado();
    let (x0, y0) = (x(&st, "cpu-load"), y(&st, "cpu-load"));
    st.begin_drag("cpu-load", x0 + 10, y0 + 5);
    st.drag_to(x0 + 40, y0 + 25);
    assert_eq!((x(&st, "cpu-load"), y(&st, "cpu-load")), (x0 + 30, y0 + 20));
    assert!(st.dirty);
}

#[test]
fn dragging_clamps_to_the_canvas() {
    let (_t, mut st) = estado();
    st.begin_drag("cpu-load", 20, 248);
    st.drag_to(-500, -500);
    assert!(x(&st, "cpu-load") >= 0 && y(&st, "cpu-load") >= 0);
    st.drag_to(9999, 9999);
    assert!(x(&st, "cpu-load") < st.raw["designed_for"]["width"].as_i64().unwrap());
    assert!(y(&st, "cpu-load") < st.raw["designed_for"]["height"].as_i64().unwrap());
}

// --- fuentes ---

#[test]
fn font_aliases_can_be_edited() {
    let (_t, mut st) = estado();
    assert!(st.set_font_field("hero", "size", "80").is_empty());
    assert_eq!(st.raw["fonts"]["hero"]["size"], json!(80));
    assert!(st.set_font_field("hero", "bold", "false").is_empty());
    assert_eq!(st.raw["fonts"]["hero"]["bold"], json!(false));
}

#[test]
fn adding_a_font_alias_is_valid_out_of_the_box() {
    let (_t, mut st) = estado();
    assert!(st.add_font("titulo").is_empty());
    assert!(st.raw["fonts"].get("titulo").is_some());
    assert!(st.save().is_empty());
}

#[test]
fn a_duplicate_font_alias_is_rejected() {
    let (_t, mut st) = estado();
    assert!(!st.add_font("hero").is_empty());
}

#[test]
fn a_font_in_use_cannot_be_removed() {
    let (_t, mut st) = estado();
    let errores = st.remove_font("hero");
    assert!(errores.iter().any(|e| e.contains("hero")));
    assert!(st.raw["fonts"].get("hero").is_some());
}

#[test]
fn an_unused_font_can_be_removed() {
    let (_t, mut st) = estado();
    st.add_font("unused");
    assert!(st.remove_font("unused").is_empty());
    assert!(st.raw["fonts"].get("unused").is_none());
}

#[test]
fn the_available_families_are_offered() {
    let (_t, mut st) = estado();
    let familias = st.font_families();
    assert!(familias.iter().any(|f| f.to_lowercase().contains("consol")));
    assert!(familias.iter().all(|f| !f.is_empty()));
}

// --- deshacer ---

#[test]
fn undo_reverts_the_last_change() {
    let (_t, mut st) = estado();
    let original = x(&st, "cpu-load");
    st.set_field("cpu-load", "x", "99");
    assert_eq!(x(&st, "cpu-load"), 99);
    assert!(st.undo());
    assert_eq!(x(&st, "cpu-load"), original);
}

#[test]
fn undo_with_nothing_to_undo_says_so() {
    let (_t, mut st) = estado();
    assert!(!st.undo());
}

#[test]
fn undo_walks_back_several_steps() {
    let (_t, mut st) = estado();
    let original = x(&st, "cpu-load");
    for v in ["10", "20", "30"] {
        st.set_field("cpu-load", "x", v);
    }
    for esperado in [20, 10, original] {
        st.undo();
        assert_eq!(x(&st, "cpu-load"), esperado);
    }
}

#[test]
fn a_whole_drag_is_one_undo_step() {
    let (_t, mut st) = estado();
    let x0 = x(&st, "cpu-load");
    st.begin_drag("cpu-load", x0, 248);
    for dx in 1..40 {
        st.drag_to(x0 + dx, 248);
    }
    st.end_drag();
    assert_ne!(x(&st, "cpu-load"), x0);
    assert!(st.undo());
    assert_eq!(x(&st, "cpu-load"), x0);
}

#[test]
fn undo_covers_adding_and_removing_widgets() {
    let (_t, mut st) = estado();
    let n = st.widget_ids().len();
    st.add_widget("rect", "nuevo");
    st.undo();
    assert_eq!(st.widget_ids().len(), n);
    st.remove_widget("cpu-load");
    st.undo();
    assert!(st.widget("cpu-load").is_some());
}

#[test]
fn undo_covers_the_background_and_the_fonts() {
    let (_t, mut st) = estado();
    let tipo = st.raw["background"]["type"].clone();
    st.set_background_type("solid");
    st.undo();
    assert_eq!(st.raw["background"]["type"], tipo);
    st.add_font("prueba");
    st.undo();
    assert!(st.raw["fonts"].get("prueba").is_none());
}

#[test]
fn the_undo_history_is_bounded() {
    let (_t, mut st) = estado();
    for i in 0..200 {
        st.set_field("cpu-load", "x", (20 + i % 50).to_string());
    }
    assert!(st.history_len() <= MAX_UNDO);
}

// --- reglas de color ---

#[test]
fn rules_are_listed_parsed() {
    let (_t, st) = estado();
    let reglas = st.rules("cpu-load");
    assert_eq!((reglas[0].op.as_str(), reglas[0].value.as_str()), (">", "90"));
    assert!(reglas[0].color.starts_with('#'));
}

#[test]
fn a_widget_without_rules_reports_an_empty_list() {
    let (_t, st) = estado();
    assert!(st.rules("cpu-bar").is_empty());
    assert!(st.rules("no-existe").is_empty());
}

#[test]
fn adding_a_rule_gives_something_valid() {
    let (_t, mut st) = estado();
    assert!(st.add_rule("cpu-temp").is_empty());
    assert_eq!(st.rules("cpu-temp").len(), 2);
    assert!(st.save().is_empty());
}

#[test]
fn editing_the_pieces_of_a_rule() {
    let (_t, mut st) = estado();
    assert!(st.set_rule("cpu-load", 0, "op", ">=").is_empty());
    assert!(st.set_rule("cpu-load", 0, "value", "75.5").is_empty());
    assert!(st.set_rule("cpu-load", 0, "color", "#00FF00").is_empty());
    let r = &st.rules("cpu-load")[0];
    assert_eq!((r.op.as_str(), r.value.as_str(), r.color.as_str()), (">=", "75.5", "#00FF00"));
    assert_eq!(st.widget("cpu-load").unwrap()["rules"][0]["when"], ">= 75.5");
}

#[test]
fn an_impossible_rule_is_reported_not_written_silently() {
    let (_t, mut st) = estado();
    let errores = st.set_rule("cpu-load", 0, "value", "no es un numero");
    assert!(errores.iter().any(|e| e.contains("rules") || e.contains("comparador")), "{errores:?}");
}

#[test]
fn a_bad_operator_is_refused() {
    let (_t, mut st) = estado();
    assert!(!st.set_rule("cpu-load", 0, "op", "=~").is_empty());
    assert_eq!(st.rules("cpu-load")[0].op, ">");
}

#[test]
fn removing_a_rule() {
    let (_t, mut st) = estado();
    let n = st.rules("cpu-load").len();
    assert!(st.remove_rule("cpu-load", 0).is_empty());
    assert_eq!(st.rules("cpu-load").len(), n - 1);
}

#[test]
fn rules_are_undoable() {
    let (_t, mut st) = estado();
    let n = st.rules("cpu-load").len();
    st.add_rule("cpu-load");
    st.undo();
    assert_eq!(st.rules("cpu-load").len(), n);
}

#[test]
fn the_operators_offered_are_the_ones_the_validator_accepts() {
    let (_t, mut st) = estado();
    for op in vmaxpanel::editor::state::RULE_OPERATORS {
        assert!(st.set_rule("cpu-load", 0, "op", op).is_empty(), "{op}");
    }
}

// --- pistas por tipo de fondo ---

#[test]
fn the_video_hint_says_ffmpeg_is_needed() {
    let pista = pista_fondo("video", || false);
    assert!(pista.contains("ffmpeg") && pista.contains("winget"));
}

#[test]
fn the_video_hint_confirms_ffmpeg_when_it_is_there() {
    let pista = pista_fondo("video", || true);
    assert!(pista.contains("ffmpeg") && !pista.contains("winget"));
}

#[test]
fn the_sequence_hint_explains_that_src_is_a_folder() {
    assert!(pista_fondo("sequence", || false).contains("folder"));
}

#[test]
fn a_static_background_has_no_hint() {
    assert_eq!(pista_fondo("solid", || false), "");
    assert_eq!(pista_fondo("gradient", || false), "");
}

// --- el árbol de widgets ---

fn filas(st: &mut EditorState) -> Vec<(String, String)> {
    st.widget_tree().into_iter().flat_map(|g| g.1).collect()
}

#[test]
fn the_widget_tree_groups_widgets_by_what_they_measure() {
    let (_t, mut st) = estado();
    let arbol: std::collections::HashMap<_, _> = st.widget_tree().into_iter().collect();
    assert!(arbol.contains_key("CPU") && arbol.contains_key("GPU"));
    assert!(arbol["CPU"].iter().any(|(w, _)| w == "cpu-load"));
}

#[test]
fn a_row_shows_the_friendly_name_and_the_id() {
    let (_t, mut st) = estado();
    let fila = filas(&mut st).into_iter().find(|f| f.0 == "cpu-load").unwrap().1;
    assert!(fila.contains("(cpu-load)"));
    assert!(!fila.split(" (").next().unwrap().trim().is_empty());
    assert_ne!(fila, "cpu-load");
}

#[test]
fn widgets_without_a_metric_land_in_their_own_group() {
    let (_t, mut st) = estado();
    let arbol: std::collections::HashMap<_, _> = st.widget_tree().into_iter().collect();
    assert!(arbol[DECORATION].iter().any(|(w, _)| {
        matches!(st.widget(w).unwrap()["type"].as_str(), Some("label" | "rect"))
    }));
}

#[test]
fn a_label_row_shows_the_text_it_draws() {
    let (_t, mut st) = estado();
    st.add_widget("label", "rotulo-sistema");
    st.set_field("rotulo-sistema", "text", "SYSTEM");
    let fila = filas(&mut st).into_iter().find(|f| f.0 == "rotulo-sistema").unwrap().1;
    assert!(fila.contains("SYSTEM"));
}

#[test]
fn the_tree_keeps_the_profile_order_inside_each_group() {
    let (_t, mut st) = estado();
    let orden = st.widget_ids();
    for (_, filas) in st.widget_tree() {
        let pos: Vec<usize> =
            filas.iter().map(|f| orden.iter().position(|w| *w == f.0).unwrap()).collect();
        assert!(pos.windows(2).all(|p| p[0] < p[1]), "{filas:?}");
    }
}

#[test]
fn every_widget_appears_exactly_once() {
    let (_t, mut st) = estado();
    let mut en_arbol: Vec<String> = filas(&mut st).into_iter().map(|f| f.0).collect();
    let mut todos = st.widget_ids();
    en_arbol.sort();
    todos.sort();
    assert_eq!(en_arbol, todos);
}

// --- zoom y grilla ---

#[test]
fn the_wheel_zooms_in_and_out() {
    assert!(zoom_step(1.0, true) > 1.0);
    assert!(zoom_step(1.0, false) < 1.0);
}

#[test]
fn the_zoom_stops_at_its_limits() {
    let mut k = 1.0;
    for _ in 0..100 {
        k = zoom_step(k, true);
    }
    assert_eq!(k, ZOOM_MAX);
    for _ in 0..200 {
        k = zoom_step(k, false);
    }
    assert_eq!(k, ZOOM_MIN);
}

#[test]
fn zooming_keeps_the_point_under_the_cursor_still() {
    assert!((vista_tras_zoom(200.0, 2.0, 50.0, 1000.0) - 0.35).abs() < 1e-9);
}

#[test]
fn the_view_never_leaves_the_document() {
    assert_eq!(vista_tras_zoom(0.0, 1.0, 500.0, 1000.0), 0.0);
    assert_eq!(vista_tras_zoom(5000.0, 1.0, 0.0, 1000.0), 1.0);
    assert_eq!(vista_tras_zoom(10.0, 1.0, 0.0, 0.0), 0.0);
}

#[test]
fn the_grid_lines_cover_the_whole_panel() {
    let (v, h) = lineas_grilla(320, 1480, 20);
    assert_eq!((v[0], h[0]), (0, 0));
    assert_eq!((*v.last().unwrap(), *h.last().unwrap()), (320, 1480));
    assert_eq!(v[1] - v[0], 20);
}

#[test]
fn a_grid_with_no_spacing_draws_nothing() {
    assert_eq!(lineas_grilla(320, 1480, 0), (vec![], vec![]));
    assert_eq!(lineas_grilla(320, 1480, -5), (vec![], vec![]));
}
