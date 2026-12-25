// Port de tests/test_cli.py y de los tests de CLI de test_install, test_bundle y test_status
// que no tocan ni el panel ni el sidecar ni el Programador de tareas.
mod support;
#[path = "support/panel.rs"]
mod panel;
#[path = "support/entorno.rs"]
mod entorno;

use entorno::*;
use panel::*;
use std::{ffi::OsString, path::Path};
use support::TempDir;
use vmaxpanel::cli::{self, Args, Modo};
use vmaxpanel::paths::Anchor;

fn repo() -> Anchor {
    Anchor::at(Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap())
}

#[test]
fn test_default_profile_path_points_at_an_existing_file() {
    let path = repo().default_profile();
    assert_eq!(path.file_name().unwrap(), "vitals.json");
    assert!(path.is_file());
}

#[test]
fn test_save_with_no_sensors_writes_a_frame_and_exits_zero() {
    let d = TempDir::new();
    let out = d.path().join("out.png");
    let perfil = repo().default_profile();
    let mut e = Entorno::new(d.path());
    let rc = e.run(&[
        "--save".as_ref(),
        out.as_os_str(),
        "--no-sensors".as_ref(),
        "--profile".as_ref(),
        perfil.as_os_str(),
    ]);
    assert_eq!(rc, 0, "{}", e.err());
    let im = image::open(out).unwrap();
    assert_eq!((im.width(), im.height()), (320, 1480));
    assert_eq!(e.pedidos(), [false]);
}

#[test]
fn test_a_missing_profile_exits_with_an_error_instead_of_a_traceback() {
    let d = TempDir::new();
    let mut e = Entorno::new(d.path());
    let rc = e.run(&[
        "--profile".as_ref(),
        d.path().join("no-existe.json").as_os_str(),
        "--save".as_ref(),
        d.path().join("out.png").as_os_str(),
        "--no-sensors".as_ref(),
    ]);
    assert_eq!(rc, 2);
    assert!(e.err().contains("layout:"));
}

#[test]
fn test_help_offers_the_english_spellings_only() {
    let d = TempDir::new();
    let mut e = Entorno::new(d.path());
    assert_eq!(e.run(&["--help".as_ref()]), 0);
    let texto = e.out();
    for castellano in ["fallar", "renombrar", "pisar"] {
        assert!(!texto.contains(castellano), "{castellano}");
    }
    assert!(texto.contains("overwrite"));
}

#[test]
fn test_the_spanish_spellings_still_work() {
    for (grafia, esperado) in [
        ("pisar", "pisar"),
        ("overwrite", "pisar"),
        ("renombrar", "renombrar"),
        ("rename", "renombrar"),
    ] {
        assert_eq!(cli::si_existe(grafia), Some(esperado), "{grafia}");
    }
}

// --- propios del port ---

fn parse(args: &[&str]) -> Result<Args, String> {
    Args::parse(&args.iter().map(OsString::from).collect::<Vec<_>>())
}

#[test]
fn sin_flags_corre_el_motor() {
    let a = parse(&[]).unwrap();
    assert_eq!(a.modo, Modo::Motor);
    assert!(a.save.is_none() && !a.once && !a.parar && !a.instalar);
}

#[test]
fn bandeja_y_editor_son_flags() {
    for (flag, modo) in [
        ("--bandeja", Modo::Bandeja),
        ("--tray", Modo::Bandeja),
        ("--editor", Modo::Editor),
    ] {
        assert_eq!(parse(&[flag]).unwrap().modo, modo, "{flag}");
    }
    // La línea que escribe `--instalar` en la tarea.
    let a = parse(&["--bandeja", "--profile", "p q.json", "--log", "l.log"]).unwrap();
    assert_eq!(a.profile.as_deref(), Some(Path::new("p q.json")));
    assert_eq!(a.log.as_deref(), Some(Path::new("l.log")));
}

#[test]
fn todas_las_grafias_de_python_se_aceptan() {
    for flag in [
        "--diagnose",
        "--diagnostico",
        "--install",
        "--instalar",
        "--uninstall",
        "--desinstalar",
        "--stop",
        "--parar",
        "--status",
        "--estado",
        "--once",
        "--no-sensors",
    ] {
        assert!(parse(&[flag]).is_ok(), "{flag}");
    }
    for flag in [
        "--profile",
        "--save",
        "--port",
        "--log",
        "--export",
        "--exportar",
        "--import",
        "--importar",
    ] {
        assert!(parse(&[flag, "x"]).is_ok(), "{flag}");
        assert!(parse(&[&format!("{flag}=x")]).is_ok(), "{flag}=");
        assert!(parse(&[flag]).is_err(), "{flag} sin valor");
    }
    assert_eq!(parse(&["--si-existe", "pisar"]).unwrap().si_existe, Some("pisar"));
    assert_eq!(parse(&["--if-exists=rename"]).unwrap().si_existe, Some("renombrar"));
    assert!(parse(&["--if-exists", "no"]).unwrap_err().contains("expected one of"));
    assert!(parse(&["--nada"]).unwrap_err().contains("unrecognized"));
    // argparse admite prefijos que identifiquen una sola opción.
    assert!(parse(&["--diagnos"]).unwrap_err().contains("ambiguous"));
    assert!(parse(&["--onc"]).unwrap().once);
}

#[test]
fn once_manda_un_cuadro_al_puerto_falso() {
    let d = TempDir::new();
    let perfil = profile(d.path(), None);
    let mut e = Entorno::new(d.path());
    let rc = e.run(&[
        "--once".as_ref(),
        "--profile".as_ref(),
        perfil.as_os_str(),
    ]);
    assert_eq!(rc, 0, "{}", e.err());
    assert_eq!(e.puertos().len(), 1);
    assert!(e.puertos()[0].closed());
    assert_eq!(e.pedidos(), [true]);
    assert!(e.out().contains("profile 'Test'; unavailable metrics: []"));
}

#[test]
fn un_segundo_vmaxpanel_sale_con_aviso_sin_tocar_el_puerto() {
    let d = TempDir::new();
    let perfil = profile(d.path(), None);
    let nombre = format!("vmaxpanel-test-cli-{}", std::process::id());
    let _primero = vmaxpanel::engine::adquirir_instancia(&nombre).unwrap();
    let mut e = Entorno::new(d.path());
    e.env.instancia = Box::new(move || vmaxpanel::engine::adquirir_instancia(&nombre));
    let rc = e.run(&["--profile".as_ref(), perfil.as_os_str()]);
    assert_eq!(rc, 2);
    assert!(e.err().contains("ya hay otro motor"));
    assert!(e.puertos().is_empty() && e.pedidos().is_empty());
}

#[test]
fn el_ancla_es_la_carpeta_del_exe() {
    // El árbol de un release: el exe al lado de la carpeta del paquete.
    let d = TempDir::new();
    let perfiles = d.path().join("vmaxpanel").join("profiles");
    std::fs::create_dir_all(&perfiles).unwrap();
    std::fs::write(perfiles.join("vitals.json"), "{}").unwrap();
    let exe = d.path().join("vmaxpanel.exe");
    std::fs::write(&exe, "").unwrap();
    let ancla = Anchor::from_exe_path(&exe);
    assert_eq!(ancla.root(), d.path());
    assert!(ancla.default_profile().is_file());
}
