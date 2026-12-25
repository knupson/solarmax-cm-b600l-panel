// Montaje común de los tests de PanelApp y del CLI: puerto y registro falsos, sin
// hardware, sin Programador de tareas y con el ancla en una carpeta temporal.
#![allow(dead_code)]

use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use vmaxpanel::app::{AppConfig, PanelApp};
use vmaxpanel::engine::{Guard as InstanceHold, adquirir_instancia};
use vmaxpanel::metrics::{Sample, Value as Metrica};
use vmaxpanel::paths::Anchor;
use vmaxpanel::providers::{Provider, Registry};
use vmaxpanel::transport::{FakeTransport, PanelLink};

pub struct FakeCpu;

impl Provider for FakeCpu {
    fn name(&self) -> &str {
        "psutil"
    }
    fn probe(&mut self) -> bool {
        true
    }
    fn metrics(&self) -> Vec<String> {
        vec!["cpu.load".into()]
    }
    fn read(&mut self) -> Sample {
        [("cpu.load".into(), Metrica::Num(42.0))].into()
    }
}

pub fn registro() -> Registry {
    Registry::new(vec![Box::new(FakeCpu)])
}

pub fn minimal() -> Value {
    json!({"version":1,"name":"Test","designed_for":{"width":320,"height":1480},
        "panel":{"rotate":180,"brightness":100,"fps":1,"jpeg_quality":82},
        "fonts":{"mono-14":{"family":"Consolas","size":14},"mono-bold-60":{"family":"Consolas","size":60,"bold":true}},
        "background":{"type":"solid","color":"#0F1218"},
        "widgets":[{"id":"hdr","type":"label","text":"CPU","x":24,"y":230,"font":"mono-14","color":"#898781"},
            {"id":"load","type":"text","metric":"cpu.load","x":20,"y":248,"font":"mono-bold-60","color":"#FFFFFF","format":"{:.1f}%","rules":[{"when":"> 85","color":"#FF4444"}]},
            {"id":"bar","type":"bar","metric":"cpu.load","x":24,"y":316,"w":272,"h":16,"radius":5,"fill":"#3987E5","track":"#242834"}]})
}

pub fn profile(dir: &Path, fps: Option<u32>) -> PathBuf {
    let mut raw = minimal();
    if let Some(fps) = fps {
        raw["panel"]["fps"] = fps.into();
    }
    let path = dir.join("vitals.json");
    std::fs::write(&path, raw.to_string()).unwrap();
    path
}

/// Un nombre de mutex propio por llamada: los tests corren en paralelo y no deben
/// verse entre sí ni con un motor de verdad.
pub fn instancia_libre() -> Result<InstanceHold, vmaxpanel::engine::YaCorre> {
    static N: AtomicU64 = AtomicU64::new(0);
    adquirir_instancia(&format!(
        "vmaxpanel-test-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ))
}

pub type Puertos = Arc<Mutex<Vec<FakeTransport>>>;

/// Configuración con falsos; `falla` hace fallar toda escritura del puerto.
pub fn config(dir: &Path, falla: Option<&'static str>) -> (AppConfig, Puertos) {
    let made: Puertos = Arc::new(Mutex::new(Vec::new()));
    let m = made.clone();
    let mut cfg = AppConfig::new(Anchor::at(dir));
    cfg.link_factory = Some(Arc::new(move || {
        let t = match falla {
            Some(msg) => FakeTransport::que_falla(msg),
            None => FakeTransport::new(),
        };
        m.lock().unwrap().push(t.clone());
        Ok(PanelLink::new(t))
    }));
    cfg.registry_factory = Some(Box::new(|| (registro(), None)));
    cfg.instance_factory = Some(Box::new(instancia_libre));
    (cfg, made)
}

pub fn app_for(dir: &Path, fps: Option<u32>) -> (PanelApp, Puertos) {
    let (cfg, made) = config(dir, None);
    (PanelApp::new(profile(dir, fps), cfg), made)
}

pub fn app_con_estado(dir: &Path, ruta: &Path) -> PanelApp {
    let (mut cfg, _) = config(dir, None);
    cfg.status_path = Some(ruta.to_path_buf());
    cfg.status_period = Some(0.02);
    PanelApp::new(profile(dir, None), cfg)
}

pub fn wait_until(secs: u64, mut pred: impl FnMut() -> bool) -> bool {
    let fin = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < fin {
        if pred() {
            return true;
        }
        thread::sleep(Duration::from_millis(20));
    }
    false
}

pub fn frames(app: &PanelApp) -> u64 {
    app.state()["frames"].as_u64().unwrap_or(0)
}
