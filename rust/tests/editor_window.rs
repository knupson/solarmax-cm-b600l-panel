//! Port de `tests/test_editor_window.py`. La lógica se prueba sobre `EditorUi`; los gestos
//! (clics, arrastre, teclas, rueda) sobre egui sin ventana: `Context::run_ui` con
//! eventos sintéticos.

#[path = "support/editor.rs"]
mod perfil;
mod support;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Color32, Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape, pos2, vec2,
};
use perfil::{en_disco, estado, widget};
use serde_json::json;
use support::TempDir;
use vmaxpanel::editor::theme;
use vmaxpanel::editor::window::{Aplicacion, Escalador, PESTANAS, Pestana};
use vmaxpanel::paths::Anchor;
use vmaxpanel::editor::{Abandono, Campo, EditorUi, Opcion, Respuesta, Rol, geometria_inicial};

fn ventana() -> (TempDir, EditorUi) {
    let (t, st) = estado();
    (t, EditorUi::new(st))
}

fn campo(wid: &str, k: &str) -> Campo {
    Campo::Widget(wid.into(), k.into())
}

fn fondo(k: &str) -> Campo {
    Campo::Fondo(k.into())
}

fn x(ed: &EditorUi, wid: &str) -> i64 {
    ed.state.widget(wid).unwrap()["x"].as_i64().unwrap()
}

fn y(ed: &EditorUi, wid: &str) -> i64 {
    ed.state.widget(wid).unwrap()["y"].as_i64().unwrap()
}

fn sel(ed: &EditorUi) -> &str {
    ed.selected.as_deref().unwrap()
}

// --- egui sin ventana ---

struct Pantalla {
    _tmp: TempDir,
    ctx: egui::Context,
    app: Aplicacion,
    tam: egui::Vec2,
    t: f64,
    formas: Vec<Shape>,
    /// El cuadro siguiente trae el pedido de cierre del sistema.
    cerrando: bool,
    comandos: Vec<egui::ViewportCommand>,
}

fn aplanar(s: Shape, out: &mut Vec<Shape>) {
    match s {
        Shape::Vec(v) => v.into_iter().for_each(|s| aplanar(s, out)),
        otro => out.push(otro),
    }
}

impl Pantalla {
    fn nueva() -> Self {
        let (t, ed) = ventana();
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut p = Pantalla {
            _tmp: t,
            ctx,
            app: Aplicacion::new(ed),
            tam: vec2(1200.0, 900.0),
            t: 0.0,
            formas: vec![],
            cerrando: false,
            comandos: vec![],
        };
        p.cuadros(3);
        p
    }

    fn cuadro(&mut self, eventos: Vec<Event>, modifiers: Modifiers) {
        self.t += 0.1;
        let mut eventos = eventos;
        eventos.insert(0, Event::ModifiersChanged(modifiers));
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.tam)),
            time: Some(self.t),
            predicted_dt: 0.1,
            focused: true,
            events: eventos,
            ..Default::default()
        };
        if std::mem::take(&mut self.cerrando) {
            let raiz = input.viewports.entry(egui::ViewportId::ROOT).or_default();
            raiz.events.push(egui::ViewportEvent::Close);
        }
        let app = &mut self.app;
        let mut salida = self.ctx.run_ui(input, |ui| app.dibujar(ui));
        if let Some(v) = salida.viewport_output.get(&egui::ViewportId::ROOT) {
            self.comandos.extend(v.commands.iter().cloned());
        }
        self.formas.clear();
        for f in std::mem::take(&mut salida.shapes) {
            aplanar(f.shape, &mut self.formas);
        }
        salida.drop_without_applying_deltas();
    }

    fn cuadros(&mut self, n: usize) {
        for _ in 0..n {
            self.cuadro(vec![], Modifiers::NONE);
        }
    }

    fn textos(&self) -> Vec<(String, Rect)> {
        self.formas
            .iter()
            .filter_map(|s| match s {
                Shape::Text(t) => {
                    Some((t.galley.text().to_string(), t.galley.rect.translate(t.pos.to_vec2())))
                }
                _ => None,
            })
            .collect()
    }

    fn hay(&self, texto: &str) -> bool {
        self.textos().iter().any(|(t, _)| t.contains(texto))
    }

    fn boton(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
    }

    fn apretar(&mut self, pos: Pos2) {
        self.cuadro(vec![Event::PointerMoved(pos)], Modifiers::NONE);
        self.cuadro(vec![Self::boton(pos, true)], Modifiers::NONE);
    }

    fn soltar(&mut self, pos: Pos2) {
        self.cuadro(vec![Self::boton(pos, false)], Modifiers::NONE);
        self.cuadros(1);
    }

    fn clic(&mut self, pos: Pos2) {
        self.apretar(pos);
        self.soltar(pos);
    }

    fn tecla(&mut self, key: Key, modifiers: Modifiers) {
        let e = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
        self.cuadro(vec![e(true)], modifiers);
        self.cuadro(vec![e(false)], Modifiers::NONE);
    }

    fn rueda(&mut self, pos: Pos2, dy: f32, modifiers: Modifiers) {
        self.cuadro(vec![Event::PointerMoved(pos)], Modifiers::NONE);
        self.cuadro(
            vec![Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: vec2(0.0, dy),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers,
            }],
            modifiers,
        );
        self.cuadros(6);
    }

    fn seleccionar(&mut self, wid: &str) {
        self.app.ed.seleccionar(wid);
        self.cuadros(2);
    }

    /// El aviso se dibuja encima: su texto es el último con ese nombre.
    fn boton_del_aviso(&mut self, texto: &str) {
        let (_, r) = self.textos().into_iter().rfind(|(t, _)| t == texto).expect("sin botón");
        self.clic(r.center());
        self.cuadros(3);
    }

    /// Centro de la vista previa en pantalla.
    fn centro(&self) -> Pos2 {
        self.app.vista.center()
    }

    // Rectángulos con borde de color de acento (la marca de selección).
    fn marcas(&self) -> Vec<Rect> {
        let acento = theme::color(theme::palette(self.ctx.global_style().visuals.dark_mode).accent);
        self.formas
            .iter()
            .filter_map(|s| match s {
                Shape::Rect(r) if r.stroke.width == 2.0 && r.stroke.color == acento => Some(r.rect),
                _ => None,
            })
            .collect()
    }

    fn lineas(&self) -> usize {
        self.formas.iter().filter(|s| matches!(s, Shape::LineSegment { .. })).count()
    }

    fn marco_del_cuadro(&self) -> Rect {
        self.formas
            .iter()
            .find_map(|s| match s {
                Shape::Rect(r) if r.fill == Color32::BLACK => Some(r.rect),
                _ => None,
            })
            .expect("no se dibujó la vista previa")
    }
}

