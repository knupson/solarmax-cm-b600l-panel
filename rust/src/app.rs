//! El motor corriendo como app dentro de la sesión del usuario (port de `vmaxpanel/app.py`).
//!
//! Acá vive toda la lógica de la bandeja sin una sola llamada a la ventana: la bandeja
//! es sólo el menú que invoca estos métodos. Un servicio de Windows no sirve: corre en
//! la sesión 0, sin ícono ni ventanas.

use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};

use crate::bundle;
use crate::engine::{
    Engine, EngineConfig, Guard, LinkFactory, RealClock, YaCorre, adquirir_instancia_unica,
};
use crate::layout::loader::{self, ProfileStore};
use crate::layout::schema;
use crate::metrics::Sample;
use crate::paths::Anchor;
use crate::providers::{DEFAULT_WARMUP, Registry, SidecarClient, build_registry, strftime_local};
use crate::render::background::ffmpeg_factory;
use crate::render::fonts::FontResolver;
use crate::render::renderer::{History, Renderer, a_rgb};
use crate::render::video::ESPERA_PRIMERO;
use crate::status::{PERIODO, StatusFile};
use crate::transport::{LinkError, PanelLink};

// El costo de cada cadencia está medido contra el panel real (i5-12400F): CPU del
// proceso sostenida 5 s. Elegir 60 fps sin saber que es el 37 % de un núcleo no es elegir.
const FPS_OPCIONES: [(i64, f64); 4] = [(1, 0.6), (10, 5.9), (30, 17.2), (60, 37.2)];
const BRILLOS: [i64; 4] = [25, 50, 75, 100];

pub type PortFactory = Arc<dyn Fn() -> Result<PanelLink, LinkError> + Send + Sync>;
pub type RegistryFactory = Box<dyn FnMut() -> (Registry, Option<SidecarClient>) + Send>;
pub type InstanceFactory = Box<dyn Fn() -> Result<Guard, YaCorre> + Send + Sync>;
type Aviso = Box<dyn Fn(&str) + Send + Sync>;

/// Guarda el perfil elegido para que sobreviva reinicios del equipo y de la tarea.
pub fn save_profile_pref(path: &Path, prefs_path: &Path) -> bool {
    let datos = json!({"profile": resolver(path)});
    let Ok(texto) = serde_json::to_string_pretty(&datos) else {
        return false;
    };
    // write_text de Python traduce los saltos de línea en Windows.
    let texto = if cfg!(windows) {
        texto.replace('\n', "\r\n")
    } else {
        texto
    };
    fs::write(prefs_path, texto).is_ok()
}

/// El perfil guardado si todavía existe; si no, `fallback`.
pub fn load_saved_profile(fallback: &Path, prefs_path: &Path) -> PathBuf {
    fs::read_to_string(prefs_path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v["profile"].as_str().map(PathBuf::from))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| fallback.to_path_buf())
}

// Como Path.resolve(): absoluta, con los enlaces resueltos y sin el prefijo `\\?\`.
fn resolver(path: &Path) -> String {
    let abs = fs::canonicalize(path)
        .or_else(|_| std::path::absolute(path))
        .unwrap_or_else(|_| path.to_path_buf());
    let s = abs.to_string_lossy();
    match s.strip_prefix(r"\\?\UNC\") {
        Some(resto) => format!(r"\\{resto}"),
        None => s.strip_prefix(r"\\?\").unwrap_or(&s).to_owned(),
    }
}

// En Windows `Path` de Python compara sin distinguir mayúsculas.
pub(crate) fn misma_ruta(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        let n = |p: &Path| -> Vec<String> {
            p.components()
                .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
                .collect()
        };
        n(a) == n(b)
    } else {
        a == b
    }
}

fn trabar<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn ahora_local(formato: &str) -> String {
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64();
    strftime_local(formato, t)
}

