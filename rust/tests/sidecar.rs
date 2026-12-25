use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value as JsonValue, json};
use vmaxpanel::metrics::{Value, is_metric};
use vmaxpanel::providers::{
    CpuLhmProvider, FakeProc, Gsa1Provider, LhmProvider, MoboProvider, MsrProvider, PdhProvider,
    Provider, Registry, SidecarClient, SidecarProcess, SmbiosProvider, VirtualClock,
};

fn sample_base() -> JsonValue {
    json!({
        "gsa1": {"cpu.temp": 42.0, "cpu.vrm_temp": 38.0, "cpu.vcore": 1.05},
        "pdh": {"cpu.clock": 4080, "cpu.name": "12th Gen Intel Core i5-12400F"},
        "lhm": {
            "gpu.name": "AMD Radeon RX 6800 XT",
            "gpu.load": 12.0,
            "gpu.temp": 51.0,
            "disk.temp.0": 34.0,
            "disk.temp.1": 40.0
        },
        "caps": {"gsa1": true, "pdh": true, "lhm": true}
    })
}

fn muestra_cpu() -> JsonValue {
    json!({
        "cpu.power": 11.4,
        "core.1.temp": 34.0,
        "core.1.clock": 4393,
        "core.1.load": 19.6,
        "core.2.temp": 37.0,
        "core.2.clock": 4193,
        "core.2.load": 8.0
    })
}

fn muestra_mobo() -> JsonValue {
    json!({
        "mb.temp.0": 29.0,
        "mb.temp.1": 34.0,
        "fan.1.rpm": 868,
        "fan.2.rpm": 0,
        "cpu.fan": 868
    })
}

fn client_for(sample: JsonValue, caps_override: Option<JsonValue>) -> (SidecarClient, FakeProc) {
    let mut payload = sample;
    if let Some(caps) = caps_override {
        payload["caps"] = caps;
    }
    let proc = FakeProc::new([
        "starting the sidecar".to_string(),
        serde_json::to_string(&payload).unwrap(),
    ]);
    let proc_for_spawn = proc.clone();
    let c = SidecarClient::with_spawn("ignored.ps1", move || {
        Arc::new(proc_for_spawn.clone()) as Arc<dyn SidecarProcess>
    })
    .start();
    assert!(c.wait_ready(2.0));
    (c, proc)
}

fn cliente_completo() -> SidecarClient {
    let mut s = sample_base();
    s["cpulhm"] = muestra_cpu();
    s["mobo"] = muestra_mobo();
    s["caps"] = json!({"gsa1": true, "pdh": true, "lhm": true, "cpulhm": true, "mobo": true});
    client_for(s, None).0
}

fn cliente_placa(placa: &str, nombres: &[&str]) -> SidecarClient {
    let mut mobo = muestra_mobo();
    for (i, n) in nombres.iter().enumerate() {
        mobo[format!("mb.temp.name.{i}")] = json!(n);
    }
    let mut s = sample_base();
    s["mobo"] = mobo;
    s["smbios"] = json!({"mb.name": placa, "mem.speed": 5600});
    s["caps"] = json!({
        "gsa1": true,
        "pdh": true,
        "lhm": true,
        "cpulhm": true,
        "mobo": true,
        "smbios": true
    });
    client_for(s, None).0
}

fn set_of<I, S>(items: I) -> BTreeSet<String>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    items.into_iter().map(Into::into).collect()
}

#[test]
fn test_client_ignores_non_json_lines_and_parses_the_sample() {
    let (c, _) = client_for(sample_base(), None);
    assert_eq!(c.namespace("gsa1")["cpu.temp"], 42.0);
    assert_eq!(
        c.caps(),
        BTreeMap::from([
            ("gsa1".into(), true),
            ("pdh".into(), true),
            ("lhm".into(), true),
        ])
    );
}

#[test]
fn test_namespace_missing_returns_empty_dict() {
    let (c, _) = client_for(json!({"caps": {"gsa1": false}}), None);
    assert_eq!(c.namespace("lhm"), json!({}));
}

#[test]
fn test_close_terminates_the_process() {
    let (c, proc) = client_for(sample_base(), None);
    c.close();
    assert!(proc.terminated());
}