// --- selección y propiedades ---

#[test]
fn selecting_a_widget_shows_its_own_properties() {
    let (_t, mut ed) = ventana();
    ed.seleccionar("ssd-2");
    assert_eq!(sel(&ed), "ssd-2");
    assert_eq!(ed.valor(&campo("ssd-2", "metric")), "disk.temp.2");
    assert_eq!(ed.valor(&campo("ssd-2", "x")), x(&ed, "ssd-2").to_string());
}

#[test]
fn switching_selection_replaces_the_properties() {
    let mut p = Pantalla::nueva();
    p.seleccionar("clock");
    assert!(p.hay("format"));
    p.seleccionar("cpu-bar");
    assert!(!p.hay("format"), "una barra no tiene format");
    assert_eq!(p.app.ed.valor(&campo("cpu-bar", "w")), "272");
    assert!(p.hay("272"));
}

#[test]
fn editing_a_field_reaches_the_state() {
    let (_t, mut ed) = ventana();
    ed.seleccionar("cpu-load");
    ed.tipear(campo("cpu-load", "x"), "99");
    ed.confirmar(&campo("cpu-load", "x"));
    assert_eq!(x(&ed, "cpu-load"), 99);
    assert!(ed.state.dirty);
}

#[test]
fn moving_with_the_buttons_moves_the_selected_widget() {
    let (_t, mut ed) = ventana();
    ed.seleccionar("cpu-load");
    let x0 = x(&ed, "cpu-load");
    ed.mover(10, -5);
    assert_eq!(x(&ed, "cpu-load"), x0 + 10);
}

// `test_a_broken_callback_is_reported_instead_of_swallowed`: no aplica, egui no tiene
// callbacks que se traguen excepciones.

#[test]
fn adding_a_widget_selects_it_and_shows_its_properties() {
    let mut p = Pantalla::nueva();
    p.app.ed.agregar("rect");
    p.cuadros(2);
    assert_eq!(sel(&p.app.ed), "rect-nuevo");
    assert!(p.hay("fill"));
}

#[test]
fn saving_from_the_window_persists() {
    let (_t, mut ed) = ventana();
    ed.seleccionar("cpu-load");
    ed.tipear(campo("cpu-load", "color"), "#00FF00");
    ed.guardar();
    assert_eq!(widget(&en_disco(&ed.state), "cpu-load")["color"], "#00FF00");
}

#[test]
fn a_real_mouse_click_on_the_list_selects_that_widget() {
    let mut p = Pantalla::nueva();
    p.seleccionar("clock");
    let fila = p.textos().into_iter().find(|(t, _)| t.ends_with("(cpu-load)"));
    let (_, r) = fila.expect("la fila no está a la vista");
    p.clic(r.center());
    assert_eq!(sel(&p.app.ed), "cpu-load");
    assert!(p.hay("COLOUR BY VALUE"));
}

#[test]
fn arrows_move_the_widget_only_when_not_editing_a_field() {
    let mut p = Pantalla::nueva();
    p.seleccionar("cpu-load");
    let x0 = x(&p.app.ed, "cpu-load");
    let id = egui::Id::unique(("campo", &campo("cpu-load", "x")));
    p.ctx.memory_mut(|m| m.request_focus(id));
    p.cuadros(2);
    assert!(p.ctx.text_edit_focused(), "el campo x no tomó el foco");
    p.tecla(Key::ArrowLeft, Modifiers::NONE);
    assert_eq!(x(&p.app.ed, "cpu-load"), x0, "la flecha movió el widget mientras se escribía");
    p.ctx.memory_mut(|m| m.surrender_focus(id));
    p.cuadros(2);
    p.tecla(Key::ArrowLeft, Modifiers::NONE);
    assert_eq!(x(&p.app.ed, "cpu-load"), x0 - 1);
}

// --- vista previa ---

#[test]
fn the_preview_grows_with_the_window() {
    let mut p = Pantalla::nueva();
    p.tam = vec2(1200.0, 600.0);
    p.cuadros(3);
    let (chico, k) = (p.marco_del_cuadro().height(), p.app.ed.escala);
    p.tam = vec2(1400.0, 1000.0);
    p.cuadros(3);
    assert!(p.marco_del_cuadro().height() > chico);
    assert!(p.app.ed.escala > k);
}

#[test]
fn the_preview_keeps_the_panel_aspect_ratio() {
    let mut p = Pantalla::nueva();
    p.tam = vec2(1400.0, 1000.0);
    p.cuadros(3);
    let m = p.marco_del_cuadro();
    assert!((m.height() / m.width() - 1480.0 / 320.0).abs() < 0.05);
}

// `test_resizing_does_not_loop_forever`: no aplica, egui redibuja por cuadro y no hay
// eventos <Configure> encadenados.

// --- selector de métrica ---

fn metricas(ed: &mut EditorUi) -> Vec<Opcion> {
    ed.opciones_metrica()
}

#[test]
fn the_metric_field_is_a_picker_with_friendly_labels() {
    let mut p = Pantalla::nueva();
    p.seleccionar("cpu-load");
    let opciones = metricas(&mut p.app.ed);
    assert!(opciones.iter().any(|o| matches!(o, Opcion::Encabezado(_))));
    let visible = opciones
        .iter()
        .find_map(|o| match o {
            Opcion::Metrica { id, etiqueta } if id == "cpu.load" => Some(etiqueta.clone()),
            _ => None,
        })
        .unwrap();
    assert_ne!(visible, "cpu.load");
    assert!(visible.contains("CPU") || visible.to_lowercase().contains("carga"));
    assert!(p.hay(&visible), "el combo no muestra la etiqueta");
}

