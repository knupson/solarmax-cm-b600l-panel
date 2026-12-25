mod support;
use serde_json::{Value, json};
use support::TempDir;
use vmaxpanel::status::{StatusFile, describe};

fn archivo(dir: &TempDir) -> StatusFile {
    StatusFile::with_clock(dir.path().join("estado.json"), || 1000.0)
}
fn publicado(state: Value, now: f64, alive: bool) -> (String, i32) {
    let dir = TempDir::new();
    let file = archivo(&dir);
    assert!(file.write(&state));
    describe(&file.read().unwrap(), now, alive)
}

#[test]
fn test_writing_and_reading_roundtrips() {
    let dir = TempDir::new();
    let file = archivo(&dir);
    assert!(file.write(&json!({"running":true,"frames":12,"panel":"ok"})));
    let state = file.read().unwrap();
    assert_eq!(state["frames"], 12);
    assert_eq!(state["pid"], std::process::id());
    assert_eq!(state["ts"], 1000.0);
}
#[test]
fn test_reading_a_missing_file_is_none_not_an_exception() {
    let dir = TempDir::new();
    assert!(
        StatusFile::new(dir.path().join("no-existe.json"))
            .read()
            .is_none()
    );
}
#[test]
fn test_reading_a_half_written_file_is_none_not_a_crash() {
    let dir = TempDir::new();
    let file = archivo(&dir);
    std::fs::write(file.path(), "{\"running\": tru").unwrap();
    assert!(file.read().is_none());
}
#[test]
fn test_writing_leaves_no_temporary_files() {
    let dir = TempDir::new();
    let file = archivo(&dir);
    for i in 0..3 {
        assert!(file.write(&json!({"frames":i})));
    }
    let names: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|p| p.unwrap().file_name())
        .collect();
    assert_eq!(names, [file.path().file_name().unwrap()]);
}
#[test]
fn test_a_write_that_fails_does_not_propagate() {
    let dir = TempDir::new();
    let file = StatusFile::new(dir.path().join("sub/no/existe/e.json"));
    assert!(!file.write(&json!({"frames":1})));
    assert!(file.read().is_none());
}
#[test]
fn test_a_fresh_state_is_reported_as_alive() {
    let (text, _) = publicado(
        json!({"running":true,"frames":30,"panel":"ok","profile":"Apex"}),
        1003.0,
        true,
    );
    assert!(text.contains("3 s ago"));
    assert!(text.contains("Apex"));
    assert!(!text.contains("colgado"));
}
#[test]
fn test_a_stale_state_says_the_process_may_be_stuck() {
    let (text, _) = publicado(
        json!({"running":true,"frames":30,"panel":"ok"}),
        1090.0,
        true,
    );
    assert!(text.contains("90 s ago"));
    assert!(text.contains("stuck"));
}
#[test]
fn test_a_dead_process_is_reported_as_dead() {
    assert!(
        publicado(json!({"running":true,"frames":30}), 1000.0, false)
            .0
            .contains("NO LONGER EXISTS")
    );
}
#[test]
fn test_describe_without_a_file_says_it_is_not_running() {
    assert!(
        describe(&Value::Null, 0.0, false)
            .0
            .contains("is not running")
    );
}
#[test]
fn test_problems_are_listed() {
    let (text, _) = publicado(
        json!({"running":true,"frames":1,"problems":["no data: cpu.fan","profile rejected"]}),
        1000.0,
        true,
    );
    assert!(text.contains("cpu.fan"));
    assert!(text.contains("profile rejected"));
}
#[test]
fn test_reconnections_are_reported_because_the_panel_restarts_on_each_one() {
    assert!(
        publicado(
            json!({"running":true,"frames":300,"panel":"ok","reconnects":4}),
            1000.0,
            true
        )
        .0
        .contains("4 reconnection")
    );
}
#[test]
fn test_no_reconnections_says_nothing_at_all() {
    for state in [
        json!({"running":true,"frames":300,"panel":"ok","reconnects":0}),
        json!({"running":true,"frames":300,"panel":"ok"}),
    ] {
        assert!(!publicado(state, 1000.0, true).0.contains("reconnection"));
    }
}
#[test]
fn test_a_paused_panel_is_not_reported_as_drawing() {
    let (text, _) = publicado(
        json!({"running":false,"paused":true,"frames":5}),
        1000.0,
        true,
    );
    assert!(text.contains("PAUSED"));
    assert!(!text.contains("STOPPED"));
}

// no aplica: test_the_app_publishes_its_state_while_it_runs; necesita PanelApp de Task 11.
// no aplica: test_stopping_publishes_the_final_state; necesita PanelApp de Task 11.
// no aplica: test_the_app_without_a_status_path_writes_nothing; necesita PanelApp de Task 11.
// no aplica: test_pausing_publishes_that_it_is_paused_not_that_it_stopped; necesita PanelApp de Task 11.
// no aplica: test_the_published_state_carries_the_problems; necesita PanelApp de Task 11.
// no aplica: test_the_cli_reports_a_running_panel_with_code_zero; necesita cli::main de Task 11.
// no aplica: test_the_cli_returns_one_when_the_panel_is_not_running; necesita cli::main de Task 11.
// no aplica: test_a_status_file_that_cannot_be_written_is_reported_once; el aviso único pertenece a PanelApp, Task 11.

