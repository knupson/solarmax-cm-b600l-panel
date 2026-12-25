//! El loop de render (port de `vmaxpanel/engine.py`).
//!
//! Cadencias separadas: los sensores se leen cada `sample_period` y los cuadros
//! salen a los fps del layout. El transporte se inyecta (`link_factory`).
//!
//! El panel se reinicia tras ~2-3 s sin datos: nada de este camino puede bloquear.
//! `run(&self)` corre en su hilo; `stop()` y `state()` se llaman desde otro.

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use tiny_skia::Pixmap;

use crate::layout::loader::{ProfileStore, Reload};
use crate::layout::model::{Layout, Size, Widget};
use crate::metrics::Sample;
use crate::paths::Anchor;
use crate::providers::Registry;
use crate::render::background::{default_video_factory, ffmpeg_factory};
use crate::render::fonts::FontResolver;
use crate::render::renderer::{History, Renderer, to_jpeg};
use crate::transport::{LinkError, PanelLink};

pub trait Clock: Send + Sync {
    fn time(&self) -> f64;
    fn sleep(&self, s: f64);
    /// Corta la espera en curso o, si no hay ninguna, la próxima. Sólo una.
    fn interrupt(&self) {}
}

/// Reloj monótono cuyo sueño se puede cortar, para que "Salir" no espere el backoff.
pub struct RealClock {
    origen: Instant,
    cortar: AtomicBool,
}

// `thread::sleep` usa el temporizador de alta resolución; las esperas sobre un
// `Condvar` se redondean en Windows al tick de 15,6 ms y bajan los fps. La tajada
// acota cuánto tarda en verse una interrupción.
const TAJADA: Duration = Duration::from_millis(10);

impl Default for RealClock {
    fn default() -> Self {
        Self {
            origen: Instant::now(),
            cortar: AtomicBool::new(false),
        }
    }
}

impl RealClock {
    pub fn new() -> Self {
        Self::default()
    }

}

impl Clock for RealClock {
    fn time(&self) -> f64 {
        self.origen.elapsed().as_secs_f64()
    }

    fn sleep(&self, s: f64) {
        if s <= 0.0 {
            return;
        }
        let fin = Instant::now() + Duration::from_secs_f64(s);
        // `swap` consume el aviso: las esperas siguientes vuelven a ser enteras.
        while !self.cortar.swap(false, Ordering::SeqCst) {
            let resta = fin.saturating_duration_since(Instant::now());
            if resta.is_zero() {
                break;
            }
            std::thread::sleep(resta.min(TAJADA));
        }
    }

    fn interrupt(&self) {
        self.cortar.store(true, Ordering::SeqCst);
    }
}

#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub profile_path: PathBuf,
    /// De acá salen los assets del renderer.
    pub anchor: Anchor,
    pub sample_period: f64,
    pub reconnect_backoff: Vec<f64>,
    /// `None` = para siempre; los tests lo acotan.
    pub max_iterations: Option<u64>,
    pub history_len: usize,
    /// Cuánto esperar el primer cuadro de un fondo de video. `--once` manda uno
    /// solo y con la espera normal saldría como color plano.
    pub espera_video: Option<Duration>,
}

impl EngineConfig {
    pub fn new(profile_path: impl Into<PathBuf>, anchor: Anchor) -> Self {
        Self {
            profile_path: profile_path.into(),
            anchor,
            sample_period: 1.0,
            reconnect_backoff: vec![1.0, 2.0, 5.0, 10.0],
            max_iterations: None,
            history_len: 320,
            espera_video: None,
        }
    }
}

pub type LinkFactory = Box<dyn FnMut() -> Result<PanelLink, LinkError> + Send>;

trait Dibujante: Send {
    fn frame(&mut self, sample: &Sample, history: &History, t: f64) -> Pixmap;
    fn set_layout(&mut self, layout: Layout);
    fn warnings(&self) -> Vec<String>;
    fn close(&mut self);
}

impl Dibujante for Renderer {
    fn frame(&mut self, sample: &Sample, history: &History, t: f64) -> Pixmap {
        Renderer::frame(self, sample, history, t)
    }
    fn set_layout(&mut self, layout: Layout) {
        Renderer::set_layout(self, layout)
    }
    fn warnings(&self) -> Vec<String> {
        Renderer::warnings(self)
    }
    fn close(&mut self) {
        Renderer::close(self)
    }
}