#[test]
fn choosing_from_the_picker_sets_the_metric_id() {
    let (_t, mut ed) = ventana();
    ed.seleccionar("cpu-load");
    let gpu = metricas(&mut ed)
        .into_iter()
        .find(|o| matches!(o, Opcion::Metrica { id, .. } if id.starts_with("gpu.")))
        .unwrap();
    ed.elegir_opcion(&gpu);
    assert!(ed.state.widget("cpu-load").unwrap()["metric"].as_str().unwrap().starts_with("gpu."));
    assert!(ed.state.dirty);
}

#[test]
fn a_group_header_is_not_selectable_as_a_metric() {
    let (_t, mut ed) = ventana();
    ed.seleccionar("cpu-load");
    let antes = ed.state.widget("cpu-load").unwrap()["metric"].clone();
    ed.elegir_opcion(&Opcion::Encabezado("CPU".into()));
    assert_eq!(ed.state.widget("cpu-load").unwrap()["metric"], antes);
    assert!(ed.state.errors.is_empty());
}

// --- pestañas ---

#[test]
fn the_window_has_tabs_for_widgets_background_and_panel() {
    let nombres: Vec<_> = PESTANAS.iter().map(|p| p.1).collect();
    assert_eq!(nombres, ["Widgets", "Background", "Fonts", "Panel"]);
}

#[test]
fn the_background_tab_shows_the_fields_of_the_current_type() {
    let mut p = Pantalla::nueva();
    p.app.pestana = Pestana::Fondo;
    p.cuadros(3);
    assert!(p.hay("gradient") && p.hay("angle"));
    assert!(!p.hay("speed"));
}

#[test]
fn switching_the_type_in_the_ui_redraws_the_fields() {
    let mut p = Pantalla::nueva();
    p.app.pestana = Pestana::Fondo;
    p.app.ed.elegir_tipo_fondo("procedural");
    p.cuadros(3);
    assert_eq!(p.app.ed.state.raw["background"]["type"], "procedural");
    assert!(p.hay("name") && p.hay("speed") && p.hay("period"));
    assert!(p.app.ed.state.errors.is_empty());
}

#[test]
fn the_stops_editor_lists_one_row_per_stop() {
    let mut p = Pantalla::nueva();
    p.app.pestana = Pestana::Fondo;
    p.cuadros(3);
    let filas = |p: &Pantalla| p.textos().iter().filter(|(t, _)| t == "−").count();
    assert_eq!(filas(&p), p.app.ed.state.stops().len());
    p.app.ed.agregar_parada();
    p.cuadros(3);
    assert_eq!(filas(&p), p.app.ed.state.stops().len());
}

#[test]
fn editing_a_stop_from_the_ui_reaches_the_state() {
    let (_t, mut ed) = ventana();
    let c = Campo::Parada(0, "color".into());
    ed.tipear(c.clone(), "#FF0000");
    ed.confirmar(&c);
    assert_eq!(ed.state.stops()[0]["color"], "#FF0000");
    assert!(ed.state.dirty);
}

#[test]
fn the_panel_tab_edits_fps() {
    let (_t, mut ed) = ventana();
    let c = Campo::Panel("fps".into());
    ed.tipear(c.clone(), "30");
    ed.confirmar(&c);
    assert_eq!(ed.state.raw["panel"]["fps"].as_f64(), Some(30.0));
}

#[test]
fn an_animated_background_shows_a_hint_about_the_preview() {
    let mut p = Pantalla::nueva();
    p.app.pestana = Pestana::Fondo;
    p.app.ed.elegir_tipo_fondo("procedural");
    p.cuadros(3);
    assert!(p.hay("animate"));
}

// --- clic y arrastre sobre la vista previa ---

#[test]
fn clicking_the_preview_selects_that_widget() {
    let mut p = Pantalla::nueva();
    let punto = p.app.a_pantalla(x(&p.app.ed, "cpu-bar") + 100, y(&p.app.ed, "cpu-bar") + 8);
    p.clic(punto);
    assert_eq!(sel(&p.app.ed), "cpu-bar");
    assert!(!p.app.ed.state.dirty, "un clic sin mover no ensucia");
}

#[test]
fn dragging_on_the_preview_moves_the_widget() {
    let mut p = Pantalla::nueva();
    let (x0, y0) = (x(&p.app.ed, "cpu-load"), y(&p.app.ed, "cpu-load"));
    let desde = p.app.a_pantalla(x0 + 5, y0 + 20);
    let hasta = p.app.a_pantalla(x0 + 45, y0 + 20);
    p.apretar(desde);
    p.cuadro(vec![Event::PointerMoved(hasta)], Modifiers::NONE);
    p.soltar(hasta);
    assert!(x(&p.app.ed, "cpu-load") > x0 + 20);
    assert!(p.app.ed.state.dirty);
}

#[test]
fn clicking_empty_space_keeps_the_selection() {
    let mut p = Pantalla::nueva();
    p.seleccionar("cpu-load");
    let punto = p.app.a_pantalla(310, 1470);
    p.clic(punto);
    assert_eq!(sel(&p.app.ed), "cpu-load");
}

#[test]
fn screen_and_panel_coordinates_round_trip() {
    let p = Pantalla::nueva();
    for (x, y) in [(0, 0), (100, 400), (319, 1479)] {
        let (vx, vy) = p.app.a_panel(p.app.a_pantalla(x, y));
        assert!((vx - x).abs() <= 2 && (vy - y).abs() <= 2, "{x},{y} -> {vx},{vy}");
    }
}

// --- fuentes ---

#[test]
fn there_is_a_fonts_tab() {
    assert!(PESTANAS.iter().any(|p| p.0 == Pestana::Fuentes && p.1 == "Fonts"));
}

#[test]
fn the_fonts_tab_lists_one_row_per_alias() {
    let mut p = Pantalla::nueva();
    p.app.pestana = Pestana::Fuentes;
    p.cuadros(3);
    for alias in p.app.ed.state.fonts() {
        assert!(p.textos().iter().any(|(t, _)| *t == alias), "{alias}");
    }
}

