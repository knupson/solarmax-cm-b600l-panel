//! WmiProvider: espacio por volumen, uptime y procesos, con una fuente CIM falsa.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use vmaxpanel::metrics::{Value, is_metric};
use vmaxpanel::providers::Provider;
use vmaxpanel::providers::wmi_provider::{
    DatosCim, FuenteCim, SalidaCim, Volumen, WmiProvider, consultar_cim_con,
};

fn datos() -> DatosCim {
    let vol = |letra: &str, etiqueta: &str, libre: f64, total: f64| Volumen {
        letra: letra.into(),
        etiqueta: etiqueta.into(),
        libre,
        total,
    };
    DatosCim {
        volumenes: vec![
            vol("C", "", 270.0, 476.0),
            vol("D", "JUEGOS", 453.6, 953.9),
            vol("G", "Google Drive", 256.5, 476.0),
        ],
        uptime: 8.9 * 3600.0,
        procesos: 193.0,
    }
}

/// Datos fijos y la cuenta de consultas.
fn fake_cim() -> (FuenteCim, Arc<AtomicUsize>) {
    let llamadas = Arc::new(AtomicUsize::new(0));
    let cuenta = llamadas.clone();
    let fuente: FuenteCim = Arc::new(move || {
        cuenta.fetch_add(1, Ordering::SeqCst);
        Ok(datos())
    });
    (fuente, llamadas)
}

fn proveedor() -> WmiProvider {
    WmiProvider::with_cim(fake_cim().0)
}

fn num(v: &Value) -> f64 {
    match v {
        Value::Num(n) => *n,
        Value::Text(t) => panic!("esperaba un número, vino {t:?}"),
    }
}

/// La primera consulta contesta; las siguientes se cuelgan hasta que se las suelta.
fn cim_que_se_cuelga() -> (FuenteCim, Receiver<()>, Sender<()>) {
    let (entro_tx, entro_rx) = channel();
    let (soltar_tx, soltar_rx) = channel::<()>();
    let soltar_rx = Mutex::new(soltar_rx);
    let llamadas = AtomicUsize::new(0);
    let fuente: FuenteCim = Arc::new(move || {
        if llamadas.fetch_add(1, Ordering::SeqCst) > 0 {
            let _ = entro_tx.send(());
            soltar_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(10))
                .map_err(|_| "nadie soltó la consulta de fondo".to_string())?;
        }
        Ok(datos())
    });
    (fuente, entro_rx, soltar_tx)
}

#[test]
fn test_serves_one_metric_set_per_volume() {
    let mut p = proveedor();
    assert!(p.probe());
    let servidas = p.metrics();
    for letra in ["C", "D", "G"] {
        for medida in ["free", "used", "total", "load"] {
            assert!(servidas.contains(&format!("vol.{letra}.{medida}")));
        }
    }
    assert!(servidas.contains(&"sys.uptime".to_string()));
    assert!(servidas.contains(&"sys.procs".to_string()));
}

#[test]
fn test_every_served_id_is_a_valid_metric() {
    for mid in proveedor().metrics() {
        assert!(is_metric(&mid), "{mid}");
    }
}

#[test]
fn test_values_are_computed_per_volume() {
    let m = proveedor().read();
    assert_eq!(num(&m["vol.C.free"]), 270.0);
    assert_eq!(num(&m["vol.C.total"]), 476.0);
    assert!((num(&m["vol.C.used"]) - 206.0).abs() < 1e-6);
    assert!((num(&m["vol.C.load"]) - 43.28).abs() < 0.1);
    assert!((num(&m["vol.D.load"]) - 52.45).abs() < 0.1);
}

#[test]
fn test_the_catalog_carries_the_friendly_device_name() {
    let cat = proveedor().catalog();
    assert!(cat["vol.D.free"].label.contains("JUEGOS"));
    assert!(cat["vol.D.free"].label.contains("D:"));
    assert!(cat["vol.D.free"].label.to_lowercase().contains("free"));
    assert!(cat["vol.C.free"].label.starts_with("C:"));
    assert!(cat["vol.G.load"].label.contains("Google Drive"));
}

#[test]
fn test_the_catalog_groups_by_device() {
    let grupos = proveedor().groups();
    assert_eq!(grupos["vol.D.free"], "Disk D: (JUEGOS)");
    assert_eq!(grupos["vol.C.free"], "Disk C:");
    assert_eq!(grupos["sys.uptime"], "Sistema");
}