// Todo lo que sólo toca el hilo de `run`.
struct Core {
    store: ProfileStore,
    registry: Registry,
    cfg: EngineConfig,
    link_factory: LinkFactory,
    link: Option<PanelLink>,
    renderer: Option<Box<dyn Dibujante>>,
    // Instante en que se creó el renderer: base del tiempo de los fondos animados.
    desde: f64,
    history: History,
    sample: Sample,
    // `None` distingue "nunca muestreado" de una muestra vacía.
    last_sample_at: Option<f64>,
    rechazo_avisado: Option<Vec<String>>,
    log: Box<dyn Fn(&str) + Send>,
    #[cfg(test)]
    antes_de_render: Option<Box<dyn FnMut(&Engine) + Send>>,
    #[cfg(test)]
    despues_de_render: Option<Box<dyn FnMut(&Engine) + Send>>,
}

// Foto que se lee desde otros hilos sin esperar al loop.
#[derive(Default)]
struct Vista {
    conectado: bool,
    sn: Option<String>,
    profile: Option<String>,
    fps: Option<f64>,
    resolution: BTreeMap<String, String>,
    // `Map` conserva el orden de inserción (preserve_order).
    unavailable: Map<String, Value>,
    warnings: Vec<String>,
    frames: u64,
    reconnects: u64,
    last_error: Option<String>,
    sample: Sample,
    last_frame: Option<Arc<Pixmap>>,
}

pub struct Engine {
    stop: Arc<AtomicBool>,
    clock: Arc<dyn Clock>,
    core: Mutex<Core>,
    vista: Mutex<Vista>,
}