#[test]
fn editing_a_font_size_from_the_ui_reaches_the_state() {
    let (_t, mut ed) = ventana();
    let c = Campo::Fuente("tag".into());
    ed.tipear(c.clone(), "18");
    ed.confirmar(&c);
    assert_eq!(ed.state.raw["fonts"]["tag"]["size"], json!(18));
    assert!(ed.state.dirty);
}

#[test]
fn removing_a_font_in_use_reports_instead_of_breaking() {
    let (_t, mut ed) = ventana();
    ed.borrar_fuente("hero");
    assert!(ed.state.raw["fonts"].get("hero").is_some());
    assert!(ed.estado.0.contains("hero"));
    assert_eq!(ed.estado.1, Rol::Error);
}

#[test]
fn the_family_picker_offers_installed_families() {
    let (_t, mut ed) = ventana();
    let familias = ed.state.font_families();
    assert!(familias.len() > 5);
    assert!(familias.iter().any(|f| f.to_lowercase().contains("consol")));
}

// --- deshacer ---

#[test]
fn control_z_undoes_from_the_window() {
    let mut p = Pantalla::nueva();
    p.seleccionar("cpu-load");
    let x0 = x(&p.app.ed, "cpu-load");
    p.app.ed.mover(20, 0);
    assert_eq!(x(&p.app.ed, "cpu-load"), x0 + 20);
    p.tecla(Key::Z, Modifiers::COMMAND);
    assert_eq!(x(&p.app.ed, "cpu-load"), x0);
}

#[test]
fn undo_refreshes_the_fields_and_the_preview() {
    let (_t, mut ed) = ventana();
    ed.seleccionar("cpu-load");
    ed.tipear(campo("cpu-load", "x"), "222");
    ed.confirmar(&campo("cpu-load", "x"));
    let rev = ed.revision;
    ed.deshacer();
    assert_ne!(ed.texto(&campo("cpu-load", "x")), "222");
    assert_eq!(ed.texto(&campo("cpu-load", "x")), x(&ed, "cpu-load").to_string());
    assert!(ed.revision > rev);
}

#[test]
fn undo_with_empty_history_says_so_in_the_status() {
    let (_t, mut ed) = ventana();
    ed.deshacer();
    assert!(ed.estado.0.contains("undo"));
}

// --- reglas ---

#[test]
fn the_rules_editor_appears_only_for_text_widgets() {
    let mut p = Pantalla::nueva();
    p.seleccionar("cpu-load");
    assert!(p.hay("COLOUR BY VALUE"));
    p.seleccionar("cpu-bar");
    assert!(!p.hay("COLOUR BY VALUE"));
}

#[test]
fn editing_a_rule_from_the_ui_reaches_the_state() {
    let (_t, mut ed) = ventana();
    ed.seleccionar("cpu-load");
    let c = Campo::Regla("cpu-load".into(), 0, "value".into());
    ed.tipear(c.clone(), "70");
    ed.confirmar(&c);
    assert_eq!(ed.state.rules("cpu-load")[0].value, "70");
    assert!(ed.state.dirty);
}

#[test]
fn adding_and_removing_a_rule_from_the_ui() {
    let (_t, mut ed) = ventana();
    ed.seleccionar("cpu-temp");
    let n = ed.state.rules("cpu-temp").len();
    ed.agregar_regla();
    assert_eq!(ed.state.rules("cpu-temp").len(), n + 1);
    ed.borrar_regla(n);
    assert_eq!(ed.state.rules("cpu-temp").len(), n);
}

#[test]
fn a_rule_that_would_break_the_layout_is_reported() {
    let (_t, mut ed) = ventana();
    ed.seleccionar("cpu-load");
    let c = Campo::Regla("cpu-load".into(), 0, "value".into());
    ed.tipear(c.clone(), "no");
    ed.confirmar(&c);
    assert!(ed.state.errors.is_empty()); // se revirtió
    assert_eq!(ed.estado.1, Rol::Error); // y lo dijo
    assert_eq!(ed.texto(&c), "90");
}

// --- exportar e importar ---

#[test]
fn exporting_from_the_editor_writes_a_bundle() {
    let (t, mut ed) = ventana();
    let destino = t.path().join("salida.vmaxpanel");
    ed.exportar_a(&destino);
    assert!(destino.exists(), "{}", ed.estado.0);
    assert!(ed.estado.0.contains("salida.vmaxpanel"));
}

#[test]
fn exporting_with_unsaved_changes_refuses_and_says_why() {
    let (t, mut ed) = ventana();
    ed.seleccionar("cpu-load");
    ed.mover(5, 0);
    let destino = t.path().join("should-not.vmaxpanel");
    ed.exportar_a(&destino);
    assert!(!destino.exists());
    assert!(ed.estado.0.contains("unsaved"));
}

#[test]
fn exporting_over_an_existing_file_refuses() {
    let (t, mut ed) = ventana();
    let destino = t.path().join("already-here.vmaxpanel");
    std::fs::write(&destino, b"something").unwrap();
    ed.exportar_a(&destino);
    assert_eq!(std::fs::read(&destino).unwrap(), b"something");
    assert!(ed.estado.0.contains("already exists"));
}

#[test]
fn importing_from_the_editor_loads_the_imported_profile() {
    let (t, mut ed) = ventana();
    let zip = t.path().join("b.vmaxpanel");
    ed.exportar_a(&zip);
    ed.perfiles_dir = t.path().join("perfiles");
    ed.assets_dir = t.path().join("a2");
    ed.importar_de(&zip);
    assert_eq!(ed.state.path.parent(), Some(ed.perfiles_dir.as_path()), "{}", ed.estado.0);
    assert!(ed.state.raw["name"].is_string());
    assert!(ed.estado.0.contains("imported"));
}

#[test]
fn a_bad_bundle_reports_in_the_status_bar_and_keeps_editing() {
    let (t, mut ed) = ventana();
    let falso = t.path().join("x.vmaxpanel");
    std::fs::write(&falso, b"no soy un zip").unwrap();
    let antes = ed.state.path.clone();
    ed.importar_de(&falso);
    assert_eq!(ed.state.path, antes);
    assert!(ed.estado.0.contains("not a readable bundle"), "{}", ed.estado.0);
}

