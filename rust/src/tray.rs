//! El ícono de la bandeja: la cara visible de la app (port de `vmaxpanel/tray.py`).
//!
//! Win32 directo, como en Python: `tray-icon` ignora un `NIM_ADD` rechazado, y al
//! inicio de sesión (cuando arranca la tarea) eso deja la app sin menú y sin aviso.
//!
//! Acá no hay lógica de negocio: el menú sólo invoca métodos de `PanelApp`. El menú y
//! el texto emergente son funciones puras; la ventana vive en `tray/win.rs`.

use std::cell::{Cell, RefCell};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use serde_json::Value;

use crate::app::{AppConfig, PanelApp, load_saved_profile, misma_ruta};
use crate::cli::Args;
use crate::paths::Anchor;
use crate::providers::build_registry_without_sensors;

#[cfg(windows)]
mod win;

pub const CMD_STATE: u32 = 1001;
pub const CMD_TOGGLE: u32 = 1002;
pub const CMD_EDITOR: u32 = 1003;
pub const CMD_PROFILE: u32 = 1004;
pub const CMD_LOG: u32 = 1005;
pub const CMD_RESTART: u32 = 1006;
pub const CMD_QUIT: u32 = 1007;
pub const CMD_EXPORT: u32 = 1008;
pub const CMD_SCREENSHOT: u32 = 1009;
// Cada lista tiene su rango (base + índice): si se pisaran con los ids fijos, elegir
// unos fps podría cerrar la app.
pub const CMD_FPS_BASE: u32 = 1100;
pub const CMD_PROFILE_BASE: u32 = 1200;
pub const CMD_BRIGHT_BASE: u32 = 1300;

pub const NIM_ADD: u32 = 0;
pub const NIM_MODIFY: u32 = 1;
pub const NIM_DELETE: u32 = 2;

pub const WM_DESTROY: u32 = 0x0002;
pub const WM_RBUTTONUP: u32 = 0x0205;
pub const WM_LBUTTONDBLCLK: u32 = 0x0203;
/// El mensaje propio del ícono (WM_APP de Python).
pub const WM_TRAY: u32 = 0x0400 + 1;

// Esperas entre intentos de poner el ícono (ms). La primera es 0; el resto cubre la
// carrera del inicio de sesión, con la barra todavía sin armar. Suman ~7 s.
const ESPERAS_ICONO: [u64; 6] = [0, 500, 1000, 1500, 2000, 2000];

const PREFIJO_TIP: &str = "VMax Panel";
const MAX_PROBLEMAS: usize = 4;
const ANCHO_LINEA: usize = 70;

/// Lo que la bandeja le pide a la app; `PanelApp` en producción, un falso en los tests.
pub trait AppBandeja: Send + Sync {
    fn state(&self) -> Value;
    fn profile_path(&self) -> PathBuf;
    fn problems(&self) -> Vec<String>;
    fn profiles(&self) -> Vec<PathBuf>;
    fn set_profile(&self, path: &Path);
    fn fps_options(&self) -> Vec<(i64, String)>;
    fn fps(&self) -> Option<f64>;
    fn set_fps(&self, valor: i64);
    fn brightness_options(&self) -> Vec<(i64, String)>;
    fn brightness(&self) -> Option<f64>;
    fn set_brightness(&self, valor: i64);
    fn toggle(&self);
    fn restart(&self);
    fn export_profile(&self) -> (Option<PathBuf>, String);
    fn save_screenshot(&self) -> (Option<PathBuf>, String);
}

// Los errores de estas órdenes no tienen ventana donde mostrarse: van al log.
fn anotar(errores: Vec<String>) {
    for e in errores {
        decir_real(true, &e);
    }
}