// Un panic en el hilo del motor no puede dejar sin estado a la bandeja.
fn trabar<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Engine {
    pub fn new(
        store: ProfileStore,
        registry: Registry,
        config: EngineConfig,
        link_factory: LinkFactory,
        clock: Arc<dyn Clock>,
    ) -> Self {
        let history = History::new(config.history_len);
        let engine = Self {
            stop: Arc::new(AtomicBool::new(false)),
            clock,
            core: Mutex::new(Core {
                store,
                registry,
                cfg: config,
                link_factory,
                link: None,
                renderer: None,
                desde: 0.0,
                history,
                sample: Sample::new(),
                last_sample_at: None,
                rechazo_avisado: None,
                log: Box::new(|m| eprintln!("{m}")),
                #[cfg(test)]
                antes_de_render: None,
                #[cfg(test)]
                despues_de_render: None,
            }),
            vista: Mutex::new(Vista::default()),
        };
        engine.publicar(&trabar(&engine.core));
        engine
    }

    // --- ciclo de vida ---

    /// No espera al backoff de reconexión (hasta 10 s): lo corta.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.clock.interrupt();
    }

    /// Para pedir la parada sin tener una referencia al motor. No corta la espera
    /// en curso: para eso está `stop()`.
    pub fn stop_flag(&self) -> Arc<AtomicBool> {
        self.stop.clone()
    }

    pub fn last_sample(&self) -> Sample {
        trabar(&self.vista).sample.clone()
    }

    pub fn last_frame(&self) -> Option<Arc<Pixmap>> {
        trabar(&self.vista).last_frame.clone()
    }

    /// Cierra los providers. Sólo después de que `run` haya vuelto.
    pub fn close_registry(&self) {
        trabar(&self.core).registry.close();
    }

    pub fn state(&self) -> Value {
        let v = trabar(&self.vista);
        json!({
            "panel": if v.conectado { "ok" } else { "disconnected" },
            "profile": v.profile,
            "sn": v.sn,
            "fps": v.fps,
            "resolution": v.resolution,
            "unavailable": v.unavailable,
            "warnings": v.warnings,
            "frames": v.frames,
            // Cada reconexión repite el handshake y el panel lo muestra como un
            // reinicio. Un reinicio con 0 acá es el loop bloqueado más de ~2 s.
            "reconnects": v.reconnects,
            "last_error": v.last_error,
            "sample": v.sample,
        })
    }

    fn publicar(&self, core: &Core) {
        let layout = core.store.current();
        let resolution = core.registry.resolution();
        // El Registry no puede enumerar las familias (fan.9.rpm, vol.Z.free): las
        // que el layout usa y nadie sirve sólo se saben acá.
        // Como en Python: primero lo del registro y después lo que agrega el
        // layout, en el orden de sus widgets.
        let mut unavailable: Map<String, Value> = core
            .registry
            .unavailable()
            .into_iter()
            .map(|(mid, motivo)| (mid, motivo.into()))
            .collect();
        for w in layout.iter().flat_map(|l| l.widgets.iter()) {
            let mid = match w {
                Widget::Text(w) => &w.metric,
                Widget::Bar(w) => &w.metric,
                Widget::Arc(w) => &w.metric,
                Widget::Graph(w) => &w.metric,
                _ => continue,
            };
            if !mid.is_empty() && !resolution.contains_key(mid) {
                unavailable.entry(mid.clone()).or_insert_with(|| {
                    "the profile uses it and no provider on this machine serves it".into()
                });
            }
        }
        let mut warnings = core
            .renderer
            .as_ref()
            .map(|r| r.warnings())
            .unwrap_or_default();
        warnings.extend_from_slice(core.store.errors());

        let mut v = trabar(&self.vista);
        v.conectado = core.link.is_some();
        v.sn = core.link.as_ref().and_then(|l| l.serial_number.clone());
        v.profile = layout.map(|l| l.name.clone());
        v.fps = layout.map(|l| l.panel.fps);
        v.resolution = resolution;
        v.unavailable = unavailable;
        v.warnings = warnings;
        v.sample = core.sample.clone();
    }

    /// Corre hasta `stop()` o `max_iterations`. Las fallas del puerto se resuelven
    /// reconectando; sólo vuelve `Err` ante un error de programación.
    pub fn run(&self) -> Result<(), LinkError> {
        let mut core = trabar(&self.core);
        let resultado = catch_unwind(AssertUnwindSafe(|| self.bucle(&mut core)));
        // Salga como salga, el puerto se cierra y se olvida: "ok" sólo mientras
        // hay alguien escribiendo en el panel.
        self.soltar(&mut core);
        match resultado {
            Ok(r) => r,
            Err(panico) => resume_unwind(panico),
        }
    }

    fn terminado(&self, core: &Core) -> bool {
        if self.stop.load(Ordering::SeqCst) {
            return true;
        }
        let frames = trabar(&self.vista).frames;
        core.cfg.max_iterations.is_some_and(|max| frames >= max)
    }

    fn bucle(&self, core: &mut Core) -> Result<(), LinkError> {
        let mut intento = 0;
        while !self.terminado(core) {
            let resultado = self.conectar(core).and_then(|()| {
                intento = 0;
                self.servir(core)
            });
            let Err(e) = resultado else { continue };
            if !e.reintentable() {
                return Err(e);
            }
            trabar(&self.vista).last_error = Some(e.to_string());
            self.soltar(core);
            if self.terminado(core) {
                break;
            }
            trabar(&self.vista).reconnects += 1;
            let backoff = &core.cfg.reconnect_backoff;
            let espera = backoff
                .get(intento)
                .or(backoff.last())
                .copied()
                .unwrap_or(1.0);
            self.clock.sleep(espera);
            intento += 1;
        }
        Ok(())
    }

    // --- conexión ---

    fn conectar(&self, core: &mut Core) -> Result<(), LinkError> {
        if core.link.is_some() {
            return Ok(());
        }
        // El layout se mira ANTES de abrir el puerto. Y se relee acá porque con un
        // perfil roto al arrancar nunca se llega a `servir`.
        if core.store.current().is_none() {
            core.store.reload_if_changed();
            self.publicar(core);
        }
        let Some(layout) = core.store.current().cloned() else {
            let errores = core.store.errors().join("; ");
            return Err(std::io::Error::other(if errores.is_empty() {
                "no valid layout is loaded".to_owned()
            } else {
                errores
            })
            .into());
        };
        let mut link = (core.link_factory)()?;
        // La fábrica ya puede haber abierto el COM: si algo falla, hay que cerrarlo.
        if let Err(e) = link
            .open()
            .and_then(|_| link.set_brightness(layout.panel.brightness.into()))
        {
            link.close();
            return Err(e);
        }
        let Size { width, height } = link.geometry;
        core.link = Some(link);
        core.desde = self.clock.time();
        let anchor = &core.cfg.anchor;
        let video = match core.cfg.espera_video {
            Some(espera) => ffmpeg_factory(anchor.lib_dir(), espera),
            None => default_video_factory(anchor),
        };
        core.renderer = Some(Box::new(Renderer::with_video(
            layout,
            FontResolver::default(),
            anchor,
            Some((width as u32, height as u32)),
            video,
        )));
        self.publicar(core);
        Ok(())
    }

    fn soltar(&self, core: &mut Core) {
        if let Some(mut link) = core.link.take() {
            link.close();
        }
        // El renderer se cierra, no sólo se olvida: un fondo de video tiene un
        // ffmpeg detrás.
        if let Some(mut renderer) = core.renderer.take() {
            renderer.close();
        }
        self.publicar(core);
    }

    // --- el loop ---

    fn servir(&self, core: &mut Core) -> Result<(), LinkError> {
        while !self.terminado(core) {
            let t0 = self.clock.time();
            #[cfg(test)]
            self.gancho(core, true);
            self.cuadro(core)?;
            #[cfg(test)]
            self.gancho(core, false);
            let fps = core.store.current().map_or(1.0, |l| l.panel.fps);
            let periodo = 1.0 / fps.max(0.1);
            if self.terminado(core) {
                break;
            }
            // El atraso de un cuadro lento se descarta, no se recupera.
            self.clock
                .sleep((periodo - (self.clock.time() - t0)).max(0.0));
        }
        Ok(())
    }

    #[cfg(test)]
    fn gancho(&self, core: &mut Core, antes: bool) {
        let campo = |c: &mut Core| {
            if antes {
                c.antes_de_render.take()
            } else {
                c.despues_de_render.take()
            }
        };
        if let Some(mut f) = campo(core) {
            f(self);
            if antes {
                core.antes_de_render = Some(f);
            } else {
                core.despues_de_render = Some(f);
            }
        }
    }

    fn cuadro(&self, core: &mut Core) -> Result<(), LinkError> {
        self.recargar(core)?;
        self.muestrear(core);
        let (Some(layout), Some(renderer), Some(link)) = (
            core.store.current(),
            core.renderer.as_mut(),
            core.link.as_mut(),
        ) else {
            return Err(LinkError::NotOpen("no hay panel conectado".into()));
        };
        let img = Arc::new(renderer.frame(
            &core.sample,
            &core.history,
            self.clock.time() - core.desde,
        ));
        trabar(&self.vista).last_frame = Some(img.clone());
        let rotate = layout.panel.rotate;
        if let Some(problema) = problema_de_rotacion(rotate, link.geometry) {
            // No se manda nada (el panel pintaría basura) ni se reconecta: se anota
            // y el loop sigue, para recargar el perfil corregido.
            trabar(&self.vista).last_error = Some(problema);
        } else {
            link.send_frame(&to_jpeg(&img, rotate, layout.panel.jpeg_quality))?;
            trabar(&self.vista).frames += 1;
        }
        self.publicar(core);
        Ok(())
    }

    fn recargar(&self, core: &mut Core) -> Result<(), LinkError> {
        match core.store.reload_if_changed() {
            Reload::Unchanged => {}
            Reload::Rejected(_) => reportar_rechazo(core),
            Reload::Changed(layout) => {
                core.rechazo_avisado = None;
                if let (Some(renderer), Some(link)) = (core.renderer.as_mut(), core.link.as_mut()) {
                    let brillo = layout.panel.brightness;
                    renderer.set_layout(layout);
                    link.set_brightness(brillo.into())?;
                }
            }
        }
        Ok(())
    }

    fn muestrear(&self, core: &mut Core) {
        let ahora = self.clock.time();
        if core
            .last_sample_at
            .is_some_and(|antes| ahora - antes < core.cfg.sample_period)
        {
            return;
        }
        core.sample = core.registry.read();
        core.history.push(&core.sample);
        core.last_sample_at = Some(ahora);
    }
}

