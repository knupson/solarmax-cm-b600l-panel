use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

use vmaxpanel::metrics::{MetricSpec, Sample, Value};
use vmaxpanel::providers::{Provider, Registry};

struct Fake {
    id: String,
    served: Vec<String>,
    values: Sample,
    ok: bool,
    reason: Option<String>,
    closed: Arc<AtomicBool>,
}

impl Fake {
    fn new(id: &str, served: &[&str]) -> Self {
        let values = served
            .iter()
            .map(|&m| (m.to_string(), Value::Num(1.0)))
            .collect();
        Self {
            id: id.to_string(),
            served: served.iter().map(|&s| s.to_string()).collect(),
            values,
            ok: true,
            reason: None,
            closed: Arc::new(AtomicBool::new(false)),
        }
    }

    fn with_values(mut self, values: &[(&str, Value)]) -> Self {
        self.values = values
            .iter()
            .map(|(k, v)| ((*k).to_string(), v.clone()))
            .collect();
        self
    }

    fn with_probe(mut self, ok: bool, reason: Option<&str>) -> Self {
        self.ok = ok;
        self.reason = reason.map(str::to_owned);
        self
    }
}

impl Provider for Fake {
    fn name(&self) -> &str {
        &self.id
    }

    fn unavailable_reason(&self) -> Option<&str> {
        self.reason.as_deref()
    }

    fn probe(&mut self) -> bool {
        self.ok
    }

    fn metrics(&self) -> Vec<String> {
        self.served.clone()
    }

    fn read(&mut self) -> Sample {
        self.values.clone()
    }

    fn close(&mut self) {
        self.closed.store(true, Ordering::SeqCst);
    }
}

struct TwoWayProvider {
    id: String,
    served: Vec<String>,
    sample: Sample,
    fail: Arc<AtomicBool>,
}

impl TwoWayProvider {
    fn new(id: &str, served: &[&str], sample: &[(&str, Value)], fail: Arc<AtomicBool>) -> Self {
        Self {
            id: id.to_string(),
            served: served.iter().map(|&s| s.to_string()).collect(),
            sample: sample
                .iter()
                .map(|(k, v)| ((*k).to_string(), v.clone()))
                .collect(),
            fail,
        }
    }
}

impl Provider for TwoWayProvider {
    fn name(&self) -> &str {
        &self.id
    }

    fn probe(&mut self) -> bool {
        true
    }

    fn metrics(&self) -> Vec<String> {
        self.served.clone()
    }

    fn read(&mut self) -> Sample {
        if self.fail.load(Ordering::SeqCst) {
            panic!("{} caido", self.id);
        }
        self.sample.clone()
    }
}

struct TryReadErrProvider {
    id: String,
    served: Vec<String>,
    sample: Sample,
    fail: Arc<AtomicBool>,
}

impl TryReadErrProvider {
    fn new(id: &str, served: &[&str], sample: &[(&str, Value)], fail: Arc<AtomicBool>) -> Self {
        Self {
            id: id.to_string(),
            served: served.iter().map(|&s| s.to_string()).collect(),
            sample: sample
                .iter()
                .map(|(k, v)| ((*k).to_string(), v.clone()))
                .collect(),
            fail,
        }
    }
}

impl Provider for TryReadErrProvider {
    fn name(&self) -> &str {
        &self.id
    }

    fn probe(&mut self) -> bool {
        true
    }

    fn metrics(&self) -> Vec<String> {
        self.served.clone()
    }

    fn read(&mut self) -> Sample {
        self.sample.clone()
    }

    fn try_read(&mut self) -> Result<Sample, String> {
        if self.fail.load(Ordering::SeqCst) {
            Err(format!("{} fallo con error", self.id))
        } else {
            Ok(self.sample.clone())
        }
    }
}


#[test]
fn test_unprobed_provider_serves_nothing() {
    let mut r = Registry::new(vec![Box::new(
        Fake::new("gsa1", &["cpu.temp"]).with_probe(false, Some("requiere placa Gigabyte")),
    )]);
    assert!(r.resolution().is_empty());
    assert_eq!(r.unavailable()["cpu.temp"], "requiere placa Gigabyte");
    assert_eq!(r.read().get("cpu.temp"), None);
}