#[test]
fn test_providers_serve_their_own_namespace_only() {
    let (c, _) = client_for(sample_base(), None);
    assert_eq!(
        set_of(Gsa1Provider::new(&c).metrics()),
        set_of(["cpu.temp", "cpu.vrm_temp", "cpu.vcore"])
    );
    assert_eq!(
        set_of(PdhProvider::new(&c).metrics()),
        set_of(["cpu.clock", "cpu.name", "cpu.name_short"])
    );
    let lhm = set_of(LhmProvider::new(&c).metrics());
    assert!(set_of(["gpu.load", "gpu.temp", "disk.temp.0", "disk.temp.1"]).is_subset(&lhm));
    assert!(!lhm.contains("cpu.temp"));
}

#[test]
fn test_lhm_disk_metrics_are_discovered_from_the_sample() {
    let (c, _) = client_for(sample_base(), None);
    assert_eq!(
        LhmProvider::new(&c).read()["disk.temp.1"],
        Value::Num(40.0)
    );
}

#[test]
fn test_probe_follows_caps() {
    let (c, _) = client_for(
        sample_base(),
        Some(json!({"gsa1": false, "pdh": true, "lhm": true})),
    );
    let mut gsa = Gsa1Provider::new(&c);
    assert!(!gsa.probe());
    assert!(gsa.unavailable_reason().unwrap().contains("Gigabyte"));
    assert!(PdhProvider::new(&c).probe());
}

#[test]
fn test_msr_provider_is_unavailable_with_a_real_reason() {
    let mut m = MsrProvider::new();
    assert_eq!(m.id(), "msr");
    assert!(!m.probe());
    assert!(
        m.unavailable_reason()
            .unwrap()
            .contains("LibreHardwareMonitor")
    );
    assert_eq!(set_of(m.metrics()), set_of(["cpu.power", "cpu.fan"]));
}

#[test]
fn test_registry_over_sidecar_marks_unserved_metrics_unavailable() {
    let (c, _) = client_for(
        sample_base(),
        Some(json!({"gsa1": false, "pdh": true, "lhm": true})),
    );
    let mut r = Registry::new(vec![
        Box::new(Gsa1Provider::new(&c)),
        Box::new(PdhProvider::new(&c)),
        Box::new(LhmProvider::new(&c)),
        Box::new(MsrProvider::new()),
    ]);
    let sample = r.read();
    assert_eq!(sample.get("cpu.temp"), None);
    assert_eq!(sample.get("cpu.power"), None);
    assert_eq!(sample["cpu.clock"], Value::Num(4080.0));
    assert!(r.unavailable()["cpu.temp"].contains("Gigabyte"));
    assert!(r.unavailable()["cpu.power"].contains("LibreHardwareMonitor"));
}

#[test]
fn test_stale_client_reports_not_fresh() {
    let (c, _) = client_for(sample_base(), None);
    assert!(c.fresh());
    c.set_time(1e12);
    assert!(!c.fresh());
}

#[test]
fn test_a_stale_sidecar_stops_serving_instead_of_freezing_values() {
    let (c, _) = client_for(sample_base(), None);
    let mut r = Registry::new(vec![
        Box::new(Gsa1Provider::new(&c)),
        Box::new(PdhProvider::new(&c)),
        Box::new(LhmProvider::new(&c)),
    ]);
    assert_eq!(r.read()["cpu.temp"], Value::Num(42.0));

    c.set_time(1e12);
    let sample = r.read();
    assert_eq!(sample.get("cpu.temp"), None);
    assert_eq!(sample.get("gpu.load"), None);
    assert!(r.unavailable().contains_key("cpu.temp"));
    assert!(r.unavailable().contains_key("gpu.load"));
    assert!(r.unavailable()["cpu.temp"].contains("sidecar"));
}

#[test]
fn test_a_capability_lost_mid_run_stops_serving_and_recovers() {
    let (c, _) = client_for(sample_base(), None);
    let mut r = Registry::new(vec![
        Box::new(Gsa1Provider::new(&c)),
        Box::new(PdhProvider::new(&c)),
        Box::new(LhmProvider::new(&c)),
    ]);
    assert_eq!(r.read()["cpu.temp"], Value::Num(42.0));

    let mut caps = BTreeMap::from([
        ("gsa1".into(), false),
        ("pdh".into(), true),
        ("lhm".into(), true),
    ]);
    c.set_caps(caps.clone());
    assert_eq!(r.read().get("cpu.temp"), None);
    assert!(r.unavailable()["cpu.temp"].contains("Gigabyte"));

    caps.insert("gsa1".into(), true);
    c.set_caps(caps);
    assert_eq!(r.read()["cpu.temp"], Value::Num(42.0));
    assert!(!r.unavailable().contains_key("cpu.temp"));
}