// --- barra de acciones ---

#[test]
fn the_save_button_is_not_trapped_inside_the_widgets_tab() {
    let mut p = Pantalla::nueva();
    for (pestana, _) in PESTANAS {
        p.app.pestana = pestana;
        p.cuadros(2);
        assert!(p.hay("Save") && p.hay("no errors"), "{pestana:?}");
    }
}

#[test]
fn changing_the_background_and_saving_persists_it() {
    let (_t, mut ed) = ventana();
    ed.elegir_tipo_fondo("solid");
    ed.tipear(fondo("color"), "#123456");
    ed.guardar();
    assert_eq!(en_disco(&ed.state)["background"]["color"], "#123456");
}

#[test]
fn a_pending_widget_field_is_committed_on_save() {
    // Con la ventana: se escribe en el campo y se hace clic directo en Save.
    let mut p = Pantalla::nueva();
    p.seleccionar("cpu-load");
    let id = egui::Id::unique(("campo", &campo("cpu-load", "x")));
    p.ctx.memory_mut(|m| m.request_focus(id));
    p.cuadros(2);
    p.tecla(Key::A, Modifiers::COMMAND);
    p.cuadro(vec![Event::Text("77".into())], Modifiers::NONE);
    assert_ne!(x(&p.app.ed, "cpu-load"), 77, "todavía no se aplicó");
    let (_, r) = p.textos().into_iter().find(|(t, _)| t == "Save").unwrap();
    p.clic(r.center());
    assert_eq!(widget(&en_disco(&p.app.ed.state), "cpu-load")["x"], json!(77));
}

#[test]
fn discarding_also_drops_what_was_typed_but_not_applied() {
    let (_t, mut ed) = ventana();
    ed.seleccionar("cpu-load");
    let x0 = x(&ed, "cpu-load");
    ed.tipear(campo("cpu-load", "x"), "999");
    ed.descartar();
    ed.guardar();
    assert_eq!(widget(&en_disco(&ed.state), "cpu-load")["x"], json!(x0));
}

#[test]
fn unsaved_changes_are_visible_in_the_title() {
    let (_t, mut ed) = ventana();
    assert!(!ed.titulo().contains("unsaved"));
    ed.seleccionar("cpu-load");
    ed.mover(3, 0);
    assert!(ed.titulo().contains("unsaved"));
    ed.guardar();
    assert!(!ed.titulo().contains("unsaved"));
}

// --- archivo del fondo ---

#[test]
fn choosing_an_asset_outside_the_project_copies_it_in() {
    let (t, mut ed) = ventana();
    let origen = t.path().join("mi video.mp4");
    std::fs::write(&origen, b"contenido").unwrap();
    ed.assets_dir = t.path().join("assets");
    assert_eq!(ed.usar_asset(&origen).as_deref(), Some("mi video.mp4"));
    assert_eq!(std::fs::read(ed.assets_dir.join("mi video.mp4")).unwrap(), b"contenido");
    assert_eq!(ed.state.raw["background"]["src"], "mi video.mp4");
}

#[test]
fn choosing_an_asset_already_inside_does_not_duplicate_it() {
    let (t, mut ed) = ventana();
    ed.assets_dir = t.path().join("assets");
    std::fs::create_dir_all(ed.assets_dir.join("fondos")).unwrap();
    let dentro = ed.assets_dir.join("fondos").join("already-here.mp4");
    std::fs::write(&dentro, b"x").unwrap();
    assert_eq!(ed.usar_asset(&dentro).as_deref(), Some("fondos/already-here.mp4"));
    assert_eq!(std::fs::read_dir(ed.assets_dir.join("fondos")).unwrap().count(), 1);
}

#[test]
fn a_name_collision_with_other_content_does_not_overwrite() {
    let (t, mut ed) = ventana();
    ed.assets_dir = t.path().join("assets");
    std::fs::create_dir_all(&ed.assets_dir).unwrap();
    std::fs::write(ed.assets_dir.join("fondo.mp4"), b"the one already there").unwrap();
    let otro = t.path().join("another folder").join("fondo.mp4");
    std::fs::create_dir_all(otro.parent().unwrap()).unwrap();
    std::fs::write(&otro, b"the new one").unwrap();
    assert_eq!(ed.usar_asset(&otro).as_deref(), Some("fondo-2.mp4"));
    assert_eq!(std::fs::read(ed.assets_dir.join("fondo.mp4")).unwrap(), b"the one already there");
    assert_eq!(std::fs::read(ed.assets_dir.join("fondo-2.mp4")).unwrap(), b"the new one");
}

#[test]
fn choosing_the_same_file_twice_reuses_the_copy() {
    let (t, mut ed) = ventana();
    ed.assets_dir = t.path().join("assets");
    let origen = t.path().join("v.mp4");
    std::fs::write(&origen, b"igual").unwrap();
    assert_eq!(ed.usar_asset(&origen).as_deref(), Some("v.mp4"));
    assert_eq!(ed.usar_asset(&origen).as_deref(), Some("v.mp4"));
    assert_eq!(std::fs::read_dir(&ed.assets_dir).unwrap().count(), 1);
}

#[test]
fn choosing_a_folder_for_a_sequence_copies_the_whole_folder() {
    let (t, mut ed) = ventana();
    ed.assets_dir = t.path().join("assets");
    let carpeta = t.path().join("cuadros");
    std::fs::create_dir_all(&carpeta).unwrap();
    for i in 0..3 {
        std::fs::write(carpeta.join(format!("{i}.png")), b"x").unwrap();
    }
    assert_eq!(ed.usar_asset(&carpeta).as_deref(), Some("cuadros"));
    assert_eq!(std::fs::read_dir(ed.assets_dir.join("cuadros")).unwrap().count(), 3);
}

#[test]
fn a_missing_asset_is_reported_and_changes_nothing() {
    let (t, mut ed) = ventana();
    let antes = ed.state.raw["background"].clone();
    ed.assets_dir = t.path().join("assets");
    assert_eq!(ed.usar_asset(&t.path().join("no-existe.mp4")), None);
    assert_eq!(ed.state.raw["background"], antes);
    assert!(ed.estado.0.contains("no-existe.mp4"));
}