#[test]
fn test_priority_prefers_more_specific_provider() {
    let mut r = Registry::new(vec![
        Box::new(Fake::new("lhm", &["cpu.temp"]).with_values(&[("cpu.temp", Value::Num(50.0))])),
        Box::new(Fake::new("gsa1", &["cpu.temp"]).with_values(&[("cpu.temp", Value::Num(42.0))])),
    ]);
    assert_eq!(r.resolution()["cpu.temp"], "gsa1");
    assert_eq!(r.read()["cpu.temp"], Value::Num(42.0));
}

#[test]
fn test_priority_is_independent_of_construction_order() {
    let a = Registry::new(vec![
        Box::new(Fake::new("gsa1", &["cpu.temp"])),
        Box::new(Fake::new("lhm", &["cpu.temp"])),
    ]);
    let b = Registry::new(vec![
        Box::new(Fake::new("lhm", &["cpu.temp"])),
        Box::new(Fake::new("gsa1", &["cpu.temp"])),
    ]);
    assert_eq!(a.resolution(), b.resolution());
}

#[test]
fn test_metric_nobody_serves_is_unavailable_with_reason() {
    let mut r = Registry::new(vec![Box::new(Fake::new("psutil", &["cpu.load"]))]);
    let sample = r.read();
    assert_eq!(sample["cpu.load"], Value::Num(1.0));
    assert!(!r.resolution().contains_key("cpu.power"));
    assert_eq!(sample.get("cpu.power"), None);
}

#[test]
fn test_none_value_is_not_unavailable() {
    // Un provider disponible que no incluye el valor en esta muestra (None en Python)
    // mantiene la resolución activa y no marca la métrica como unavailable.
    let mut r = Registry::new(vec![Box::new(
        Fake::new("gsa1", &["cpu.temp"]).with_values(&[]),
    )]);
    let sample = r.read();
    assert_eq!(sample.get("cpu.temp"), None);
    assert_eq!(r.resolution().get("cpu.temp").map(String::as_str), Some("gsa1"));
    assert!(!r.unavailable().contains_key("cpu.temp"));
}

#[test]
fn test_provider_exception_degrades_without_killing_read() {
    struct Boom;
    impl Provider for Boom {
        fn name(&self) -> &str {
            "gsa1"
        }
        fn probe(&mut self) -> bool {
            true
        }
        fn metrics(&self) -> Vec<String> {
            vec!["cpu.temp".into()]
        }
        fn read(&mut self) -> Sample {
            panic!("wmi murio");
        }
    }

    let mut r = Registry::new(vec![
        Box::new(Boom),
        Box::new(Fake::new("psutil", &["cpu.load"])),
    ]);
    let sample = r.read();
    assert_eq!(sample.get("cpu.temp"), None);
    assert_eq!(sample["cpu.load"], Value::Num(1.0));
    assert!(r.unavailable()["cpu.temp"].contains("wmi murio"));
}

#[test]
fn test_provider_recovers_after_degrading() {
    struct Flaky {
        calls: AtomicUsize,
    }
    impl Provider for Flaky {
        fn name(&self) -> &str {
            "gsa1"
        }
        fn probe(&mut self) -> bool {
            true
        }
        fn metrics(&self) -> Vec<String> {
            vec!["cpu.temp".into()]
        }
        fn read(&mut self) -> Sample {
            if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                panic!("wmi murio");
            }
            Sample::from([("cpu.temp".into(), Value::Num(42.0))])
        }
    }

    let mut r = Registry::new(vec![Box::new(Flaky {
        calls: AtomicUsize::new(0),
    })]);

    let first = r.read();
    assert_eq!(first.get("cpu.temp"), None);
    assert!(!r.resolution().contains_key("cpu.temp"));
    assert!(r.unavailable()["cpu.temp"].contains("wmi murio"));

    let second = r.read();
    assert_eq!(r.resolution()["cpu.temp"], "gsa1");
    assert!(!r.unavailable().contains_key("cpu.temp"));
    assert_eq!(second["cpu.temp"], Value::Num(42.0));
}