impl AppBandeja for PanelApp {
    fn state(&self) -> Value {
        PanelApp::state(self)
    }
    fn profile_path(&self) -> PathBuf {
        PanelApp::profile_path(self)
    }
    fn problems(&self) -> Vec<String> {
        PanelApp::problems(self)
    }
    fn profiles(&self) -> Vec<PathBuf> {
        PanelApp::profiles(self)
    }
    fn set_profile(&self, path: &Path) {
        anotar(PanelApp::set_profile(self, path));
    }
    fn fps_options(&self) -> Vec<(i64, String)> {
        PanelApp::fps_options(self)
    }
    fn fps(&self) -> Option<f64> {
        PanelApp::fps(self)
    }
    fn set_fps(&self, valor: i64) {
        anotar(PanelApp::set_fps(self, valor));
    }
    fn brightness_options(&self) -> Vec<(i64, String)> {
        PanelApp::brightness_options(self)
    }
    fn brightness(&self) -> Option<f64> {
        PanelApp::brightness(self)
    }
    fn set_brightness(&self, valor: i64) {
        anotar(PanelApp::set_brightness(self, valor));
    }
    // El aviso de "ya hay otro motor" lo imprime la propia app.
    fn toggle(&self) {
        let _ = PanelApp::toggle(self);
    }
    fn restart(&self) {
        self.stop();
        let _ = self.start();
    }
    fn export_profile(&self) -> (Option<PathBuf>, String) {
        PanelApp::export_profile(self, None, None, None)
    }
    fn save_screenshot(&self) -> (Option<PathBuf>, String) {
        PanelApp::save_screenshot(self, None, None)
    }
}

// --- menú y texto emergente (puro) ---

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Separador,
    Entrada { id: u32, texto: String, gris: bool, marcado: bool },
    Sub { texto: String, items: Vec<Item> },
}

/// (comando, etiqueta, marcada).
pub type Entradas = Vec<(u32, String, bool)>;

/// Lo que el menú necesita además del estado.
#[derive(Debug, Clone, Default)]
pub struct Opciones {
    pub problemas: Vec<String>,
    pub brillo: Entradas,
    pub perfiles: Entradas,
    pub fps: Entradas,
    pub hay_log: bool,
}

fn recortar_utf16(texto: &str, max: usize) -> String {
    let mut unidades = 0;
    texto
        .chars()
        .take_while(|c| {
            unidades += c.len_utf16();
            unidades <= max
        })
        .collect()
}

fn marca(estado: &Value, clave: &str) -> bool {
    estado[clave].as_bool().unwrap_or(false)
}

/// El texto emergente: lo único que se ve sin abrir el menú. `szTip` es WCHAR[128].
pub fn texto_tooltip(estado: &Value) -> String {
    if marca(estado, "paused") {
        return format!("{PREFIJO_TIP} — paused");
    }
    if !marca(estado, "running") {
        return format!("{PREFIJO_TIP} — stopped");
    }
    let temps: Vec<String> = [("CPU", "cpu.temp"), ("GPU", "gpu.temp")]
        .iter()
        .filter_map(|(etq, clave)| {
            let v = estado["sample"][*clave].as_f64()?;
            Some(format!("{etq} {v:.0}°C"))
        })
        .collect();
    let extra = if temps.is_empty() {
        String::new()
    } else {
        format!(" · {}", temps.join(" · "))
    };
    let perfil = estado["profile"].as_str().filter(|p| !p.is_empty());
    let texto = format!(
        "{PREFIJO_TIP} — {}, {} frames{extra}",
        perfil.unwrap_or("no profile"),
        estado["frames"].as_u64().unwrap_or(0)
    );
    recortar_utf16(&texto, 127)
}

/// Los problemas recortados para caber en el menú: cuatro y un contador. Quien
/// necesita los veinte abre el log.
pub fn lineas_de_problemas(problemas: &[String]) -> Vec<String> {
    let mut lineas: Vec<String> = problemas
        .iter()
        .take(MAX_PROBLEMAS)
        .map(|p| format!("⚠ {}", p.chars().take(ANCHO_LINEA).collect::<String>()))
        .collect();
    if problemas.len() > MAX_PROBLEMAS {
        lineas.push(format!(
            "… and {} more (see the log)",
            problemas.len() - MAX_PROBLEMAS
        ));
    }
    lineas
}

fn numeradas(base: u32, opciones: Vec<(i64, String)>, actual: Option<f64>) -> Entradas {
    opciones
        .into_iter()
        .zip(base..)
        .map(|((valor, etiqueta), cmd)| (cmd, etiqueta, actual == Some(valor as f64)))
        .collect()
}

fn entrada(id: u32, texto: impl Into<String>) -> Item {
    Item::Entrada { id, texto: texto.into(), gris: false, marcado: false }
}

fn gris(id: u32, texto: impl Into<String>) -> Item {
    Item::Entrada { id, texto: texto.into(), gris: true, marcado: false }
}

fn submenu(texto: &str, entradas: &Entradas) -> Item {
    let items = entradas
        .iter()
        .map(|(id, texto, marcado)| Item::Entrada {
            id: *id,
            texto: texto.clone(),
            gris: false,
            marcado: *marcado,
        })
        .collect();
    Item::Sub { texto: texto.into(), items }
}

