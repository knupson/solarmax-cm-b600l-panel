//! Port de `tests/test_engine.py`: FakeTransport y reloj virtual.

use std::path::Path;
use std::sync::atomic::AtomicUsize;

use super::*;
use crate::providers::{MsrProvider, Provider};
use crate::metrics::Value as Metrica;
use crate::transport::FakeTransport;

struct FakeCpu(Arc<AtomicUsize>);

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
        self.0.fetch_add(1, Ordering::SeqCst);
        [("cpu.load".into(), Metrica::Num(42.0))].into()
    }
}

type AlDormir = Box<dyn FnMut(usize, f64) + Send>;

/// Reloj virtual: el loop avanza sin dormir de verdad.
struct FakeClock {
    now: Mutex<f64>,
    esperas: Mutex<Vec<f64>>,
    al_dormir: Mutex<Option<AlDormir>>,
}

impl FakeClock {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            now: Mutex::new(1000.0),
            esperas: Mutex::default(),
            al_dormir: Mutex::default(),
        })
    }
    fn esperas(&self) -> Vec<f64> {
        trabar(&self.esperas).clone()
    }
    fn al_dormir(&self, f: impl FnMut(usize, f64) + Send + 'static) {
        *trabar(&self.al_dormir) = Some(Box::new(f));
    }
}

impl Clock for FakeClock {
    fn time(&self) -> f64 {
        *trabar(&self.now)
    }
    fn sleep(&self, s: f64) {
        let n = {
            let mut e = trabar(&self.esperas);
            e.push(s);
            // Tope: sin él un bug es un bucle infinito sobre el reloj virtual.
            assert!(e.len() < 1000, "el motor no termina");
            e.len()
        };
        if let Some(f) = trabar(&self.al_dormir).as_mut() {
            f(n, s);
        }
        *trabar(&self.now) += s.max(0.0);
    }
}

struct Tmp(PathBuf);