#[test]
fn test_unknown_metric_id_is_rejected_at_construction() {
    let err = Registry::try_new(vec![Box::new(Fake::new("psutil", &["cpu.powr"]))] )
        .err()
        .expect("debe rechazar métrica desconocida");
    assert!(err.contains("cpu.powr"), "{err}");

    let panicked = std::panic::catch_unwind(|| {
        Registry::new(vec![Box::new(Fake::new("psutil", &["cpu.powr"]))]);
    });
    assert!(panicked.is_err());
}

#[test]
fn test_close_closes_every_provider() {
    let f = Fake::new("psutil", &["cpu.load"]);
    let closed = f.closed.clone();
    let mut r = Registry::new(vec![Box::new(f)]);
    r.close();
    assert!(closed.load(Ordering::SeqCst));
}

#[test]
fn test_a_failing_owner_falls_back_to_a_lower_priority_provider() {
    let pdh_fail = Arc::new(AtomicBool::new(false));
    let pdh = TwoWayProvider::new(
        "pdh",
        &["cpu.clock"],
        &[("cpu.clock", Value::Num(4080.0))],
        pdh_fail.clone(),
    );
    let psu = TwoWayProvider::new(
        "psutil",
        &["cpu.clock"],
        &[("cpu.clock", Value::Num(3200.0))],
        Arc::new(AtomicBool::new(false)),
    );
    let mut r = Registry::new(vec![Box::new(pdh), Box::new(psu)]);
    assert_eq!(r.read()["cpu.clock"], Value::Num(4080.0));
    assert_eq!(r.resolution()["cpu.clock"], "pdh");

    pdh_fail.store(true, Ordering::SeqCst);
    let sample = r.read();
    assert_eq!(
        sample["cpu.clock"],
        Value::Num(3200.0),
        "no hizo failover a psutil"
    );
    assert_eq!(r.resolution()["cpu.clock"], "psutil");
    assert!(!r.unavailable().contains_key("cpu.clock"));
}

#[test]
fn test_a_failing_owner_via_try_read_err_falls_back_to_a_lower_priority_provider() {
    let pdh_fail = Arc::new(AtomicBool::new(false));
    let pdh = TryReadErrProvider::new(
        "pdh",
        &["cpu.clock"],
        &[("cpu.clock", Value::Num(4080.0))],
        pdh_fail.clone(),
    );
    let psu = TryReadErrProvider::new(
        "psutil",
        &["cpu.clock"],
        &[("cpu.clock", Value::Num(3200.0))],
        Arc::new(AtomicBool::new(false)),
    );
    let mut r = Registry::new(vec![Box::new(pdh), Box::new(psu)]);
    assert_eq!(r.read()["cpu.clock"], Value::Num(4080.0));
    assert_eq!(r.resolution()["cpu.clock"], "pdh");

    pdh_fail.store(true, Ordering::SeqCst);
    let sample = r.read();
    assert_eq!(
        sample["cpu.clock"],
        Value::Num(3200.0),
        "no hizo failover a psutil ante Err en try_read"
    );
    assert_eq!(r.resolution()["cpu.clock"], "psutil");
    assert!(!r.unavailable().contains_key("cpu.clock"));
}

#[test]
fn test_try_read_err_with_no_surviving_provider_is_unavailable_with_error_message() {
    let only_fail = Arc::new(AtomicBool::new(false));
    let only = TryReadErrProvider::new(
        "pdh",
        &["cpu.clock"],
        &[("cpu.clock", Value::Num(4080.0))],
        only_fail.clone(),
    );
    let mut r = Registry::new(vec![Box::new(only)]);
    assert_eq!(r.read()["cpu.clock"], Value::Num(4080.0));

    only_fail.store(true, Ordering::SeqCst);
    assert_eq!(r.read().get("cpu.clock"), None);
    assert!(r.unavailable()["cpu.clock"].contains("pdh fallo con error"));
}