#[test]
fn test_smbios_provider_serves_the_memory_speed() {
    let mut s = sample_base();
    s["smbios"] = json!({"mem.speed": 5600});
    s["caps"] = json!({"gsa1": true, "pdh": true, "lhm": true, "smbios": true});
    let (c, _) = client_for(s, None);
    let mut p = SmbiosProvider::new(&c);
    assert!(p.metrics().contains(&"mem.speed".to_string()));
    assert!(p.probe());
    assert_eq!(p.read()["mem.speed"], Value::Num(5600.0));
}

#[test]
fn test_smbios_provider_serves_the_motherboard_model() {
    let mut s = sample_base();
    s["smbios"] = json!({"mem.speed": 5600, "mb.name": "B550 AORUS ELITE"});
    s["caps"] = json!({"gsa1": true, "pdh": true, "lhm": true, "smbios": true});
    let (c, _) = client_for(s, None);
    let mut p = SmbiosProvider::new(&c);
    assert!(p.metrics().contains(&"mb.name".to_string()));
    assert_eq!(p.read()["mb.name"], Value::Text("B550 AORUS ELITE".into()));
}

#[test]
fn test_smbios_provider_is_unavailable_without_the_capability() {
    let (c, _) = client_for(sample_base(), None);
    let mut p = SmbiosProvider::new(&c);
    assert!(!p.probe());
    assert!(p.unavailable_reason().is_some_and(|r| !r.is_empty()));
}

#[test]
fn test_close_waits_for_the_process_instead_of_only_signalling_it() {
    let (c, proc) = client_for(sample_base(), None);
    c.close();
    assert!(proc.terminated() && proc.waited());
}

#[test]
fn test_close_during_a_respawn_does_not_leave_a_live_sidecar() {
    let procs: Arc<Mutex<Vec<FakeProc>>> = Arc::new(Mutex::new(Vec::new()));
    let holder: Arc<Mutex<Option<SidecarClient>>> = Arc::new(Mutex::new(None));

    let procs_for_spawn = procs.clone();
    let holder_for_spawn = holder.clone();

    let c = SidecarClient::with_spawn("ignored.ps1", move || {
        let p = FakeProc::new([serde_json::to_string(&sample_base()).unwrap()]);
        let count = {
            let mut list = procs_for_spawn.lock().unwrap();
            list.push(p.clone());
            list.len()
        };
        if count == 1 {
            if let Some(client) = holder_for_spawn.lock().unwrap().clone() {
                client.close();
            }
        }
        Arc::new(p) as Arc<dyn SidecarProcess>
    });
    *holder.lock().unwrap() = Some(c.clone());
    c.start();

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        let list = procs.lock().unwrap();
        if !list.is_empty() && list.iter().all(|p| p.terminated()) {
            break;
        }
        drop(list);
        thread::sleep(Duration::from_millis(20));
    }

    let list = procs.lock().unwrap();
    assert!(!list.is_empty(), "it never spawned");
    let alive = list.iter().filter(|p| !p.terminated()).count();
    assert_eq!(alive, 0, "{alive} sidecar(s) alive with no owner");
}

#[test]
fn test_a_disk_without_a_reading_does_not_shift_the_others() {
    let mut s = sample_base();
    s["lhm"]["disk.temp.0"] = json!(34.0);
    s["lhm"]["disk.temp.1"] = JsonValue::Null;
    s["lhm"]["disk.temp.2"] = json!(41.0);
    let (c, _) = client_for(s, None);
    let mut r = Registry::new(vec![Box::new(LhmProvider::new(&c))]);
    let out = r.read();
    assert_eq!(out["disk.temp.0"], Value::Num(34.0));
    assert_eq!(out.get("disk.temp.1"), None);
    assert!(!r.unavailable().contains_key("disk.temp.1"));
    assert_eq!(out["disk.temp.2"], Value::Num(41.0));
}

#[test]
fn test_the_set_of_disk_ids_does_not_depend_on_which_disks_answered() {
    let mut s = sample_base();
    s["lhm"]["disk.temp.0"] = JsonValue::Null;
    s["lhm"]["disk.temp.1"] = json!(36.0);
    s["lhm"]["disk.temp.2"] = JsonValue::Null;
    let (c, _) = client_for(s, None);
    let metrics = set_of(LhmProvider::new(&c).metrics());
    assert!(set_of(["disk.temp.0", "disk.temp.1", "disk.temp.2"]).is_subset(&metrics));
}