#[test]
fn test_wmi_is_not_queried_on_every_read() {
    let (cim, llamadas) = fake_cim();
    let mut p = WmiProvider::with_cim(cim).with_ttl(30.0);
    for _ in 0..5 {
        p.read();
    }
    assert_eq!(llamadas.load(Ordering::SeqCst), 1);
}

#[test]
fn test_a_failing_query_does_not_break_the_read() {
    let mut p = WmiProvider::with_cim(Arc::new(|| Err("WMI no responde".to_string())));
    assert!(!p.probe());
    assert!(p.unavailable_reason().is_some());
    assert!(p.read().is_empty());
}

#[test]
fn test_a_stale_cache_is_refreshed_off_the_calling_thread() {
    let (cim, entro, soltar) = cim_que_se_cuelga();
    let mut p = WmiProvider::with_cim(cim).with_ttl(0.0);
    assert_eq!(num(&p.read()["vol.C.free"]), 270.0); // la primera sí es sincrónica

    let t0 = Instant::now();
    let m = p.read();
    let tardo = t0.elapsed();

    entro
        .recv_timeout(Duration::from_secs(5))
        .expect("el refresco de fondo nunca arrancó");
    assert!(tardo < Duration::from_millis(500), "read() bloqueó {tardo:?}");
    assert_eq!(num(&m["vol.C.free"]), 270.0);
    let _ = soltar.send(());
}

#[test]
fn test_a_failing_refresh_keeps_the_last_good_reading() {
    let falla = Arc::new(AtomicBool::new(false));
    let f = falla.clone();
    let mut p = WmiProvider::with_cim(Arc::new(move || {
        if f.load(Ordering::SeqCst) {
            Err("WMI no responde".to_string())
        } else {
            Ok(datos())
        }
    }))
    .with_ttl(0.0);
    assert_eq!(num(&p.read()["vol.C.free"]), 270.0);
    falla.store(true, Ordering::SeqCst);
    for _ in 0..40 {
        p.read();
        if p.unavailable_reason().is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(p.unavailable_reason().is_some(), "el fallo tiene que quedar dicho");
    assert_eq!(num(&p.read()["vol.C.free"]), 270.0);
}

#[test]
fn test_a_refresh_that_never_comes_back_stops_serving_the_old_reading() {
    let (cim, _entro, soltar) = cim_que_se_cuelga();
    let mut p = WmiProvider::with_cim(cim).with_ttl(0.0).with_max_stale(0.2);
    assert_eq!(num(&p.read()["vol.C.free"]), 270.0);
    thread::sleep(Duration::from_millis(350));
    assert!(p.read().is_empty());
    assert!(p.unavailable_reason().is_some());
    let _ = soltar.send(());
}

#[test]
fn test_the_cim_query_decodes_as_utf8_and_not_the_ansi_codepage() {
    let mut guion = String::new();
    // La etiqueta en UTF-8 más un byte suelto inválido, y un solo volumen colapsado a objeto.
    let mut stdout =
        br#"{"volumenes": {"letra": "D", "etiqueta": "M"#.to_vec();
    stdout.extend_from_slice("úsica".as_bytes());
    stdout.push(0x81);
    stdout.extend_from_slice(br#"", "libre": 1.0, "total": 2.0}, "uptime": 1, "procesos": 2}"#);
    let datos = consultar_cim_con(|args| {
        guion = args.last().unwrap().to_string();
        Ok(SalidaCim {
            ok: true,
            stdout,
            stderr: Vec::new(),
        })
    })
    .expect("un byte raro no puede perder la consulta entera");
    assert_eq!(datos.volumenes[0].etiqueta, "Música\u{fffd}");
    // El lado de PowerShell tiene que estar de acuerdo.
    assert!(guion.contains("OutputEncoding") && guion.contains("UTF8"));
}

#[test]
fn read_no_bloquea_con_wmi_lento() {
    let llamadas = AtomicUsize::new(0);
    let (entro_tx, entro_rx) = channel();
    let mut p = WmiProvider::with_cim(Arc::new(move || {
        if llamadas.fetch_add(1, Ordering::SeqCst) > 0 {
            let _ = entro_tx.send(());
            thread::sleep(Duration::from_secs(3));
        }
        Ok(datos())
    }))
    .with_ttl(0.0);
    assert!(p.probe());
    // La primera de estas lanza el refresco; las siguientes corren con él en vuelo.
    for _ in 0..3 {
        let t0 = Instant::now();
        let m = p.read();
        let tardo = t0.elapsed();
        assert!(tardo < Duration::from_millis(5), "read() tardó {tardo:?}");
        assert_eq!(num(&m["vol.C.free"]), 270.0);
        entro_rx.recv_timeout(Duration::from_millis(100)).ok();
    }
}
