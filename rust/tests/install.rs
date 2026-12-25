mod support;
#[path = "support/panel.rs"]
mod panel;
#[path = "support/entorno.rs"]
mod entorno;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};
use support::TempDir;
use vmaxpanel::install::{self, DiagnosticInputs, InstallOptions};

struct Env {
    _tmp: TempDir,
    root: PathBuf,
    profile: PathBuf,
    inputs: DiagnosticInputs,
    options: InstallOptions,
}
impl Env {
    fn new() -> Self {
        let tmp = TempDir::new();
        let root = tmp.path().to_path_buf();
        let profile = root.join("vitals.json");
        fs::write(&profile, serde_json::to_vec(&minimal()).unwrap()).unwrap();
        let inputs = DiagnosticInputs {
            sensors_dll: root.join("missing.dll"),
            ..Default::default()
        };
        fs::write(root.join("vmaxpanelw.exe"), b"").unwrap();
        fs::create_dir_all(root.join("vmaxpanel/profiles")).unwrap();
        let options = InstallOptions {
            executable: root.join("vmaxpanelw.exe"),
            usuario: "DOM\\u".into(),
            working_dir: root.clone(),
            log: Some(root.join("l.log")),
            temp_dir: root.clone(),
            prefs: None,
        };
        Self {
            _tmp: tmp,
            root,
            profile,
            inputs,
            options,
        }
    }
    fn checks(&self) -> Vec<install::Chequeo> {
        install::diagnosticar(&self.profile, &self.inputs)
    }
    fn check(&self, name: &str) -> install::Chequeo {
        self.checks()
            .into_iter()
            .find(|c| c.nombre == name)
            .unwrap()
    }
    fn xml(&self) -> String {
        install::xml_tarea(
            &self.profile,
            self.options.log.as_deref(),
            &self.options.executable,
            &self.options.usuario,
            &self.options.working_dir,
        )
        .unwrap()
    }
    fn raw(&self, raw: Value) {
        fs::write(&self.profile, serde_json::to_vec(&raw).unwrap()).unwrap();
    }
}
fn minimal() -> Value {
    json!({"version":1,"name":"Test","designed_for":{"width":320,"height":1480},"panel":{"rotate":180,"brightness":100,"fps":1,"jpeg_quality":82},"fonts":{"f":{"family":"Consolas","size":14}},"background":{"type":"solid","color":"#000000"},"widgets":[{"id":"a","type":"text","metric":"cpu.load","x":0,"y":0,"font":"f","color":"#FFFFFF","format":"{:.0f}"}]})
}
#[derive(Default)]
struct FakeRunner {
    calls: Vec<Vec<String>>,
    code: i32,
    salida: String,
}
impl FakeRunner {
    fn run(&mut self, argv: &[String]) -> (i32, String) {
        self.calls.push(argv.to_vec());
        (self.code, self.salida.clone())
    }
}
fn tag(xml: &str, name: &str) -> String {
    xml.split_once(&format!("<{name}>"))
        .unwrap()
        .1
        .split_once(&format!("</{name}>"))
        .unwrap()
        .0
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

#[test]
fn test_a_missing_ffmpeg_is_a_warning_not_a_failure() {
    let e = Env::new();
    assert_eq!(e.check("ffmpeg").ok, None);
    assert!(!install::bloquea(&e.checks()));
}
#[test]
fn test_an_invalid_profile_blocks_the_install() {
    let e = Env::new();
    fs::write(&e.profile, b"{ no es json").unwrap();
    assert_eq!(e.check("profile").ok, Some(false));
    assert!(install::bloquea(&e.checks()));
}
#[test]
fn test_a_panel_that_is_not_plugged_in_does_not_block() {
    let mut e = Env::new();
    e.inputs.panel = Err("no panel".into());
    assert_eq!(e.check("panel").ok, None);
    assert!(!install::bloquea(&e.checks()));
}
#[test]
fn test_the_diagnosis_reports_the_dependencies_it_found() {
    let e = Env::new();
    let c = e.checks();
    // El binario reemplaza los paquetes de Python por dependencias compiladas.
    for n in [
        "rust",
        "image",
        "serialport",
        "sysinfo",
        "sensors",
        "ffmpeg",
        "profile",
        "panel",
    ] {
        assert!(c.iter().any(|c| c.nombre == n));
    }
}
#[test]
fn test_the_task_xml_runs_the_tray_with_the_profile() {
    let e = Env::new();
    let x = e.xml();
    assert_eq!(tag(&x, "Command"), e.options.executable.to_string_lossy());
    let a = tag(&x, "Arguments");
    assert!(a.starts_with("--bandeja --profile \""));
    assert!(a.contains(e.profile.to_str().unwrap()));
    assert!(a.contains("--log \""));
}
#[test]
fn test_the_task_survives_running_on_battery() {
    let x = Env::new().xml();
    for t in ["DisallowStartIfOnBatteries", "StopIfGoingOnBatteries"] {
        assert_eq!(tag(&x, t), "false");
    }
}
#[test]
fn test_the_task_has_no_time_limit() {
    assert_eq!(tag(&Env::new().xml(), "ExecutionTimeLimit"), "PT0S");
}
#[test]
fn test_paths_with_ampersands_do_not_break_the_xml() {
    let mut e = Env::new();
    e.profile = e.root.join("a & b.json");
    e.options.executable = e.root.join("Games & Things/vmaxpanel.exe");
    e.options.usuario = "DOM\\u<&>".into();
    let x = e.xml();
    assert!(x.contains("a &amp; b.json"));
    assert!(tag(&x, "Arguments").contains("a & b.json"));
    assert_eq!(tag(&x, "UserId"), "DOM\\u<&>");
}
#[test]
fn test_installing_registers_the_task_by_xml() {
    let e = Env::new();
    let mut r = FakeRunner::default();
    let (code, l) = install::instalar(&e.profile, &e.options, &e.inputs, &mut |a| r.run(a));
    assert_eq!(code, 0);
    let a = r.calls.last().unwrap();
    for v in ["/Create", "/XML", install::TAREA, "/F"] {
        assert!(a.iter().any(|s| s == v));
    }
    assert!(a[0].ends_with("schtasks.exe"));
    assert!(l.join(" ").contains(install::TAREA));
}
#[test]
fn test_the_xml_file_is_utf16_and_gets_cleaned_up() {
    let e = Env::new();
    let mut seen = None;
    let (code, _) = install::instalar(&e.profile, &e.options, &e.inputs, &mut |a| {
        let p = PathBuf::from(&a[a.iter().position(|v| v == "/XML").unwrap() + 1]);
        let b = fs::read(&p).unwrap();
        assert_eq!(&b[..2], b"\xff\xfe");
        let s = String::from_utf16(
            &b[2..]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect::<Vec<_>>(),
        )
        .unwrap();
        assert!(s.contains("--bandeja"));
        seen = Some(p);
        (0, String::new())
    });
    assert_eq!(code, 0);
    assert!(!seen.unwrap().exists());
}
#[test]
fn test_installing_stops_before_touching_the_system_if_a_check_blocks() {
    let e = Env::new();
    fs::write(&e.profile, b"{").unwrap();
    let mut r = FakeRunner::default();
    let (c, l) = install::instalar(&e.profile, &e.options, &e.inputs, &mut |a| r.run(a));
    assert_eq!(c, 2);
    assert!(r.calls.is_empty());
    assert!(l.join(" ").contains("profile"));
}
#[test]
fn test_a_failing_schtasks_is_reported_not_swallowed() {
    let e = Env::new();
    let (c, l) = install::instalar(&e.profile, &e.options, &e.inputs, &mut |_| {
        (1, "Access is denied.".into())
    });
    assert_eq!(c, 1);
    assert!(l.join(" ").contains("Access is denied."));
}
#[test]
fn test_uninstalling_deletes_the_task() {
    let mut r = FakeRunner::default();
    assert_eq!(install::desinstalar(&mut |a| r.run(a)).0, 0);
    assert_eq!(&r.calls[0][1..], ["/Delete", "/TN", install::TAREA, "/F"]);
}
#[test]
fn test_uninstalling_a_task_that_is_not_there_is_not_an_error() {
    let (c, l) = install::desinstalar(&mut |_| {
        (
            1,
            "ERROR: The system cannot find the file specified.".into(),
        )
    });
    assert_eq!(c, 0);
    assert!(l.join(" ").contains("no estaba registrada"));
}
fn cli_args(e: &Env, flag: &str) -> (entorno::Entorno, i32) {
    let mut c = entorno::Entorno::new(&e.root);
    let code = c.run(&["--profile".as_ref(), e.profile.as_os_str(), flag.as_ref()]);
    (c, code)
}
#[test]
fn test_the_cli_diagnoses_without_touching_anything() {
    let e = Env::new();
    let (c, code) = cli_args(&e, "--diagnostico");
    assert_eq!(code, 0, "{}", c.out());
    assert!(c.llamadas.lock().unwrap().is_empty());
    assert!(c.out().contains("profile"));
}
#[test]
fn test_the_cli_install_flag_reaches_the_installer() {
    let e = Env::new();
    let mut c = entorno::Entorno::new(&e.root);
    let xml = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let visto = xml.clone();
    c.env.runner = Box::new(move |argv| {
        // El XML temporal se borra al volver: se lee acá.
        let bytes = fs::read(&argv[5]).unwrap();
        let wide: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect();
        *visto.lock().unwrap() = String::from_utf16(&wide).unwrap();
        (0, String::new())
    });
    let code = c.run(&[
        "--profile".as_ref(),
        e.profile.as_os_str(),
        "--instalar".as_ref(),
    ]);
    assert_eq!(code, 0, "{}", c.out());
    assert!(xml.lock().unwrap().contains(e.profile.to_str().unwrap()));
    assert!(c.out().contains("Installing VMax Panel with profile"));
    // Con el registro hecho, el perfil queda recordado para la bandeja.
    let prefs = fs::read_to_string(e.root.join("vmaxpanel-prefs.json")).unwrap();
    assert!(prefs.contains("vitals.json"));
}
#[test]
fn test_the_cli_uninstall_flag_reaches_the_installer() {
    let e = Env::new();
    let (c, code) = cli_args(&e, "--desinstalar");
    assert_eq!(code, 0);
    assert!(c.llamadas.lock().unwrap()[0].contains(&"/Delete".into()));
    assert!(c.out().contains("borrada"));
}
#[test]
fn un_registro_fallido_no_recuerda_el_perfil() {
    let mut e = Env::new();
    let prefs = e.root.join("vmaxpanel-prefs.json");
    e.options.prefs = Some(prefs.clone());
    let (code, _) = install::instalar(&e.profile, &e.options, &e.inputs, &mut |_| {
        (1, "no".into())
    });
    assert_eq!(code, 1);
    assert!(!prefs.exists());
    let (code, _) = install::instalar(&e.profile, &e.options, &e.inputs, &mut |_| {
        (0, String::new())
    });
    assert_eq!(code, 0);
    assert!(prefs.exists());
}
#[test]
fn test_a_port_already_in_use_says_who_probably_has_it() {
    let mut e = Env::new();
    e.inputs.panel = Err("PermissionError(13, Acceso denegado.)".into());
    let c = e.check("panel");
    assert_eq!(c.ok, None);
    assert!(c.detalle.contains("en uso"));
    assert!(c.detalle.contains("LCD Control"));
}
#[test]
fn test_a_serial_exception_wrapping_the_permission_error_is_recognized() {
    let mut e = Env::new();
    e.inputs.panel =
        Err("could not open port 'COM3': PermissionError(13, 'Acceso denegado.', None, 5)".into());
    assert!(e.check("panel").detalle.contains("en uso"));
}
#[test]
fn test_the_task_runs_elevated() {
    assert_eq!(tag(&Env::new().xml(), "RunLevel"), "HighestAvailable");
}
#[test]
fn test_a_denied_registration_says_it_needs_admin() {
    let e = Env::new();
    let (c, l) = install::instalar(&e.profile, &e.options, &e.inputs, &mut |_| {
        (1, "ERROR: Access is denied.".into())
    });
    assert_eq!(c, 1);
    assert!(l.join(" ").contains("administrador"));
}
fn stop(
    processes: Vec<install::Process>,
    kill: bool,
    task_code: i32,
) -> (i32, Vec<String>, Vec<u32>, Vec<Vec<String>>) {
    let mut r = FakeRunner {
        code: task_code,
        ..Default::default()
    };
    let mut killed = Vec::new();
    let (c, l) = install::parar(
        &mut |a| r.run(a),
        &mut |p| {
            if kill {
                killed.push(p);
            }
            kill
        },
        &mut || processes.clone(),
    );
    (c, l, killed, r.calls)
}
fn proc(pid: u32, line: &str) -> install::Process {
    let first = line.split_whitespace().next().unwrap_or("");
    let image = first.rsplit(['\\', '/']).next().unwrap_or("").to_string();
    (pid, image, Some(line.into()))
}
#[test]
fn test_stopping_stops_the_task_and_kills_the_processes() {
    let (c, l, k, a) = stop(
        vec![
            proc(111, "pythonw.exe -m vmaxpanel.tray"),
            proc(222, "powershell.exe -File sensors.ps1"),
            proc(333, "notepad.exe"),
        ],
        true,
        0,
    );
    assert_eq!(c, 0);
    assert_eq!(k, [111, 222]);
    assert!(a[0].contains(&"/End".into()));
    assert!(l.join(" ").contains("111"));
}
#[test]
fn test_stopping_when_nothing_is_running_is_not_an_error() {
    let (c, l, _, _) = stop(vec![], true, 1);
    assert_eq!(c, 0);
    let s = l.join(" ").to_lowercase();
    assert!(s.contains("no quedaron procesos"));
    assert!(s.contains("no estaba registrada"));
}
#[test]
fn test_stopping_does_not_touch_an_unrelated_python() {
    let (_, _, k, _) = stop(
        vec![
            proc(1, "python.exe otra_cosa.py"),
            proc(2, "python.exe -m pytest"),
            proc(3, "pythonw.exe -m vmaxpanel --profile x.json"),
        ],
        true,
        0,
    );
    assert_eq!(k, [3]);
}
#[test]
fn test_the_cli_has_a_stop_flag() {
    let e = Env::new();
    let (c, code) = cli_args(&e, "--parar");
    assert_eq!(code, 0);
    assert!(c.llamadas.lock().unwrap()[0].contains(&"/End".into()));
    assert!(c.out().contains("No quedaron procesos"));
}
#[test]
fn test_a_process_it_cannot_inspect_is_reported_not_ignored() {
    let (c, l, _, _) = stop(vec![(999, "python.exe".into(), None)], true, 0);
    assert_eq!(c, 0);
    let s = l.join(" ");
    assert!(s.contains("administrador"));
    assert!(s.contains("999"));
}
#[test]
fn test_a_process_it_cannot_kill_is_reported() {
    let (_, l, _, _) = stop(vec![proc(7, "pythonw.exe -m vmaxpanel.tray")], false, 0);
    let s = l.join(" ").to_lowercase();
    assert!(s.contains("no se pudo terminar"));
    assert!(s.contains("administrador"));
}
#[test]
fn test_missing_sensors_dll_limits_but_does_not_block() {
    let e = Env::new();
    assert_eq!(e.check("sensors").ok, None);
    assert!(!install::bloquea(&e.checks()));
}
#[test]
fn test_the_sensors_check_says_where_to_get_the_dll() {
    let s = Env::new().check("sensors").detalle;
    for t in ["LibreHardwareMonitor", "github", "0.9.5", "TODAS", "PawnIO"] {
        assert!(s.contains(t), "{s}");
    }
}
#[test]
fn test_the_sensors_check_lists_what_is_lost_without_it() {
    let s = Env::new().check("sensors").detalle;
    for t in ["GPU", "por núcleo", "RPM"] {
        assert!(s.contains(t));
    }
}
#[test]
fn test_the_task_gets_an_absolute_profile_path() {
    let e = Env::new();
    let rel = Path::new("perfiles/mio.json");
    let x = install::xml_tarea(
        rel,
        Some(Path::new("vmaxpanel.log")),
        &e.options.executable,
        "DOM\\u",
        &e.root,
    )
    .unwrap();
    assert!(tag(&x, "Arguments").contains(&format!(
        "--profile \"{}\"",
        std::path::absolute(rel).unwrap().display()
    )));
    assert!(tag(&x, "Arguments").contains(&format!(
        "--log \"{}\"",
        std::path::absolute("vmaxpanel.log").unwrap().display()
    )));
}
#[test]
fn test_stop_does_not_kill_the_process_that_is_running_it() {
    let (_, _, k, _) = stop(
        vec![
            proc(std::process::id(), "python.exe -m vmaxpanel --stop"),
            proc(4321, "pythonw.exe -u -m vmaxpanel.tray --profile apex.json"),
        ],
        true,
        0,
    );
    assert_eq!(k, [4321]);
}
#[test]
fn test_stop_recognises_its_own_process_by_either_spelling() {
    for flag in ["--stop", "--parar"] {
        let (_, _, k, _) = stop(
            vec![proc(
                std::process::id(),
                &format!("python.exe -m vmaxpanel {flag}"),
            )],
            true,
            0,
        );
        assert!(k.is_empty());
    }
}
#[test]
fn test_uninstalling_a_task_that_is_not_there_is_idempotent_in_any_language() {
    let mut seen = false;
    let (c, _) = install::desinstalar(&mut |a| {
        seen |= a.iter().any(|v| v == "/Query");
        (1, "FEHLER: Der angegebene Task existiert nicht.".into())
    });
    assert_eq!(c, 0);
    assert!(seen);
}
#[test]
fn test_a_delete_that_fails_for_a_real_reason_still_reports_failure() {
    let (c, _) = install::desinstalar(&mut |a| {
        if a.iter().any(|v| v == "/Delete") {
            (1, "ERROR: Access is denied.".into())
        } else {
            (0, String::new())
        }
    });
    assert_ne!(c, 0);
}
#[test]
fn test_the_diagnostic_names_the_metrics_this_machine_cannot_serve() {
    let mut e = Env::new();
    let mut raw = minimal();
    for (i, m) in ["vol.Z.used", "core.9.temp"].iter().enumerate() {
        let mut w = raw["widgets"][0].clone();
        w["id"] = json!(format!("b{i}"));
        w["metric"] = json!(m);
        raw["widgets"].as_array_mut().unwrap().push(w);
    }
    e.raw(raw);
    e.inputs.catalog = Ok(BTreeSet::from(["cpu.load".into()]));
    let c = e.check("metrics");
    assert_eq!(c.ok, None);
    for s in ["vol.Z.used", "core.9.temp"] {
        assert!(c.detalle.contains(s));
    }
    assert!(!c.detalle.contains("cpu.load"));
}
#[test]
fn test_the_diagnostic_is_quiet_when_every_metric_resolves() {
    let mut e = Env::new();
    e.inputs.catalog = Ok(BTreeSet::from(["cpu.load".into()]));
    assert_eq!(e.check("metrics").ok, Some(true));
}
fn dll(e: &Env, text: &str) -> PathBuf {
    let p = e.root.join("LibreHardwareMonitorLib.dll");
    let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    fs::write(&p, bytes).unwrap();
    p
}
#[test]
fn test_the_diagnostic_reports_a_dll_that_would_load_winring0() {
    let e = Env::new();
    let c = install::chequeo_ring0(&dll(&e, "WinRing0"), &[], None);
    assert_eq!(c.ok, None);
    assert!(c.detalle.contains("WinRing0"));
    assert!(c.detalle.contains("PawnIO"));
}
#[test]
fn test_the_diagnostic_is_happy_with_a_pawnio_build() {
    let e = Env::new();
    assert_eq!(
        install::chequeo_ring0(&dll(&e, "PawnIO"), &[], None).ok,
        Some(true)
    );
}
#[test]
fn test_the_diagnostic_notices_the_driver_is_loaded_right_now() {
    let e = Env::new();
    let c = install::chequeo_ring0(
        &dll(&e, "PawnIO"),
        &[(
            "R0powershell".into(),
            "Running".into(),
            r"\??\C:\WINDOWS\powershell.sys".into(),
        )],
        None,
    );
    assert_eq!(c.ok, None);
    assert!(c.detalle.contains("R0powershell"));
    assert!(c.detalle.contains("sc.exe delete"));
}
#[test]
fn test_no_sensor_dll_means_no_ring0_question() {
    let e = Env::new();
    assert_eq!(
        install::chequeo_ring0(&e.inputs.sensors_dll, &[], None).ok,
        Some(true)
    );
}
#[test]
fn test_the_diagnostic_reports_the_dll_version() {
    let e = Env::new();
    let c = install::chequeo_ring0(&dll(&e, "PawnIO"), &[], Some("0.9.6.0"));
    assert_eq!(c.ok, Some(true));
    assert!(c.detalle.contains("0.9.6"));
}
#[test]
fn test_an_old_dll_is_called_out_by_version_even_without_the_driver_string() {
    let e = Env::new();
    let c = install::chequeo_ring0(&dll(&e, "nada relevante"), &[], Some("0.9.3.0"));
    assert_eq!(c.ok, None);
    assert!(c.detalle.contains("0.9.3"));
    assert!(c.detalle.contains("0.9.5"));
}
#[test]
fn parar_reconoce_python_y_rust() {
    let (_, _, k, _) = stop(
        vec![
            proc(111, "pythonw -m vmaxpanel.tray"),
            proc(222, "vmaxpanel.exe --bandeja"),
            proc(333, r"powershell -File vmaxpanel\sensors.ps1"),
            proc(std::process::id(), "vmaxpanel.exe --parar"),
            proc(444, "notepad.exe"),
        ],
        true,
        0,
    );
    assert_eq!(k, [111, 222, 333]);
}

#[test]
fn reconoce_rust_por_el_nombre_de_imagen_aunque_el_comando_no_tenga_extension() {
    for line in [
        "vmaxpanel  --bandeja",
        r".\vmaxpanel --bandeja",
        r#""C:\Games & Things\VMAXPANEL.EXE" --bandeja"#,
    ] {
        assert!(install::es_mio("VMaxPanel.exe", Some(line)), "{line}");
    }
    assert!(install::es_mio("vmaxpanel.exe", None));
    for (image, line) in [
        ("pythonw.exe", "pythonw -m vmaxpanel.tray"),
        ("python3.13.exe", "python -m vmaxpanel"),
        ("powershell.exe", r"powershell -File x\sensors.ps1"),
        ("pwsh.exe", "pwsh -File vmaxpanel/sensors.ps1"),
    ] {
        assert!(install::es_mio(image, Some(line)), "{line}");
    }
}
#[test]
fn un_editor_que_menciona_vmaxpanel_no_es_nuestro() {
    for (image, line) in [
        ("notepad.exe", "notepad.exe vmaxpanel.exe"),
        ("notepad.exe", r#"notepad.exe "C:\panel\vmaxpanel.exe""#),
        ("Code.exe", r"code.exe E:\repo\vmaxpanel\sensors.ps1"),
        ("Code.exe", "code.exe -m vmaxpanel.tray"),
        ("otro-vmaxpanel.exe", "otro-vmaxpanel.exe --bandeja"),
        ("python.exe", "python.exe otra_cosa.py"),
    ] {
        assert!(!install::es_mio(image, Some(line)), "{image}: {line}");
    }
    assert!(!install::es_mio("notepad.exe", None));
}
#[test]
fn parar_mata_la_bandeja_lanzada_sin_extension_y_nunca_a_si_mismo() {
    let tray = |pid, line: Option<&str>| (pid, "vmaxpanel.exe".to_string(), line.map(String::from));
    let (_, _, k, _) = stop(
        vec![
            tray(11, Some("vmaxpanel  --bandeja")),
            tray(12, Some(r".\vmaxpanel --bandeja")),
            tray(13, None),
            tray(std::process::id(), Some("vmaxpanel --parar")),
        ],
        true,
        0,
    );
    assert_eq!(k, [11, 12, 13]);
}
#[test]
fn servicios_ring0_usa_runner_inyectado_y_filtra_lineas_invalidas() {
    let services = install::servicios_ring0(&mut |argv| {
        assert!(argv[0].ends_with("powershell.exe"));
        assert!(argv.iter().any(|a| a == "-NonInteractive"));
        (
            0,
            "ruido\nR0powershell|Running|C:\\powershell.sys\n|Running|x\nR0python|Stopped|x.sys\n"
                .into(),
        )
    });
    assert_eq!(
        services,
        [
            (
                "R0powershell".into(),
                "Running".into(),
                r"C:\powershell.sys".into()
            ),
            ("R0python".into(), "Stopped".into(), "x.sys".into())
        ]
    );
}

#[cfg(windows)]
#[test]
fn el_xml_no_se_puede_cambiar_mientras_schtasks_lo_lee() {
    use std::{io::Read, os::windows::fs::OpenOptionsExt};
    const FILE_SHARE_READ: u32 = 1;
    let e = Env::new();
    let mut paths = Vec::new();
    for _ in 0..2 {
        let (code, l) = install::instalar(&e.profile, &e.options, &e.inputs, &mut |a| {
            let p = PathBuf::from(&a[a.iter().position(|v| v == "/XML").unwrap() + 1]);
            assert!(fs::OpenOptions::new().write(true).open(&p).is_err());
            assert!(fs::remove_file(&p).is_err());
            assert!(fs::rename(&p, p.with_extension("otro")).is_err());
            // Un lector estricto, que no tolera a nadie con acceso de escritura.
            let mut b = Vec::new();
            fs::OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .open(&p)
                .unwrap()
                .read_to_end(&mut b)
                .unwrap();
            assert_eq!(&b[..2], b"\xff\xfe");
            paths.push(p);
            (0, String::new())
        });
        assert_eq!(code, 0, "{l:?}");
    }
    assert!(paths.iter().all(|p| !p.exists()));
    // El nombre no es adivinable a partir del PID y un contador.
    let pid = std::process::id().to_string();
    for p in &paths {
        let name = p.file_stem().unwrap().to_string_lossy().into_owned();
        let random = name.rsplit('-').next().unwrap();
        assert!(name.contains(&pid) && random.len() == 16, "{name}");
    }
    assert_ne!(paths[0], paths[1]);
}

#[test]
fn reconoce_el_binario_sin_consola() {
    assert!(install::es_mio("vmaxpanelw.exe", None));
    assert!(install::es_mio("VMaxPanelW.exe", Some("vmaxpanelw --bandeja")));
    let w = |pid| (pid, "vmaxpanelw.exe".to_string(), None);
    let (_, _, k, _) = stop(vec![w(21), w(std::process::id())], true, 0);
    assert_eq!(k, [21]);
}

#[test]
fn la_tarea_registra_el_binario_sin_consola_de_al_lado() {
    let opciones = InstallOptions::new(&vmaxpanel::paths::Anchor::at("raiz"));
    assert_eq!(opciones.executable, Path::new("raiz").join("vmaxpanelw.exe"));
}

#[test]
fn sin_el_binario_sin_consola_no_se_registra_nada() {
    let mut e = Env::new();
    e.options.executable = e.root.join("no-esta/vmaxpanelw.exe");
    let mut r = FakeRunner::default();
    let (code, l) = install::instalar(&e.profile, &e.options, &e.inputs, &mut |a| r.run(a));
    assert_eq!(code, 2);
    assert!(r.calls.is_empty());
    assert!(l.join(" ").contains("vmaxpanelw.exe"));
}

#[test]
fn sin_la_carpeta_de_perfiles_al_lado_no_se_registra_nada() {
    // Como al correr desde rust/target: el exe está, pero sin perfiles ni sidecar.
    let e = Env::new();
    fs::remove_dir_all(e.root.join("vmaxpanel")).unwrap();
    let mut r = FakeRunner::default();
    let (code, l) = install::instalar(&e.profile, &e.options, &e.inputs, &mut |a| r.run(a));
    assert_eq!(code, 2);
    assert!(r.calls.is_empty());
    assert!(l.join(" ").contains("profiles"), "{l:?}");

    // Por el CLI tampoco: ni se llega a diagnosticar, que abriría el panel.
    let mut c = entorno::Entorno::new(&e.root);
    c.env.diagnostico = Box::new(|_, _, _| panic!("no tenía que diagnosticar"));
    let code = c.run(&["--profile".as_ref(), e.profile.as_os_str(), "--instalar".as_ref()]);
    assert_eq!(code, 2);
    assert!(c.llamadas.lock().unwrap().is_empty());
    assert!(c.out().contains("profiles"), "{}", c.out());
}