#[test]
fn test_the_disk_name_travels_beside_its_temperature() {
    let mut s = sample_base();
    s["lhm"]["disk.temp.0"] = json!(34.0);
    s["lhm"]["disk.name.0"] = json!("C:");
    s["lhm"]["disk.temp.1"] = json!(40.0);
    s["lhm"]["disk.name.1"] = json!("D:");
    let (c, _) = client_for(s, None);
    let metrics = set_of(LhmProvider::new(&c).metrics());
    assert!(set_of(["disk.name.0", "disk.name.1"]).is_subset(&metrics));

    let mut r = Registry::new(vec![Box::new(LhmProvider::new(&c))]);
    let out = r.read();
    assert_eq!(
        (&out["disk.name.0"], &out["disk.temp.0"]),
        (&Value::Text("C:".into()), &Value::Num(34.0))
    );
    assert_eq!(
        (&out["disk.name.1"], &out["disk.temp.1"]),
        (&Value::Text("D:".into()), &Value::Num(40.0))
    );
}

#[test]
fn test_close_does_not_leave_the_reader_thread_sleeping_out_the_backoff() {
    let procs: Arc<Mutex<Vec<FakeProc>>> = Arc::new(Mutex::new(Vec::new()));
    let procs_for_spawn = procs.clone();

    let c = SidecarClient::with_spawn("ignored.ps1", move || {
        let p = FakeProc::new(Vec::<String>::new());
        procs_for_spawn.lock().unwrap().push(p.clone());
        Arc::new(p) as Arc<dyn SidecarProcess>
    });
    c.set_backoff(&[30.0]);
    c.start();

    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline && procs.lock().unwrap().is_empty() {
        thread::sleep(Duration::from_millis(20));
    }
    assert!(!procs.lock().unwrap().is_empty(), "it never spawned");
    thread::sleep(Duration::from_millis(150));

    let t0 = Instant::now();
    c.close();
    assert!(
        !c.is_thread_alive(),
        "the thread is still sleeping the backoff {:.1}s after close()",
        t0.elapsed().as_secs_f64()
    );
    assert!(t0.elapsed() < Duration::from_secs(2));
}

#[test]
fn test_pdh_provider_derives_the_short_cpu_name() {
    let mut s = sample_base();
    s["pdh"] = json!({"cpu.clock": 4080, "cpu.name": "12th Gen Intel(R) Core(TM) i5-12400F"});
    let (c, _) = client_for(s, None);
    let mut p = PdhProvider::new(&c);
    assert!(p.metrics().contains(&"cpu.name_short".to_string()));
    let muestra = p.read();
    assert_eq!(
        muestra["cpu.name"],
        Value::Text("12th Gen Intel(R) Core(TM) i5-12400F".into())
    );
    assert_eq!(
        muestra["cpu.name_short"],
        Value::Text("Core i5-12400F".into())
    );
}

#[test]
fn test_the_short_name_is_absent_when_there_is_no_name() {
    let mut s = sample_base();
    s["pdh"] = json!({"cpu.clock": 4080});
    let (c, _) = client_for(s, None);
    assert_eq!(PdhProvider::new(&c).read().get("cpu.name_short"), None);
}

#[test]
fn test_cpu_lhm_provider_serves_package_power_and_per_core() {
    let mut p = CpuLhmProvider::new(cliente_completo());
    assert!(p.probe());
    let servidas = set_of(p.metrics());
    assert!(servidas.contains("cpu.power"));
    assert!(set_of(["core.1.temp", "core.1.clock", "core.1.load"]).is_subset(&servidas));
    let m = p.read();
    assert_eq!(m["cpu.power"], Value::Num(11.4));
    assert_eq!(m["core.1.load"], Value::Num(19.6));
}

#[test]
fn test_mobo_provider_serves_fans_and_board_temps() {
    let mut p = MoboProvider::new(cliente_completo());
    let servidas = set_of(p.metrics());
    assert!(set_of(["fan.1.rpm", "fan.2.rpm", "mb.temp.0", "cpu.fan"]).is_subset(&servidas));
    assert_eq!(p.read()["cpu.fan"], Value::Num(868.0));
}

#[test]
fn test_the_board_table_names_the_sensors_lhm_left_generic() {
    let genericos = [
        "Temperature #1",
        "Temperature #2",
        "Temperature #3",
        "Temperature #4",
        "Temperature #5",
        "Temperature #6",
    ];
    let mut p = MoboProvider::new(cliente_placa("B760M D3HP", &genericos));
    let m = p.read();
    assert_eq!(m["mb.temp.name.1"], Value::Text("PCH".into()));
    assert_eq!(m["mb.temp.name.3"], Value::Text("PCIEX16".into()));
    assert!(p.metrics().contains(&"mb.temp.name.3".to_string()));
    assert_eq!(p.catalog()["mb.temp.name.3"].kind, "text");
}

