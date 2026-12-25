//! La ventana en egui. Sólo cablea controles a `EditorUi`.
//!
//! La vista previa y el indexado de fuentes van en hilos aparte: la interfaz no se
//! bloquea esperando a ffmpeg ni al disco.

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Button, CentralPanel, CollapsingHeader, Color32, ComboBox, Grid, Id, Key,
    Layout, Modal, Modifiers, Panel, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind,
    TextEdit, Ui, pos2, vec2,
};
use eframe::egui::style::ScrollStyle;
use image::RgbImage;
use serde_json::Value as Json;

use crate::bundle;
use crate::layout::schema;
use crate::metrics::Sample;
use crate::paths::Anchor;
use crate::render::fonts::FontResolver;
use crate::render::renderer::a_rgb;

use super::control::{
    Abandono, Campo, EditorUi, Opcion, Respuesta, Rol, TIPOS_NUEVOS, geometria_inicial,
};
use super::dialogos::{self, Pedido};
use super::state::{
    Catalogo, EditorState, GRILLA_FINA, GRILLA_GRUESA, Previewer, catalogo_de, catalogo_generico,
    catalogo_real, hay_ffmpeg, lineas_grilla, pista_fondo, vista_tras_zoom, zoom_step,
};
use super::theme;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pestana {
    Widgets,
    Fondo,
    Fuentes,
    Panel,
}

pub const PESTANAS: [(Pestana, &str); 4] = [
    (Pestana::Widgets, "Widgets"),
    (Pestana::Fondo, "Background"),
    (Pestana::Fuentes, "Fonts"),
    (Pestana::Panel, "Panel"),
];

const VIVO_CADA: Duration = Duration::from_secs(2);

type Arbol = Vec<(String, Vec<(String, String)>)>;
type Gancho = Box<dyn Fn(&str)>;

/// Achica un cuadro a `ancho` x `alto`. Se llama sólo desde el hilo de la vista previa:
/// con Lanczos cuesta decenas de milisegundos.
pub type Escalador = Arc<dyn Fn(&RgbImage, u32, u32) -> RgbImage + Send + Sync>;

/// Como Pillow.
fn lanczos(img: &RgbImage, ancho: u32, alto: u32) -> RgbImage {
    image::imageops::resize(img, ancho, alto, image::imageops::FilterType::Lanczos3)
}

enum Orden {
    Layout(Json, Sample),
    /// Píxeles físicos que ocupa la vista previa.
    Medida([usize; 2]),
}

struct Hilos {
    pedidos: Sender<Orden>,
    /// Ya achicados: acá sólo se suben como textura.
    cuadros: Receiver<egui::ColorImage>,
    recursos: Option<Receiver<(FontResolver, Catalogo)>>,
}

// Dibuja y achica: un cuadro nuevo por cada layout o medida, sólo importa lo último.
fn hilo_vista_previa(
    ctx: egui::Context,
    anchor: Anchor,
    escalar: Escalador,
    pedidos: Receiver<Orden>,
    cuadros: Sender<egui::ColorImage>,
) {
    let mut previewer = Previewer::new(anchor);
    let mut original: Option<RgbImage> = None;
    let mut medida: Option<[usize; 2]> = None;
    while let Ok(primero) = pedidos.recv() {
        let mut layout = None;
        let mut cambio = false;
        for orden in std::iter::once(primero).chain(pedidos.try_iter()) {
            match orden {
                Orden::Layout(raw, muestra) => layout = Some((raw, muestra)),
                Orden::Medida(m) => {
                    cambio |= medida != Some(m);
                    medida = Some(m);
                }
            }
        }
        if let Some((raw, muestra)) = layout
            && let Some(img) = previewer.render(&raw, &muestra)
        {
            original = Some(a_rgb(&img));
            cambio = true;
        }
        let (true, Some(img), Some(m)) = (cambio, &original, medida) else { continue };
        // Ampliado no se toca: la textura se estira con píxeles nítidos.
        let ancho = m[0].clamp(1, img.width() as usize);
        let alto = m[1].clamp(1, img.height() as usize);
        let chica;
        let fuente = if ancho < img.width() as usize {
            chica = escalar(img, ancho as u32, alto as u32);
            &chica
        } else {
            img
        };
        let color = egui::ColorImage::from_rgb(
            [fuente.width() as usize, fuente.height() as usize],
            fuente.as_raw(),
        );
        if cuadros.send(color).is_err() {
            break;
        }
        ctx.request_repaint();
    }
}