// Primer nombre libre `<base>.<ext>`, `<base>-2.<ext>`…: nunca se pisa lo anterior.
fn libre(carpeta: &Path, base: &str, ext: &str) -> PathBuf {
    let mut destino = carpeta.join(format!("{base}{ext}"));
    let mut i = 2;
    while destino.exists() {
        destino = carpeta.join(format!("{base}-{i}{ext}"));
        i += 1;
    }
    destino
}

struct Corrida {
    engine: Arc<Engine>,
    hilo: JoinHandle<()>,
}

struct Latido {
    parar: mpsc::Sender<()>,
    hilo: JoinHandle<()>,
}

struct Estado {
    anchor: Anchor,
    profile_path: Mutex<PathBuf>,
    corrida: Mutex<Option<Corrida>>,
    paused: AtomicBool,
    // Última foto en vida: el estado y la muestra con la que se puede sacar una captura.
    ultimo: Mutex<(Map<String, Value>, Sample)>,
    status: Option<StatusFile>,
    aviso_estado: AtomicBool,
    aviso: Aviso,
}

impl Estado {
    fn profile(&self) -> PathBuf {
        trabar(&self.profile_path).clone()
    }

    fn engine(&self) -> Option<Arc<Engine>> {
        trabar(&self.corrida).as_ref().map(|c| c.engine.clone())
    }

    fn running(&self) -> bool {
        trabar(&self.corrida)
            .as_ref()
            .is_some_and(|c| !c.hilo.is_finished())
    }

    fn foto(&self, engine: &Engine, running: bool) -> Map<String, Value> {
        let mut st = match engine.state() {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        let ruta = self.profile().to_string_lossy().into_owned();
        st.insert("profile_path".into(), ruta.into());
        st.insert("running".into(), running.into());
        st.insert("paused".into(), self.paused.load(Ordering::SeqCst).into());
        st
    }

    fn state(&self) -> Value {
        if self.running()
            && let Some(engine) = self.engine()
        {
            return Value::Object(self.foto(&engine, true));
        }
        // Con el motor caído se devuelve la última foto viva: rearmarla desde uno ya
        // cerrado borraría la razón por la que se cayó.
        let mut st = trabar(&self.ultimo).0.clone();
        st.insert("running".into(), false.into());
        st.insert("paused".into(), self.paused.load(Ordering::SeqCst).into());
        Value::Object(st)
    }

    fn problems(&self) -> Vec<String> {
        problemas(&self.state())
    }

    fn publicar_estado(&self) -> bool {
        let Some(status) = &self.status else {
            return false;
        };
        let mut st = self.state();
        st["problems"] = problemas(&st).into();
        let ok = status.write(&st);
        // Una sola vez: el latido corre cada 5 s. Sin este aviso, `--status` diría
        // "no está corriendo" de un panel que sí dibuja.
        if !ok && !self.aviso_estado.swap(true, Ordering::SeqCst) {
            (self.aviso)(&format!(
                "could not publish the status to {}: '--status' will not be able to answer",
                status.path().display()
            ));
        }
        ok
    }
}

// Todo lo que está mal ahora, junto y sin repetidos, en el orden en que aparece.
fn problemas(st: &Value) -> Vec<String> {
    let mut fuera: Vec<String> = Vec::new();
    if let Some(e) = st["last_error"].as_str().filter(|e| !e.is_empty()) {
        fuera.push(e.to_owned());
    }
    if let Some(w) = st["warnings"].as_array() {
        fuera.extend(w.iter().filter_map(|v| v.as_str().map(str::to_owned)));
    }
    if let Some(faltan) = st["unavailable"].as_object().filter(|m| !m.is_empty()) {
        let mut claves: Vec<&str> = faltan.keys().map(String::as_str).collect();
        claves.sort_unstable();
        fuera.push(format!("no data: {}", claves.join(", ")));
    }
    let mut vistos = std::collections::BTreeSet::new();
    fuera.retain(|p| vistos.insert(p.clone()));
    fuera
}

/// Un motor en su propio hilo, con arrancar, pausar y parar.
///
/// `pause()` no es "dejar de dibujar": baja el motor y suelta el puerto, que es como
/// se le presta el panel a LCD Control sin cerrar la app.
pub struct PanelApp {
    estado: Arc<Estado>,
    // Serializa `start`: llamarlo dos veces no levanta dos motores.
    ciclo: Mutex<()>,
    latido: Mutex<Option<Latido>>,
    link: PortFactory,
    registry: Mutex<RegistryFactory>,
    instancia: InstanceFactory,
    periodo: Duration,
}

pub struct AppConfig {
    pub anchor: Anchor,
    pub link_factory: Option<PortFactory>,
    pub registry_factory: Option<RegistryFactory>,
    pub instance_factory: Option<InstanceFactory>,
    pub port: Option<String>,
    /// El archivo de estado es opcional: sin él no se escribe nada ni las prefs.
    pub status_path: Option<PathBuf>,
    pub status_period: Option<f64>,
    pub warn: Option<Aviso>,
}

impl AppConfig {
    pub fn new(anchor: Anchor) -> Self {
        Self {
            anchor,
            link_factory: None,
            registry_factory: None,
            instance_factory: None,
            port: None,
            status_path: None,
            status_period: None,
            warn: None,
        }
    }
}

impl PanelApp {
    pub fn new(profile_path: impl Into<PathBuf>, cfg: AppConfig) -> Self {
        let port = cfg.port;
        let link = cfg
            .link_factory
            .unwrap_or_else(|| Arc::new(move || PanelLink::autodetect(port.as_deref())));
        let script = cfg.anchor.sidecar_script();
        let registry = cfg
            .registry_factory
            .unwrap_or_else(|| Box::new(move || build_registry(&script, DEFAULT_WARMUP)));
        Self {
            estado: Arc::new(Estado {
                anchor: cfg.anchor,
                profile_path: Mutex::new(profile_path.into()),
                corrida: Mutex::new(None),
                paused: AtomicBool::new(false),
                ultimo: Mutex::new((Map::new(), Sample::new())),
                status: cfg.status_path.map(StatusFile::new),
                aviso_estado: AtomicBool::new(false),
                aviso: cfg.warn.unwrap_or_else(|| Box::new(|m| eprintln!("{m}"))),
            }),
            ciclo: Mutex::new(()),
            latido: Mutex::new(None),
            link,
            registry: Mutex::new(registry),
            instancia: cfg
                .instance_factory
                .unwrap_or_else(|| Box::new(adquirir_instancia_unica)),
            periodo: Duration::from_secs_f64(
                cfg.status_period.filter(|p| *p > 0.0).unwrap_or(PERIODO),
            ),
        }
    }

