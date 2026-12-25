use crate::{
    layout::{loader, model::Widget},
    paths::Anchor,
};
use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    hash::{BuildHasher, RandomState},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

pub const TAREA: &str = "PanelVitals";
/// Los nombres de imagen de los dos binarios.
pub const EXE_CONSOLA: &str = "vmaxpanel.exe";
pub const EXE_VENTANA: &str = "vmaxpanelw.exe";
pub const NS: &str = "http://schemas.microsoft.com/windows/2004/02/mit/task";
pub const COMO_SENSORES: &str = "Opcional. Sin la DLL el panel funciona: reloj, carga de CPU, temperatura y VCORE vía GSA1, RAM, discos y procesos. Se pierden GPU, temperaturas por núcleo, potencia del paquete, temperaturas de discos y RPM. Descargá LibreHardwareMonitor 0.9.5 o posterior de https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/releases y copiá TODAS las DLL y subcarpetas a vmaxpanel/lib/. Necesita PawnIO (winget install --id=namazso.PawnIO -e); sus módulos vienen dentro del assembly.";
pub const EN_USO: &str = "El puerto está en uso: otro proceso ya lo tiene (la bandeja o LCD Control). Cerrá el que sobre; sólo uno puede manejar el panel a la vez.";
pub type RunnerResult = (i32, String);
pub type Service = (String, String, String);
/// PID, nombre de imagen y línea de comandos (`None` si no se pudo leer).
pub type Process = (u32, String, Option<String>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chequeo {
    pub nombre: String,
    pub ok: Option<bool>,
    pub detalle: String,
}
impl Chequeo {
    pub fn new(nombre: impl Into<String>, ok: Option<bool>, detalle: impl Into<String>) -> Self {
        Self {
            nombre: nombre.into(),
            ok,
            detalle: detalle.into(),
        }
    }
    pub fn marca(&self) -> &str {
        match self.ok {
            Some(true) => "ok",
            Some(false) => "MISSING",
            None => "optional",
        }
    }
}
pub fn bloquea(checks: &[Chequeo]) -> bool {
    checks.iter().any(|c| c.ok == Some(false))
}

/// Resultados de los adaptadores de video, transporte y registro de sensores.
/// El llamador conserva el cierre de los recursos que abrió para obtenerlos.
pub struct DiagnosticInputs {
    pub sensors_dll: PathBuf,
    pub ffmpeg: Option<PathBuf>,
    pub panel: Result<String, String>,
    pub catalog: Result<BTreeSet<String>, String>,
    pub servicios: Vec<Service>,
    pub dll_version: Option<String>,
}
impl Default for DiagnosticInputs {
    fn default() -> Self {
        Self {
            sensors_dll: Anchor::from_exe()
                .unwrap_or_else(|_| Anchor::at("."))
                .lib_dir()
                .join("LibreHardwareMonitorLib.dll"),
            ffmpeg: None,
            panel: Err("No se detectó un panel".into()),
            catalog: Err("No se consultó el registro de sensores".into()),
            servicios: Vec::new(),
            dll_version: None,
        }
    }
}
impl DiagnosticInputs {
    pub fn at(anchor: &Anchor) -> Self {
        let sensors_dll = anchor.lib_dir().join("LibreHardwareMonitorLib.dll");
        let dll_version = version_dll(&sensors_dll);
        Self {
            sensors_dll,
            dll_version,
            ..Default::default()
        }
    }
}
fn puerto_tomado(error: &str) -> bool {
    let text = error.to_lowercase();
    [
        "permissionerror",
        "acceso denegado",
        "access is denied",
        "errno 13",
    ]
    .iter()
    .any(|s| text.contains(s))
}
pub fn diagnosticar(profile_path: &Path, inputs: &DiagnosticInputs) -> Vec<Chequeo> {
    let mut checks = vec![
        Chequeo::new(
            "rust",
            Some(true),
            format!("VMax Panel {}", env!("CARGO_PKG_VERSION")),
        ),
        Chequeo::new("image", Some(true), "Render incluido en el binario"),
        Chequeo::new(
            "serialport",
            Some(true),
            "Transporte incluido en el binario",
        ),
        Chequeo::new(
            "sysinfo",
            Some(true),
            "CPU, RAM, red y discos incluidos en el binario",
        ),
    ];
    checks.push(Chequeo::new(
        "sensors",
        if inputs.sensors_dll.exists() {
            Some(true)
        } else {
            None
        },
        if inputs.sensors_dll.exists() {
            inputs.sensors_dll.display().to_string()
        } else {
            COMO_SENSORES.into()
        },
    ));
    checks.push(Chequeo::new(
        "ffmpeg",
        inputs.ffmpeg.as_ref().map(|_| true),
        inputs
            .ffmpeg
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| {
                "Sólo para fondos de video. Instalá ffmpeg y agregalo al PATH.".into()
            }),
    ));
    match loader::load(profile_path) {
        Ok(layout) => {
            checks.push(Chequeo::new(
                "profile",
                Some(true),
                format!(
                    "{}: {:?}, {} widgets",
                    profile_path.display(),
                    layout.name,
                    layout.widgets.len()
                ),
            ));
            checks.push(chequeo_ring0(
                &inputs.sensors_dll,
                &inputs.servicios,
                inputs.dll_version.as_deref(),
            ));
            let requested: BTreeSet<String> = layout
                .widgets
                .iter()
                .filter_map(|w| match w {
                    Widget::Text(w) => Some(&w.metric),
                    Widget::Bar(w) => Some(&w.metric),
                    Widget::Arc(w) => Some(&w.metric),
                    Widget::Graph(w) => Some(&w.metric),
                    _ => None,
                })
                .filter(|s| !s.is_empty())
                .cloned()
                .collect();
            checks.push(chequeo_metricas(&requested, &inputs.catalog));
        }
        Err(e) => {
            checks.push(Chequeo::new(
                "profile",
                Some(false),
                format!("{}: {e}", profile_path.display()),
            ));
            checks.push(chequeo_ring0(
                &inputs.sensors_dll,
                &inputs.servicios,
                inputs.dll_version.as_deref(),
            ));
        }
    }
    checks.push(match &inputs.panel {
        Ok(serial) => Chequeo::new("panel", Some(true), serial),
        Err(e) => Chequeo::new(
            "panel",
            None,
            if puerto_tomado(e) {
                EN_USO.to_owned()
            } else {
                format!("{e}. La bandeja reintenta hasta que aparezca.")
            },
        ),
    });
    checks
}
pub fn chequeo_metricas(
    requested: &BTreeSet<String>,
    catalog: &Result<BTreeSet<String>, String>,
) -> Chequeo {
    if requested.is_empty() {
        return Chequeo::new("metrics", Some(true), "El perfil no lee métricas");
    }
    let available = match catalog {
        Ok(c) => c,
        Err(e) => return Chequeo::new("metrics", None, format!("No se pudieron verificar: {e}")),
    };
    let missing: Vec<_> = requested.difference(available).cloned().collect();
    if missing.is_empty() {
        return Chequeo::new(
            "metrics",
            Some(true),
            format!("Las {} métricas del perfil tienen fuente", requested.len()),
        );
    }
    let preview = missing
        .iter()
        .take(8)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ")
        + if missing.len() > 8 { "..." } else { "" };
    Chequeo::new(
        "metrics",
        None,
        format!(
            "{} de {} métricas no tienen fuente en esta máquina y mostrarán '--': {preview}. Probá otro perfil o editalo en el editor",
            missing.len(),
            requested.len()
        ),
    )
}
fn old_version(version: &str) -> bool {
    let parts = version
        .split('.')
        .take(3)
        .map(str::parse::<u32>)
        .collect::<Result<Vec<_>, _>>();
    parts.is_ok_and(|p| p.as_slice() < [0, 9, 5].as_slice())
}
pub fn chequeo_ring0(dll: &Path, servicios: &[Service], version: Option<&str>) -> Chequeo {
    let loaded = servicios
        .iter()
        .map(|(n, s, p)| format!("{n} ({s}) {p}"))
        .collect::<Vec<_>>()
        .join("; ");
    let cleanup = || {
        format!(
            "Cargado AHORA: {loaded}. Sigue residente después de parar el panel. Desde una consola de administrador: sc.exe stop <nombre> && sc.exe delete <nombre>; después borrá el archivo .sys"
        )
    };
    if !dll.exists() {
        return if loaded.is_empty() {
            Chequeo::new(
                "ring0",
                Some(true),
                "Sin DLL de sensores, no se carga un driver de kernel",
            )
        } else {
            Chequeo::new("ring0", None, cleanup())
        };
    }
    let bytes = match fs::read(dll) {
        Ok(b) => b,
        Err(e) => return Chequeo::new("ring0", None, format!("No se pudo leer: {e}")),
    };
    let text = String::from_utf16_lossy(
        &bytes
            .chunks_exact(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect::<Vec<_>>(),
    ) + &String::from_utf8_lossy(&bytes);
    let suffix = if loaded.is_empty() {
        String::new()
    } else {
        format!(". {}", cleanup())
    };
    if let Some(v) = version.filter(|v| old_version(v)) {
        return Chequeo::new(
            "ring0",
            None,
            format!(
                "LibreHardwareMonitor {v} es anterior a 0.9.5, cuando WinRing0 pasó a PawnIO. WinRing0 figura en la lista de drivers vulnerables de Windows. Actualizá: https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/releases{suffix}"
            ),
        );
    }
    let version_tag = version
        .map(|v| format!(" (LibreHardwareMonitor {v})"))
        .unwrap_or_default();
    if text.contains("PawnIO") && !text.contains("WinRing0") {
        return Chequeo::new(
            "ring0",
            if loaded.is_empty() { Some(true) } else { None },
            format!("La DLL usa PawnIO (firmado, módulos verificados){version_tag}{suffix}"),
        );
    }
    if text.contains("WinRing0") {
        return Chequeo::new(
            "ring0",
            None,
            format!(
                "La DLL carga WinRing0 para acceder a MSR. Está en la lista de drivers vulnerables de Windows: acceso arbitrario al kernel, certificado vencido en 2008. Actualizá a LibreHardwareMonitor 0.9.5 o posterior con PawnIO: https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/releases{suffix}"
            ),
        );
    }
    Chequeo::new(
        "ring0",
        Some(true),
        "La DLL no nombra ningún driver de kernel conocido",
    )
}

pub struct InstallOptions {
    pub executable: PathBuf,
    pub usuario: String,
    pub working_dir: PathBuf,
    pub log: Option<PathBuf>,
    pub temp_dir: PathBuf,
    /// Dónde recordar el perfil instalado. `None` = no recordar (tests).
    pub prefs: Option<PathBuf>,
}
impl InstallOptions {
    pub fn new(anchor: &Anchor) -> Self {
        let domain = std::env::var("USERDOMAIN")
            .or_else(|_| std::env::var("COMPUTERNAME"))
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| ".".into());
        Self {
            // La tarea corre el binario sin consola, que va al lado de éste.
            executable: anchor.root().join(EXE_VENTANA),
            usuario: format!(
                "{domain}\\{}",
                std::env::var("USERNAME").unwrap_or_default()
            ),
            working_dir: anchor.root().to_path_buf(),
            log: Some(anchor.log_path()),
            temp_dir: std::env::temp_dir(),
            prefs: Some(anchor.prefs_path()),
        }
    }
}
fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
fn absolute(path: &Path) -> io::Result<String> {
    Ok(std::path::absolute(path)?.to_string_lossy().into_owned())
}
pub fn xml_tarea(
    profile_path: &Path,
    log: Option<&Path>,
    executable: &Path,
    usuario: &str,
    working_dir: &Path,
) -> io::Result<String> {
    let mut args = format!("--bandeja --profile \"{}\"", absolute(profile_path)?);
    if let Some(log) = log {
        args.push_str(&format!(" --log \"{}\"", absolute(log)?));
    }
    let user = escape(usuario);
    let command = escape(&absolute(executable)?);
    let cwd = escape(&absolute(working_dir)?);
    let args = escape(&args);
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="{NS}">
  <RegistrationInfo>
    <Description>VMax Panel: panel LCD del gabinete Solarmax CM-B600L.</Description>
    <URI>\{TAREA}</URI>
  </RegistrationInfo>
  <Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd><RestartOnIdle>false</RestartOnIdle></IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled><Hidden>false</Hidden><RunOnlyIfIdle>false</RunOnlyIfIdle><WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit><Priority>7</Priority>
    <RestartOnFailure><Interval>PT1M</Interval><Count>3</Count></RestartOnFailure>
  </Settings>
  <Actions Context="Author"><Exec><Command>{command}</Command><Arguments>{args}</Arguments><WorkingDirectory>{cwd}</WorkingDirectory></Exec></Actions>
</Task>
"#
    ))
}
pub fn schtasks() -> String {
    PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()))
        .join("System32/schtasks.exe")
        .to_string_lossy()
        .into_owned()
}
fn command(args: &[&str]) -> Vec<String> {
    std::iter::once(schtasks())
        .chain(args.iter().map(|s| s.to_string()))
        .collect()
}
/// Reabre el XML sólo para lectura y sin compartir escritura ni borrado, así
/// nadie lo cambia mientras schtasks (elevado) lo lee. Con el handle de escritura
/// abierto, un lector que no tolere escritores no podría abrirlo; por eso se
/// reabre y se compara lo que quedó.
fn sostener(path: &Path, esperado: &[u8]) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        options.share_mode(FILE_SHARE_READ);
    }
    let mut file = options.open(path)?;
    let mut leido = Vec::new();
    file.read_to_end(&mut leido)?;
    if leido != esperado {
        return Err(io::Error::other(
            "el XML temporal cambió antes de registrarlo",
        ));
    }
    Ok(file)
}
struct TempXml(PathBuf);
impl Drop for TempXml {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
/// Lo que impide registrar la tarea, antes de tocar el panel o el sistema.
pub fn puede_instalar(options: &InstallOptions) -> Result<(), String> {
    // Desde rust/target la tarea apuntaría a un exe que cargo pisa, sin sidecar ni perfiles.
    let perfiles = Anchor::at(&options.working_dir).profiles_dir();
    if !perfiles.is_dir() {
        return Err(format!(
            "No se registró nada: no está {}. Copiá {EXE_CONSOLA} y {EXE_VENTANA} a la raíz del repo o del release e instalá desde ahí.",
            perfiles.display()
        ));
    }
    if !options.executable.is_file() {
        return Err(format!(
            "No se registró nada: falta {}. {EXE_VENTANA} va en la misma carpeta que {EXE_CONSOLA}.",
            options.executable.display()
        ));
    }
    Ok(())
}
pub fn instalar(
    profile_path: &Path,
    options: &InstallOptions,
    inputs: &DiagnosticInputs,
    runner: &mut impl FnMut(&[String]) -> RunnerResult,
) -> RunnerResultLines {
    if let Err(motivo) = puede_instalar(options) {
        return (2, vec![motivo]);
    }
    let checks = diagnosticar(profile_path, inputs);
    let mut lines: Vec<_> = checks
        .iter()
        .map(|c| format!("  [{:>8}] {}: {}", c.marca(), c.nombre, c.detalle))
        .collect();
    if bloquea(&checks) {
        lines.push("No se registró nada: resolvé primero lo que dice MISSING.".into());
        return (2, lines);
    }
    let result = (|| -> io::Result<RunnerResult> {
        let xml = xml_tarea(
            profile_path,
            options.log.as_deref(),
            &options.executable,
            &options.usuario,
            &options.working_dir,
        )?;
        // Nombre impredecible: RandomState trae claves aleatorias del sistema.
        let random = RandomState::new().hash_one((std::process::id(), SystemTime::now()));
        let path = options.temp_dir.join(format!(
            "vmaxpanel-tarea-{}-{random:016x}.xml",
            std::process::id()
        ));
        let mut bytes = vec![0xff, 0xfe];
        bytes.extend(xml.encode_utf16().flat_map(u16::to_le_bytes));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        // `tmp` se declara antes que `guard`: al salir se suelta primero el handle
        // y recién después se borra el archivo.
        let tmp = TempXml(path);
        file.write_all(&bytes)?;
        drop(file);
        let _guard = sostener(&tmp.0, &bytes)?;
        Ok(runner(&command(&[
            "/Create",
            "/TN",
            TAREA,
            "/XML",
            &tmp.0.to_string_lossy(),
            "/F",
        ])))
    })();
    let (code, output) = match result {
        Ok(r) => r,
        Err(e) => {
            lines.push(format!("No se pudo registrar la tarea: {e}"));
            return (1, lines);
        }
    };
    if code == 0 {
        if let Some(prefs) = &options.prefs {
            crate::app::save_profile_pref(profile_path, prefs);
        }
        lines.push(format!(
            "Tarea {TAREA} registrada: la bandeja arranca al iniciar sesión."
        ));
        lines.push(format!("Para iniciarla ahora: schtasks /Run /TN {TAREA}"));
    } else {
        lines.push(format!("schtasks falló (código {code}): {}", output.trim()));
        if ["denied", "denegado"]
            .iter()
            .any(|s| output.to_lowercase().contains(s))
        {
            lines.push(
                "La tarea corre elevada: abrí PowerShell como administrador y repetí el comando."
                    .into(),
            );
        }
    }
    (code, lines)
}
pub type RunnerResultLines = (i32, Vec<String>);
fn tarea_existe(runner: &mut impl FnMut(&[String]) -> RunnerResult) -> bool {
    runner(&command(&["/Query", "/TN", TAREA])).0 == 0
}
pub fn desinstalar(runner: &mut impl FnMut(&[String]) -> RunnerResult) -> RunnerResultLines {
    let (code, output) = runner(&command(&["/Delete", "/TN", TAREA, "/F"]));
    if code == 0 {
        return (
            0,
            vec![format!(
                "Tarea {TAREA} borrada. El panel ya no arranca solo."
            )],
        );
    }
    if !tarea_existe(runner) {
        return (
            0,
            vec![format!(
                "La tarea {TAREA} no estaba registrada; no había nada para borrar."
            )],
        );
    }
    (
        code,
        vec![format!("schtasks falló (código {code}): {}", output.trim())],
    )
}
/// Decide por el nombre de imagen: `vmaxpanel  --bandeja` desde cmd no trae la
/// extensión en la línea de comandos. Las marcas de Python sólo valen para
/// intérpretes, así un editor con un archivo del panel abierto no cuenta.
pub fn es_mio(imagen: &str, linea: Option<&str>) -> bool {
    let imagen = imagen.to_lowercase();
    if imagen == EXE_CONSOLA || imagen == EXE_VENTANA {
        return true;
    }
    if !["python", "powershell", "pwsh"]
        .iter()
        .any(|prefix| imagen.starts_with(prefix))
    {
        return false;
    }
    let linea = linea.unwrap_or("").to_lowercase();
    [
        "vmaxpanel.tray",
        "-m vmaxpanel",
        r"vmaxpanel\sensors.ps1",
        "vmaxpanel/sensors.ps1",
        "sensors.ps1",
    ]
    .iter()
    .any(|m| linea.contains(m))
}
pub fn parar(
    runner: &mut impl FnMut(&[String]) -> RunnerResult,
    matar: &mut impl FnMut(u32) -> bool,
    listar: &mut impl FnMut() -> Vec<Process>,
) -> RunnerResultLines {
    let (code, _) = runner(&command(&["/End", "/TN", TAREA]));
    let mut lines = vec![if code == 0 {
        format!("Tarea {TAREA} detenida")
    } else if !tarea_existe(runner) {
        format!("La tarea {TAREA} no estaba registrada")
    } else {
        format!("La tarea {TAREA} no estaba corriendo")
    }];
    let mut killed = 0;
    let mut opaque = Vec::new();
    let mut stubborn = Vec::new();
    for (pid, image, line) in listar() {
        // El PID identifica al llamador independientemente del alias --parar/--stop.
        if pid == std::process::id() {
            continue;
        }
        if !es_mio(&image, line.as_deref()) {
            if line.is_none() {
                opaque.push(pid.to_string());
            }
            continue;
        }
        let line = line.unwrap_or(image);
        if matar(pid) {
            killed += 1;
            lines.push(format!(
                "  terminado {pid}: {}",
                line.chars().take(70).collect::<String>()
            ));
        } else {
            stubborn.push(pid.to_string());
        }
    }
    lines.push(if killed > 0 {
        format!("{killed} proceso(s) del panel detenidos")
    } else {
        "No quedaron procesos del panel corriendo (parar la tarea también detiene los suyos)".into()
    });
    if !stubborn.is_empty() {
        lines.push(format!("No se pudo terminar {}: ejecutá desde una consola de administrador (la bandeja corre elevada)",stubborn.join(", ")));
    }
    if !opaque.is_empty() {
        lines.push(format!("No se pueden inspeccionar {} proceso(s) ({}): ejecutá desde una consola de administrador para ver si son del panel",opaque.len(),opaque.join(", ")));
    }
    lines.push(format!("Para volver a arrancar: schtasks /Run /TN {TAREA}"));
    (0, lines)
}

pub fn correr(argv: &[String]) -> RunnerResult {
    use std::{
        process::{Command, Stdio},
        thread,
        time::{Duration, Instant},
    };
    let Some(program) = argv.first() else {
        return (1, "Comando vacío".into());
    };
    let mut command = Command::new(program);
    command
        .args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(e) => return (1, e.to_string()),
    };
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return (1, "El comando no terminó en 30 segundos".into());
            }
        }
    }
    match child.wait_with_output() {
        Ok(o) => (
            o.status.code().unwrap_or(1),
            String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr),
        ),
        Err(e) => (1, e.to_string()),
    }
}
pub fn servicios_ring0(runner: &mut impl FnMut(&[String]) -> RunnerResult) -> Vec<Service> {
    let ps = "Get-CimInstance Win32_SystemDriver | Where-Object { $_.Name -match '^R0' } | ForEach-Object { \"$($_.Name)|$($_.State)|$($_.PathName)\" }";
    let program =
        PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()))
            .join("System32/WindowsPowerShell/v1.0/powershell.exe");
    let (_, output) = runner(&[
        program.to_string_lossy().into_owned(),
        "-NoProfile".into(),
        "-NonInteractive".into(),
        "-ExecutionPolicy".into(),
        "Bypass".into(),
        "-Command".into(),
        ps.into(),
    ]);
    output
        .lines()
        .filter_map(|l| {
            let p: Vec<_> = l.trim().split('|').collect();
            if p.len() == 3 && !p[0].is_empty() {
                Some((p[0].into(), p[1].into(), p[2].into()))
            } else {
                None
            }
        })
        .collect()
}
pub fn listar_sistema() -> Vec<Process> {
    let Ok(system) = sysinfo::System::new_with_specifics(
        sysinfo::RefreshKind::nothing().with_processes(sysinfo::ProcessRefreshKind::everything()),
    ) else {
        return Vec::new();
    };
    let mut processes = Vec::new();
    for (pid, p) in system.processes() {
        let name = p.name().to_string_lossy().to_lowercase();
        if !["python", "pythonw", "powershell", "pwsh", EXE_CONSOLA, EXE_VENTANA]
            .iter()
            .any(|prefix| name.starts_with(prefix))
        {
            continue;
        }
        let line = if p.cmd().is_empty() {
            None
        } else {
            Some(
                p.cmd()
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        let s = s.to_string_lossy();
                        if i == 0 && s.contains(' ') {
                            format!("\"{s}\"")
                        } else {
                            s.into_owned()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" "),
            )
        };
        processes.push((pid.as_u32(), name, line));
    }
    processes
}
pub fn matar_sistema(pid: u32) -> bool {
    if pid == std::process::id() {
        return false;
    }
    let Ok(mut system) = sysinfo::System::new() else {
        return false;
    };
    let pid = sysinfo::Pid::from_u32(pid);
    system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
    if !system.process(pid).is_some_and(|p| p.kill()) {
        return false;
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    // Esperamos la liberación de la DLL antes de informar que el sidecar terminó.
    while std::time::Instant::now() < deadline {
        system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
        if system.process(pid).is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    true
}

#[cfg(windows)]
pub fn version_dll(path: &Path) -> Option<String> {
    use std::{ffi::c_void, os::windows::ffi::OsStrExt};
    #[link(name = "version")]
    unsafe extern "system" {
        fn GetFileVersionInfoSizeW(filename: *const u16, handle: *mut u32) -> u32;
        fn GetFileVersionInfoW(
            filename: *const u16,
            handle: u32,
            len: u32,
            data: *mut c_void,
        ) -> i32;
        fn VerQueryValueW(
            data: *const c_void,
            block: *const u16,
            buffer: *mut *mut c_void,
            len: *mut u32,
        ) -> i32;
    }
    let filename: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // Los punteros apuntan a buffers propios; VerQueryValue devuelve una vista dentro de data.
    unsafe {
        let size = GetFileVersionInfoSizeW(filename.as_ptr(), std::ptr::null_mut());
        if size == 0 {
            return None;
        }
        let mut data = vec![0_u8; size as usize];
        if GetFileVersionInfoW(filename.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let mut ptr = std::ptr::null_mut();
        let mut len = 0;
        if VerQueryValueW(
            data.as_ptr().cast(),
            [92_u16, 0].as_ptr(),
            &mut ptr,
            &mut len,
        ) == 0
            || len < 16
            || ptr.is_null()
        {
            return None;
        }
        let ms = std::ptr::read_unaligned(ptr.cast::<u32>().add(2));
        let ls = std::ptr::read_unaligned(ptr.cast::<u32>().add(3));
        Some(format!(
            "{}.{}.{}.{}",
            ms >> 16,
            ms & 0xffff,
            ls >> 16,
            ls & 0xffff
        ))
    }
}
#[cfg(not(windows))]
pub fn version_dll(_path: &Path) -> Option<String> {
    None
}