pub struct Aplicacion {
    pub ed: EditorUi,
    pub pestana: Pestana,
    hilos: Option<Hilos>,
    textura: Option<egui::TextureHandle>,
    /// Última medida que se le avisó al hilo.
    medida_pedida: Option<[usize; 2]>,
    pedida: Option<u64>,
    arbol: Option<(u64, Arbol)>,
    familias: Vec<String>,
    opciones: Option<(u64, Vec<Opcion>)>,
    /// Control de texto con el foco en este cuadro.
    foco: Option<Campo>,
    /// Abrir el grupo y hacer scroll hasta la selección.
    revelada: Option<String>,
    arrastre: Option<(i64, i64)>,
    pendiente_scroll: Option<egui::Vec2>,
    /// Esquina del cuadro en pantalla y área visible de la vista previa (último cuadro).
    pub origen: Pos2,
    pub vista: Rect,
    /// La vista previa entera, barras incluidas.
    pub area: Rect,
    pub desplazamiento: egui::Vec2,
    titulo: String,
    medida: bool,
    /// Ya se contestó la pregunta: el próximo cierre pasa.
    cerrar_confirmado: bool,
    /// Se llama con el nombre de la parte que se está dibujando; los tests lo usan
    /// para provocar un fallo.
    pub gancho: Option<Gancho>,
    ultimo_vivo: Instant,
    hay_ffmpeg: bool,
}

impl Aplicacion {
    /// Sin hilos ni diálogos: lo que usan los tests.
    pub fn new(ed: EditorUi) -> Self {
        Self {
            ed,
            pestana: Pestana::Widgets,
            hilos: None,
            textura: None,
            medida_pedida: None,
            pedida: None,
            arbol: None,
            familias: vec![],
            opciones: None,
            foco: None,
            revelada: None,
            arrastre: None,
            pendiente_scroll: None,
            origen: Pos2::ZERO,
            vista: Rect::NOTHING,
            area: Rect::NOTHING,
            desplazamiento: egui::Vec2::ZERO,
            titulo: String::new(),
            medida: false,
            cerrar_confirmado: false,
            gancho: None,
            ultimo_vivo: Instant::now(),
            hay_ffmpeg: false,
        }
    }

    pub fn con_hilos(ctx: &egui::Context, perfil: PathBuf, anchor: Anchor) -> Self {
        theme::apply(ctx);
        theme::fuentes(ctx);
        let mut estado = EditorState::new(perfil, anchor.clone());
        // Hasta que llegue el catálogo real (consulta WMI) se usan las genéricas.
        estado.set_catalogo(catalogo_generico());
        estado.esperar_fuentes();

        let (tx_recursos, recursos) = channel();
        let repintar = ctx.clone();
        std::thread::spawn(move || {
            let fuentes = FontResolver::default();
            let _ = fuentes.index();
            let _ = tx_recursos.send((fuentes, catalogo_de(catalogo_real)));
            repintar.request_repaint();
        });

        let mut app = Self::new(EditorUi::new(estado));
        app.iniciar_vista_previa(ctx, anchor.clone(), Arc::new(lanczos));
        if let Some(h) = &mut app.hilos {
            h.recursos = Some(recursos);
        }
        app.hay_ffmpeg = hay_ffmpeg(&anchor);
        app
    }