#[test]
fn the_choose_button_appears_only_for_backgrounds_with_a_file() {
    let mut p = Pantalla::nueva();
    p.app.pestana = Pestana::Fondo;
    p.app.ed.elegir_tipo_fondo("solid");
    p.cuadros(3);
    assert!(!p.hay("Choose"));
    p.app.ed.elegir_tipo_fondo("video");
    p.cuadros(3);
    assert!(p.hay("Choose"));
}

// --- tamaño inicial ---

#[test]
fn the_window_opens_big_enough_to_see_the_preview() {
    let (w, h) = geometria_inicial(1920.0, 1080.0);
    assert!(h >= 900.0 && w >= 1000.0);
    assert!(h <= 1080.0 && w <= 1920.0);
}

#[test]
fn the_initial_size_fits_a_small_screen() {
    let (w, h) = geometria_inicial(1366.0, 768.0);
    assert!(w <= 1366.0 && h <= 768.0);
}

// --- zoom, marca de selección y grilla ---

#[test]
fn control_and_the_wheel_zoom_the_preview() {
    let mut p = Pantalla::nueva();
    let antes = p.app.ed.escala;
    let c = p.centro();
    p.rueda(c, 1.0, Modifiers::COMMAND);
    assert!(p.app.ed.escala > antes);
    p.rueda(c, -1.0, Modifiers::COMMAND);
    p.rueda(c, -1.0, Modifiers::COMMAND);
    assert!(p.app.ed.escala < antes);
}

#[test]
fn the_wheel_on_its_own_scrolls_and_does_not_zoom() {
    let mut p = Pantalla::nueva();
    p.app.ed.zoom_a(2.0);
    p.cuadros(3);
    let arriba = p.app.desplazamiento.y;
    let c = p.centro();
    p.rueda(c, -3.0, Modifiers::NONE);
    assert_eq!(p.app.ed.escala, 2.0);
    assert!(p.app.desplazamiento.y > arriba);
}

#[test]
fn the_zoom_survives_a_redraw() {
    let mut p = Pantalla::nueva();
    p.app.ed.zoom_a(2.0);
    p.cuadros(2);
    let nx = (x(&p.app.ed, "cpu-load") + 4).to_string();
    p.app.ed.tipear(campo("cpu-load", "x"), nx);
    p.cuadros(3);
    assert_eq!(p.app.ed.escala, 2.0);
}

#[test]
fn control_zero_goes_back_to_fitting() {
    let mut p = Pantalla::nueva();
    let cabe = p.app.ed.escala;
    p.app.ed.zoom_a(3.0);
    p.cuadros(3);
    p.tecla(Key::Num0, Modifiers::COMMAND);
    p.cuadros(3);
    assert_eq!(p.app.ed.zoom, None);
    assert!((p.app.ed.escala - cabe).abs() < 0.02, "{cabe} {}", p.app.ed.escala);
}

#[test]
fn the_selected_widget_is_outlined_on_the_preview() {
    let mut p = Pantalla::nueva();
    p.seleccionar("cpu-bar");
    let caja = p.app.ed.state.widget_bbox("cpu-bar").unwrap();
    let marcas = p.marcas();
    assert_eq!(marcas.len(), 1);
    let (a, b) = (p.app.a_pantalla(caja.0, caja.1), p.app.a_pantalla(caja.2, caja.3));
    assert!(marcas[0].min.distance(a) <= 2.0 && marcas[0].max.distance(b) <= 2.0);
}

#[test]
fn the_outline_follows_the_selection() {
    let mut p = Pantalla::nueva();
    p.seleccionar("cpu-load");
    let primera = p.marcas();
    p.seleccionar("gpu-load");
    assert_ne!(primera, p.marcas());
}

#[test]
fn the_outline_is_not_part_of_the_rendered_frame() {
    let (_t, mut ed) = ventana();
    let sin = ed.state.preview();
    ed.grilla = true;
    ed.seleccionar("cpu-bar");
    assert!(sin.data() == ed.state.preview().data());
}

#[test]
fn the_grid_turns_on_and_off() {
    let mut p = Pantalla::nueva();
    let base = p.lineas();
    p.app.ed.grilla = true;
    p.cuadros(2);
    assert!(p.lineas() > base + 10);
    p.app.ed.grilla = false;
    p.cuadros(2);
    assert_eq!(p.lineas(), base);
}

#[test]
fn the_grid_is_not_written_into_the_profile() {
    let mut p = Pantalla::nueva();
    p.app.ed.grilla = true;
    p.cuadros(2);
    assert!(!p.app.ed.state.raw.to_string().contains("grid\":"));
    assert!(!p.app.ed.state.dirty);
}

#[test]
fn clicking_while_scrolled_selects_the_right_widget() {
    let mut p = Pantalla::nueva();
    p.app.ed.zoom_a(1.5);
    p.cuadros(3);
    let c = p.centro();
    let destino = (x(&p.app.ed, "gpu-load") + 5, y(&p.app.ed, "gpu-load") + 20);
    for _ in 0..30 {
        p.rueda(c, -1.0, Modifiers::NONE);
        if p.app.vista.shrink(20.0).contains(p.app.a_pantalla(destino.0, destino.1)) {
            break;
        }
    }
    assert!(p.app.desplazamiento.y > 0.0);
    let punto = p.app.a_pantalla(destino.0, destino.1);
    assert!(p.app.vista.contains(punto), "gpu-load quedó fuera de la vista: {punto:?}");
    p.clic(punto);
    assert_eq!(sel(&p.app.ed), "gpu-load");
}

// `test_the_group_row_ids_carry_no_control_characters`: no aplica, los ids de egui no
// pasan por Tcl.

#[test]
fn a_widget_whose_id_looks_like_a_group_is_still_selectable() {
    let (_t, mut ed) = ventana();
    ed.agregar("text");
    let nuevo = sel(&ed).to_string();
    for w in ed.state.raw["widgets"].as_array_mut().unwrap() {
        if w["id"] == nuevo.as_str() {
            w["id"] = json!("::group::impostor");
        }
    }
    ed.refrescar(false);
    ed.seleccionar("::group::impostor");
    assert_eq!(sel(&ed), "::group::impostor");
}