impl Tmp {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "vmax-engine-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn perfil(&self) -> PathBuf {
        self.0.join("vitals.json")
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn minimal() -> Value {
    json!({"version":1,"name":"Test","designed_for":{"width":320,"height":1480},
        "panel":{"rotate":180,"brightness":100,"fps":1,"jpeg_quality":82},
        "fonts":{"mono-14":{"family":"Consolas","size":14},"mono-bold-60":{"family":"Consolas","size":60,"bold":true}},
        "background":{"type":"solid","color":"#0F1218"},
        "widgets":[{"id":"hdr","type":"label","text":"CPU","x":24,"y":230,"font":"mono-14","color":"#898781"},
            {"id":"load","type":"text","metric":"cpu.load","x":20,"y":248,"font":"mono-bold-60","color":"#FFFFFF","format":"{:.1f}%","rules":[{"when":"> 85","color":"#FF4444"}]},
            {"id":"bar","type":"bar","metric":"cpu.load","x":24,"y":316,"w":272,"h":16,"radius":5,"fill":"#3987E5","track":"#242834"}]})
}

fn con(over: Value) -> Value {
    let mut raw = minimal();
    raw.as_object_mut()
        .unwrap()
        .extend(over.as_object().unwrap().clone());
    raw
}

fn escribir(path: &Path, raw: &Value) {
    std::fs::write(path, raw.to_string()).unwrap();
}

struct Montaje {
    eng: Engine,
    made: Arc<Mutex<Vec<FakeTransport>>>,
    clock: Arc<FakeClock>,
    lecturas: Arc<AtomicUsize>,
    tmp: Tmp,
}

impl Montaje {
    fn made(&self, i: usize) -> FakeTransport {
        trabar(&self.made)[i].clone()
    }
    fn creados(&self) -> usize {
        trabar(&self.made).len()
    }
    fn estado(&self) -> Value {
        self.eng.state()
    }
    fn antes(&self, f: impl FnMut(&Engine) + Send + 'static) {
        trabar(&self.eng.core).antes_de_render = Some(Box::new(f));
    }
    fn despues(&self, f: impl FnMut(&Engine) + Send + 'static) {
        trabar(&self.eng.core).despues_de_render = Some(Box::new(f));
    }
    fn log(&self) -> Arc<Mutex<Vec<String>>> {
        let lineas = Arc::new(Mutex::new(Vec::new()));
        let l = lineas.clone();
        trabar(&self.eng.core).log = Box::new(move |m| trabar(&l).push(m.to_owned()));
        lineas
    }
}

struct Opciones {
    transports: Vec<FakeTransport>,
    iterations: Option<u64>,
    raw: Value,
    // Texto crudo del perfil, para arrancar con un JSON roto.
    texto: Option<&'static str>,
}

fn opciones() -> Opciones {
    Opciones {
        transports: vec![],
        iterations: Some(3),
        raw: minimal(),
        texto: None,
    }
}

fn montar(op: Opciones) -> Montaje {
    let tmp = Tmp::new();
    match op.texto {
        Some(t) => std::fs::write(tmp.perfil(), t).unwrap(),
        None => escribir(&tmp.perfil(), &op.raw),
    }
    let mut store = ProfileStore::new(tmp.perfil());
    let _ = store.load_now();
    let made = Arc::new(Mutex::new(Vec::new()));
    let m = made.clone();
    let mut cola = std::collections::VecDeque::from(op.transports);
    let factory: LinkFactory = Box::new(move || {
        let t = cola.pop_front().unwrap_or_default();
        trabar(&m).push(t.clone());
        Ok(PanelLink::new(t))
    });
    let clock = FakeClock::new();
    let mut cfg = EngineConfig::new(tmp.perfil(), Anchor::at(tmp.0.clone()));
    cfg.max_iterations = op.iterations;
    let lecturas = Arc::new(AtomicUsize::new(0));
    let registry = Registry::new(vec![Box::new(FakeCpu(lecturas.clone()))]);
    let eng = Engine::new(store, registry, cfg, factory, clock.clone());
    Montaje {
        eng,
        made,
        clock,
        lecturas,
        tmp,
    }
}

fn motor(iterations: u64) -> Montaje {
    montar(Opciones {
        iterations: Some(iterations),
        ..opciones()
    })
}

fn cuadros(t: &FakeTransport) -> Vec<Vec<u8>> {
    t.writes()
        .into_iter()
        .filter(|w| w.starts_with(&[0xFF, 0xD8, 0xFF]))
        .collect()
}

#[test]
fn test_run_sends_one_frame_per_iteration() {
    let m = motor(3);
    m.eng.run().unwrap();
    assert_eq!(cuadros(&m.made(0)).len(), 3);
    assert_eq!(m.estado()["frames"], 3);
    assert!(m.eng.last_frame().is_some());
    assert!(m.eng.last_sample().contains_key("cpu.load"));
}

#[test]
fn test_run_handshakes_and_sets_brightness_once() {
    let m = motor(3);
    m.eng.run().unwrap();
    let writes = m.made(0).writes();
    assert_eq!(writes[0], [0xF0, 0xA5, 0x5A, 0x0F]);
    assert_eq!(writes.iter().filter(|w| w.starts_with(&[0xAA, 0xBB])).count(), 1);
}

#[test]
fn test_state_reports_the_panel_and_the_profile() {
    // "ok" sólo tiene sentido con el enlace abierto: se mira desde adentro.
    let m = motor(1);
    let foto = Arc::new(Mutex::new(Value::Null));
    let f = foto.clone();
    m.despues(move |e| *trabar(&f) = e.state());
    m.eng.run().unwrap();
    let c = trabar(&foto);
    assert_eq!(c["panel"], "ok");
    assert_eq!(c["profile"], "Test");
    assert!(c["sn"].as_str().unwrap().starts_with("VMAX"));
    assert_eq!(c["resolution"]["cpu.load"], "psutil");
}

#[test]
fn las_claves_de_state_son_las_de_python_y_en_su_orden() {
    let m = motor(1);
    let claves: Vec<String> = m.estado().as_object().unwrap().keys().cloned().collect();
    assert_eq!(
        claves,
        [
            "panel",
            "profile",
            "sn",
            "fps",
            "resolution",
            "unavailable",
            "warnings",
            "frames",
            "reconnects",
            "last_error",
            "sample"
        ]
    );
}

#[test]
fn test_state_lists_unavailable_metrics_with_reasons() {
    let m = motor(1);
    trabar(&m.eng.core).registry = Registry::new(vec![
        Box::new(FakeCpu(m.lecturas.clone())),
        Box::new(MsrProvider::new()),
    ]);
    m.eng.run().unwrap();
    let motivo = m.estado()["unavailable"]["cpu.power"].to_string();
    assert!(motivo.contains("LibreHardwareMonitor"), "{motivo}");
}

#[test]
fn las_metricas_sin_dato_van_en_el_orden_del_perfil() {
    let texto = |id: &str, metric: &str| {
        json!({"id":id,"type":"text","metric":metric,"x":1,"y":1,
            "font":"mono-14","color":"#FFFFFF","format":"{}"})
    };
    let m = montar(Opciones {
        raw: con(json!({"widgets":[texto("a","vol.Z.free"),texto("b","fan.9.rpm"),
            texto("c","core.12.temp"),texto("d","cpu.load")]})),
        ..opciones()
    });
    let estado = m.estado();
    let claves: Vec<&String> = estado["unavailable"].as_object().unwrap().keys().collect();
    assert_eq!(claves, ["vol.Z.free", "fan.9.rpm", "core.12.temp"]);
}

#[test]
fn test_frame_rate_respects_the_layout_fps() {
    let m = montar(Opciones {
        iterations: Some(4),
        raw: con(json!({"panel":{"rotate":0,"brightness":100,"fps":2,"jpeg_quality":82}})),
        ..opciones()
    });
    let inicio = m.clock.time();
    m.eng.run().unwrap();
    let pasado = m.clock.time() - inicio;
    assert!((1.4..=1.6).contains(&pasado), "{pasado}");
}

#[test]
fn test_sensors_are_sampled_once_per_period_not_once_per_frame() {
    let m = montar(Opciones {
        iterations: Some(8),
        raw: con(json!({"panel":{"rotate":0,"brightness":100,"fps":4,"jpeg_quality":82}})),
        ..opciones()
    });
    m.eng.run().unwrap();
    assert!(m.lecturas.load(Ordering::SeqCst) <= 4);
}

// Reescribe el perfil justo antes del segundo cuadro.
fn reescribir_tras_el_primer_cuadro(m: &Montaje, texto: String) {
    let path = m.tmp.perfil();
    m.antes(move |e| {
        if e.state()["frames"] == 1 {
            std::fs::write(&path, &texto).unwrap();
        }
    });
}

#[test]
fn test_layout_change_is_picked_up_without_restarting() {
    let m = motor(4);
    reescribir_tras_el_primer_cuadro(&m, con(json!({"name":"Recargado"})).to_string());
    m.eng.run().unwrap();
    assert_eq!(m.estado()["profile"], "Recargado");
}

#[test]
fn test_broken_layout_on_reload_keeps_rendering_the_previous_one() {
    let m = motor(4);
    reescribir_tras_el_primer_cuadro(&m, "{roto".into());
    m.log();
    m.eng.run().unwrap();
    let st = m.estado();
    assert_eq!(st["profile"], "Test");
    assert_eq!(st["frames"], 4);
    assert!(
        st["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("JSON")),
        "{st}"
    );
}

#[test]
fn test_serial_failure_reconnects_with_backoff() {
    let muerto = FakeTransport::que_falla("puerto tomado");
    let m = montar(Opciones {
        transports: vec![muerto.clone(), FakeTransport::new()],
        iterations: Some(2),
        ..opciones()
    });
    let inicio = m.clock.time();
    m.eng.run().unwrap();
    assert_eq!(m.creados(), 2);
    assert!(m.clock.time() > inicio);
    // El transporte que falló en el handshake queda cerrado, no filtrado.
    assert!(muerto.closed());
    assert_eq!(m.estado()["panel"], "disconnected");
}

#[test]
fn test_state_publishes_the_reconnection_count() {
    let m = motor(2);
    m.eng.run().unwrap();
    assert_eq!(m.estado()["reconnects"], 0);

    let m = montar(Opciones {
        transports: vec![FakeTransport::que_falla("puerto tomado"), FakeTransport::new()],
        iterations: Some(2),
        ..opciones()
    });
    m.eng.run().unwrap();
    assert_eq!(m.estado()["reconnects"], 1);
}

#[test]
fn falla_serie_reconecta_con_backoff() {
    // Handshake, brillo y dos cuadros salen bien; el tercer cuadro falla y las dos
    // reconexiones siguientes también.
    let m = montar(Opciones {
        transports: vec![
            FakeTransport::que_falla_tras(4, "panel desenchufado"),
            FakeTransport::que_falla("panel desenchufado"),
            FakeTransport::que_falla("panel desenchufado"),
        ],
        iterations: Some(4),
        raw: con(json!({"panel":{"rotate":0,"brightness":100,"fps":4,"jpeg_quality":82}})),
        ..opciones()
    });
    m.eng.run().unwrap();
    let backoff: Vec<f64> = m.clock.esperas().into_iter().filter(|s| *s >= 1.0).collect();
    assert_eq!(backoff, [1.0, 2.0, 5.0]);
    let st = m.estado();
    // Python cuenta cada reintento, no cada corte.
    assert_eq!(st["reconnects"], 3);
    assert_eq!(st["frames"], 4);
    assert!(st["last_error"].as_str().unwrap().contains("panel desenchufado"));
}

#[test]
fn un_corte_en_medio_de_un_cuadro_cuenta_una_reconexion() {
    let m = montar(Opciones {
        transports: vec![FakeTransport::que_falla_tras(4, "panel desenchufado")],
        iterations: Some(4),
        ..opciones()
    });
    m.eng.run().unwrap();
    assert_eq!(m.estado()["reconnects"], 1);
    assert!(m.made(0).closed());
    assert_eq!(cuadros(&m.made(1)).len(), 2);
}

#[test]
fn el_backoff_se_queda_en_el_ultimo_valor() {
    let m = montar(Opciones {
        transports: (0..6).map(|_| FakeTransport::que_falla("x")).collect(),
        iterations: Some(1),
        ..opciones()
    });
    m.eng.run().unwrap();
    assert_eq!(m.clock.esperas(), [1.0, 2.0, 5.0, 10.0, 10.0, 10.0]);
}

#[test]
fn test_clean_exit_closes_the_link() {
    let m = motor(2);
    m.eng.run().unwrap();
    assert!(m.made(0).closed());
    assert_eq!(m.estado()["panel"], "disconnected");
}

#[test]
fn test_stop_ends_the_loop() {
    let m = montar(Opciones {
        iterations: None,
        ..opciones()
    });
    m.despues(|e| {
        if e.state()["frames"].as_u64() >= Some(2) {
            e.stop();
        }
    });
    m.eng.run().unwrap();
    assert_eq!(m.estado()["frames"], 2);
}

#[test]
fn state_y_stop_responden_desde_otro_hilo() {
    let m = montar(Opciones {
        iterations: None,
        ..opciones()
    });
    let clock = Arc::new(RealClock::new());
    let mut eng = m.eng;
    eng.clock = clock.clone();
    let eng = Arc::new(eng);
    let hilo = {
        let eng = eng.clone();
        std::thread::spawn(move || eng.run().unwrap())
    };
    let limite = Instant::now() + Duration::from_secs(30);
    while eng.state()["frames"] == 0 {
        assert!(Instant::now() < limite, "no salió ningún cuadro");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(eng.state()["panel"], "ok");
    eng.stop();
    hilo.join().unwrap();
    assert_eq!(eng.state()["panel"], "disconnected");
}

#[test]
fn una_interrupcion_corta_una_sola_espera() {
    let clock = RealClock::new();
    clock.interrupt();
    clock.sleep(30.0);
    let t0 = Instant::now();
    clock.sleep(0.05);
    assert!(t0.elapsed() >= Duration::from_millis(50), "{:?}", t0.elapsed());
}

#[test]
fn stop_no_espera_el_backoff() {
    let m = montar(Opciones {
        transports: vec![FakeTransport::que_falla("puerto tomado")],
        iterations: None,
        ..opciones()
    });
    let mut eng = m.eng;
    eng.clock = Arc::new(RealClock::new());
    trabar(&eng.core).cfg.reconnect_backoff = vec![10.0];
    let eng = Arc::new(eng);
    let hilo = {
        let eng = eng.clone();
        std::thread::spawn(move || eng.run().unwrap())
    };
    let limite = Instant::now() + Duration::from_secs(30);
    while eng.state()["reconnects"] == 0 {
        assert!(Instant::now() < limite, "no llegó al backoff");
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(50));
    let t0 = Instant::now();
    eng.stop();
    hilo.join().unwrap();
    assert!(t0.elapsed() < Duration::from_secs(2), "{:?}", t0.elapsed());
}

#[test]
fn el_reloj_real_interrumpido_no_duerme() {
    let clock = RealClock::new();
    clock.interrupt();
    let t0 = Instant::now();
    clock.sleep(30.0);
    assert!(t0.elapsed() < Duration::from_secs(5));
}

fn un_cuadro(panel: Value) -> Vec<u8> {
    let mut p = json!({"brightness":100,"fps":1});
    p.as_object_mut()
        .unwrap()
        .extend(panel.as_object().unwrap().clone());
    let m = montar(Opciones {
        iterations: Some(1),
        raw: con(json!({ "panel": p })),
        ..opciones()
    });
    m.eng.run().unwrap();
    cuadros(&m.made(0)).remove(0)
}

#[test]
fn test_jpeg_quality_comes_from_the_profile() {
    let peor = un_cuadro(json!({"rotate":0,"jpeg_quality":40}));
    let mejor = un_cuadro(json!({"rotate":0,"jpeg_quality":95}));
    assert!(peor.len() < mejor.len());
}

#[test]
fn test_rotation_comes_from_the_profile() {
    let decodificar = |rotate: u16| {
        let datos = un_cuadro(json!({"rotate":rotate,"jpeg_quality":95}));
        image::load_from_memory(&datos).unwrap().to_rgb8()
    };
    let (derecho, cabeza) = (decodificar(0), decodificar(180));
    assert_eq!(derecho.dimensions(), (320, 1480));
    assert_eq!(cabeza.dimensions(), (320, 1480));
    assert_ne!(derecho, cabeza);
    // Con tolerancia: el JPEG tiene pérdida.
    let girado = image::imageops::rotate180(&cabeza);
    let peor = derecho
        .as_raw()
        .iter()
        .zip(girado.as_raw())
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap();
    assert!(peor <= 40, "180 no es la misma imagen dada vuelta (delta {peor})");
}

#[test]
fn test_an_invalid_profile_at_startup_is_picked_up_once_the_user_fixes_it() {
    let m = montar(Opciones {
        iterations: Some(1),
        texto: Some("{roto"),
        ..opciones()
    });
    assert!(m.estado()["profile"].is_null());
    let (path, stop) = (m.tmp.perfil(), m.eng.stop_flag());
    m.clock.al_dormir(move |n, _| {
        if n == 1 {
            escribir(&path, &minimal());
        }
        if n > 5 {
            stop.store(true, Ordering::SeqCst);
        }
    });
    m.eng.run().unwrap();
    assert_eq!(m.estado()["frames"], 1, "nunca releyó el perfil");
    assert_eq!(m.estado()["profile"], "Test");
    assert!(!cuadros(&m.made(0)).is_empty());
}

#[test]
fn test_a_rotation_that_does_not_fit_the_panel_is_refused_instead_of_sent() {
    let m = montar(Opciones {
        iterations: Some(1),
        raw: con(json!({"panel":{"rotate":90,"brightness":100,"fps":1,"jpeg_quality":82}})),
        ..opciones()
    });
    assert!(trabar(&m.eng.core).store.errors().is_empty());
    let stop = m.eng.stop_flag();
    m.clock.al_dormir(move |n, _| {
        if n > 3 {
            stop.store(true, Ordering::SeqCst);
        }
    });
    m.eng.run().unwrap();
    assert!(cuadros(&m.made(0)).is_empty());
    assert_eq!(m.estado()["frames"], 0);
    assert!(m.estado()["last_error"].as_str().unwrap().contains("rotate"));
}

#[test]
fn test_a_rejected_hot_reload_is_reported_instead_of_silent() {
    let m = motor(4);
    let roto = con(json!({"widgets":[{"id":"x","type":"text","metric":"no.existe","x":1,"y":1,
        "font":"mono-14","color":"#FFFFFF","format":"{}"}]}));
    reescribir_tras_el_primer_cuadro(&m, roto.to_string());
    let log = m.log();
    m.eng.run().unwrap();
    let salida = trabar(&log).join("\n");
    assert!(salida.contains("rejected"), "{salida}");
    assert!(salida.contains("no.existe"), "{salida}");
    assert_eq!(m.estado()["profile"], "Test");
    assert_eq!(m.estado()["frames"], 4);
}

#[test]
fn test_the_rejection_is_not_logged_once_per_frame() {
    let m = motor(6);
    std::fs::write(m.tmp.perfil(), "{roto").unwrap();
    trabar(&m.eng.core).store.reload_if_changed();
    let log = m.log();
    m.eng.run().unwrap();
    let salida = trabar(&log).join("\n");
    assert!(salida.matches("rejected").count() <= 1, "{salida}");
}

struct RendererContado(Arc<AtomicUsize>);

impl Dibujante for RendererContado {
    fn frame(&mut self, _: &Sample, _: &History, _: f64) -> Pixmap {
        unreachable!()
    }
    fn set_layout(&mut self, _: Layout) {}
    fn warnings(&self) -> Vec<String> {
        vec![]
    }
    fn close(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn test_dropping_the_link_closes_the_renderer() {
    let m = motor(1);
    m.eng.run().unwrap();
    assert!(m.made(0).closed());
    let cerrados = Arc::new(AtomicUsize::new(0));
    let mut core = trabar(&m.eng.core);
    core.renderer = Some(Box::new(RendererContado(cerrados.clone())));
    m.eng.soltar(&mut core);
    assert_eq!(cerrados.load(Ordering::SeqCst), 1);
    assert!(core.renderer.is_none());
}

#[test]
fn test_state_reports_a_metric_the_layout_uses_and_nobody_serves() {
    let mut raw = minimal();
    raw["widgets"].as_array_mut().unwrap().push(
        json!({"id":"fantasma","type":"text","metric":"fan.9.rpm","x":10,"y":10,
            "font":"mono-14","color":"#FFFFFF","format":"{:.0f}"}),
    );
    let m = montar(Opciones {
        iterations: Some(2),
        raw,
        ..opciones()
    });
    m.eng.run().unwrap();
    let faltan = m.estado()["unavailable"].clone();
    assert!(!faltan["fan.9.rpm"].as_str().unwrap().trim().is_empty(), "{faltan}");
}

#[test]
fn test_a_metric_that_is_served_is_not_reported_as_missing() {
    let m = motor(2);
    m.eng.run().unwrap();
    assert!(m.estado()["unavailable"].get("cpu.load").is_none());
}

#[test]
fn segundo_motor_no_arranca() {
    // Nombre propio del test: no choca con un motor real que esté corriendo.
    let nombre = format!("vmaxpanel-motor-test-{}", std::process::id());
    let guard = adquirir_instancia(&nombre).expect("el primero arranca");
    assert_eq!(adquirir_instancia(&nombre).unwrap_err(), YaCorre);
    assert!(YaCorre.to_string().contains("no se abre el puerto"));
    drop(guard);
    assert!(adquirir_instancia(&nombre).is_ok(), "al soltarlo se libera");
}

#[test]
fn sin_permiso_para_global_usa_local() {
    let pedidos = Mutex::new(Vec::new());
    let r = adquirir_con("x", |n| {
        trabar(&pedidos).push(n.to_owned());
        if n.starts_with("Global") {
            Creacion::SinPermiso
        } else {
            Creacion::YaExiste
        }
    });
    assert_eq!(r.unwrap_err(), YaCorre);
    assert_eq!(*trabar(&pedidos), ["Global\\x", "Local\\x"]);
}

#[test]
fn el_reloj_real_no_redondea_al_tick_de_windows() {
    let clock = RealClock::new();
    let t0 = Instant::now();
    for _ in 0..20 {
        clock.sleep(0.005);
    }
    let pasado = t0.elapsed();
    assert!(pasado >= Duration::from_millis(100), "{pasado:?}");
    assert!(pasado < Duration::from_millis(150), "{pasado:?}");
}

#[test]
fn el_reloj_real_se_deja_interrumpir_mientras_duerme() {
    let clock = Arc::new(RealClock::new());
    let c = clock.clone();
    let hilo = std::thread::spawn(move || c.sleep(30.0));
    std::thread::sleep(Duration::from_millis(50));
    let t0 = Instant::now();
    clock.interrupt();
    hilo.join().unwrap();
    assert!(t0.elapsed() < Duration::from_millis(200), "{:?}", t0.elapsed());
}

// Cuadros que salen en 2 s con el reloj de verdad y un fondo liso. `sn` fija la
// geometría: con un panel chico se mide el reloj y no el render sin optimizar.
fn cuadros_en_2s(fps: u32, sn: &str) -> usize {
    let m = montar(Opciones {
        transports: vec![FakeTransport::con_sn(sn)],
        iterations: None,
        raw: con(json!({"panel":{"rotate":0,"brightness":100,"fps":fps,"jpeg_quality":82}})),
        ..opciones()
    });
    let mut eng = m.eng;
    eng.clock = Arc::new(RealClock::new());
    let eng = Arc::new(eng);
    let hilo = {
        let eng = eng.clone();
        std::thread::spawn(move || eng.run().unwrap())
    };
    let limite = Instant::now() + Duration::from_secs(30);
    while eng.state()["frames"] == 0 {
        assert!(Instant::now() < limite, "no salió ningún cuadro");
        std::thread::sleep(Duration::from_millis(1));
    }
    let antes = eng.state()["frames"].as_u64().unwrap();
    std::thread::sleep(Duration::from_secs(2));
    let despues = eng.state()["frames"].as_u64().unwrap();
    eng.stop();
    hilo.join().unwrap();
    (despues - antes) as usize
}

#[test]
#[ignore = "depende de la carga de la máquina: correr con --ignored"]
fn con_el_reloj_real_a_30_fps_salen_los_cuadros() {
    let n = cuadros_en_2s(30, "VMAXA170100*0100S261001155");
    println!("fps 30: {n} cuadros en 2 s");
    assert!(n >= 50, "{n} cuadros en 2 s");
}