/// Por qué este `rotate` no entra en el panel. El validador no puede saberlo: no
/// conoce la geometría.
fn problema_de_rotacion(rotate: u16, g: Size) -> Option<String> {
    if (rotate != 90 && rotate != 270) || g.width == g.height {
        return None;
    }
    let (w, h) = (g.width, g.height);
    Some(format!(
        "panel.rotate {rotate} turns the frame into {h}x{w}, but the panel is {w}x{h}: use 0 or 180"
    ))
}

// Un perfil rechazado no puede ser silencioso, pero a 30 fps un aviso por cuadro
// inunda el log: se avisa una vez por contenido distinto.
fn reportar_rechazo(core: &mut Core) {
    let errores = core.store.errors();
    if core.rechazo_avisado.as_deref() == Some(errores) {
        return;
    }
    (core.log)(&format!(
        "profile rejected, keeping the previous one: {}",
        errores.join("; ")
    ));
    (core.log)(
        "  if you just added a metric, this process started earlier and does not know it: the tray has to be restarted.",
    );
    core.rechazo_avisado = Some(errores.to_vec());
}

// --- instancia única ---

/// Ya hay un motor corriendo: el segundo no debe tocar el puerto.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("ya hay otro motor de vmaxpanel corriendo: no se abre el puerto del panel")]
pub struct YaCorre;