pub fn menu(estado: &Value, editor_abierto: bool, opciones: &Opciones) -> Vec<Item> {
    let titulo = if marca(estado, "paused") {
        "Paused".to_owned()
    } else if !marca(estado, "running") {
        "Stopped".to_owned()
    } else {
        format!(
            "{} · {} frames",
            estado["panel"].as_str().unwrap_or("disconnected"),
            estado["frames"].as_u64().unwrap_or(0)
        )
    };
    let mut items = vec![gris(CMD_STATE, titulo)];
    // Los problemas arriba, antes de cualquier acción.
    items.extend(lineas_de_problemas(&opciones.problemas).into_iter().map(|l| gris(0, l)));
    items.push(Item::Separador);
    let pausa = if marca(estado, "paused") { "Resume" } else { "Pause (releases the port)" };
    items.push(entrada(CMD_TOGGLE, pausa));
    items.push(entrada(CMD_RESTART, "Restart the engine"));
    items.push(submenu("Brightness", &opciones.brillo));
    // Con el editor abierto, perfil y fps se atenúan: los dos escriben el mismo
    // archivo y el último que guarda borra al otro.
    if editor_abierto {
        items.push(gris(0, "Profile (close the editor first)"));
        items.push(gris(0, "Frames per second (close the editor first)"));
    } else {
        items.push(submenu("Profile", &opciones.perfiles));
        items.push(submenu("Frames per second", &opciones.fps));
    }
    items.push(Item::Separador);
    items.push(entrada(CMD_EDITOR, "Layout editor…"));
    items.push(entrada(CMD_PROFILE, "Open the profile (JSON)"));
    items.push(entrada(CMD_EXPORT, "Export the profile…"));
    items.push(entrada(CMD_SCREENSHOT, "Save screenshot…"));
    items.push(if opciones.hay_log {
        entrada(CMD_LOG, "View the log")
    } else {
        gris(CMD_LOG, "View the log")
    });
    items.push(Item::Separador);
    items.push(entrada(CMD_QUIT, "Exit"));
    items
}

// --- que el ícono se VEA ---

/// Una subclave de `HKCU\Control Panel\NotifyIconSettings`.
#[derive(Debug, Clone, Default)]
pub struct EntradaIcono {
    pub subclave: String,
    pub exe: String,
    pub tooltip: String,
    /// `IsPromoted` si existe.
    pub promovido: Option<u32>,
}

/// Saca el ícono del menú de ocultos, donde Windows 11 manda todo ícono nuevo.
/// Devuelve `true` si cambió algo.
///
/// Un `IsPromoted` presente no se toca: en 0 significa que el usuario lo apagó a mano.
/// Nunca falla: es cosmético y no puede frenar el arranque de la bandeja.
pub fn promover_icono(
    exe: &str,
    tip_prefijo: &str,
    leer: impl FnOnce() -> io::Result<Vec<EntradaIcono>>,
    mut escribir: impl FnMut(&str, u32) -> io::Result<()>,
) -> bool {
    let Ok(entradas) = leer() else {
        return false;
    };
    let exe = exe.to_lowercase();
    entradas
        .iter()
        .find(|e| e.exe.to_lowercase() == exe && e.tooltip.starts_with(tip_prefijo))
        .is_some_and(|e| e.promovido.is_none() && escribir(&e.subclave, 1).is_ok())
}

// --- la bandeja ---

/// Lo que toca Windows; los tests lo reemplazan.
pub trait Shell {
    /// `Shell_NotifyIconW`: `false` si Windows lo rechazó.
    fn notificar(&self, accion: u32, tip: &str) -> bool;
    /// Muestra el menú y devuelve el comando elegido (0 = ninguno).
    fn mostrar_menu(&self, items: &[Item]) -> u32;
    /// Destruye la ventana oculta.
    fn salir(&self);
    /// Corta el bombeo de mensajes.
    fn terminar_bombeo(&self);
}

/// El proceso del editor.
pub trait Proceso {
    fn vivo(&mut self) -> bool;
    /// El código con que terminó, si terminó mal.
    fn fallo(&mut self) -> Option<i32> {
        None
    }
}

struct Hijo(std::process::Child);

impl Proceso for Hijo {
    fn vivo(&mut self) -> bool {
        matches!(self.0.try_wait(), Ok(None))
    }

