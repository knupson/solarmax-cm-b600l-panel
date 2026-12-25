//! Fondo de video decodificado por ffmpeg como proceso externo (port de `render/video.py`).
//!
//! Un ffmpeg por fondo escupe rgb24 del tamaño exacto del panel; un hilo lo drena y publica
//! sólo cuadros completos.

use crate::{layout::model::Size, paths::Anchor};
use std::{
    ffi::OsString,
    io::{self, Read},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tiny_skia::Pixmap;

const NOMBRES: [&str; 2] = ["ffmpeg.exe", "ffmpeg"];
pub const COMO_INSTALAR: &str = "ffmpeg is missing and video backgrounds need it: install it with 'winget install Gyan.FFmpeg', or drop ffmpeg.exe into vmaxpanel/lib/";
/// La bandeja no tiene consola: sin esto cada arranque abriría una ventana negra.
const SIN_VENTANA: u32 = 0x0800_0000;
pub const ESPERA_PRIMERO: Duration = Duration::from_secs(2);
const ESPERA_CIERRE: Duration = Duration::from_secs(3);

/// Ruta del ejecutable: primero `lib/` junto a la app, después el PATH.
pub fn buscar_ffmpeg() -> Option<PathBuf> {
    let lib = Anchor::from_exe().ok()?.lib_dir();
    buscar_ffmpeg_en(&lib, std::env::var_os("PATH"))
}

pub fn buscar_ffmpeg_en(lib: &Path, path: Option<OsString>) -> Option<PathBuf> {
    let junto = NOMBRES.iter().map(|n| lib.join(n)).find(|p| p.is_file());
    junto.or_else(|| {
        let dirs: Vec<_> = path.iter().flat_map(std::env::split_paths).collect();
        NOMBRES.iter().find_map(|n| {
            dirs.iter()
                .map(|d| d.join(n))
                .find(|p| p.is_file())
        })
    })
}

/// Lo que `VideoSource` necesita de un proceso; los tests ponen uno falso.
pub trait FfmpegProc: Send {
    fn take_stdout(&mut self) -> Option<Box<dyn Read + Send>>;
    fn take_stderr(&mut self) -> Option<Box<dyn Read + Send>>;
    fn kill(&mut self) -> io::Result<()>;
    /// `true` si el proceso ya terminó (y quedó cosechado).
    fn exited(&mut self) -> bool;
}

impl FfmpegProc for Child {
    fn take_stdout(&mut self) -> Option<Box<dyn Read + Send>> {
        self.stdout.take().map(|s| Box::new(s) as _)
    }
    fn take_stderr(&mut self) -> Option<Box<dyn Read + Send>> {
        self.stderr.take().map(|s| Box::new(s) as _)
    }
    fn kill(&mut self) -> io::Result<()> {
        Child::kill(self)
    }
    fn exited(&mut self) -> bool {
        matches!(self.try_wait(), Ok(Some(_)))
    }
}

pub type Spawner = Box<dyn FnOnce() -> io::Result<Box<dyn FfmpegProc>> + Send>;

pub fn argumentos(ruta: &Path, size: Size, fps: f64) -> Vec<OsString> {
    // -stream_loop va antes de -i (repite la entrada) y -re marca el ritmo natural: sin él
    // ffmpeg decodifica a fondo y quema un núcleo.
    let mut args: Vec<OsString> = ["-hide_banner", "-loglevel", "error", "-stream_loop", "-1", "-re", "-i"]
        .map(OsString::from)
        .into();
    args.push(ruta.into());
    let resto = [
        "-f", "rawvideo", "-pix_fmt", "rgb24", "-s",
        &format!("{}x{}", size.width, size.height),
        "-r", &fps.to_string(), "-an", "-sn", "-",
    ]
    .map(OsString::from);
    args.extend(resto);
    args
}

/// Spawner real. `exe == None` (no hay ffmpeg) falla con `NotFound`.
pub fn spawner_ffmpeg(exe: Option<PathBuf>, ruta: &Path, size: Size, fps: f64) -> Spawner {
    let args = argumentos(ruta, size, fps);
    Box::new(move || {
        let exe = exe.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, COMO_INSTALAR))?;
        lanzar(&exe, &args)
    })
}