/// Mientras viva, ningún otro motor puede tomar la instancia.
#[derive(Debug)]
pub struct Guard(isize);

impl Drop for Guard {
    fn drop(&mut self) {
        #[cfg(windows)]
        if self.0 != 0 {
            use windows::Win32::Foundation::{CloseHandle, HANDLE};
            // SAFETY: el handle es propio y se cierra una sola vez.
            let _ = unsafe { CloseHandle(HANDLE(self.0 as *mut _)) };
        }
    }
}

enum Creacion {
    Tomado(Guard),
    YaExiste,
    SinPermiso,
}

pub fn adquirir_instancia_unica() -> Result<Guard, YaCorre> {
    adquirir_instancia("vmaxpanel-motor")
}

/// `Global\` para verse entre sesiones; `Local\` si no hay permiso para crearlo.
pub fn adquirir_instancia(nombre: &str) -> Result<Guard, YaCorre> {
    adquirir_con(nombre, crear_mutex)
}

fn adquirir_con(nombre: &str, crear: impl Fn(&str) -> Creacion) -> Result<Guard, YaCorre> {
    for ambito in ["Global", "Local"] {
        match crear(&format!("{ambito}\\{nombre}")) {
            Creacion::Tomado(guard) => return Ok(guard),
            Creacion::YaExiste => return Err(YaCorre),
            Creacion::SinPermiso => {}
        }
    }
    // Sin poder crear ni el local no hay cómo saberlo: el COM sigue siendo exclusivo.
    Ok(Guard(0))
}

#[cfg(windows)]
fn crear_mutex(nombre: &str) -> Creacion {
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, GetLastError,
    };
    use windows::Win32::System::Threading::{
        CreateMutexW, OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE,
    };
    use windows::core::{HSTRING, PCWSTR};

    let ancho = HSTRING::from(nombre);
    let ptr = PCWSTR(ancho.as_ptr());
    // SAFETY: `ancho` vive durante las llamadas y los handles se cierran en Guard.
    unsafe {
        match CreateMutexW(None, false, ptr) {
            Ok(handle) => {
                let existia = GetLastError() == ERROR_ALREADY_EXISTS;
                let guard = Guard(handle.0 as isize);
                if existia {
                    Creacion::YaExiste
                } else {
                    Creacion::Tomado(guard)
                }
            }
            Err(e) if e.code() == ERROR_ACCESS_DENIED.to_hresult() => {
                // Denegado puede ser "existe, creado por un proceso elevado".
                match OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, ptr) {
                    Ok(handle) => {
                        let _ = CloseHandle(handle);
                        Creacion::YaExiste
                    }
                    Err(e) if e.code() == ERROR_ACCESS_DENIED.to_hresult() => Creacion::YaExiste,
                    Err(_) => Creacion::SinPermiso,
                }
            }
            Err(_) => Creacion::SinPermiso,
        }
    }
}

#[cfg(not(windows))]
fn crear_mutex(_: &str) -> Creacion {
    Creacion::SinPermiso
}

#[cfg(test)]
#[path = "tests_engine.rs"]
mod tests;