    fn fallo(&mut self) -> Option<i32> {
        match self.0.try_wait() {
            Ok(Some(s)) if !s.success() => Some(s.code().unwrap_or(-1)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evento {
    Menu,
    DobleClic,
    Refrescar,
    /// Explorer se reinició y el ícono anterior ya no existe.
    BarraCreada,
    Destruir,
}

/// Traduce un mensaje de Windows; `None` = no es nuestro.
pub fn evento(msg: u32, lparam: isize, barra_creada: u32) -> Option<Evento> {
    match msg {
        WM_TRAY => Some(match (lparam & 0xFFFF) as u32 {
            WM_RBUTTONUP => Evento::Menu,
            WM_LBUTTONDBLCLK => Evento::DobleClic,
            _ => Evento::Refrescar,
        }),
        WM_DESTROY => Some(Evento::Destruir),
        m if m == barra_creada && m != 0 => Some(Evento::BarraCreada),
        _ => None,
    }
}

type Tarea = Box<dyn FnOnce() + Send>;
/// (es un error, texto).
pub type Decir = Arc<dyn Fn(bool, &str) + Send + Sync>;
pub type LanzadorEditor = Box<dyn Fn(&Path) -> io::Result<Box<dyn Proceso>>>;

/// Todos los métodos toman `&self`: el menú corre un bucle de mensajes anidado y la
/// ventana puede volver a entrar mientras está abierto.
pub struct Bandeja<S: Shell> {
    pub shell: S,
    app: Arc<dyn AppBandeja>,
    pub log_path: Option<PathBuf>,
    pub editor: RefCell<Option<Box<dyn Proceso>>>,
    pub lanzar_editor: LanzadorEditor,
    /// Lo que puede tardar no corre en el hilo de los mensajes.
    pub lanzar: Box<dyn Fn(Tarea)>,
    pub abrir: Arc<dyn Fn(&Path) + Send + Sync>,
    pub decir: Decir,
    pub promover: Box<dyn Fn() -> bool>,
    pub dormir: Box<dyn Fn(Duration)>,
    icono_puesto: Cell<bool>,
    hay_icono: Cell<bool>,
    destruida: Cell<bool>,
}

/// Borra el ícono y destruye la ventana al soltarse, salga `run` como salga (error del
/// bombeo o pánico). Tras un cierre normal no hace nada.
pub struct Desmonte<'a, S: Shell>(pub &'a Bandeja<S>);

impl<S: Shell> Drop for Desmonte<'_, S> {
    fn drop(&mut self) {
        self.0.desmontar();
    }
}

fn decir_real(error: bool, texto: &str) {
    // Sin consola ni log la escritura falla; no es motivo para caerse.
    let _ = if error {
        writeln!(io::stderr(), "{texto}")
    } else {
        writeln!(io::stdout(), "{texto}")
    };
}

// Proceso aparte: el panel sigue dibujando si el editor se cae. Sin heredar la salida:
// al cerrarse la bandeja, el pipe del log roto haría caer al editor.
fn editor_real(perfil: &Path) -> io::Result<Box<dyn Proceso>> {
    let hijo = Command::new(std::env::current_exe()?)
        .args(["--editor", "--profile"])
        .arg(perfil)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    Ok(Box::new(Hijo(hijo)))
}

fn promover_real() -> bool {
    #[cfg(windows)]
    {
        std::env::current_exe().is_ok_and(|exe| {
            promover_icono(
                &exe.to_string_lossy(),
                PREFIJO_TIP,
                win::leer_entradas_icono,
                win::escribir_promovido,
            )
        })
    }
    #[cfg(not(windows))]
    false
}

impl<S: Shell> Bandeja<S> {
    pub fn new(app: Arc<dyn AppBandeja>, shell: S, log_path: Option<PathBuf>) -> Self {
        Self {
            shell,
            app,
            log_path,
            editor: RefCell::new(None),
            lanzar_editor: Box::new(editor_real),
            lanzar: Box::new(|tarea| {
                thread::spawn(tarea);
            }),
            abrir: Arc::new(abrir_con_shell),
            decir: Arc::new(decir_real),
            promover: Box::new(promover_real),
            dormir: Box::new(thread::sleep),
            icono_puesto: Cell::new(false),
            hay_icono: Cell::new(false),
            destruida: Cell::new(false),
        }
    }

    pub fn icono_puesto(&self) -> bool {
        self.icono_puesto.get()
    }

    fn tip(&self) -> String {
        texto_tooltip(&self.app.state())
    }

    /// Pone el ícono VERIFICANDO que Windows lo aceptó: al inicio de sesión la barra
    /// puede no estar lista, y sin ícono no hay menú.
    pub fn agregar_icono(&self) {
        let tip = self.tip();
        self.hay_icono.set(true);
        self.icono_puesto.set(false);
        for (intento, espera) in ESPERAS_ICONO.iter().enumerate() {
            if self.shell.notificar(NIM_ADD, &tip) {
                self.icono_puesto.set(true);
                if intento > 0 {
                    (self.decir)(false, &format!("tray icon added on attempt {}", intento + 1));
                }
                // La entrada del registro recién existe después del NIM_ADD. Y Windows
                // decide barra u ocultos en ese momento: hay que borrar y volver a poner.
                if (self.promover)() {
                    (self.decir)(
                        false,
                        "the icon was hidden (the Windows 11 default): promoted it to the taskbar",
                    );
                    self.shell.notificar(NIM_DELETE, &tip);
                    self.shell.notificar(NIM_ADD, &tip);
                }
                return;
            }
            if *espera > 0 {
                (self.dormir)(Duration::from_millis(*espera));
            }
        }
        (self.decir)(
            true,
            "could not add the icon to the tray: Windows rejected NIM_ADD. The panel keeps \
             drawing, but with no menu. The editor still opens with 'vmaxpanel --editor', \
             and it comes down with 'vmaxpanel --stop'.",
        );
    }

    /// `TaskbarCreated` llega también al cambiar el DPI, con el ícono todavía puesto:
    /// agregarlo de nuevo fallaría y trabaría el hilo de mensajes en los reintentos.
    fn reponer_icono(&self) {
        if self.shell.notificar(NIM_MODIFY, &self.tip()) {
            self.hay_icono.set(true);
            self.icono_puesto.set(true);
        } else {
            self.agregar_icono();
        }
    }

    fn quitar_icono(&self) {
        if self.hay_icono.replace(false) {
            self.shell.notificar(NIM_DELETE, "");
        }
    }

    fn desmontar(&self) {
        // La marca va antes: `salir` vuelve a entrar con `Destruir`.
        if !self.destruida.replace(true) {
            self.quitar_icono();
            self.shell.salir();
        }
    }

    fn refrescar_tip(&self) {
        // De paso, avisa si el editor se cayó sin esperar a que se abra el menú.
        self.editor_abierto();
        if self.hay_icono.get() {
            self.shell.notificar(NIM_MODIFY, &self.tip());
        }
    }

    pub fn editor_abierto(&self) -> bool {
        let fallo = {
            let mut editor = self.editor.borrow_mut();
            let Some(proceso) = editor.as_mut() else {
                return false;
            };
            if proceso.vivo() {
                return true;
            }
            let fallo = proceso.fallo();
            *editor = None;
            fallo
        };
        if let Some(codigo) = fallo {
            (self.decir)(true, &format!("the editor exited with code {codigo}"));
        }
        false
    }

    /// Uno solo: dos editores sobre el mismo perfil se pisan los guardados.
    pub fn abrir_editor(&self) {
        if self.editor_abierto() {
            return;
        }
        match (self.lanzar_editor)(&self.app.profile_path()) {
            Ok(proceso) => *self.editor.borrow_mut() = Some(proceso),
            Err(e) => (self.decir)(true, &format!("could not open the editor: {e}")),
        }
    }

    pub fn opciones(&self) -> Opciones {
        let actual = self.app.profile_path();
        let perfiles = self
            .app
            .profiles()
            .iter()
            .zip(CMD_PROFILE_BASE..)
            .map(|(p, cmd)| {
                let nombre = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                (cmd, nombre, misma_ruta(p, &actual))
            })
            .collect();
        Opciones {
            problemas: self.app.problems(),
            brillo: numeradas(CMD_BRIGHT_BASE, self.app.brightness_options(), self.app.brightness()),
            perfiles,
            fps: numeradas(CMD_FPS_BASE, self.app.fps_options(), self.app.fps()),
            hay_log: self.log_path.as_deref().is_some_and(Path::exists),
        }
    }

    fn mostrar_menu(&self) {
        let estado = self.app.state();
        let items = menu(&estado, self.editor_abierto(), &self.opciones());
        let cmd = self.shell.mostrar_menu(&items);
        if cmd != 0 {
            self.despachar(cmd);
        }
    }

    // En otro hilo: reiniciar el motor o comprimir un video congelaría la bandeja.
    fn en_hilo(&self, tarea: impl FnOnce(&dyn AppBandeja) + Send + 'static) {
        let app = self.app.clone();
        (self.lanzar)(Box::new(move || tarea(app.as_ref())));
    }

    fn entregar(&self, pedido: fn(&dyn AppBandeja) -> (Option<PathBuf>, String), carpeta: bool) {
        let (abrir, decir) = (self.abrir.clone(), self.decir.clone());
        self.en_hilo(move |app| {
            let (destino, mensaje) = pedido(app);
            decir(false, &mensaje);
            // Abrir el resultado es la única confirmación: la bandeja no tiene ventana.
            if let Some(destino) = destino {
                match destino.parent() {
                    Some(padre) if carpeta => abrir(padre),
                    _ => abrir(&destino),
                }
            }
        });
    }

    pub fn despachar(&self, cmd: u32) {
        let elegido = |base: u32, cupo: u32| {
            (base..base + cupo).contains(&cmd).then(|| (cmd - base) as usize)
        };
        if let Some(i) = elegido(CMD_BRIGHT_BASE, 16) {
            if let Some(&(valor, _)) = self.app.brightness_options().get(i) {
                self.en_hilo(move |app| app.set_brightness(valor));
            }
        } else if let Some(i) = elegido(CMD_PROFILE_BASE, 32) {
            if let Some(perfil) = self.app.profiles().into_iter().nth(i) {
                self.en_hilo(move |app| app.set_profile(&perfil));
            }
        } else if let Some(i) = elegido(CMD_FPS_BASE, 64) {
            // El editor tiene el perfil en memoria: al guardar borraría los fps.
            if !self.editor_abierto()
                && let Some(&(valor, _)) = self.app.fps_options().get(i)
            {
                self.en_hilo(move |app| app.set_fps(valor));
            }
        } else {
            match cmd {
                CMD_TOGGLE => self.en_hilo(|app| app.toggle()),
                CMD_RESTART => self.en_hilo(|app| app.restart()),
                CMD_EDITOR => self.abrir_editor(),
                CMD_PROFILE => (self.abrir)(&self.app.profile_path()),
                CMD_EXPORT => self.entregar(|app| app.export_profile(), true),
                CMD_SCREENSHOT => self.entregar(|app| app.save_screenshot(), false),
                CMD_LOG => {
                    if let Some(log) = &self.log_path {
                        (self.abrir)(log);
                    }
                }
                CMD_QUIT => self.shell.salir(),
                _ => {}
            }
        }
    }

    pub fn atender(&self, ev: Evento) {
        match ev {
            Evento::Menu => self.mostrar_menu(),
            Evento::DobleClic => self.abrir_editor(),
            Evento::Refrescar => self.refrescar_tip(),
            Evento::BarraCreada => self.reponer_icono(),
            Evento::Destruir => {
                self.destruida.set(true);
                self.quitar_icono();
                self.shell.terminar_bombeo();
            }
        }
    }
}

/// Abre un archivo con su app asociada, sin bloquear la bandeja.
fn abrir_con_shell(ruta: &Path) {
    #[cfg(windows)]
    if win::shell_open(ruta) {
        return;
    }
    // Python cae a `cmd /c start`, pero cmd reinterpreta `&` y `^` del nombre del archivo y
    // el proceso corre elevado: sin respaldo por shell, sólo el aviso.
    decir_real(true, &format!("could not open {}", ruta.display()));
}

/// `--bandeja`: el `main` de `tray.py`. El log ya lo redirigió el CLI.
pub fn desde_cli(anchor: &Anchor, args: &Args) -> i32 {
    let pedido = args.profile.clone().unwrap_or_else(|| anchor.default_profile());
    let perfil = load_saved_profile(&pedido, &anchor.prefs_path());
    let mut cfg = AppConfig::new(anchor.clone());
    cfg.port = args.port.clone();
    // Es el proceso que de verdad maneja el panel: el único que puede contestar `--status`.
    cfg.status_path = Some(anchor.status_path());
    if args.no_sensors {
        cfg.registry_factory = Some(Box::new(|| (build_registry_without_sensors(), None)));
    }
    let app = Arc::new(PanelApp::new(perfil, cfg));
    #[cfg(windows)]
    {
        let icono = anchor.assets_dir().join("vmaxpanel.ico");
        match win::run(app, args.log.clone(), &icono) {
            Ok(()) => 0,
            Err(e) => {
                decir_real(true, &format!("could not start the tray: {e}"));
                1
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        decir_real(true, "the tray only exists on Windows");
        2
    }
}