#[test]
fn test_a_name_that_came_from_the_library_is_never_overridden() {
    let nombres = [
        "Chipset",
        "VRM",
        "CPU",
        "Temperature #4",
        "Temperature #5",
        "Temperature #6",
    ];
    let m = MoboProvider::new(cliente_placa("B760M D3HP", &nombres)).read();
    assert_eq!(m["mb.temp.name.0"], Value::Text("Chipset".into()));
    assert_eq!(m["mb.temp.name.1"], Value::Text("VRM".into()));
    assert_eq!(m["mb.temp.name.3"], Value::Text("PCIEX16".into()));
}

#[test]
fn test_an_unknown_board_keeps_the_generic_names() {
    let genericos = [
        "Temperature #1",
        "Temperature #2",
        "Temperature #3",
        "Temperature #4",
        "Temperature #5",
        "Temperature #6",
    ];
    let m = MoboProvider::new(cliente_placa("Some Other B760", &genericos)).read();
    assert_eq!(m["mb.temp.name.0"], Value::Text("Temperature #1".into()));
    assert_eq!(m["mb.temp.name.3"], Value::Text("Temperature #4".into()));
}

#[test]
fn test_every_id_these_providers_serve_is_valid() {
    let c = cliente_completo();
    let providers: Vec<Box<dyn Provider>> = vec![
        Box::new(CpuLhmProvider::new(&c)),
        Box::new(MoboProvider::new(&c)),
    ];
    for p in providers {
        for mid in p.metrics() {
            assert!(is_metric(&mid), "{mid}");
        }
    }
}

#[test]
fn test_their_catalogs_use_friendly_names_and_groups() {
    let c = cliente_completo();
    let cpu = CpuLhmProvider::new(&c);
    let mobo = MoboProvider::new(&c);
    let mut cat = cpu.catalog();
    cat.extend(mobo.catalog());
    let mut grupos = cpu.groups();
    grupos.extend(mobo.groups());

    assert!(cat["core.1.temp"].label.contains('1'));
    assert_eq!(grupos["core.1.temp"], "CPU cores");
    assert_eq!(grupos["fan.1.rpm"], "Fans");
    assert!(cat["cpu.fan"].label.to_uppercase().contains("CPU"));
    assert_eq!(grupos["mb.temp.0"], "Motherboard");
}

#[test]
fn test_a_machine_without_these_sources_reports_why() {
    let (c, _) = client_for(sample_base(), None);
    let mut cpu = CpuLhmProvider::new(&c);
    let mut mobo = MoboProvider::new(&c);
    assert!(!cpu.probe());
    assert!(cpu.unavailable_reason().is_some_and(|r| !r.is_empty()));
    assert!(!mobo.probe());
    assert!(mobo.unavailable_reason().is_some_and(|r| !r.is_empty()));
}

#[test]
fn close_fuerza_si_el_evento_no_alcanza() {
    let clock = VirtualClock::new(1_000.0);
    let proc = FakeProc::ignoring_stop_event(
        [serde_json::to_string(&sample_base()).unwrap()],
        clock.clone(),
    );
    let proc_for_spawn = proc.clone();
    let c = SidecarClient::with_spawn("ignored.ps1", move || {
        Arc::new(proc_for_spawn.clone()) as Arc<dyn SidecarProcess>
    })
    .with_clock(clock.clone())
    .start();

    assert!(c.wait_ready(2.0));
    assert!(!proc.terminated());

    let t0_virtual = clock.now();
    let t0_wall = Instant::now();
    c.close();
    let elapsed_virtual = clock.now() - t0_virtual;
    let elapsed_wall = t0_wall.elapsed().as_secs_f64();

    assert!(
        (3.0..=3.5).contains(&elapsed_virtual),
        "reloj virtual avanzo {elapsed_virtual:.2} s (esperaba 3.0..=3.5 s)"
    );
    assert!(
        elapsed_wall <= 3.5,
        "close() tardo {elapsed_wall:.2} s reales (> 3.5 s)"
    );
    assert!(proc.event_signaled(), "debio intentar el evento primero");
    assert!(proc.terminated(), "debio forzar TerminateProcess tras los 3 s");
    assert!(proc.waited(), "debio cosechar el proceso con wait()");
    assert!(!c.is_thread_alive());
}