    // --- ciclo de vida ---

    pub fn profile_path(&self) -> PathBuf {
        self.estado.profile()
    }

    pub fn paused(&self) -> bool {
        self.estado.paused.load(Ordering::SeqCst)
    }

    pub fn running(&self) -> bool {
        self.estado.running()
    }

    /// Idempotente. Falla sólo si otro motor ya está corriendo.
    pub fn start(&self) -> Result<(), YaCorre> {
        let _ciclo = trabar(&self.ciclo);
        if self.running() {
            return Ok(());
        }
        self.estado.paused.store(false, Ordering::SeqCst);
        // La instancia se toma antes de armar el registro y el puerto, y se suelta
        // cuando el motor termina (también al pausar).
        let guard = match (self.instancia)() {
            Ok(g) => g,
            Err(e) => {
                trabar(&self.estado.ultimo)
                    .0
                    .insert("last_error".into(), e.to_string().into());
                // No se publica: el archivo de estado es del motor que sí está corriendo.
                (self.estado.aviso)(&e.to_string());
                return Err(e);
            }
        };
        let profile = self.profile_path();
        let mut store = ProfileStore::new(&profile);
        // Un perfil roto no frena el arranque: el motor reintenta y lo relee solo.
        let _ = store.load_now();
        let (registry, client) = (trabar(&self.registry))();
        let link = self.link.clone();
        let factory: LinkFactory = Box::new(move || link());
        let engine = Arc::new(Engine::new(
            store,
            registry,
            EngineConfig::new(profile, self.estado.anchor.clone()),
            factory,
            Arc::new(RealClock::new()),
        ));
        let (estado, motor) = (self.estado.clone(), engine.clone());
        let hilo = thread::Builder::new()
            .name("vmaxpanel-engine".into())
            .spawn(move || servir(&estado, &motor, client, guard))
            .expect("no se pudo crear el hilo del motor");
        *trabar(&self.estado.corrida) = Some(Corrida { engine, hilo });
        self.arrancar_latido();
        Ok(())
    }