#[test]
fn test_the_owner_takes_the_metric_back_when_it_recovers() {
    let pdh_fail = Arc::new(AtomicBool::new(true));
    let pdh = TwoWayProvider::new(
        "pdh",
        &["cpu.clock"],
        &[("cpu.clock", Value::Num(4080.0))],
        pdh_fail.clone(),
    );
    let psu = TwoWayProvider::new(
        "psutil",
        &["cpu.clock"],
        &[("cpu.clock", Value::Num(3200.0))],
        Arc::new(AtomicBool::new(false)),
    );
    let mut r = Registry::new(vec![Box::new(pdh), Box::new(psu)]);
    assert_eq!(r.read()["cpu.clock"], Value::Num(3200.0));

    pdh_fail.store(false, Ordering::SeqCst);
    assert_eq!(r.read()["cpu.clock"], Value::Num(4080.0));
    assert_eq!(r.resolution()["cpu.clock"], "pdh");
}

#[test]
fn test_a_metric_with_no_surviving_provider_is_unavailable_with_the_reason() {
    let only_fail = Arc::new(AtomicBool::new(false));
    let only = TwoWayProvider::new(
        "pdh",
        &["cpu.clock"],
        &[("cpu.clock", Value::Num(4080.0))],
        only_fail.clone(),
    );
    let mut r = Registry::new(vec![Box::new(only)]);
    assert_eq!(r.read()["cpu.clock"], Value::Num(4080.0));

    only_fail.store(true, Ordering::SeqCst);
    assert_eq!(r.read().get("cpu.clock"), None);
    assert!(r.unavailable()["cpu.clock"].contains("pdh"));
}

#[test]
fn test_the_registry_aggregates_catalog_and_groups() {
    struct ConCatalogo {
        ok: bool,
        reason: Option<String>,
    }
    impl Provider for ConCatalogo {
        fn name(&self) -> &str {
            "wmi"
        }
        fn unavailable_reason(&self) -> Option<&str> {
            self.reason.as_deref()
        }
        fn probe(&mut self) -> bool {
            if !self.ok {
                self.reason = Some("no anda".into());
                return false;
            }
            true
        }
        fn metrics(&self) -> Vec<String> {
            vec!["vol.D.free".into()]
        }
        fn read(&mut self) -> Sample {
            Sample::from([("vol.D.free".into(), Value::Num(453.6))])
        }
        fn catalog(&self) -> BTreeMap<String, MetricSpec> {
            BTreeMap::from([(
                "vol.D.free".into(),
                MetricSpec {
                    id: Cow::Borrowed("vol.D.free"),
                    label: Cow::Borrowed("D: (JUEGOS) — libre"),
                    unit: Cow::Borrowed("GiB"),
                    kind: Cow::Borrowed("number"),
                    min: Some(0.0),
                    max: None,
                },
            )])
        }
        fn groups(&self) -> BTreeMap<String, String> {
            BTreeMap::from([("vol.D.free".into(), "Disk D: (JUEGOS)".into())])
        }
    }

    let r = Registry::new(vec![Box::new(ConCatalogo {
        ok: true,
        reason: None,
    })]);
    assert_eq!(r.catalog()["vol.D.free"].label, "D: (JUEGOS) — libre");
    assert_eq!(r.groups()["vol.D.free"], "Disk D: (JUEGOS)");

    let r2 = Registry::new(vec![Box::new(ConCatalogo {
        ok: false,
        reason: None,
    })]);
    assert!(!r2.catalog().contains_key("vol.D.free"));
}

#[test]
fn test_the_catalog_falls_back_to_the_generic_label() {
    let r = Registry::new(vec![Box::new(TwoWayProvider::new(
        "pdh",
        &["cpu.clock"],
        &[("cpu.clock", Value::Num(4080.0))],
        Arc::new(AtomicBool::new(false)),
    ))]);
    assert_eq!(r.catalog()["cpu.clock"].label, "CPU clock");
    assert_eq!(r.groups().get("cpu.clock").map(String::as_str), Some("CPU"));
}

#[test]
fn test_the_unavailable_reason_is_the_providers_own_words() {
    struct Caido {
        reason: Option<String>,
    }
    impl Provider for Caido {
        fn name(&self) -> &str {
            "gsa1"
        }
        fn unavailable_reason(&self) -> Option<&str> {
            self.reason.as_deref()
        }
        fn probe(&mut self) -> bool {
            self.reason = Some("needs a Gigabyte board with GSA1".into());
            false
        }
        fn metrics(&self) -> Vec<String> {
            vec!["cpu.temp".into()]
        }
        fn read(&mut self) -> Sample {
            Sample::new()
        }
    }

    let mut r = Registry::new(vec![Box::new(Caido { reason: None })]);
    assert_eq!(r.read().get("cpu.temp"), None);
    assert_eq!(
        r.unavailable()["cpu.temp"],
        "needs a Gigabyte board with GSA1"
    );
}