#[test]
fn test_the_fps_is_shown_without_a_pointless_decimal() {
    let (text, _) = publicado(
        json!({"running":true,"profile":"Apex","frames":9,"fps":30.0}),
        1000.0,
        true,
    );
    assert!(text.contains("30 fps"));
    assert!(!text.contains("30.0"));
}
#[test]
fn test_a_fractional_fps_keeps_its_decimal() {
    assert!(
        publicado(json!({"running":true,"frames":1,"fps":0.5}), 1000.0, true)
            .0
            .contains("0.5 fps")
    );
}

#[test]
fn estado_lo_lee_python() {
    let expected: Value =
        serde_json::from_str(include_str!("fixtures/estado-python.json")).unwrap();
    let dir = TempDir::new();
    let file = StatusFile::with_clock(dir.path().join("estado.json"), || 1000.0);
    let mut state = expected.clone();
    state.as_object_mut().unwrap().remove("ts");
    state.as_object_mut().unwrap().remove("pid");
    assert!(file.write(&state));
    let mut got = file.read().unwrap();
    let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    assert_eq!(keys(&got), keys(&expected));
    got["pid"] = expected["pid"].clone();
    assert_eq!(got, expected);
    let bytes = std::fs::read(file.path()).unwrap();
    assert!(std::str::from_utf8(&bytes).unwrap().contains("Conexión"));
}
#[test]
fn codigos_de_salida_siguen_running_incluso_con_estado_viejo_o_proceso_muerto() {
    for (state, alive, code) in [
        (Value::Null, false, 1),
        (json!({}), true, 1),
        (json!({"running":false,"paused":true}), true, 1),
        (json!({"running":true}), false, 0),
    ] {
        assert_eq!(describe(&state, 1090.0, alive).1, code);
    }
}
#[test]
fn edad_futura_y_umbral_de_vejez() {
    let state = json!({"running":true,"ts":1000.0});
    assert!(describe(&state, 999.0, true).0.contains("0 s ago"));
    assert!(!describe(&state, 1030.0, true).0.contains("stuck"));
    assert!(describe(&state, 1030.1, true).0.contains("stuck"));
    assert!(
        !describe(&json!({"running":false,"ts":1000.0}), 2000.0, true)
            .0
            .contains("stuck")
    );
}
#[test]
fn fps_rechaza_booleanos_y_usa_seis_cifras_significativas() {
    for (fps, expected) in [
        (json!(true), "?"),
        (Value::Null, "?"),
        (json!(1.23456789), "1.23457"),
        (json!(0.00001), "1e-05"),
        (json!(1000000.0), "1e+06"),
        (json!(999999.9), "1e+06"),
    ] {
        assert!(
            describe(&json!({"fps":fps}), 1000.0, true)
                .0
                .contains(&format!("{expected} fps"))
        );
    }
}
#[test]
fn un_reemplazo_fallido_borra_el_temporal_y_preserva_el_destino() {
    let dir = TempDir::new();
    let path = dir.path().join("estado.json");
    std::fs::create_dir(&path).unwrap();
    assert!(!StatusFile::new(&path).write(&json!({"frames":1})));
    assert!(path.is_dir());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}
#[test]
fn write_no_modifica_la_entrada_y_pisa_ts_y_pid() {
    let dir = TempDir::new();
    let file = archivo(&dir);
    let state = json!({"ts":-1,"pid":-1,"extra":"ñ"});
    assert!(file.write(&state));
    assert_eq!(state["ts"], -1);
    let got = file.read().unwrap();
    assert_eq!(got["ts"], 1000.0);
    assert_eq!(got["pid"], std::process::id());
    assert_eq!(got["extra"], "ñ");
}
#[test]
fn descripcion_completa_coincide_con_python() {
    let cases: Vec<(Value, f64, bool, String, i32)> =
        serde_json::from_str(include_str!("fixtures/status-python.json")).unwrap();
    for (state, now, alive, expected, code) in cases {
        assert_eq!(
            describe(&state, now, alive),
            (expected, code),
            "{state} {now} {alive}"
        );
    }
}
#[test]
fn escrituras_concurrentes_publican_json_completo() {
    let dir = TempDir::new();
    let file = std::sync::Arc::new(archivo(&dir));
    assert!(file.write(&json!({"frames":0})));
    let (completed, done) = std::sync::mpsc::channel();
    for writer in 0..2 {
        let file = file.clone();
        let completed = completed.clone();
        std::thread::spawn(move || {
            for frame in 1..=50 {
                if !file.write(&json!({"frames":frame,"writer":writer})) {
                    completed.send(false).unwrap();
                    return;
                }
            }
            completed.send(true).unwrap();
        });
    }
    for _ in 0..100 {
        let state = file
            .read()
            .expect("un reemplazo atómico nunca deja JSON parcial");
        assert!(state["frames"].is_number());
    }
    for _ in 0..2 {
        assert!(
            done.recv_timeout(std::time::Duration::from_secs(5))
                .unwrap()
        );
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}