    /// Pide la parada y espera. La siesta del motor se corta: no espera el backoff.
    pub fn stop(&self) {
        if let Some(engine) = self.estado.engine() {
            engine.stop();
        }
        let fin = Instant::now() + Duration::from_secs(10);
        while self.running() && Instant::now() < fin {
            thread::sleep(Duration::from_millis(5));
        }
        self.parar_latido();
        let corrida = trabar(&self.estado.corrida).take();
        if let Some(c) = corrida
            && c.hilo.is_finished()
        {
            let _ = c.hilo.join();
        }
        // Se publica DESPUÉS de parar: con running=true en el archivo, `--status`
        // mentiría justo en el caso que más importa.
        self.publicar_estado();
    }

    pub fn pause(&self) {
        if self.paused() {
            return;
        }
        self.stop();
        self.estado.paused.store(true, Ordering::SeqCst);
        // Otra vez: `stop` publicó con paused todavía en falso.
        self.publicar_estado();
    }

    pub fn resume(&self) -> Result<(), YaCorre> {
        if !self.paused() {
            return Ok(());
        }
        self.estado.paused.store(false, Ordering::SeqCst);
        self.start()
    }

    pub fn toggle(&self) -> Result<(), YaCorre> {
        if self.paused() {
            self.resume()
        } else {
            self.pause();
            Ok(())
        }
    }

    // --- perfiles ---