#[test]
fn test_a_provider_that_serves_a_metric_keeps_it_out_of_the_unavailable_list() {
    let mut r = Registry::new(vec![Box::new(Fake::new("psutil", &["cpu.load"]))]);
    r.read();
    assert!(!r.unavailable().contains_key("cpu.load"));
    assert!(!r.unavailable().contains_key("gpu.temp"));
}

#[test]
fn test_the_reason_of_a_failing_provider_wins_over_the_generic_one() {
    let p = Fake::new("gsa1", &["cpu.vcore"])
        .with_probe(false, Some("WinRing0 is on the Windows blocklist"));
    let mut r = Registry::new(vec![Box::new(p)]);
    r.read();
    assert_eq!(
        r.unavailable()["cpu.vcore"],
        "WinRing0 is on the Windows blocklist"
    );
}

#[test]
fn probe_que_falla_con_panic_no_aborta_el_arranque() {
    struct ProbeBoom;
    impl Provider for ProbeBoom {
        fn name(&self) -> &str {
            "gsa1"
        }
        fn probe(&mut self) -> bool {
            panic!("acceso denegado");
        }
        fn metrics(&self) -> Vec<String> {
            vec!["cpu.temp".into()]
        }
        fn read(&mut self) -> Sample {
            Sample::new()
        }
    }

    let mut r = Registry::new(vec![
        Box::new(ProbeBoom),
        Box::new(Fake::new("psutil", &["cpu.load"])),
    ]);
    assert_eq!(r.read()["cpu.load"], Value::Num(1.0));
    assert!(r.unavailable()["cpu.temp"].contains("detection failed: acceso denegado"));
}

#[test]
fn catalogo_grupos_y_close_toleran_fallos_y_cierran_no_disponibles() {
    struct Roto {
        closed: Arc<AtomicBool>,
    }
    impl Provider for Roto {
        fn name(&self) -> &str {
            "pdh"
        }
        fn probe(&mut self) -> bool {
            true
        }
        fn metrics(&self) -> Vec<String> {
            vec!["cpu.clock".into()]
        }
        fn read(&mut self) -> Sample {
            Sample::from([("cpu.clock".into(), Value::Num(4000.0))])
        }
        fn catalog(&self) -> BTreeMap<String, MetricSpec> {
            panic!("catalogo roto");
        }
        fn groups(&self) -> BTreeMap<String, String> {
            panic!("grupos rotos");
        }
        fn close(&mut self) {
            self.closed.store(true, Ordering::SeqCst);
            panic!("close roto");
        }
    }

    let closed_roto = Arc::new(AtomicBool::new(false));
    let caido = Fake::new("gsa1", &["cpu.temp"]).with_probe(false, Some("sin gsa1"));
    let closed_caido = caido.closed.clone();

    let mut r = Registry::new(vec![
        Box::new(Roto {
            closed: closed_roto.clone(),
        }),
        Box::new(caido),
    ]);
    assert_eq!(r.catalog()["cpu.clock"].label, "CPU clock");
    assert_eq!(r.groups()["cpu.clock"], "CPU");
    r.close();
    assert!(closed_roto.load(Ordering::SeqCst));
    assert!(closed_caido.load(Ordering::SeqCst));
}

#[test]
fn los_motivos_salen_en_orden_de_prioridad_de_provider() {
    // psutil se pasa primero, pero gsa1 manda: Python ordena por prioridad, no alfabético.
    let mut r = Registry::new(vec![
        Box::new(Fake::new("psutil", &["cpu.load"]).with_probe(false, Some("sin psutil"))),
        Box::new(Fake::new("gsa1", &["cpu.vcore", "cpu.temp"]).with_probe(false, Some("sin gsa1"))),
    ]);
    r.read();
    let claves: Vec<String> = r.unavailable().keys().cloned().collect();
    assert_eq!(claves, ["cpu.vcore", "cpu.temp", "cpu.load"]);
}
