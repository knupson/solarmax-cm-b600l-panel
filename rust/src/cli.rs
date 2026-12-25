//! Línea de comandos (port de `vmaxpanel/cli.py`).
//!
//! Cada nombre en castellano es alias del inglés: están en tareas programadas
//! instaladas y en scripts ya escritos. Los mensajes son los de Python.

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::app::PortFactory;
use crate::bundle;
use crate::engine::{Engine, EngineConfig, Guard, LinkFactory, RealClock, YaCorre};
use crate::install::{self, DiagnosticInputs, InstallOptions, Process, RunnerResult};
use crate::layout::loader::{self, ProfileStore};
use crate::layout::model::Widget;
use crate::logsetup::run_with_log;
use crate::paths::Anchor;
use crate::providers::{
    DEFAULT_WARMUP, Registry, SidecarClient, build_registry, build_registry_without_sensors,
    volcar_metricas,
};
use crate::render::background::ffmpeg_factory;
use crate::render::fonts::FontResolver;
use crate::render::renderer::{History, Renderer, a_rgb};
use crate::render::video::{self, ESPERA_PRIMERO};
use crate::status::{StatusFile, describe};
use crate::transport::PanelLink;

const SI_EXISTE_PUBLICAS: &str = "fail, rename, overwrite";

/// Traduce cualquiera de las dos grafías de `--if-exists` a la que habla `bundle`.
pub fn si_existe(valor: &str) -> Option<&'static str> {
    match valor {
        "fail" | "fallar" => Some("fallar"),
        "rename" | "renombrar" => Some("renombrar"),
        "overwrite" | "pisar" => Some("pisar"),
        _ => None,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Modo {
    /// Sin flags: el motor en primer plano.
    #[default]
    Motor,
    Bandeja,
    Editor,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Args {
    pub modo: Modo,
    pub profile: Option<PathBuf>,
    pub save: Option<PathBuf>,
    pub port: Option<String>,
    pub once: bool,
    pub no_sensors: bool,
    pub log: Option<PathBuf>,
    pub diagnostico: bool,
    pub instalar: bool,
    pub desinstalar: bool,
    pub parar: bool,
    pub estado: bool,
    pub exportar: Option<PathBuf>,
    pub importar: Option<PathBuf>,
    pub si_existe: Option<&'static str>,
    /// Oculto: paridad de métricas.
    pub volcar_metricas: Option<PathBuf>,
    pub ayuda: bool,
}

const OPCIONES: &[(&str, bool)] = &[
    // (nombre, lleva valor)
    ("--help", false),
    ("--profile", true),
    ("--save", true),
    ("--port", true),
    ("--once", false),
    ("--no-sensors", false),
    ("--log", true),
    ("--diagnose", false),
    ("--diagnostico", false),
    ("--install", false),
    ("--instalar", false),
    ("--uninstall", false),
    ("--desinstalar", false),
    ("--stop", false),
    ("--parar", false),
    ("--status", false),
    ("--estado", false),
    ("--export", true),
    ("--exportar", true),
    ("--import", true),
    ("--importar", true),
    ("--if-exists", true),
    ("--si-existe", true),
    ("--tray", false),
    ("--bandeja", false),
    ("--editor", false),
    ("--volcar-metricas", true),
];

// Como argparse: nombre exacto o prefijo que identifique uno solo.
fn buscar(nombre: &str) -> Result<(&'static str, bool), String> {
    if nombre == "-h" {
        return Ok(("--help", false));
    }
    if let Some(o) = OPCIONES.iter().find(|o| o.0 == nombre) {
        return Ok(*o);
    }
    let candidatos: Vec<_> = OPCIONES
        .iter()
        .filter(|o| nombre.starts_with("--") && nombre.len() > 2 && o.0.starts_with(nombre))
        .collect();
    match candidatos.as_slice() {
        [uno] => Ok(**uno),
        [] => Err(format!("unrecognized arguments: {nombre}")),
        varios => Err(format!(
            "ambiguous option: {nombre} could match {}",
            varios.iter().map(|o| o.0).collect::<Vec<_>>().join(", ")
        )),
    }
}

impl Args {
    pub fn parse(argv: &[OsString]) -> Result<Args, String> {
        let mut a = Args::default();
        let mut it = argv.iter();
        while let Some(crudo) = it.next() {
            let texto = crudo.to_string_lossy();
            let (nombre, pegado) = match texto.split_once('=') {
                Some((n, v)) if n.starts_with("--") => (n, Some(OsString::from(v))),
                _ => (texto.as_ref(), None),
            };
            let (opcion, lleva) = buscar(nombre)?;
            let valor = match (lleva, pegado) {
                (false, None) => OsString::new(),
                (false, Some(_)) => return Err(format!("argument {opcion}: ignored explicit argument")),
                (true, Some(v)) => v,
                (true, None) => it
                    .next()
                    .filter(|v| !v.to_string_lossy().starts_with("--"))
                    .cloned()
                    .ok_or_else(|| format!("argument {opcion}: expected one argument"))?,
            };
            match opcion {
                "--help" => a.ayuda = true,
                "--profile" => a.profile = Some(valor.into()),
                "--save" => a.save = Some(valor.into()),
                "--port" => a.port = Some(valor.to_string_lossy().into_owned()),
                "--once" => a.once = true,
                "--no-sensors" => a.no_sensors = true,
                "--log" => a.log = Some(valor.into()),
                "--diagnose" | "--diagnostico" => a.diagnostico = true,
                "--install" | "--instalar" => a.instalar = true,
                "--uninstall" | "--desinstalar" => a.desinstalar = true,
                "--stop" | "--parar" => a.parar = true,
                "--status" | "--estado" => a.estado = true,
                "--export" | "--exportar" => a.exportar = Some(valor.into()),
                "--import" | "--importar" => a.importar = Some(valor.into()),
                "--if-exists" | "--si-existe" => {
                    let v = valor.to_string_lossy();
                    a.si_existe = Some(si_existe(&v).ok_or_else(|| {
                        format!(
                            "argument --if-exists/--si-existe: '{v}': expected one of {SI_EXISTE_PUBLICAS}"
                        )
                    })?);
                }
                "--tray" | "--bandeja" => a.modo = Modo::Bandeja,
                "--editor" => a.modo = Modo::Editor,
                "--volcar-metricas" => a.volcar_metricas = Some(valor.into()),
                _ => unreachable!("opción sin destino: {opcion}"),
            }
        }
        Ok(a)
    }
}

pub fn ayuda() -> String {
    format!(
        "usage: vmaxpanel [options]

  -h, --help                  show this help message and exit
  --profile FILE              the layout to use (default: the Vitals profile)
  --save FILE                 render a PNG and exit, without touching the panel
  --port PORT                 the panel's COM port; autodetected by default
  --once                      send a single frame
  --no-sensors                do not launch the sidecar (useful for testing layouts)
  --log FILE                  write everything to this file as well as to the console
  --diagnose, --diagnostico   check dependencies, sensors, profile and panel, then
                              exit without changing anything
  --install, --instalar       check everything, then register the task that starts the
                              tray at logon
  --uninstall, --desinstalar  remove that task; the panel stops starting on its own
  --stop, --parar             bring the panel down now: stop the task and kill the
                              tray, the engine and the sensor sidecar
  --status, --estado          say whether the panel is drawing right now, by reading
                              what the process driving it publishes
  --export, --exportar FILE   save the profile and its assets into a single file
                              ({ext}) to share or back up
  --import, --importar FILE   install a profile exported with --export
  --if-exists, --si-existe {{fail,rename,overwrite}}
                              what to do on import when a profile of that name already
                              exists (default: fail and change nothing)
  --tray, --bandeja           run in the notification area
  --editor                    open the layout editor
",
        ext = bundle::EXT
    )
}

pub type RegistroFactory = Box<dyn FnMut(bool) -> (Registry, Option<SidecarClient>)>;
pub type Lanzador = Box<dyn FnMut(&Args) -> i32>;

/// Todo lo que el CLI toca fuera del proceso, para que los tests lo reemplacen.
pub struct Env {
    pub anchor: Anchor,
    pub out: Box<dyn Write>,
    pub err: Box<dyn Write>,
    pub runner: Box<dyn FnMut(&[String]) -> RunnerResult>,
    pub listar: Box<dyn FnMut() -> Vec<Process>>,
    pub matar: Box<dyn FnMut(u32) -> bool>,
    pub diagnostico: Box<dyn FnMut(&Anchor, &Path, Option<&str>) -> DiagnosticInputs>,
    /// ¿Sigue vivo el proceso que publicó el estado?
    pub vivo: Box<dyn Fn(u32) -> bool>,
    /// `true` = con sidecar.
    pub registro: RegistroFactory,
    pub link: Box<dyn Fn(Option<&str>) -> PortFactory>,
    pub instancia: Box<dyn Fn() -> Result<Guard, YaCorre>>,
    pub bandeja: Lanzador,
    pub editor: Lanzador,
}

impl Env {
    pub fn real(anchor: Anchor) -> Env {
        let script = anchor.sidecar_script();
        let raiz = anchor.clone();
        let para_editor = anchor.clone();
        Env {
            anchor,
            out: Box::new(io::stdout()),
            err: Box::new(io::stderr()),
            runner: Box::new(install::correr),
            listar: Box::new(install::listar_sistema),
            matar: Box::new(install::matar_sistema),
            diagnostico: Box::new(recolectar),
            vivo: Box::new(proceso_vivo),
            registro: Box::new(move |sensores| {
                if sensores {
                    build_registry(&script, DEFAULT_WARMUP)
                } else {
                    (build_registry_without_sensors(), None)
                }
            }),
            link: Box::new(|port| {
                let port = port.map(str::to_owned);
                Arc::new(move || PanelLink::autodetect(port.as_deref()))
            }),
            instancia: Box::new(crate::engine::adquirir_instancia_unica),
            bandeja: Box::new(move |args| crate::tray::desde_cli(&raiz, args)),
            editor: Box::new(move |a| crate::editor::run(a, &para_editor)),
        }
    }
}

// El pid se recicla: tiene que seguir siendo un proceso del panel (Python o Rust, que
// comparten el archivo de estado).
fn proceso_vivo(pid: u32) -> bool {
    let Ok(mut system) = sysinfo::System::new() else {
        return false;
    };
    let pid = sysinfo::Pid::from_u32(pid);
    system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
    system.process(pid).is_some_and(|p| {
        let nombre = p.name().to_string_lossy().to_lowercase();
        nombre.contains("python") || nombre.contains("vmaxpanel")
    })
}

// Lo que `diagnosticar` necesita saber de esta máquina. Abre y cierra el panel.
fn recolectar(anchor: &Anchor, profile: &Path, port: Option<&str>) -> DiagnosticInputs {
    let mut inputs = DiagnosticInputs::at(anchor);
    inputs.ffmpeg = video::buscar_ffmpeg_en(&anchor.lib_dir(), std::env::var_os("PATH"));
    inputs.servicios = install::servicios_ring0(&mut install::correr);
    // El registro sólo se arma si el perfil lee métricas: levantar el sidecar tarda.
    let pide = loader::load(profile).is_ok_and(|l| {
        l.widgets.iter().any(|w| {
            matches!(
                w,
                Widget::Text(_) | Widget::Bar(_) | Widget::Arc(_) | Widget::Graph(_)
            )
        })
    });
    if pide {
        let (mut registry, client) = build_registry(&anchor.sidecar_script(), 10.0);
        inputs.catalog = Ok(registry.catalog().into_keys().collect());
        registry.close();
        if let Some(client) = client {
            client.close();
        }
    }
    inputs.panel = PanelLink::autodetect(port)
        .and_then(|mut link| {
            let sn = link.open();
            link.close();
            sn
        })
        .map_err(|e| e.to_string());
    inputs
}

/// El `main` de los dos binarios.
pub fn correr_proceso() -> ! {
    let code = main(std::env::args_os().skip(1).collect());
    // process::exit no vacía el buffer de stdout.
    let _ = io::stdout().flush();
    std::process::exit(code);
}

/// Binario sin consola propia: toma la del padre sin pisar una salida ya redirigida.
pub fn adjuntar_consola() {
    #[cfg(windows)]
    {
        use std::os::windows::io::IntoRawHandle;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::Console::{
            ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE,
            STD_OUTPUT_HANDLE, SetStdHandle,
        };
        // SAFETY: llamadas sobre los handles estándar del propio proceso, al arrancar.
        unsafe {
            let previos = [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE]
                .map(|cual| (cual, GetStdHandle(cual).ok().filter(|h| !h.is_invalid() && !h.0.is_null())));
            if AttachConsole(ATTACH_PARENT_PROCESS).is_err() {
                return;
            }
            for (cual, previo) in previos {
                let handle = previo.or_else(|| {
                    std::fs::OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open("CONOUT$")
                        .ok()
                        .map(|f| HANDLE(f.into_raw_handle()))
                });
                if let Some(handle) = handle {
                    let _ = SetStdHandle(cual, handle);
                }
            }
        }
    }
}

// El motor en primer plano, para que Ctrl+C lo baje con orden: sin esto el sidecar
// quedaría vivo con su driver cargado.
static EN_PRIMER_PLANO: Mutex<Option<Arc<Engine>>> = Mutex::new(None);

#[cfg(windows)]
unsafe extern "system" fn al_cortar(evento: u32) -> windows::core::BOOL {
    // 0 = Ctrl+C, 1 = Ctrl+Break.
    if evento <= 1
        && let Ok(actual) = EN_PRIMER_PLANO.lock()
        && let Some(engine) = actual.as_ref()
    {
        engine.stop();
        return true.into();
    }
    false.into()
}

fn atender_ctrl_c(engine: Option<Arc<Engine>>) {
    let poner = engine.is_some();
    if let Ok(mut actual) = EN_PRIMER_PLANO.lock() {
        *actual = engine;
    }
    #[cfg(windows)]
    // SAFETY: el manejador es una función estática.
    unsafe {
        use windows::Win32::System::Console::SetConsoleCtrlHandler;
        let _ = SetConsoleCtrlHandler(Some(al_cortar), poner);
    }
}

pub fn main(argv: Vec<OsString>) -> i32 {
    match Anchor::from_exe() {
        Ok(anchor) => run(&argv, &mut Env::real(anchor)),
        Err(e) => {
            eprintln!("no se pudo ubicar el ejecutable: {e}");
            1
        }
    }
}

pub fn run(argv: &[OsString], env: &mut Env) -> i32 {
    let a = match Args::parse(argv) {
        Ok(a) => a,
        Err(e) => {
            let _ = writeln!(env.err, "usage: vmaxpanel [-h] [options]\nvmaxpanel: error: {e}");
            return 2;
        }
    };
    if a.ayuda {
        let _ = write!(env.out, "{}", ayuda());
        return 0;
    }
    if let Some(destino) = &a.volcar_metricas {
        return match volcar_metricas(destino) {
            Ok(()) => 0,
            Err(e) => {
                let _ = writeln!(env.err, "{e:#}");
                1
            }
        };
    }
    let profile = a
        .profile
        .clone()
        .unwrap_or_else(|| env.anchor.default_profile());

    // Antes de `run_with_log`: imprimen en la consola y salen. Quien dice "no anda"
    // necesita el diagnóstico en pantalla, no en un archivo.
    if a.parar {
        let r = install::parar(&mut env.runner, &mut env.matar, &mut env.listar);
        return reportar(env, r);
    }
    if a.desinstalar {
        let r = install::desinstalar(&mut env.runner);
        return reportar(env, r);
    }
    if a.instalar {
        let mut options = InstallOptions::new(&env.anchor);
        if let Err(motivo) = install::puede_instalar(&options) {
            return reportar(env, (2, vec![motivo]));
        }
        let _ = writeln!(
            env.out,
            "Installing VMax Panel with profile {}",
            profile.display()
        );
        let inputs = (env.diagnostico)(&env.anchor, &profile, a.port.as_deref());
        if let Some(log) = &a.log {
            options.log = Some(log.clone());
        }
        let r = install::instalar(&profile, &options, &inputs, &mut env.runner);
        return reportar(env, r);
    }
    if a.estado {
        return estado(env);
    }
    if let Some(destino) = &a.exportar {
        return exportar(env, &profile, destino);
    }
    if let Some(origen) = &a.importar {
        return importar(env, origen, a.si_existe.unwrap_or("fallar"));
    }
    if a.diagnostico {
        let inputs = (env.diagnostico)(&env.anchor, &profile, a.port.as_deref());
        let checks = install::diagnosticar(&profile, &inputs);
        for c in &checks {
            let _ = writeln!(env.out, "  [{:>8}] {}: {}", c.marca(), c.nombre, c.detalle);
        }
        return if install::bloquea(&checks) { 2 } else { 0 };
    }

    let resultado = run_with_log(a.log.as_deref(), || match a.modo {
        Modo::Bandeja => (env.bandeja)(&a),
        Modo::Editor => (env.editor)(&a),
        Modo::Motor => correr(env, &a, &profile),
    });
    match resultado {
        Ok(code) => code,
        Err(e) => {
            let _ = writeln!(env.err, "could not open the log: {e}");
            1
        }
    }
}

fn reportar(env: &mut Env, (code, lineas): (i32, Vec<String>)) -> i32 {
    for l in lineas {
        let _ = writeln!(env.out, "{l}");
    }
    code
}

fn estado(env: &mut Env) -> i32 {
    let leido = StatusFile::new(env.anchor.status_path())
        .read()
        .unwrap_or_default();
    let ahora = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64();
    let pid = leido["pid"].as_u64().and_then(|p| u32::try_from(p).ok());
    let vivo = pid.is_some_and(|p| (env.vivo)(p));
    // 1 y no 2: no es un error de uso, es la respuesta "no está corriendo".
    let (texto, code) = describe(&leido, ahora, vivo);
    let _ = writeln!(env.out, "{texto}");
    code
}

fn exportar(env: &mut Env, perfil: &Path, destino: &Path) -> i32 {
    // Sin --if-exists a propósito: el paquete anterior puede ser el que ya se mandó.
    if destino.exists() {
        let _ = writeln!(
            env.out,
            "{} already exists: pick another name or delete it first.",
            destino.display()
        );
        return 2;
    }
    let info = match bundle::export_profile(perfil, destino, &env.anchor.assets_dir()) {
        Ok(info) => info,
        Err(e) => {
            let _ = writeln!(env.out, "{e}");
            return 2;
        }
    };
    let kb = std::fs::metadata(destino).map_or(0.0, |m| m.len() as f64 / 1024.0);
    let assets = if info.assets.is_empty() {
        "none".to_owned()
    } else {
        info.assets.join(", ")
    };
    let nombre = perfil.file_name().unwrap_or_default().to_string_lossy();
    let _ = writeln!(env.out, "exported: {} ({kb:.0} KB)", destino.display());
    let _ = writeln!(env.out, "  profile: {nombre}");
    let _ = writeln!(env.out, "  assets:  {assets}");
    let _ = writeln!(env.out, "  fonts:   {}", info.fonts.join(", "));
    if !info.faltantes.is_empty() {
        let _ = writeln!(
            env.out,
            "  CAREFUL, these were missing and are not in the bundle: {}",
            info.faltantes.join(", ")
        );
    }
    // Las fuentes no viajan (son de Microsoft): se dice para que no sorprenda del otro lado.
    let _ = writeln!(
        env.out,
        "  (fonts are not packaged: they are requested by family and are present on any Windows)"
    );
    0
}

fn importar(env: &mut Env, origen: &Path, si_existe: &str) -> i32 {
    let info = match bundle::import_bundle(
        origen,
        &env.anchor.profiles_dir(),
        &env.anchor.assets_dir(),
        si_existe,
    ) {
        Ok(info) => info,
        Err(e) => {
            let _ = writeln!(env.out, "{e}");
            return 2;
        }
    };
    let _ = writeln!(env.out, "imported: {}", info.profile.display());
    if !info.assets.is_empty() {
        let _ = writeln!(env.out, "  assets: {}", info.assets.join(", "));
    }
    if !info.fuentes_faltantes.is_empty() {
        let _ = writeln!(
            env.out,
            "  fonts NOT present on this machine: {}",
            info.fuentes_faltantes.join(", ")
        );
        let _ = writeln!(
            env.out,
            "  the panel will substitute another one: the layout looks different but it works."
        );
    }
    let _ = writeln!(
        env.out,
        "  to use it: pick it from the tray menu, or --profile {}",
        info.profile.display()
    );
    0
}

fn correr(env: &mut Env, a: &Args, profile: &Path) -> i32 {
    let mut store = ProfileStore::new(profile);
    if let Err(e) = store.load_now() {
        for linea in e.errors {
            let _ = writeln!(env.err, "layout: {linea}");
        }
        return 2;
    }
    let Some(layout) = store.current().cloned() else {
        return 2;
    };
    // La instancia se toma antes de levantar el sidecar; `--save` no toca el panel.
    let _instancia = if a.save.is_some() {
        None
    } else {
        match (env.instancia)() {
            Ok(guard) => Some(guard),
            Err(e) => {
                let _ = writeln!(env.err, "{e}");
                return 2;
            }
        }
    };
    let (mut registry, client) = (env.registro)(!a.no_sensors);
    let cerrar = |client: Option<SidecarClient>| {
        if let Some(client) = client {
            client.close();
        }
    };

    if let Some(destino) = &a.save {
        let mut r = Renderer::with_video(
            layout,
            FontResolver::default(),
            &env.anchor,
            None,
            ffmpeg_factory(env.anchor.lib_dir(), ESPERA_PRIMERO),
        );
        let img = r.frame(&registry.read(), &History::default(), 0.0);
        let code = match a_rgb(&img).save(destino) {
            Ok(()) => {
                for w in r.warnings() {
                    let _ = writeln!(env.err, "warning: {w}");
                }
                let _ = writeln!(env.out, "saved {}", destino.display());
                0
            }
            Err(e) => {
                let _ = writeln!(env.err, "could not write {}: {e}", destino.display());
                1
            }
        };
        registry.close();
        cerrar(client);
        return code;
    }

    let mut cfg = EngineConfig::new(profile, env.anchor.clone());
    if a.once {
        cfg.max_iterations = Some(1);
        cfg.espera_video = Some(ESPERA_PRIMERO);
    }
    let mut sin_dato: Vec<String> = registry
        .unavailable()
        .keys()
        .map(|m| format!("'{m}'"))
        .collect();
    sin_dato.sort();
    let _ = writeln!(
        env.out,
        "profile '{}'; unavailable metrics: [{}]",
        layout.name,
        sin_dato.join(", ")
    );
    let _ = env.out.flush();
    let link = (env.link)(a.port.as_deref());
    let factory: LinkFactory = Box::new(move || link());
    let engine = Arc::new(Engine::new(
        store,
        registry,
        cfg,
        factory,
        Arc::new(RealClock::new()),
    ));
    atender_ctrl_c(Some(engine.clone()));
    let resultado = engine.run();
    atender_ctrl_c(None);
    engine.close_registry();
    cerrar(client);
    match resultado {
        Ok(()) => 0,
        Err(e) => {
            let _ = writeln!(env.err, "{e}");
            1
        }
    }
}