    /// Los .json que están al lado del perfil actual, ordenados.
    pub fn profiles(&self) -> Vec<PathBuf> {
        let actual = self.profile_path();
        let carpeta = match actual.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        let mut hallados: Vec<PathBuf> = fs::read_dir(carpeta)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("json"))
            })
            .collect();
        hallados.sort_by_key(|p| p.to_string_lossy().to_lowercase());
        hallados
    }

    /// Cambia de perfil y reinicia el motor. Devuelve los errores.
    ///
    /// Se valida ANTES de tocar el motor: elegir mal de una lista no puede costar el
    /// perfil que andaba. Reinicio y no recarga porque el registro se arma al arrancar.
    pub fn set_profile(&self, path: &Path) -> Vec<String> {
        if misma_ruta(path, &self.profile_path()) {
            return Vec::new();
        }
        if let Err(e) = loader::load(path) {
            return e.errors;
        }
        let corria = self.running();
        if corria {
            self.stop();
        }
        *trabar(&self.estado.profile_path) = path.to_path_buf();
        if self.estado.status.is_some() {
            save_profile_pref(path, &self.estado.anchor.prefs_path());
        }
        if corria && let Err(e) = self.start() {
            return vec![e.to_string()];
        }
        Vec::new()
    }

    // --- estado publicado a un archivo ---

    /// Escribe el estado actual, si hay un archivo configurado.
    pub fn publicar_estado(&self) -> bool {
        self.estado.publicar_estado()
    }

    fn arrancar_latido(&self) {
        if self.estado.status.is_none() {
            return;
        }
        let mut latido = trabar(&self.latido);
        if latido.as_ref().is_some_and(|l| !l.hilo.is_finished()) {
            return;
        }
        let (parar, rx) = mpsc::channel();
        let (estado, periodo) = (self.estado.clone(), self.periodo);
        let hilo = thread::Builder::new()
            .name("vmaxpanel-estado".into())
            .spawn(move || {
                estado.publicar_estado();
                // Espera cortable: parar el motor no puede tardar un período entero.
                while rx.recv_timeout(periodo) == Err(RecvTimeoutError::Timeout) {
                    estado.publicar_estado();
                }
            })
            .expect("no se pudo crear el hilo del estado");
        *latido = Some(Latido { parar, hilo });
    }

    fn parar_latido(&self) {
        let Some(l) = trabar(&self.latido).take() else {
            return;
        };
        let _ = l.parar.send(());
        let _ = l.hilo.join();
    }

    // --- exportar y capturas ---

    /// Guarda el perfil y sus assets en un paquete. No falla nunca hacia afuera: lo
    /// llama la bomba de mensajes, donde un error no lo ve nadie.
    pub fn export_profile(
        &self,
        carpeta: Option<&Path>,
        assets_dir: Option<&Path>,
        fecha: Option<&str>,
    ) -> (Option<PathBuf>, String) {
        // La carpeta sale de dónde está instalado el paquete, no de dónde está el perfil.
        let anchor = &self.estado.anchor;
        let carpeta = carpeta.map_or_else(|| anchor.exports_dir(), Path::to_path_buf);
        let assets = assets_dir.map_or_else(|| anchor.assets_dir(), Path::to_path_buf);
        let fecha = fecha.map_or_else(|| ahora_local("%Y-%m-%d"), str::to_owned);
        let perfil = self.profile_path();
        let stem = perfil.file_stem().unwrap_or_default().to_string_lossy();
        // Exportar dos veces el mismo día no pisa el paquete que quizá ya se compartió.
        let destino = libre(&carpeta, &format!("{stem}-{fecha}"), bundle::EXT);
        match bundle::export_profile(&perfil, &destino, &assets) {
            Ok(info) => {
                let nombre = destino.file_name().unwrap_or_default().to_string_lossy();
                let extra = match info.assets.len() {
                    0 => String::new(),
                    n => format!(" with {n} asset(s)"),
                };
                let mensaje = format!("exported to {nombre}{extra}");
                (Some(destino), mensaje)
            }
            Err(e) => (None, format!("could not export: {e}")),
        }
    }

    /// Guarda el cuadro actual del panel como PNG.
    pub fn save_screenshot(
        &self,
        carpeta: Option<&Path>,
        fecha: Option<&str>,
    ) -> (Option<PathBuf>, String) {
        let anchor = &self.estado.anchor;
        let carpeta = carpeta.map_or_else(|| anchor.captures_dir(), Path::to_path_buf);
        let fecha = fecha.map_or_else(|| ahora_local("%Y-%m-%d-%H%M%S"), str::to_owned);
        let perfil = self.profile_path();
        let stem = perfil.file_stem().unwrap_or_default().to_string_lossy();
        let destino = libre(&carpeta, &format!("{stem}-{fecha}"), ".png");
        let guardar = || -> Result<(), String> {
            fs::create_dir_all(&carpeta).map_err(|e| e.to_string())?;
            let engine = self.estado.engine();
            let cuadro = match engine.as_ref().and_then(|e| e.last_frame()) {
                Some(img) => a_rgb(&img),
                None => {
                    let layout = loader::load(&perfil).map_err(|e| e.to_string())?;
                    let muestra = match &engine {
                        Some(e) => e.last_sample(),
                        None => trabar(&self.estado.ultimo).1.clone(),
                    };
                    let mut r = Renderer::with_video(
                        layout,
                        FontResolver::default(),
                        anchor,
                        None,
                        ffmpeg_factory(anchor.lib_dir(), ESPERA_PRIMERO),
                    );
                    a_rgb(&r.frame(&muestra, &History::default(), 0.0))
                }
            };
            cuadro
                .save_with_format(&destino, image::ImageFormat::Png)
                .map_err(|e| e.to_string())
        };
        match guardar() {
            Ok(()) => {
                let nombre = destino.file_name().unwrap_or_default().to_string_lossy();
                let mensaje = format!("screenshot saved to {nombre}");
                (Some(destino), mensaje)
            }
            Err(e) => (None, format!("could not save screenshot: {e}")),
        }
    }

    // --- fps y brillo ---

    /// (fps, etiqueta) para el menú.
    pub fn fps_options(&self) -> Vec<(i64, String)> {
        FPS_OPCIONES
            .iter()
            .map(|(v, c)| (*v, format!("{v} fps · {c:.0}% of one core")))
            .collect()
    }

    /// Los fps que dice el perfil en disco, o `None` si no se puede leer.
    pub fn fps(&self) -> Option<f64> {
        self.campo_panel("fps")
    }

    /// Escribe los fps en el perfil; el motor lo recarga en caliente.
    pub fn set_fps(&self, valor: i64) -> Vec<String> {
        self.escribir_panel("fps", valor)
    }

    pub fn brightness_options(&self) -> Vec<(i64, String)> {
        BRILLOS.iter().map(|v| (*v, format!("{v}%"))).collect()
    }

    pub fn brightness(&self) -> Option<f64> {
        self.campo_panel("brightness")
    }

    pub fn set_brightness(&self, valor: i64) -> Vec<String> {
        self.escribir_panel("brightness", valor)
    }

    fn leer_crudo(&self) -> Result<Value, String> {
        let texto = fs::read_to_string(self.profile_path()).map_err(|e| e.to_string())?;
        serde_json::from_str(&texto).map_err(|e| e.to_string())
    }

    fn campo_panel(&self, clave: &str) -> Option<f64> {
        self.leer_crudo().ok()?["panel"][clave].as_f64()
    }

    // Se valida antes de escribir (el motor rechazaría un perfil inválido y el cambio
    // no se vería), y si no se puede leer no se escribe: se perdería lo que quedaba.
    fn escribir_panel(&self, clave: &str, valor: i64) -> Vec<String> {
        let mut crudo = match self.leer_crudo() {
            Ok(v) => v,
            Err(e) => return vec![format!("could not read the profile: {e}")],
        };
        match crudo.as_object_mut() {
            Some(obj) => {
                let panel = obj.entry("panel").or_insert_with(|| json!({}));
                match panel.as_object_mut() {
                    Some(p) => p.insert(clave.into(), valor.into()),
                    None => return schema::validate(&crudo),
                };
            }
            None => return schema::validate(&crudo),
        }
        let errores = schema::validate(&crudo);
        if !errores.is_empty() {
            return errores;
        }
        match loader::save_raw(&crudo, self.profile_path()) {
            Ok(()) => Vec::new(),
            Err(e) => vec![format!("could not write the profile: {e}")],
        }
    }

    // --- problemas y estado ---

    /// Todo lo que está mal ahora, en una sola lista y en lenguaje llano.
    pub fn problems(&self) -> Vec<String> {
        self.estado.problems()
    }

    /// Nunca falla: la bandeja lo pinta cada vez que se abre el menú.
    pub fn state(&self) -> Value {
        self.estado.state()
    }
}

// Al soltar la app se baja el motor con orden: el puerto y el sidecar no quedan tomados.
impl Drop for PanelApp {
    fn drop(&mut self) {
        if trabar(&self.estado.corrida).is_some() {
            self.stop();
        }
    }
}

fn servir(estado: &Estado, engine: &Engine, client: Option<SidecarClient>, guard: Guard) {
    match catch_unwind(AssertUnwindSafe(|| engine.run())) {
        Ok(Ok(())) => {}
        Ok(Err(e)) => (estado.aviso)(&format!("engine stopped: {e}")),
        // El hook de pánico ya imprimió el detalle.
        Err(_) => (estado.aviso)("engine stopped by a panic"),
    }
    // La foto se congela ANTES de soltar los recursos: después ya no describen la
    // corrida que terminó.
    let foto = estado.foto(engine, true);
    *trabar(&estado.ultimo) = (foto, engine.last_sample());
    let _ = catch_unwind(AssertUnwindSafe(|| engine.close_registry()));
    if let Some(client) = client {
        client.close();
    }
    drop(guard);
}