fn lanzar(exe: &Path, args: &[OsString]) -> io::Result<Box<dyn FfmpegProc>> {
    // stderr por pipe: es el único lugar donde ffmpeg dice por qué no pudo abrir el archivo.
    let child = Command::new(exe)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(SIN_VENTANA)
        .spawn()?;
    Ok(Box::new(child))
}

#[derive(Default)]
struct Estado {
    ultimo: Option<Pixmap>,
    /// Llegó un cuadro o el lector terminó: ya no tiene sentido seguir esperando.
    hubo_uno: bool,
    warnings: Vec<String>,
}

#[derive(Default)]
struct Compartido {
    estado: Mutex<Estado>,
    listo: Condvar,
    stop: AtomicBool,
    proc: Mutex<Option<Box<dyn FfmpegProc>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Compartido {
    fn avisar(&self, texto: String) {
        let mut e = lock(&self.estado);
        if !e.warnings.contains(&texto) {
            e.warnings.push(texto);
        }
    }

    fn esperar_salida(&self, limite: Duration) -> bool {
        let fin = Instant::now() + limite;
        loop {
            if lock(&self.proc).as_mut().is_none_or(|p| p.exited()) {
                return true;
            }
            if Instant::now() >= fin {
                return false;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn matar(&self) {
        if let Some(p) = lock(&self.proc).as_mut() {
            let _ = p.kill();
        }
        self.esperar_salida(ESPERA_CIERRE);
    }
}

pub struct VideoSource {
    nombre: String,
    size: Size,
    spawn: Option<Spawner>,
    comp: Arc<Compartido>,
    hilo: Option<JoinHandle<()>>,
    /// Cuánto espera la PRIMERA llamada a `frame()`: `--save` dibuja un cuadro y sale.
    pub espera_primero: Duration,
    ya_espere: bool,
}

impl VideoSource {
    pub fn new(ruta: &Path, size: Size, spawn: Spawner) -> Self {
        let nombre = ruta
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        Self {
            nombre,
            size,
            spawn: Some(spawn),
            comp: Arc::default(),
            hilo: None,
            espera_primero: ESPERA_PRIMERO,
            ya_espere: false,
        }
    }

    /// Con el ffmpeg real. La búsqueda en disco corre en el hilo lector, no en quien llama.
    pub fn ffmpeg(ruta: &Path, size: Size, fps: f64, lib: PathBuf) -> Self {
        let fps = if fps > 0.0 { fps.max(0.1) } else { 30.0 };
        let args = argumentos(ruta, size, fps);
        let spawn: Spawner = Box::new(move || {
            let exe = buscar_ffmpeg_en(&lib, std::env::var_os("PATH"))
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, COMO_INSTALAR))?;
            lanzar(&exe, &args)
        });
        Self::new(ruta, size, spawn)
    }

    pub fn start(&mut self) {
        let Some(spawn) = self.spawn.take() else {
            return;
        };
        let comp = self.comp.clone();
        let (nombre, size) = (self.nombre.clone(), self.size);
        let hilo = thread::Builder::new()
            .name("vmaxpanel-video".into())
            .spawn(move || {
                leer(&comp, spawn, &nombre, size);
                // Pase lo que pase, quien espera el primer cuadro tiene que dejar de esperar.
                lock(&comp.estado).hubo_uno = true;
                comp.listo.notify_all();
            });
        match hilo {
            Ok(h) => self.hilo = Some(h),
            Err(e) => self.comp.avisar(format!("could not open the video: {e}")),
        }
    }

    /// El último cuadro completo, o `None` si todavía no llegó ninguno.
    pub fn frame(&mut self) -> Option<Pixmap> {
        let mut e = lock(&self.comp.estado);
        if !self.ya_espere {
            self.ya_espere = true;
            if self.hilo.is_some() {
                e = self
                    .comp
                    .listo
                    .wait_timeout_while(e, self.espera_primero, |e| !e.hubo_uno)
                    .unwrap_or_else(|p| p.into_inner())
                    .0;
            }
        }
        e.ultimo.clone()
    }

    pub fn warnings(&self) -> Vec<String> {
        lock(&self.comp.estado).warnings.clone()
    }

    pub fn is_running(&self) -> bool {
        self.hilo.as_ref().is_some_and(|h| !h.is_finished())
    }

    /// Mata ffmpeg y espera: un huérfano seguiría decodificando para nadie.
    pub fn close(&mut self) {
        self.spawn = None;
        self.comp.stop.store(true, Ordering::SeqCst);
        self.comp.matar();
        if let Some(h) = self.hilo.take() {
            let fin = Instant::now() + ESPERA_CIERRE;
            while !h.is_finished() && Instant::now() < fin {
                thread::sleep(Duration::from_millis(5));
            }
            if h.is_finished() {
                let _ = h.join();
            }
        }
    }
}

impl Drop for VideoSource {
    fn drop(&mut self) {
        self.close();
    }
}

fn leer(comp: &Compartido, spawn: Spawner, nombre: &str, size: Size) {
    let mut proc = match spawn() {
        Ok(p) => p,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return comp.avisar(COMO_INSTALAR.into());
        }
        Err(e) => return comp.avisar(format!("could not open the video: {e}")),
    };
    let stdout = proc.take_stdout();
    let mut stderr = proc.take_stderr();
    *lock(&comp.proc) = Some(proc);
    // close() pudo llegar mientras se lanzaba: en ese caso no vio el proceso.
    if comp.stop.load(Ordering::SeqCst) {
        return comp.matar();
    }
    let (Some(mut flujo), Some(mut cuadro)) = (
        stdout,
        Pixmap::new(size.width.max(0) as u32, size.height.max(0) as u32),
    ) else {
        comp.avisar("could not open the video: no output".into());
        return comp.matar();
    };
    let mut datos = vec![0; size.width as usize * size.height as usize * 3];
    let mut hubo = false;
    while !comp.stop.load(Ordering::SeqCst) {
        // read_exact: publicar un read() parcial sería media imagen más basura.
        if flujo.read_exact(&mut datos).is_err() {
            if !comp.stop.load(Ordering::SeqCst) {
                explicar_el_final(comp, nombre, hubo, stderr.take());
            }
            return;
        }
        for (dst, src) in cuadro.data_mut().chunks_exact_mut(4).zip(datos.chunks_exact(3)) {
            dst[..3].copy_from_slice(src);
            dst[3] = 255;
        }
        hubo = true;
        let mut e = lock(&comp.estado);
        e.ultimo = Some(cuadro.clone());
        e.hubo_uno = true;
        drop(e);
        comp.listo.notify_all();
    }
}

/// Distingue "no se pudo abrir" de "se cortó": las dos llegan como stdout vacío.
fn explicar_el_final(
    comp: &Compartido,
    nombre: &str,
    hubo: bool,
    stderr: Option<Box<dyn Read + Send>>,
) {
    // Sólo se lee stderr si el proceso murió: leerlo vivo bloquea el hilo.
    let mut motivo = String::new();
    if comp.esperar_salida(Duration::from_secs(1)) {
        let mut crudo = Vec::new();
        if let Some(mut s) = stderr {
            let _ = s.read_to_end(&mut crudo);
        }
        if let Some(l) = String::from_utf8_lossy(&crudo)
            .lines()
            .map(str::trim)
            .rfind(|l| !l.is_empty())
        {
            motivo = format!(": {l}");
        }
    }
    comp.avisar(if hubo {
        format!("the video was cut short (ffmpeg stopped writing){motivo}")
    } else {
        format!("ffmpeg could not open {nombre}{motivo}")
    });
}