    /// Arranca el hilo que dibuja y achica la vista previa.
    pub fn iniciar_vista_previa(&mut self, ctx: &egui::Context, anchor: Anchor, escalar: Escalador) {
        let (pedidos, rx_pedidos) = channel();
        let (tx_cuadros, cuadros) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            hilo_vista_previa(ctx, anchor, escalar, rx_pedidos, tx_cuadros)
        });
        self.hilos = Some(Hilos { pedidos, cuadros, recursos: None });
        self.pedida = None;
        self.medida_pedida = None;
    }

    /// Tamaño de la textura que se está mostrando.
    pub fn medida_textura(&self) -> Option<[usize; 2]> {
        self.textura.as_ref().map(|t| t.resolution())
    }

    // --- coordenadas ---

    /// Pantalla -> panel (320x1480).
    pub fn a_panel(&self, p: Pos2) -> (i64, i64) {
        let k = self.ed.escala.max(1e-6) as f32;
        let d = (p - self.origen) / k;
        (d.x.round() as i64, d.y.round() as i64)
    }

    pub fn a_pantalla(&self, x: i64, y: i64) -> Pos2 {
        self.origen + vec2(x as f32, y as f32) * self.ed.escala as f32
    }

    // --- un cuadro de interfaz ---

    pub fn dibujar(&mut self, ui: &mut Ui) {
        self.resguardar(ui.ctx().clone(), |s| s.cuadro_de_interfaz(ui));
    }

    // Un pánico acá cerraría la ventana con los cambios adentro: se informa en la barra
    // de estado y se sigue. Cada panel va aparte para que Save no dependa de los demás.
    fn resguardar(&mut self, ctx: egui::Context, parte: impl FnOnce(&mut Self)) {
        if let Err(panico) = catch_unwind(AssertUnwindSafe(|| parte(self))) {
            let texto = format!("internal error: {}", mensaje(panico.as_ref()));
            if self.ed.estado.0 != texto {
                ctx.request_repaint(); // la barra ya se dibujó
            }
            self.ed.decir(texto, Rol::Error);
        }
    }

    fn probar(&self, parte: &str) {
        if let Some(g) = &self.gancho {
            g(parte);
        }
    }

    fn cuadro_de_interfaz(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.recibir(&ctx);
        if ctx.input(|i| i.viewport().close_requested())
            && !self.cerrar_confirmado
            && !self.ed.pedir(Abandono::Cerrar)
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        // Con la pregunta abierta el teclado es sólo para ella.
        if self.ed.por_confirmar.is_none() {
            self.atajos(&ctx);
        }
        self.foco = None;
        let mut pedido = None;

        Panel::bottom("pie").show(ui, |ui| {
            self.resguardar(ui.ctx().clone(), |s| s.pie(ui, &mut pedido));
        });
        let ancho = (ui.available_width() - 300.0).clamp(520.0, 660.0);
        Panel::left("controles")
            .default_size(ancho)
            .size_range(520.0..=760.0)
            .show(ui, |ui| {
                self.resguardar(ui.ctx().clone(), |s| s.controles(ui, &mut pedido));
            });
        CentralPanel::default().show(ui, |ui| {
            self.resguardar(ui.ctx().clone(), |s| s.vista_previa(ui));
        });
        self.aviso(&ctx);

        let foco = self.foco.clone();
        self.ed.aplicar_pendientes(foco.as_ref());
        self.pedir_cuadro();
        if let Some(p) = pedido {
            self.atender(p);
            ctx.request_repaint();
        }
    }

    fn recibir(&mut self, ctx: &egui::Context) {
        let Some(h) = &self.hilos else { return };
        if let Some((fuentes, catalogo)) = h.recursos.as_ref().and_then(|r| r.try_recv().ok()) {
            self.ed.state.set_fuentes(fuentes);
            self.ed.state.set_catalogo(catalogo);
            self.familias = self.ed.state.font_families();
            self.arbol = None;
            self.opciones = None;
        }
        if let Some(img) = h.cuadros.try_iter().last() {
            self.textura = Some(ctx.load_texture("preview", img, egui::TextureOptions::NEAREST));
        }
        if self.ed.en_vivo {
            if self.ultimo_vivo.elapsed() >= VIVO_CADA {
                self.ultimo_vivo = Instant::now();
                self.ed.tick_vivo();
            }
            ctx.request_repaint_after(VIVO_CADA);
        }
    }

    // Con un layout inválido queda el último cuadro válido.
    fn pedir_cuadro(&mut self) {
        if let Some(h) = &self.hilos
            && self.pedida != Some(self.ed.revision)
            && self.ed.state.errors.is_empty()
        {
            self.pedida = Some(self.ed.revision);
            let (raw, muestra) = (self.ed.state.raw.clone(), self.ed.state.sample.clone());
            let _ = h.pedidos.send(Orden::Layout(raw, muestra));
        }
    }

    fn atajos(&mut self, ctx: &egui::Context) {
        let tecla = |m, k| ctx.input_mut(|i| i.consume_key(m, k));
        if tecla(Modifiers::COMMAND, Key::S) {
            self.ed.guardar();
        }
        if tecla(Modifiers::COMMAND, Key::Z) {
            self.ed.deshacer();
        }
        if tecla(Modifiers::COMMAND, Key::Num0) {
            self.ed.ajustar_zoom();
        }
        // Las flechas mueven el widget salvo que se esté escribiendo: corregir un dígito
        // de `x` no puede correrlo un píxel.
        if ctx.text_edit_focused() {
            return;
        }
        for (k, dx, dy) in [
            (Key::ArrowLeft, -1, 0),
            (Key::ArrowRight, 1, 0),
            (Key::ArrowUp, 0, -1),
            (Key::ArrowDown, 0, 1),
        ] {
            if tecla(Modifiers::NONE, k) {
                self.ed.mover(dx, dy);
            }
        }
    }

    fn aviso(&mut self, ctx: &egui::Context) {
        if self.ed.por_confirmar.is_none() {
            return;
        }
        let mut respuesta = None;
        let modal = Modal::new(Id::unique("sin-guardar")).show(ctx, |ui| {
            ui.heading("Unsaved changes");
            ui.add_space(6.0);
            ui.label("This profile has changes that are not saved.");
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                for (texto, r) in [
                    ("Save", Respuesta::Guardar),
                    ("Discard", Respuesta::Descartar),
                    ("Cancel", Respuesta::Cancelar),
                ] {
                    if ui.button(texto).clicked() {
                        respuesta = Some(r);
                    }
                }
            });
        });
        // Escape o un clic afuera es cancelar.
        let Some(r) = respuesta.or(modal.should_close().then_some(Respuesta::Cancelar)) else {
            return;
        };
        match self.ed.responder(r) {
            Some(Abandono::Cerrar) => {
                self.cerrar_confirmado = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Some(Abandono::Importar(ruta)) => self.ed.importar_de(&ruta),
            None => {}
        }
        ctx.request_repaint();
    }

    fn atender(&mut self, (accion, pedido): (Accion, Pedido)) {
        let Some(ruta) = dialogos::mostrar(&pedido) else { return };
        match accion {
            Accion::Exportar => self.ed.exportar_a(&ruta),
            Accion::Importar => self.ed.pedir_importar(&ruta),
            Accion::Asset => {
                self.ed.usar_asset(&ruta);
            }
        }
    }

    // La barra de acciones y el estado están fuera de las pestañas: desde cualquiera se
    // puede guardar y ver la respuesta.
    fn pie(&mut self, ui: &mut Ui, pedido: &mut Option<(Accion, Pedido)>) {
        self.probar("pie");
        let p = theme::palette(ui.visuals().dark_mode);
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let guardar =
                Button::new(RichText::new("Save").color(theme::color(p.accent_text)).strong())
                    .fill(theme::color(p.accent))
                    .min_size(vec2(84.0, 28.0));
            if ui.add(guardar).on_hover_text("Ctrl+S").clicked() {
                self.ed.guardar();
            }
            if ui.button("Discard changes").clicked() {
                self.ed.descartar();
            }
            if ui.button("Export…").clicked() {
                let stem = self.ed.state.path.file_stem().unwrap_or_default().to_string_lossy();
                *pedido = Some((
                    Accion::Exportar,
                    Pedido::Guardar {
                        titulo: "Export profile",
                        nombre: format!("{stem}{}", bundle::EXT),
                        extension: "vmaxpanel",
                        filtros: vec![("VMax Panel profile", "*.vmaxpanel")],
                    },
                ));
            }
            if ui.button("Import…").clicked() {
                *pedido = Some((
                    Accion::Importar,
                    Pedido::Abrir {
                        titulo: "Import profile",
                        filtros: vec![
                            ("VMax Panel profile", "*.vmaxpanel"),
                            ("All files", "*.*"),
                        ],
                    },
                ));
            }
        });
        let color = match self.ed.estado.1 {
            Rol::Ok => p.ok,
            Rol::Warn => p.warn,
            Rol::Error => p.error,
            Rol::Muted => p.muted,
        };
        ui.colored_label(theme::color(color), &self.ed.estado.0);
        ui.add_space(4.0);
    }

    fn controles(&mut self, ui: &mut Ui, pedido: &mut Option<(Accion, Pedido)>) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            for (p, nombre) in PESTANAS {
                let texto = RichText::new(nombre).size(15.0);
                if ui.selectable_label(self.pestana == p, texto).clicked() {
                    self.pestana = p;
                }
            }
        });
        ui.separator();
        match self.pestana {
            Pestana::Widgets => self.widgets(ui),
            Pestana::Fondo => self.fondo(ui, pedido),
            Pestana::Fuentes => self.fuentes(ui),
            Pestana::Panel => self.panel(ui),
        }
    }

    // --- pestaña Widgets ---

    fn widgets(&mut self, ui: &mut Ui) {
        let alto = ui.available_height();
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(vec2(232.0, alto), Layout::top_down(Align::Min), |ui| {
                self.lista(ui);
            });
            ui.separator();
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.weak("Move");
                    for (texto, dx, dy) in [
                        ("←", -1, 0),
                        ("→", 1, 0),
                        ("↑", 0, -1),
                        ("↓", 0, 1),
                        ("←10", -10, 0),
                        ("→10", 10, 0),
                        ("↑10", 0, -10),
                        ("↓10", 0, 10),
                    ] {
                        // Un hueco separa "de a uno" de "de a diez".
                        if texto == "←10" {
                            ui.add_space(8.0);
                        }
                        if ui.button(texto).clicked() {
                            self.ed.mover(dx, dy);
                        }
                    }
                });
                ui.separator();
                ScrollArea::vertical()
                    .id_salt("propiedades")
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.propiedades(ui));
            });
        });
    }

    fn lista(&mut self, ui: &mut Ui) {
        if self.arbol.as_ref().is_none_or(|(r, _)| *r != self.ed.revision) {
            self.arbol = Some((self.ed.revision, self.ed.state.widget_tree()));
        }
        let (rev, arbol) = self.arbol.take().expect("recién armado");
        let revelar = self.revelada != self.ed.selected;
        self.revelada = self.ed.selected.clone();
        let mut elegido = None;
        ScrollArea::vertical()
            .id_salt("lista")
            .max_height(ui.available_height() - 66.0)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (grupo, filas) in &arbol {
                    let aqui = filas.iter().any(|(w, _)| Some(w) == self.ed.selected.as_ref());
                    CollapsingHeader::new(RichText::new(grupo).strong())
                        .id_salt(("grupo", grupo))
                        .default_open(true)
                        .open((revelar && aqui).then_some(true))
                        .show(ui, |ui| {
                            for (wid, fila) in filas {
                                let sel = self.ed.selected.as_ref() == Some(wid);
                                let r = ui.selectable_label(sel, fila);
                                if r.clicked() {
                                    elegido = Some(wid.clone());
                                }
                                if sel && revelar {
                                    r.scroll_to_me(None);
                                }
                            }
                        });
                }
            });
        self.arbol = Some((rev, arbol));
        if let Some(wid) = elegido {
            self.ed.seleccionar(&wid);
        }
        ui.horizontal(|ui| {
            for tipo in TIPOS_NUEVOS {
                if ui.button(format!("+{tipo}")).clicked() {
                    self.ed.agregar(tipo);
                }
            }
        });
        // Destructivo y a un clic de los que crean: va en color de error.
        let borrar = RichText::new("Delete").color(ui.visuals().error_fg_color);
        if ui.add(Button::new(borrar).min_size(vec2(ui.available_width(), 24.0))).clicked() {
            self.ed.borrar();
        }
    }

    fn texto(&mut self, ui: &mut Ui, campo: Campo, ancho: f32) {
        let mut buf = self.ed.texto(&campo);
        // add_sized: dentro de una Grid, desired_width solo se achica al ancho de la columna.
        let r = ui.add_sized(
            [ancho, ui.spacing().interact_size.y],
            TextEdit::singleline(&mut buf).id(Id::unique(("campo", &campo))),
        );
        if r.changed() {
            self.ed.tipear(campo.clone(), buf);
        }
        if r.has_focus() {
            self.foco = Some(campo);
        }
    }

    fn propiedades(&mut self, ui: &mut Ui) {
        self.probar("propiedades");
        let Some(wid) = self.ed.selected.clone() else {
            ui.weak("Select a widget in the list or on the preview.");
            return;
        };
        let Some(w) = self.ed.state.widget(&wid).and_then(Json::as_object).cloned() else {
            return;
        };
        Grid::new("props").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
            for (clave, valor) in &w {
                if matches!(clave.as_str(), "id" | "type" | "rules") {
                    continue;
                }
                etiqueta(ui, clave);
                match clave.as_str() {
                    "metric" => self.selector_metrica(ui, valor.as_str().unwrap_or("")),
                    "font" => {
                        let actual = valor.as_str().unwrap_or("");
                        let aliases = self.ed.state.fonts();
                        if let Some(a) = combo(ui, "font", actual, &aliases, 160.0) {
                            self.ed.elegir("font", &a);
                        }
                    }
                    _ => self.texto(ui, Campo::Widget(wid.clone(), clave.clone()), 230.0),
                }
                ui.end_row();
            }
        });
        // Sólo los textos tienen reglas en este motor.
        if w.get("type").and_then(Json::as_str) == Some("text") {
            self.reglas(ui, &wid);
        }
    }

    fn selector_metrica(&mut self, ui: &mut Ui, actual: &str) {
        if self.opciones.as_ref().is_none_or(|(r, _)| *r != self.ed.revision) {
            self.opciones = Some((self.ed.revision, self.ed.opciones_metrica()));
        }
        let (rev, opciones) = self.opciones.take().expect("recién armado");
        let visible = opciones
            .iter()
            .find_map(|o| match o {
                Opcion::Metrica { id, etiqueta } if id == actual => Some(etiqueta.as_str()),
                _ => None,
            })
            .unwrap_or(actual);
        let mut elegida = None;
        ComboBox::from_id_salt("metric")
            .selected_text(visible)
            .width(240.0)
            .height(420.0)
            .show_ui(ui, |ui| {
                for o in &opciones {
                    match o {
                        Opcion::Encabezado(g) => {
                            ui.add_space(4.0);
                            ui.weak(g.to_uppercase());
                        }
                        Opcion::Metrica { id, etiqueta } => {
                            if ui.selectable_label(id == actual, etiqueta).clicked() {
                                elegida = Some(o.clone());
                            }
                        }
                    }
                }
            });
        self.opciones = Some((rev, opciones));
        if let Some(o) = elegida {
            self.ed.elegir_opcion(&o);
        }
    }

    fn reglas(&mut self, ui: &mut Ui, wid: &str) {
        ui.add_space(10.0);
        ui.weak("COLOUR BY VALUE");
        let operadores: Vec<String> =
            super::state::RULE_OPERATORS.iter().map(|s| s.to_string()).collect();
        for (i, regla) in self.ed.state.rules(wid).into_iter().enumerate() {
            ui.horizontal(|ui| {
                if let Some(op) = combo(ui, ("op", i), &regla.op, &operadores, 48.0) {
                    self.ed.elegir_operador(i, &op);
                }
                self.texto(ui, Campo::Regla(wid.to_string(), i, "value".into()), 70.0);
                self.texto(ui, Campo::Regla(wid.to_string(), i, "color".into()), 90.0);
                if ui.button("−").clicked() {
                    self.ed.borrar_regla(i);
                }
            });
        }
        if ui.button("+ rule").clicked() {
            self.ed.agregar_regla();
        }
    }

    // --- pestaña Background ---

    fn fondo(&mut self, ui: &mut Ui, pedido: &mut Option<(Accion, Pedido)>) {
        let tipo = self.ed.state.background_type();
        let tipos: Vec<String> =
            self.ed.state.background_types().iter().map(|s| s.to_string()).collect();
        ui.horizontal(|ui| {
            ui.weak("Type");
            if let Some(t) = combo(ui, "tipo-fondo", &tipo, &tipos, 140.0) {
                self.ed.elegir_tipo_fondo(&t);
            }
        });
        let tipo = self.ed.state.background_type();
        let pista = pista_fondo(&tipo, || self.hay_ffmpeg);
        if !pista.is_empty() {
            ui.add_space(6.0);
            ui.weak(pista);
        }
        ui.add_space(8.0);
        let campos = self.ed.state.background_fields(Some(&tipo));
        Grid::new("fondo").num_columns(3).show(ui, |ui| {
            for clave in campos {
                etiqueta(ui, clave);
                let campo = Campo::Fondo(clave.to_string());
                let lista: Option<&[&str]> = match clave {
                    "name" => Some(schema::PROCEDURALES),
                    "fit" => Some(schema::FITS),
                    _ => None,
                };
                match lista {
                    Some(l) => {
                        let l: Vec<String> = l.iter().map(|s| s.to_string()).collect();
                        let actual = self.ed.valor(&campo);
                        if let Some(v) = combo(ui, clave, &actual, &l, 140.0) {
                            self.ed.elegir_fondo(clave, &v);
                        }
                    }
                    None => self.texto(ui, campo, 180.0),
                }
                if clave == "src" && ui.button("Choose…").clicked() {
                    *pedido = Some((Accion::Asset, pedido_asset(&tipo)));
                }
                ui.end_row();
            }
        });
        if !self.ed.state.has_stops(Some(&tipo)) {
            return;
        }
        ui.add_space(14.0);
        ui.weak("GRADIENT STOPS");
        let n = self.ed.state.stops().len();
        Grid::new("paradas").num_columns(4).show(ui, |ui| {
            ui.label("");
            ui.weak("at");
            ui.weak("colour");
            ui.end_row();
            for i in 0..n {
                ui.weak(i.to_string());
                self.texto(ui, Campo::Parada(i, "at".into()), 60.0);
                self.texto(ui, Campo::Parada(i, "color".into()), 90.0);
                if ui.button("−").clicked() {
                    self.ed.borrar_parada(i);
                }
                ui.end_row();
            }
        });
        if ui.button("+ stop").clicked() {
            self.ed.agregar_parada();
        }
    }

    // --- pestaña Fonts ---

    fn fuentes(&mut self, ui: &mut Ui) {
        ui.weak(
            "Fonts are requested by FAMILY, not by file: profiles get shared and Consolas is \
             not redistributable. A family that is not installed falls back to the default \
             font silently, which is why the combo only offers the ones present on this \
             machine.",
        );
        ui.add_space(8.0);
        // Sin hilos (tests) se indexa acá; con ventana llega desde el hilo de recursos.
        if self.familias.is_empty() && self.hilos.is_none() {
            self.familias = self.ed.state.font_families();
        }
        let aliases = self.ed.state.fonts();
        Grid::new("fuentes").num_columns(6).show(ui, |ui| {
            for t in ["alias", "family", "size", "", "used by", ""] {
                ui.weak(t);
            }
            ui.end_row();
            for alias in &aliases {
                let spec = self.ed.state.raw["fonts"][alias.as_str()].clone();
                ui.label(alias);
                let familia = spec.get("family").and_then(Json::as_str).unwrap_or("");
                if let Some(f) = combo(ui, ("familia", alias), familia, &self.familias, 200.0) {
                    self.ed.elegir_fuente(alias, "family", &f);
                }
                self.texto(ui, Campo::Fuente(alias.clone()), 44.0);
                let mut bold = spec.get("bold").and_then(Json::as_bool).unwrap_or(false);
                if ui.checkbox(&mut bold, "bold").changed() {
                    self.ed.elegir_fuente(alias, "bold", if bold { "true" } else { "false" });
                }
                let n = self.ed.state.font_users(alias).len();
                ui.weak(format!("{n} widget{}", if n == 1 { "" } else { "s" }));
                if ui.button("−").clicked() {
                    self.ed.borrar_fuente(alias);
                }
                ui.end_row();
            }
        });
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.weak("New alias");
            ui.add(TextEdit::singleline(&mut self.ed.font_nuevo).desired_width(130.0));
            if ui.button("+ alias").clicked() {
                self.ed.agregar_fuente();
            }
        });
    }

    // --- pestaña Panel ---

    fn panel(&mut self, ui: &mut Ui) {
        ui.weak(
            "The panel refreshes at 60 Hz: above that, frames are discarded. Measured cost: \
             1 fps ≈ 1% of one core, 30 ≈ 17%, 60 ≈ 37%.",
        );
        ui.add_space(8.0);
        Grid::new("panel").num_columns(3).show(ui, |ui| {
            for clave in self.ed.state.panel_fields() {
                etiqueta(ui, clave);
                self.texto(ui, Campo::Panel(clave.to_string()), 80.0);
                ui.weak(match clave {
                    "fps" => "frames per second, 1-60",
                    "brightness" => "0-100 %",
                    "rotate" => "degrees: 0, 90, 180, 270",
                    _ => "1-100; the panel is fed JPEG",
                });
                ui.end_row();
            }
        });
    }

    // --- vista previa ---

    fn vista_previa(&mut self, ui: &mut Ui) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.weak("Preview");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let mut vivo = self.ed.en_vivo;
                if ui.checkbox(&mut vivo, "Live").changed() {
                    self.ed.alternar_vivo(vivo);
                }
                ui.checkbox(&mut self.ed.grilla, "Grid");
                ui.weak(format!("{:.0}%", self.ed.escala * 100.0));
            });
        });
        let libre = ui.available_size();
        let k = self.ed.escala_para(f64::from(libre.x - 16.0), f64::from(libre.y - 16.0));
        let (pw, ph) = self.ed.state.canvas();
        let tam = vec2(pw as f32, ph as f32) * k as f32;
        let mut area = ScrollArea::both().id_salt("vista").auto_shrink([false, false]);
        if let Some(o) = self.pendiente_scroll.take() {
            area = area.scroll_offset(o);
        }
        // Barra sólida: ocupa su lugar y queda fuera de `inner_rect`. Flotante, se dibuja
        // sobre la vista y arrastrarla arrastraba también el widget de abajo.
        ui.spacing_mut().scroll = ScrollStyle::solid();
        self.area = ui.available_rect_before_wrap();
        let salida = area.show(ui, |ui| {
            self.probar("lienzo");
            // Angosto va centrado; ampliado no hay margen.
            let ancho = tam.x.max(ui.available_width());
            let (rect, resp) =
                ui.allocate_exact_size(vec2(ancho, tam.y), Sense::click_and_drag());
            self.origen = rect.min + vec2(((ancho - tam.x) / 2.0).max(0.0).floor(), 0.0);
            self.pintar(ui, Rect::from_min_size(self.origen, tam));
            resp
        });
        self.vista = salida.inner_rect;
        self.desplazamiento = salida.state.clamped_offset();
        self.gestos(ui.ctx(), &salida.inner);
    }

    fn gestos(&mut self, ctx: &egui::Context, resp: &egui::Response) {
        let (apretado, sostenido, pos, ruedas) = ctx.input(|i| {
            let ruedas: Vec<f32> = i
                .events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::MouseWheel { delta, modifiers, .. } if modifiers.command => {
                        Some(delta.y)
                    }
                    _ => None,
                })
                .collect();
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.pointer.latest_pos(),
                ruedas,
            )
        });
        let Some(pos) = pos else { return };
        let encima = resp.contains_pointer() && self.vista.contains(pos);

        if apretado && encima {
            let p = self.a_panel(pos);
            if self.ed.presionar(p.0, p.1) {
                self.arrastre = Some(p);
            }
        }
        if let Some(anterior) = self.arrastre {
            let p = self.a_panel(pos);
            if p != anterior {
                self.ed.arrastrar(p.0, p.1);
                self.arrastre = Some(p);
            }
            if !sostenido {
                self.ed.soltar();
                self.arrastre = None;
            }
        }

        // Ctrl+rueda: el punto bajo el puntero se queda quieto.
        if encima {
            for dy in ruedas.into_iter().filter(|d| *d != 0.0) {
                let punto = (pos - self.origen) / self.ed.escala as f32;
                self.ed.zoom_a(zoom_step(self.ed.escala, dy > 0.0));
                let k = self.ed.escala;
                let (pw, ph) = self.ed.state.canvas();
                let puntero = pos - self.vista.min;
                let eje = |punto: f32, puntero: f32, lienzo: i64, vista: f32| {
                    let total = (lienzo as f64 * k).max(f64::from(vista));
                    (vista_tras_zoom(f64::from(punto), k, f64::from(puntero), total) * total) as f32
                };
                self.pendiente_scroll = Some(vec2(
                    eje(punto.x, puntero.x, pw, self.vista.width()),
                    eje(punto.y, puntero.y, ph, self.vista.height()),
                ));
                ctx.request_repaint();
            }
        }
    }

    // La grilla y la selección se dibujan ENCIMA del cuadro, nunca dentro: lo que recibe
    // el panel es sólo el layout.
    fn pintar(&mut self, ui: &mut Ui, marco: Rect) {
        let ppp = ui.ctx().pixels_per_point();
        let meta = [
            ((marco.width() * ppp).round() as usize).max(1),
            ((marco.height() * ppp).round() as usize).max(1),
        ];
        if let Some(h) = &self.hilos
            && self.medida_pedida != Some(meta)
        {
            self.medida_pedida = Some(meta);
            let _ = h.pedidos.send(Orden::Medida(meta));
        }
        let pintor = ui.painter();
        match &self.textura {
            Some(t) => {
                let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                pintor.image(t.id(), marco, uv, Color32::WHITE);
            }
            None => {
                pintor.rect_filled(marco, 0.0, Color32::BLACK);
            }
        }
        let p = theme::palette(ui.visuals().dark_mode);
        let borde = Stroke::new(1.0, theme::color(p.border));
        pintor.rect_stroke(marco, 0.0, borde, StrokeKind::Outside);
        let k = self.ed.escala as f32;
        if self.ed.grilla {
            let (pw, ph) = self.ed.state.canvas();
            let mut pasos =
                vec![(GRILLA_GRUESA, theme::color(p.accent).gamma_multiply(0.6))];
            if self.ed.grilla_fina_visible() {
                pasos.insert(0, (GRILLA_FINA, theme::color(p.muted).gamma_multiply(0.3)));
            }
            for (paso, color) in pasos {
                let (xs, ys) = lineas_grilla(pw as i32, ph as i32, paso);
                for x in xs {
                    let sx = marco.min.x + x as f32 * k;
                    pintor.vline(sx, marco.y_range(), Stroke::new(1.0, color));
                }
                for y in ys {
                    let sy = marco.min.y + y as f32 * k;
                    pintor.hline(marco.x_range(), sy, Stroke::new(1.0, color));
                }
            }
        }
        if let Some(wid) = self.ed.selected.clone()
            && let Some(c) = self.ed.state.widget_bbox(&wid)
        {
            let caja = Rect::from_min_max(
                marco.min + vec2(c.0 as f32, c.1 as f32) * k,
                marco.min + vec2(c.2 as f32, c.3 as f32) * k,
            );
            let marca = Stroke::new(2.0, theme::color(p.accent));
            ui.painter().rect_stroke(caja, 0.0, marca, StrokeKind::Middle);
        }
    }
}

