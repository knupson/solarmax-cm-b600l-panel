//! La lógica de la ventana sin ventana: lo que en Python son los métodos de
//! `EditorWindow`. `window.rs` sólo dibuja y llama acá.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::bundle;
use crate::status::StatusFile;

use super::state::{
    EditorState, GRILLA_FINA, PREVIEW_SCALE, ZOOM_MAX, ZOOM_MIN, demo_sample, mismo_contenido,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rol {
    Ok,
    Warn,
    Error,
    Muted,
}

/// Un control de texto. Lo tipeado queda en `pendientes` hasta confirmarse.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Campo {
    /// (id del widget, clave)
    Widget(String, String),
    Fondo(String),
    Panel(String),
    /// Tamaño de un alias de fuente.
    Fuente(String),
    Parada(usize, String),
    /// (id del widget, índice, pieza)
    Regla(String, usize, String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Opcion {
    Encabezado(String),
    Metrica { id: String, etiqueta: String },
}

/// Lo que haría perder los cambios sin guardar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Abandono {
    Cerrar,
    Importar(PathBuf),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Respuesta {
    Guardar,
    Descartar,
    Cancelar,
}

pub const TIPOS_NUEVOS: [&str; 4] = ["text", "label", "bar", "rect"];

pub struct EditorUi {
    pub state: EditorState,
    pub selected: Option<String>,
    pub estado: (String, Rol),
    /// `None` = ajustar al contenedor, hasta que se usa la rueda.
    pub zoom: Option<f64>,
    pub escala: f64,
    pub grilla: bool,
    pub en_vivo: bool,
    pub pendientes: BTreeMap<Campo, String>,
    pub font_nuevo: String,
    pub perfiles_dir: PathBuf,
    pub assets_dir: PathBuf,
    /// Lo que está esperando la respuesta sobre los cambios sin guardar.
    pub por_confirmar: Option<Abandono>,
    /// Sube con cada cambio: la ventana redibuja la vista previa y la lista.
    pub revision: u64,
}

impl EditorUi {
    pub fn new(state: EditorState) -> Self {
        let perfiles_dir = state.anchor().profiles_dir();
        let assets_dir = state.anchor().assets_dir();
        let mut ui = Self {
            state,
            selected: None,
            estado: (String::new(), Rol::Muted),
            zoom: None,
            escala: PREVIEW_SCALE,
            grilla: false,
            en_vivo: false,
            pendientes: BTreeMap::new(),
            font_nuevo: String::new(),
            perfiles_dir,
            assets_dir,
            por_confirmar: None,
            revision: 0,
        };
        ui.refrescar(true);
        ui
    }

    fn cambio(&mut self) {
        self.revision += 1;
    }

    /// Conserva la selección si sigue existiendo; si no, la primera o ninguna.
    pub fn refrescar(&mut self, elegir_primero: bool) {
        let ids = self.state.widget_ids();
        if !self.selected.as_ref().is_some_and(|s| ids.contains(s)) {
            self.selected = ids.into_iter().next().filter(|_| elegir_primero);
        }
        self.cambio();
        self.mostrar_errores();
    }

    pub fn decir(&mut self, texto: impl Into<String>, rol: Rol) {
        self.estado = (texto.into(), rol);
    }

    pub fn mostrar_errores(&mut self) {
        let marca = if self.state.dirty { "• " } else { "" };
        if self.state.errors.is_empty() {
            self.decir(format!("{marca}no errors"), Rol::Ok);
        } else {
            let primeros: Vec<_> = self.state.errors.iter().take(3).cloned().collect();
            self.decir(format!("{marca}{}", primeros.join(" / ")), Rol::Error);
        }
    }

    // Tras un cambio: redibujar y decir los errores, o por qué se rechazó.
    fn informar(&mut self, rechazo: Vec<String>) {
        self.cambio();
        if rechazo.is_empty() {
            self.mostrar_errores();
        } else {
            self.decir(rechazo.join(" / "), Rol::Error);
        }
    }

    pub fn titulo(&self) -> String {
        let nombre = self.state.path.file_name().unwrap_or_default().to_string_lossy();
        let sucio = if self.state.dirty { " • unsaved changes" } else { "" };
        format!("Layout editor — {nombre}{sucio}")
    }

    pub fn seleccionar(&mut self, wid: &str) {
        if self.state.widget(wid).is_some() {
            self.selected = Some(wid.to_string());
            self.cambio();
            self.mostrar_errores();
        }
    }

    // --- campos de texto ---

    /// El valor que ese control tiene guardado en el layout.
    pub fn valor(&self, campo: &Campo) -> String {
        use super::state::texto_de;
        let raw = &self.state.raw;
        let de = |v: Option<&serde_json::Value>| v.map(texto_de).unwrap_or_default();
        match campo {
            Campo::Widget(wid, k) => de(self.state.widget(wid).and_then(|w| w.get(k))),
            Campo::Fondo(k) => de(raw.get("background").and_then(|b| b.get(k))),
            Campo::Panel(k) => de(raw.get("panel").and_then(|p| p.get(k))),
            Campo::Fuente(a) => de(raw.get("fonts").and_then(|f| f.get(a)).and_then(|f| f.get("size"))),
            Campo::Parada(i, k) => {
                let paradas = self.state.stops();
                paradas.get(*i).and_then(|s| s.get(k)).map(texto_de).unwrap_or_else(|| {
                    if k == "at" { "0".into() } else { "#000000".into() }
                })
            }
            Campo::Regla(wid, i, k) => {
                let r = self.state.rules(wid);
                r.get(*i).map_or_else(String::new, |r| match k.as_str() {
                    "value" => r.value.clone(),
                    "op" => r.op.clone(),
                    _ => r.color.clone(),
                })
            }
        }
    }

    pub fn tipear(&mut self, campo: Campo, texto: impl Into<String>) {
        self.pendientes.insert(campo, texto.into());
    }

    /// Lo tipeado en `campo`, o lo guardado si no hay nada pendiente.
    pub fn texto(&self, campo: &Campo) -> String {
        self.pendientes.get(campo).cloned().unwrap_or_else(|| self.valor(campo))
    }

    pub fn confirmar(&mut self, campo: &Campo) {
        let Some(texto) = self.pendientes.remove(campo) else { return };
        let rechazo = match campo {
            Campo::Widget(wid, k) => {
                self.state.set_field(wid, k, texto);
                vec![]
            }
            Campo::Fondo(k) => {
                self.state.set_background_field(k, &texto);
                vec![]
            }
            Campo::Panel(k) => {
                self.state.set_panel_field(k, &texto);
                vec![]
            }
            Campo::Fuente(a) => {
                self.state.set_font_field(a, "size", &texto);
                vec![]
            }
            Campo::Parada(i, k) => {
                let r = self.state.set_stop(*i, k, &texto);
                // Un número mal escrito no llega a escribirse: hay que decirlo.
                if k == "at" && texto.trim().parse::<f64>().is_err() { r } else { vec![] }
            }
            Campo::Regla(wid, i, k) => self.state.set_rule(wid, *i, k, &texto),
        };
        self.informar(rechazo);
    }

    /// Confirma lo tipeado y no aplicado (salvo el control que tiene el foco).
    pub fn aplicar_pendientes(&mut self, salvo: Option<&Campo>) {
        let campos: Vec<Campo> =
            self.pendientes.keys().filter(|c| Some(*c) != salvo).cloned().collect();
        for c in campos {
            self.confirmar(&c);
        }
    }

    // --- acciones ---

    pub fn guardar(&mut self) {
        self.aplicar_pendientes(None);
        let errores = self.state.save();
        self.mostrar_errores();
        if errores.is_empty() {
            self.decir("saved; the panel picks it up on its own", Rol::Ok);
        } else if self.state.errors.is_empty() {
            self.decir(errores.join(" / "), Rol::Error); // no se pudo escribir
        }
    }

    pub fn deshacer(&mut self) {
        self.pendientes.clear();
        if !self.state.undo() {
            self.decir("there is nothing to undo", Rol::Muted);
            return;
        }
        self.refrescar(false);
    }

    pub fn descartar(&mut self) {
        self.pendientes.clear();
        self.state.reload();
        self.refrescar(true);
    }

    /// `true` si `accion` puede seguir ya. Con cambios sin guardar queda esperando.
    pub fn pedir(&mut self, accion: Abandono) -> bool {
        self.aplicar_pendientes(None); // lo tipeado también es un cambio
        if !self.state.dirty {
            return true;
        }
        self.por_confirmar = Some(accion);
        false
    }

    /// Devuelve lo que hay que hacer ahora. Si no se pudo guardar, nada: el porqué
    /// queda en la barra de estado.
    pub fn responder(&mut self, respuesta: Respuesta) -> Option<Abandono> {
        let accion = self.por_confirmar.take()?;
        match respuesta {
            Respuesta::Cancelar => None,
            Respuesta::Descartar => Some(accion),
            Respuesta::Guardar => {
                self.guardar();
                (!self.state.dirty).then_some(accion)
            }
        }
    }

    pub fn mover(&mut self, dx: i64, dy: i64) {
        let Some(wid) = self.selected.clone() else { return };
        self.aplicar_pendientes(None);
        self.state.move_widget(&wid, dx, dy);
        self.informar(vec![]);
    }

    /// Las flechas mueven el widget salvo que se esté escribiendo.
    pub fn flecha(&mut self, dx: i64, dy: i64, escribiendo: bool) {
        if !escribiendo {
            self.mover(dx, dy);
        }
    }

    pub fn agregar(&mut self, tipo: &str) {
        self.aplicar_pendientes(None);
        let ids = self.state.widget_ids();
        let base = format!("{tipo}-nuevo");
        let mut wid = base.clone();
        let mut n = 2;
        while ids.contains(&wid) {
            wid = format!("{base}{n}");
            n += 1;
        }
        self.state.add_widget(tipo, &wid);
        self.selected = Some(wid);
        self.refrescar(false);
    }

    pub fn borrar(&mut self) {
        let Some(wid) = self.selected.take() else { return };
        self.pendientes.clear();
        self.state.remove_widget(&wid);
        self.refrescar(true);
    }

    /// Cambia un campo desde un combo o casilla (se aplica al instante).
    pub fn elegir(&mut self, clave: &str, valor: &str) {
        let Some(wid) = self.selected.clone() else { return };
        self.state.set_field(&wid, clave, valor);
        self.informar(vec![]);
    }

    pub fn elegir_tipo_fondo(&mut self, tipo: &str) {
        self.pendientes.retain(|c, _| !matches!(c, Campo::Fondo(_) | Campo::Parada(..)));
        self.state.set_background_type(tipo);
        self.informar(vec![]);
    }

    pub fn elegir_fondo(&mut self, clave: &str, valor: &str) {
        self.state.set_background_field(clave, valor);
        self.informar(vec![]);
    }

    pub fn elegir_fuente(&mut self, alias: &str, clave: &str, valor: &str) {
        self.state.set_font_field(alias, clave, valor);
        self.informar(vec![]);
    }

    pub fn agregar_fuente(&mut self) {
        self.aplicar_pendientes(None);
        let alias = std::mem::take(&mut self.font_nuevo);
        let r = self.state.add_font(&alias);
        // Los errores de validación se muestran igual que siempre.
        let rechazo = if r == self.state.errors { vec![] } else { r };
        self.informar(rechazo);
    }

    pub fn borrar_fuente(&mut self, alias: &str) {
        self.aplicar_pendientes(None);
        let r = self.state.remove_font(alias);
        let rechazo = if r == self.state.errors { vec![] } else { r };
        self.informar(rechazo);
    }

    pub fn agregar_parada(&mut self) {
        self.aplicar_pendientes(None);
        self.state.add_stop();
        self.informar(vec![]);
    }

    pub fn borrar_parada(&mut self, i: usize) {
        self.aplicar_pendientes(None);
        let r = self.state.remove_stop(i);
        let rechazo = if r == self.state.errors { vec![] } else { r };
        self.informar(rechazo);
    }

    pub fn elegir_operador(&mut self, i: usize, op: &str) {
        let Some(wid) = self.selected.clone() else { return };
        let r = self.state.set_rule(&wid, i, "op", op);
        self.informar(r);
    }

    pub fn agregar_regla(&mut self) {
        let Some(wid) = self.selected.clone() else { return };
        self.aplicar_pendientes(None);
        self.state.add_rule(&wid);
        self.informar(vec![]);
    }

    pub fn borrar_regla(&mut self, i: usize) {
        let Some(wid) = self.selected.clone() else { return };
        self.aplicar_pendientes(None);
        self.state.remove_rule(&wid, i);
        self.informar(vec![]);
    }

    /// Las opciones del selector de métrica: encabezados por dispositivo (no
    /// seleccionables) y las métricas con nombre legible.
    pub fn opciones_metrica(&mut self) -> Vec<Opcion> {
        let mut out = vec![];
        for (grupo, filas) in self.state.metric_groups() {
            out.push(Opcion::Encabezado(grupo));
            out.extend(filas.into_iter().map(|(id, etiqueta)| Opcion::Metrica { id, etiqueta }));
        }
        out
    }

    pub fn elegir_opcion(&mut self, opcion: &Opcion) {
        if let Opcion::Metrica { id, .. } = opcion {
            self.elegir("metric", id);
        }
    }

    // --- arrastre sobre la vista previa (coordenadas de panel) ---

    pub fn presionar(&mut self, x: i64, y: i64) -> bool {
        // Un clic en el vacío NO deselecciona: se perdería lo que se estaba editando.
        let Some(wid) = self.state.hit_test(x, y) else { return false };
        self.aplicar_pendientes(None);
        self.seleccionar(&wid);
        self.state.begin_drag(&wid, x, y);
        true
    }

    pub fn arrastrar(&mut self, x: i64, y: i64) {
        self.state.drag_to(x, y);
        self.informar(vec![]);
    }

    pub fn soltar(&mut self) {
        self.state.end_drag();
    }

    // --- zoom ---

    pub fn zoom_a(&mut self, k: f64) {
        self.zoom = Some(k.clamp(ZOOM_MIN, ZOOM_MAX));
        self.escala = self.zoom.unwrap_or(k);
    }

    /// Ctrl+0: volver a ajustar al contenedor.
    pub fn ajustar_zoom(&mut self) {
        self.zoom = None;
    }

    /// La escala de este cuadro. El zoom a mano le gana al ajuste.
    pub fn escala_para(&mut self, ancho: f64, alto: f64) -> f64 {
        let (pw, ph) = self.state.canvas();
        self.escala = self.zoom.unwrap_or_else(|| {
            if ancho <= 1.0 || alto <= 1.0 {
                PREVIEW_SCALE
            } else {
                // Más de 1:1 es agrandado borroso que nadie pidió.
                (ancho / pw as f64).min(alto / ph as f64).clamp(ZOOM_MIN, 1.0)
            }
        });
        self.escala
    }

    pub fn grilla_fina_visible(&self) -> bool {
        f64::from(GRILLA_FINA) * self.escala >= 12.0
    }

    // --- vivo ---

    pub fn alternar_vivo(&mut self, si: bool) {
        self.en_vivo = si;
        if si {
            self.tick_vivo();
        } else {
            self.state.sample = demo_sample();
            self.cambio();
        }
    }

    /// Lee del archivo de estado la muestra que publica el motor.
    pub fn tick_vivo(&mut self) {
        let estado = StatusFile::new(self.state.anchor().status_path()).read();
        let Some(vivo) = estado.as_ref().and_then(|s| s.get("sample")) else { return };
        let Ok(vivo) = serde_json::from_value::<crate::metrics::Sample>(
            serde_json::Value::Object(
                vivo.as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(_, v)| v.is_number() || v.is_string())
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
            ),
        ) else {
            return;
        };
        if vivo.is_empty() {
            return;
        }
        let mut base = demo_sample();
        base.extend(vivo);
        self.state.sample = base;
        self.cambio();
    }

    // --- archivo del fondo ---

    /// Deja `origen` disponible como asset y lo escribe en `src`. Si está fuera de
    /// `vmaxpanel/assets` lo COPIA: el motor rechaza rutas de afuera.
    pub fn usar_asset(&mut self, origen: &Path) -> Option<String> {
        let nombre_de = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if !origen.exists() {
            self.decir(format!("{} does not exist", nombre_de(origen)), Rol::Error);
            return None;
        }
        let raiz = self.assets_dir.clone();
        let resultado = std::fs::create_dir_all(&raiz).and_then(|()| {
            match ya_esta_adentro(origen, &raiz) {
                Some(n) => Ok(n),
                None => copiar_asset(origen, &raiz),
            }
        });
        let nombre = match resultado {
            Ok(n) => n,
            Err(e) => {
                self.decir(format!("could not copy {}: {e}", nombre_de(origen)), Rol::Error);
                return None;
            }
        };
        self.pendientes.remove(&Campo::Fondo("src".into()));
        self.elegir_fondo("src", &nombre);
        self.decir(format!("background: {nombre}"), Rol::Ok);
        Some(nombre)
    }

    // --- exportar / importar ---

    pub fn exportar_a(&mut self, destino: &Path) {
        let nombre = destino.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if self.state.dirty {
            // Exportar lee el ARCHIVO, no la pantalla.
            self.decir("there are unsaved changes: save first, then export", Rol::Warn);
            return;
        }
        if destino.exists() {
            self.decir(format!("{nombre} already exists: pick another name"), Rol::Warn);
            return;
        }
        match bundle::export_profile(&self.state.path, destino, &self.assets_dir) {
            Ok(info) => {
                let assets = if info.assets.is_empty() {
                    "no assets".to_string()
                } else {
                    info.assets.join(", ")
                };
                self.decir(
                    format!(
                        "exported to {nombre} ({assets}). Fonts do not travel: they are \
                         requested by family."
                    ),
                    Rol::Ok,
                );
            }
            Err(e) => self.decir(e.0, Rol::Error),
        }
    }

    /// Importa, preguntando antes si hay cambios sin guardar.
    pub fn pedir_importar(&mut self, origen: &Path) {
        if self.pedir(Abandono::Importar(origen.to_path_buf())) {
            self.importar_de(origen);
        }
    }

    /// Importa y pasa a editar lo importado.
    pub fn importar_de(&mut self, origen: &Path) {
        let info = match bundle::import_bundle(
            origen,
            &self.perfiles_dir,
            &self.assets_dir,
            "renombrar",
        ) {
            Ok(i) => i,
            Err(e) => return self.decir(e.0, Rol::Error),
        };
        self.abrir(&info.profile);
        let faltan = info.fuentes_faltantes.join(", ");
        let aviso = if faltan.is_empty() {
            String::new()
        } else {
            format!(" Careful: you do not have {faltan}, so it looks different.")
        };
        let nombre = info.profile.file_name().unwrap_or_default().to_string_lossy().into_owned();
        self.decir(
            format!("imported as {nombre}, and opened.{aviso}"),
            if faltan.is_empty() { Rol::Ok } else { Rol::Warn },
        );
    }

    pub fn abrir(&mut self, perfil: &Path) {
        self.pendientes.clear();
        self.state.path = perfil.to_path_buf();
        self.state.sample = demo_sample();
        self.state.reload();
        self.selected = None;
        self.refrescar(true);
    }
}

/// El nombre relativo (con `/`) si `origen` ya vive bajo `raiz`.
fn ya_esta_adentro(origen: &Path, raiz: &Path) -> Option<String> {
    let (o, r) = (std::fs::canonicalize(origen).ok()?, std::fs::canonicalize(raiz).ok()?);
    let rel = o.strip_prefix(r).ok()?;
    Some(rel.to_string_lossy().replace('\\', "/"))
}

/// Copia (archivo o carpeta) sin pisar el asset de otro perfil: mismo contenido se
/// reutiliza, distinto se renombra a `-2`.
fn copiar_asset(origen: &Path, raiz: &Path) -> std::io::Result<String> {
    let nombre = origen
        .file_name()
        .ok_or_else(|| std::io::Error::other("no file name"))?
        .to_string_lossy()
        .into_owned();
    let stem = origen.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let ext = origen.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let mut elegido = nombre;
    let mut i = 2;
    while raiz.join(&elegido).exists() {
        if mismo_contenido(origen, &raiz.join(&elegido))? {
            return Ok(elegido);
        }
        elegido = format!("{stem}-{i}{ext}");
        i += 1;
    }
    let destino = raiz.join(&elegido);
    if origen.is_dir() {
        copiar_carpeta(origen, &destino)?;
    } else {
        std::fs::copy(origen, &destino)?;
    }
    Ok(elegido)
}

fn copiar_carpeta(de: &Path, a: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(a)?;
    for e in std::fs::read_dir(de)? {
        let e = e?;
        let destino = a.join(e.file_name());
        if e.file_type()?.is_dir() {
            copiar_carpeta(&e.path(), &destino)?;
        } else {
            std::fs::copy(e.path(), destino)?;
        }
    }
    Ok(())
}

// Lo que pide cada columna: controles y la vista previa de un panel vertical.
const ANCHO_CONTROLES: f64 = 700.0;
const ANCHO_PREVIEW: f64 = 420.0;

/// Tamaño inicial acotado por la pantalla: en 1366x768 pedir 950 de alto escondería Save.
pub fn geometria_inicial(ancho_pantalla: f64, alto_pantalla: f64) -> (f64, f64) {
    let ancho = (ANCHO_CONTROLES + ANCHO_PREVIEW).min((ancho_pantalla * 0.9).floor());
    let alto = 950f64.min((alto_pantalla * 0.85).floor());
    (ancho.max(900.0), alto.max(600.0))
}
