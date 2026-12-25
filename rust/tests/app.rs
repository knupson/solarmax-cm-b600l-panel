// Port de tests/test_app.py.
mod support;
#[path = "support/panel.rs"]
mod panel;

use panel::*;
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    thread,
    time::{Duration, Instant},
};
use support::TempDir;
use vmaxpanel::app::{PanelApp, load_saved_profile, save_profile_pref};

fn leer(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn test_start_renders_frames_in_the_background() {
    let d = TempDir::new();
    let (app, _) = app_for(d.path(), Some(30));
    app.start().unwrap();
    assert!(wait_until(20, || frames(&app) >= 2));
    assert_eq!(app.state()["running"], true);
    app.stop();
}

#[test]
fn test_stop_ends_the_thread_and_releases_the_panel() {
    let d = TempDir::new();
    let (app, made) = app_for(d.path(), Some(30));
    app.start().unwrap();
    assert!(wait_until(20, || frames(&app) >= 1));
    app.stop();
    assert_eq!(app.state()["running"], false);
    assert!(made.lock().unwrap()[0].closed());
}

#[test]
fn test_pause_stops_drawing_and_frees_the_port_then_resume_comes_back() {
    let d = TempDir::new();
    let (app, made) = app_for(d.path(), None);
    app.start().unwrap();
    assert!(wait_until(20, || frames(&app) >= 1));

    app.pause();
    assert!(app.paused());
    assert!(made.lock().unwrap()[0].closed());
    let quietos = frames(&app);
    thread::sleep(Duration::from_millis(300));
    assert_eq!(frames(&app), quietos);

    app.resume().unwrap();
    assert!(!app.paused());
    assert!(wait_until(20, || frames(&app) > quietos));
    assert_eq!(made.lock().unwrap().len(), 2);
    app.stop();
}

#[test]
fn test_start_is_idempotent() {
    let d = TempDir::new();
    let (app, made) = app_for(d.path(), None);
    app.start().unwrap();
    app.start().unwrap();
    assert!(wait_until(20, || frames(&app) >= 1));
    app.stop();
    assert_eq!(app.state()["running"], false);
    assert_eq!(made.lock().unwrap().len(), 1);
}

#[test]
fn test_stop_does_not_wait_out_the_reconnect_backoff() {
    let d = TempDir::new();
    let (cfg, _) = config(d.path(), Some("port taken"));
    let app = PanelApp::new(profile(d.path(), None), cfg);
    app.start().unwrap();
    assert!(wait_until(20, || !app.state()["last_error"].is_null()));
    let t0 = Instant::now();
    app.stop();
    assert!(
        t0.elapsed() < Duration::from_millis(1500),
        "se quedó esperando el backoff"
    );
    assert_eq!(app.state()["running"], false);
}

#[test]
fn test_state_survives_a_broken_profile_at_startup() {
    let d = TempDir::new();
    let path = d.path().join("vitals.json");
    fs::write(&path, "{roto").unwrap();
    let (cfg, _) = config(d.path(), None);
    let app = PanelApp::new(path, cfg);
    app.start().unwrap();
    assert!(wait_until(20, || {
        app.state()["warnings"]
            .as_array()
            .is_some_and(|w| !w.is_empty())
    }));
    assert!(app.state()["profile"].is_null());
    app.stop();
}

#[test]
fn test_set_fps_writes_the_profile_and_the_engine_picks_it_up() {
    let d = TempDir::new();
    let (app, _) = app_for(d.path(), None);
    assert_eq!(app.fps(), Some(1.0));
    assert!(app.set_fps(30).is_empty());
    assert_eq!(app.fps(), Some(30.0));
    assert_eq!(leer(&app.profile_path())["panel"]["fps"], json!(30));
    app.start().unwrap();
    assert!(wait_until(20, || app.state()["fps"].as_f64() == Some(30.0)));
    app.stop();
}

#[test]
fn test_set_fps_rejects_what_the_panel_cannot_show() {
    let d = TempDir::new();
    let (app, _) = app_for(d.path(), None);
    let errores = app.set_fps(120);
    assert!(errores.iter().any(|e| e.contains("fps")), "{errores:?}");
    assert_eq!(app.fps(), Some(1.0));
    assert_eq!(leer(&app.profile_path())["panel"]["fps"], json!(1));
}

#[test]
fn test_set_fps_keeps_the_rest_of_the_profile_intact() {
    let d = TempDir::new();
    let (app, _) = app_for(d.path(), None);
    let antes = leer(&app.profile_path());
    assert!(app.set_fps(60).is_empty());
    let despues = leer(&app.profile_path());
    assert_eq!(despues["widgets"], antes["widgets"]);
    assert_eq!(despues["panel"]["brightness"], antes["panel"]["brightness"]);
    let claves = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    assert_eq!(claves(&despues), claves(&antes));
}

#[test]
fn test_set_fps_on_a_broken_profile_reports_instead_of_overwriting() {
    let d = TempDir::new();
    let (app, _) = app_for(d.path(), None);
    fs::write(app.profile_path(), "{roto").unwrap();
    assert!(!app.set_fps(30).is_empty());
    assert_eq!(fs::read_to_string(app.profile_path()).unwrap(), "{roto");
}

#[test]
fn test_the_cpu_cost_of_each_option_is_published() {
    let d = TempDir::new();
    let (app, _) = app_for(d.path(), None);
    let opciones = app.fps_options();
    assert_eq!(
        opciones.iter().map(|o| o.0).collect::<Vec<_>>(),
        [1, 10, 30, 60]
    );
    for (valor, etiqueta) in opciones {
        assert!(etiqueta.contains(&valor.to_string()));
        assert!(etiqueta.contains('%'));
    }
}

#[test]
fn test_profiles_lists_the_json_files_next_to_the_current_one() {
    let d = TempDir::new();
    let (app, _) = app_for(d.path(), None);
    fs::write(d.path().join("otro.json"), minimal().to_string()).unwrap();
    fs::write(d.path().join("notas.txt"), "x").unwrap();
    let nombres: Vec<String> = app
        .profiles()
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(nombres, ["otro.json", "vitals.json"]);
}

#[test]
fn test_switching_profile_restarts_the_engine_on_the_new_one() {
    let d = TempDir::new();
    let (app, _) = app_for(d.path(), None);
    let otro = d.path().join("otro.json");
    let mut raw = minimal();
    raw["name"] = "Otro".into();
    fs::write(&otro, raw.to_string()).unwrap();
    app.start().unwrap();
    assert!(wait_until(20, || frames(&app) >= 1));
    assert!(app.set_profile(&otro).is_empty());
    assert_eq!(app.profile_path(), otro);
    assert!(wait_until(20, || app.state()["profile"] == "Otro"));
    app.stop();
}

#[test]
fn test_switching_to_a_broken_profile_is_refused() {
    let d = TempDir::new();
    let (app, _) = app_for(d.path(), None);
    let roto = d.path().join("roto.json");
    fs::write(&roto, "{no es json").unwrap();
    let original = app.profile_path();
    assert!(!app.set_profile(&roto).is_empty());
    assert_eq!(app.profile_path(), original);
}

#[test]
fn test_switching_to_the_same_profile_is_a_no_op() {
    let d = TempDir::new();
    let (app, _) = app_for(d.path(), None);
    assert!(app.set_profile(&app.profile_path()).is_empty());
}

#[test]
fn test_brightness_options_and_writing() {
    let d = TempDir::new();
    let (app, _) = app_for(d.path(), None);
    let opciones: Vec<i64> = app.brightness_options().iter().map(|o| o.0).collect();
    assert_eq!(opciones, [25, 50, 75, 100]);
    assert_eq!(app.brightness(), Some(100.0));
    assert!(app.set_brightness(50).is_empty());
    assert_eq!(app.brightness(), Some(50.0));
    assert_eq!(leer(&app.profile_path())["panel"]["brightness"], json!(50));
}

#[test]
fn test_brightness_out_of_range_is_refused() {
    let d = TempDir::new();
    let (app, _) = app_for(d.path(), None);
    assert!(!app.set_brightness(150).is_empty());
    assert_eq!(app.brightness(), Some(100.0));
}

#[test]
fn test_problems_lists_what_is_wrong_right_now() {
    let d = TempDir::new();
    let (app, _) = app_for(d.path(), None);
    fs::write(app.profile_path(), "{roto").unwrap();
    app.start().unwrap();
    assert!(wait_until(20, || !app.problems().is_empty()));
    assert!(wait_until(20, || app.problems().iter().any(|p| {
        let p = p.to_lowercase();
        p.contains("perfil") || p.contains("json")
    })));
    app.stop();
}

#[test]
fn test_problems_is_empty_when_everything_is_fine() {
    let d = TempDir::new();
    let (app, _) = app_for(d.path(), None);
    app.start().unwrap();
    assert!(wait_until(20, || frames(&app) >= 1));
    assert_eq!(app.problems(), Vec::<String>::new());
    app.stop();
}

#[test]
fn test_export_writes_a_bundle_next_to_the_project() {
    let d = TempDir::new();
    let (app, _) = app_for(d.path(), None);
    let salidas = d.path().join("salidas");
    let (destino, mensaje) =
        app.export_profile(Some(&salidas), Some(d.path()), Some("2026-08-12"));
    let destino = destino.expect(&mensaje);
    let nombre = destino.file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(nombre, "vitals-2026-08-12.vmaxpanel");
    assert!(destino.exists());
    assert!(mensaje.contains(&nombre));
}

#[test]
fn test_exporting_twice_does_not_overwrite() {
    let d = TempDir::new();
    let (app, _) = app_for(d.path(), None);
    let salidas = d.path().join("salidas");
    let exportar = || {
        app.export_profile(Some(&salidas), Some(d.path()), Some("2026-08-12"))
            .0
            .unwrap()
    };
    let (primero, segundo) = (exportar(), exportar());
    assert_ne!(primero, segundo);
    assert!(primero.exists() && segundo.exists());
}

#[test]
fn test_exporting_a_broken_profile_reports_instead_of_raising() {
    let d = TempDir::new();
    let (app, _) = app_for(d.path(), None);
    fs::write(app.profile_path(), "{ roto").unwrap();
    let (destino, mensaje) = app.export_profile(Some(&d.path().join("s")), Some(d.path()), None);
    assert!(destino.is_none());
    assert!(mensaje.to_lowercase().contains("no"));
}

#[test]
fn test_the_export_folder_does_not_depend_on_where_the_profile_lives() {
    let d = TempDir::new();
    let hondo = d.path().join("a/b");
    fs::create_dir_all(&hondo).unwrap();
    let (cfg, _) = config(d.path(), None);
    let app = PanelApp::new(profile(&hondo, None), cfg);
    let (destino, _) = app.export_profile(None, Some(d.path()), Some("2026-08-12"));
    assert_eq!(
        destino.unwrap().parent().unwrap(),
        d.path().join("perfiles-exportados")
    );
}

// --- propios del port ---

#[test]
fn captura_sin_motor_dibuja_el_perfil_y_no_pisa_la_anterior() {
    let d = TempDir::new();
    let (app, _) = app_for(d.path(), None);
    let sacar = || app.save_screenshot(None, Some("x")).0.unwrap();
    let (a, b) = (sacar(), sacar());
    assert_eq!(a, d.path().join("capturas/vitals-x.png"));
    assert_eq!(b, d.path().join("capturas/vitals-x-2.png"));
    let img = image::open(a).unwrap();
    assert_eq!((img.width(), img.height()), (320, 1480));
}

#[test]
fn las_prefs_guardan_la_ruta_absoluta_y_solo_valen_si_existe() {
    let d = TempDir::new();
    let perfil = profile(d.path(), None);
    let prefs = d.path().join("prefs.json");
    assert!(save_profile_pref(&perfil, &prefs));
    let guardado = leer(&prefs)["profile"].as_str().unwrap().to_owned();
    assert!(Path::new(&guardado).is_absolute() && !guardado.starts_with(r"\\?\"));
    assert!(load_saved_profile(Path::new("otro.json"), &prefs).is_file());
    fs::remove_file(&perfil).unwrap();
    assert_eq!(
        load_saved_profile(Path::new("otro.json"), &prefs),
        Path::new("otro.json")
    );
}

#[test]
fn un_segundo_motor_no_arranca_y_lo_dice() {
    let d = TempDir::new();
    let nombre = format!("vmaxpanel-test-app-{}", std::process::id());
    let _otro = vmaxpanel::engine::adquirir_instancia(&nombre).unwrap();
    let (mut cfg, made) = config(d.path(), None);
    cfg.instance_factory = Some(Box::new(move || {
        vmaxpanel::engine::adquirir_instancia(&nombre)
    }));
    let app = PanelApp::new(profile(d.path(), None), cfg);
    assert!(app.start().is_err());
    assert!(!app.running());
    assert!(made.lock().unwrap().is_empty());
    assert!(app.problems().iter().any(|p| p.contains("ya hay otro motor")));
}