enum Accion {
    Exportar,
    Importar,
    Asset,
}

fn mensaje(panico: &(dyn Any + Send)) -> &str {
    panico
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| panico.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("unknown panic")
}

fn pedido_asset(tipo: &str) -> Pedido {
    if tipo == "sequence" {
        return Pedido::Carpeta { titulo: "Folder holding the sequence frames" };
    }
    let primero = if tipo == "video" {
        ("Video", "*.mp4;*.webm;*.mkv;*.gif;*.avi;*.mov")
    } else {
        ("Imagen", "*.png;*.jpg;*.jpeg;*.bmp;*.gif")
    };
    Pedido::Abrir { titulo: "Background file", filtros: vec![primero, ("All files", "*.*")] }
}

fn etiqueta(ui: &mut Ui, texto: &str) {
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.weak(texto);
    });
}

/// Combo cerrado; devuelve lo elegido.
fn combo(
    ui: &mut Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    actual: &str,
    opciones: &[String],
    ancho: f32,
) -> Option<String> {
    let mut elegido = None;
    ComboBox::from_id_salt(id).selected_text(actual).width(ancho).show_ui(ui, |ui| {
        for o in opciones {
            if ui.selectable_label(o == actual, o).clicked() {
                elegido = Some(o.clone());
            }
        }
    });
    elegido
}

impl eframe::App for Aplicacion {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // La primera vez se acota el tamaño a la pantalla: que Save no quede debajo.
        if !self.medida
            && let Some(monitor) = ctx.input(|i| i.viewport().monitor_size)
        {
            self.medida = true;
            let (w, h) = geometria_inicial(f64::from(monitor.x), f64::from(monitor.y));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(w as f32, h as f32)));
        }
        self.dibujar(ui);
        let titulo = self.ed.titulo();
        if titulo != self.titulo {
            self.titulo = titulo.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(titulo));
        }
    }
}