#[test]
fn a_click_that_misses_leaves_pointer_free() {
    let mut p = Pantalla::nueva();
    p.seleccionar("cpu-load");
    let x0 = x(&p.app.ed, "cpu-load");
    p.apretar(pos2(5.0, 5.0));
    p.cuadro(vec![Event::PointerMoved(p.centro())], Modifiers::NONE);
    p.soltar(p.centro());
    assert_eq!(x(&p.app.ed, "cpu-load"), x0, "arrastrar desde fuera no mueve nada");
}

// --- barras de desplazamiento ---

/// Zoom 2x y la ventana a una altura que deja `wid` justo detrás del borde inferior (o
/// derecho) de la vista, que es donde va la barra flotante.
fn arrastrar_barra(horizontal: bool) {
    let mut p = Pantalla::nueva();
    let wid = if horizontal { "cpu-temp" } else { "cpu-bar" };
    p.app.ed.zoom_a(2.0);
    p.cuadros(3);
    let c = p.app.ed.state.widget_bbox(wid).unwrap();
    let medio = (c.1 + c.3) as f32; // centro en y, ya a 2x
    let punto = if horizontal {
        let alto = p.tam.y + (medio + 3.0 - p.app.area.height());
        p.tam.y = alto;
        p.cuadros(4);
        pos2(p.app.vista.min.x + 2.0 * c.0 as f32 + 8.0, p.app.area.max.y - 3.0)
    } else {
        p.tam.y = 900.0;
        p.cuadros(4);
        let c2 = p.app.vista.center();
        for _ in 0..40 {
            if p.app.a_pantalla(c.0, (c.1 + c.3) / 2).y < p.app.vista.min.y + 120.0 {
                break;
            }
            p.rueda(c2, -0.5, Modifiers::NONE);
        }
        pos2(p.app.area.max.x - 3.0, p.app.a_pantalla(c.0, (c.1 + c.3) / 2).y)
    };
    let debajo = p.app.a_panel(punto);
    assert!(
        debajo.0 >= c.0 && debajo.0 <= c.2 && debajo.1 >= c.1 && debajo.1 <= c.3,
        "el punto {debajo:?} no cae sobre {wid} {c:?}"
    );
    let antes = p.app.ed.state.raw.clone();
    let scroll = p.app.desplazamiento;
    let destino = punto + if horizontal { vec2(100.0, 0.0) } else { vec2(0.0, 100.0) };

    p.apretar(punto);
    p.cuadro(vec![Event::PointerMoved(destino)], Modifiers::NONE);
    p.cuadros(2);
    p.soltar(destino);

    assert_eq!(p.app.ed.state.raw, antes, "arrastrar la barra movió un widget");
    assert!(!p.app.ed.state.dirty);
    assert!(!p.app.ed.state.undo(), "quedó una entrada de deshacer");
    let d = p.app.desplazamiento - scroll;
    // Un clic fuera del tirador salta hasta ahí: el sentido depende de dónde estaba.
    assert!(if horizontal { d.x } else { d.y }.abs() > 20.0, "la barra no desplazó: {d:?}");
}

#[test]
fn dragging_the_horizontal_scrollbar_does_not_drag_the_widget_underneath() {
    arrastrar_barra(true);
}

#[test]
fn dragging_the_vertical_scrollbar_does_not_drag_the_widget_underneath() {
    arrastrar_barra(false);
}

// --- hilo de la vista previa ---

