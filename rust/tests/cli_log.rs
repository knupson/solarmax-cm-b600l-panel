// Port de los tests de `--log` de tests/test_cli.py. Van aparte porque la redirección
// cambia los handles estándar de todo el proceso: se corren de a uno.
mod support;
#[path = "support/panel.rs"]
mod panel;
#[path = "support/entorno.rs"]
mod entorno;

use entorno::Entorno;
use panel::profile;
use std::{
    ffi::OsStr,
    fs, io,
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    sync::{Mutex, MutexGuard},
};
use support::TempDir;

fn de_a_uno() -> MutexGuard<'static, ()> {
    static LOG: Mutex<()> = Mutex::new(());
    LOG.lock().unwrap_or_else(|e| e.into_inner())
}

// Salida real del proceso: es la que `--log` duplica en el archivo.
fn entorno(root: &Path) -> Entorno {
    let mut e = Entorno::new(root);
    e.env.out = Box::new(io::stdout());
    e.env.err = Box::new(io::stderr());
    e
}

fn guardar(e: &mut Entorno, perfil: &Path, png: &Path, log: &Path) -> i32 {
    e.run(&[
        OsStr::new("--save"),
        png.as_os_str(),
        OsStr::new("--no-sensors"),
        OsStr::new("--profile"),
        perfil.as_os_str(),
        OsStr::new("--log"),
        log.as_os_str(),
    ])
}

#[test]
fn test_log_redirects_stdout_and_stderr_to_the_file() {
    let _uno = de_a_uno();
    let d = TempDir::new();
    let perfil = profile(d.path(), None);
    let log = d.path().join("panel.log");
    let rc = guardar(&mut entorno(d.path()), &perfil, &d.path().join("o.png"), &log);
    assert_eq!(rc, 0);
    assert!(fs::read_to_string(log).unwrap().contains("saved"));
}

#[test]
fn test_log_appends_instead_of_truncating() {
    let _uno = de_a_uno();
    let d = TempDir::new();
    let perfil = profile(d.path(), None);
    let log = d.path().join("panel.log");
    fs::write(&log, "corrida previa\n").unwrap();
    guardar(&mut entorno(d.path()), &perfil, &d.path().join("a.png"), &log);
    assert!(fs::read_to_string(log).unwrap().contains("corrida previa"));
}

#[test]
fn test_log_captures_the_error_of_a_broken_profile() {
    let _uno = de_a_uno();
    let d = TempDir::new();
    let log = d.path().join("panel.log");
    let roto = d.path().join("roto.json");
    fs::write(&roto, "{no es json").unwrap();
    let rc = guardar(&mut entorno(d.path()), &roto, &d.path().join("o.png"), &log);
    assert_eq!(rc, 2);
    assert!(fs::read_to_string(log).unwrap().contains("layout:"));
}

#[test]
fn test_log_captures_a_traceback_from_an_unexpected_crash() {
    let _uno = de_a_uno();
    let d = TempDir::new();
    let perfil = profile(d.path(), None);
    let log = d.path().join("panel.log");
    let mut e = entorno(d.path());
    e.env.registro = Box::new(|_| panic!("explosion de prueba"));
    let caida = catch_unwind(AssertUnwindSafe(|| {
        guardar(&mut e, &perfil, &d.path().join("o.png"), &log)
    }));
    assert!(caida.is_err());
    let texto = fs::read_to_string(log).unwrap();
    assert!(texto.contains("panic: explosion de prueba"), "{texto}");
}