#[test]
fn the_preview_is_rescaled_off_the_ui_thread() {
    let mut p = Pantalla::nueva();
    let llamadas = Arc::new(Mutex::new(Vec::new()));
    let anotar = llamadas.clone();
    let escalar: Escalador = Arc::new(move |img, w, h| {
        anotar.lock().unwrap().push((std::thread::current().id(), [w as usize, h as usize]));
        image::imageops::resize(img, w, h, image::imageops::FilterType::Nearest)
    });
    let ancla = Anchor::at(p._tmp.path());
    p.app.iniciar_vista_previa(&p.ctx, ancla, escalar);

    for zoom in [0.36, 0.5] {
        p.app.ed.zoom_a(zoom);
        let meta = [(320.0 * zoom).round() as usize, (1480.0 * zoom).round() as usize];
        let fin = Instant::now() + Duration::from_secs(30);
        while p.app.medida_textura() != Some(meta) {
            assert!(Instant::now() < fin, "no llegó {meta:?}: {:?}", p.app.medida_textura());
            p.cuadros(1);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(llamadas.lock().unwrap().iter().any(|(_, m)| *m == meta));
    }
    let interfaz = std::thread::current().id();
    assert!(llamadas.lock().unwrap().iter().all(|(h, _)| *h != interfaz));
}

// --- cambios sin guardar ---

fn sucia() -> (TempDir, EditorUi) {
    let (t, mut ed) = ventana();
    ed.seleccionar("cpu-load");
    ed.mover(5, 0);
    (t, ed)
}

#[test]
fn a_clean_editor_leaves_without_asking() {
    let (_t, mut ed) = ventana();
    assert!(ed.pedir(Abandono::Cerrar));
    assert_eq!(ed.por_confirmar, None);
}

#[test]
fn a_dirty_editor_asks_and_cancel_keeps_the_edits() {
    let (_t, mut ed) = sucia();
    let x1 = x(&ed, "cpu-load");
    assert!(!ed.pedir(Abandono::Cerrar));
    assert_eq!(ed.por_confirmar, Some(Abandono::Cerrar));
    assert_eq!(ed.responder(Respuesta::Cancelar), None);
    assert_eq!(ed.por_confirmar, None);
    assert!(ed.state.dirty);
    assert_eq!(x(&ed, "cpu-load"), x1);
}

#[test]
fn discard_proceeds_without_writing() {
    let (_t, mut ed) = sucia();
    let disco = en_disco(&ed.state);
    ed.pedir(Abandono::Cerrar);
    assert_eq!(ed.responder(Respuesta::Descartar), Some(Abandono::Cerrar));
    assert_eq!(en_disco(&ed.state), disco);
}

#[test]
fn save_writes_and_proceeds() {
    let (_t, mut ed) = sucia();
    let x1 = x(&ed, "cpu-load");
    ed.pedir(Abandono::Cerrar);
    assert_eq!(ed.responder(Respuesta::Guardar), Some(Abandono::Cerrar));
    assert_eq!(widget(&en_disco(&ed.state), "cpu-load")["x"], json!(x1));
}

#[test]
fn a_save_that_fails_does_not_proceed() {
    let (_t, mut ed) = sucia();
    ed.tipear(campo("cpu-load", "color"), "no es un color");
    ed.pedir(Abandono::Cerrar);
    assert_eq!(ed.responder(Respuesta::Guardar), None);
    assert!(ed.state.dirty);
    assert_eq!(ed.estado.1, Rol::Error);
}

#[test]
fn what_was_typed_but_not_applied_counts_as_unsaved() {
    let (_t, mut ed) = ventana();
    ed.seleccionar("cpu-load");
    ed.tipear(campo("cpu-load", "x"), "99");
    assert!(!ed.pedir(Abandono::Cerrar));
}

#[test]
fn importing_over_unsaved_changes_waits_for_the_answer() {
    let (t, mut ed) = ventana();
    let zip = t.path().join("b.vmaxpanel");
    ed.exportar_a(&zip);
    ed.perfiles_dir = t.path().join("perfiles");
    ed.assets_dir = t.path().join("a2");
    let antes = ed.state.path.clone();
    ed.seleccionar("cpu-load");
    ed.mover(5, 0);

    ed.pedir_importar(&zip);
    assert_eq!(ed.state.path, antes, "importó sin preguntar");
    assert_eq!(ed.por_confirmar, Some(Abandono::Importar(zip.clone())));
    assert!(!ed.perfiles_dir.exists());
}

#[test]
fn closing_a_dirty_window_is_cancelled_and_asks() {
    let mut p = Pantalla::nueva();
    p.seleccionar("cpu-load");
    p.app.ed.mover(5, 0);
    p.cerrando = true;
    p.cuadros(3);
    assert!(p.comandos.contains(&egui::ViewportCommand::CancelClose));
    assert!(p.hay("Unsaved changes") && p.hay("Discard") && p.hay("Cancel"));

    // Con la pregunta abierta las flechas no tocan el perfil.
    let x1 = x(&p.app.ed, "cpu-load");
    p.tecla(Key::ArrowLeft, Modifiers::NONE);
    assert_eq!(x(&p.app.ed, "cpu-load"), x1);

    p.boton_del_aviso("Cancel");
    assert!(!p.hay("Unsaved changes"));
    assert!(!p.comandos.contains(&egui::ViewportCommand::Close));
    assert!(p.app.ed.state.dirty);
}

#[test]
fn discarding_from_the_prompt_closes_for_good() {
    let mut p = Pantalla::nueva();
    p.seleccionar("cpu-load");
    p.app.ed.mover(5, 0);
    p.cerrando = true;
    p.cuadros(3);
    p.boton_del_aviso("Discard");
    assert!(p.comandos.contains(&egui::ViewportCommand::Close));
    p.comandos.clear();
    p.cerrando = true; // el cierre que provoca ese comando
    p.cuadros(2);
    assert!(!p.comandos.contains(&egui::ViewportCommand::CancelClose));
}

#[test]
fn closing_a_clean_window_is_not_intercepted() {
    let mut p = Pantalla::nueva();
    p.cerrando = true;
    p.cuadros(3);
    assert!(!p.comandos.contains(&egui::ViewportCommand::CancelClose));
    assert!(!p.hay("Unsaved changes"));
}

#[test]
fn saving_from_the_import_prompt_saves_and_then_imports() {
    let mut p = Pantalla::nueva();
    let zip = p._tmp.path().join("b.vmaxpanel");
    p.app.ed.exportar_a(&zip);
    p.app.ed.perfiles_dir = p._tmp.path().join("perfiles");
    p.app.ed.assets_dir = p._tmp.path().join("a2");
    let antes = p.app.ed.state.path.clone();
    p.seleccionar("cpu-load");
    p.app.ed.mover(5, 0);
    let x1 = x(&p.app.ed, "cpu-load");
    p.app.ed.pedir_importar(&zip);
    p.cuadros(3);
    p.boton_del_aviso("Save");
    let guardado: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&antes).unwrap()).unwrap();
    assert_eq!(widget(&guardado, "cpu-load")["x"], json!(x1));
    assert_eq!(p.app.ed.state.path.parent(), Some(p.app.ed.perfiles_dir.as_path()));
}

// --- pánicos en la interfaz ---

#[test]
fn a_panic_while_drawing_is_reported_and_the_edits_survive() {
    for donde in ["pie", "propiedades", "lienzo"] {
        let mut p = Pantalla::nueva();
        p.seleccionar("cpu-load");
        p.app.ed.mover(5, 0);
        let x1 = x(&p.app.ed, "cpu-load");
        p.app.gancho = Some(Box::new(move |seccion| {
            if seccion == donde {
                panic!("boom en {donde}");
            }
        }));
        p.cuadros(3);
        assert_eq!(p.app.ed.estado.0, format!("internal error: boom en {donde}"), "{donde}");
        assert_eq!(p.app.ed.estado.1, Rol::Error);
        assert!(p.app.ed.state.dirty);
        assert_eq!(x(&p.app.ed, "cpu-load"), x1);

        // La barra de abajo sigue viva aunque falle otra parte: se puede guardar.
        if donde != "pie" {
            assert!(p.hay(&format!("internal error: boom en {donde}")), "{donde}");
            let (_, r) = p.textos().into_iter().find(|(t, _)| t == "Save").unwrap();
            p.clic(r.center());
            assert_eq!(widget(&en_disco(&p.app.ed.state), "cpu-load")["x"], json!(x1), "{donde}");
        }

        p.app.gancho = None;
        p.app.ed.seleccionar("clock");
        p.cuadros(3);
        assert!(p.hay("format") && p.hay("Save"), "{donde}: la interfaz no volvió");
    }
}
