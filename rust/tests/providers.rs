use std::collections::BTreeSet;

use vmaxpanel::metrics::{Value, is_metric};
use vmaxpanel::providers::{
    FakeSysinfoSource, MsrProvider, NetCounter, NetIfStat, Provider, SysinfoProvider,
    strftime_local,
};

fn num(v: &Value) -> f64 {
    match v {
        Value::Num(n) => *n,
        other => panic!("esperaba Value::Num, vino {other:?}"),
    }
}

fn text(v: &Value) -> &str {
    match v {
        Value::Text(s) => s.as_str(),
        other => panic!("esperaba Value::Text, vino {other:?}"),
    }
}

#[test]
fn test_psutil_provider_probes_true() {
    let mut p = SysinfoProvider::fake();
    assert_eq!(p.id(), "psutil");
    assert_eq!(p.name(), "psutil");
    assert!(p.probe());
    assert_eq!(p.unavailable_reason(), None);
}

#[test]
fn test_psutil_declares_only_registered_metrics() {
    let p = SysinfoProvider::fake();
    let metrics: BTreeSet<String> = p.metrics().into_iter().collect();
    for mid in &metrics {
        assert!(is_metric(mid), "{mid}");
    }
    for req in ["cpu.load", "mem.used", "net.down", "clock.time"] {
        assert!(metrics.contains(req), "falta {req}");
    }
}

#[test]
fn test_psutil_read_returns_declared_keys_only() {
    let mut p = SysinfoProvider::fake();
    p.read(); // la primera lectura establece la base de red por adaptador
    let sample = p.read();
    let declared: BTreeSet<String> = p.metrics().into_iter().collect();
    let got: BTreeSet<String> = sample.keys().cloned().collect();
    assert_eq!(got, declared);

    let cpu_load = num(&sample["cpu.load"]);
    assert!((0.0..=100.0).contains(&cpu_load));
    assert!(num(&sample["mem.used"]) > 0.0);
    assert!(num(&sample["net.down"]) >= 0.0);
    assert!(!text(&sample["cpu.name"]).is_empty());
}

#[test]
fn test_psutil_clock_and_date_are_strings() {
    let sample = SysinfoProvider::fake().read();
    let time_str = text(&sample["clock.time"]);
    assert_eq!(time_str.len(), 5);
    assert_eq!(&time_str[2..3], ":");
    assert!(!text(&sample["clock.date"]).is_empty());
}

#[test]
fn test_psutil_also_serves_the_short_cpu_name() {
    let mut src = FakeSysinfoSource::default();
    src.processor = "Intel64 Family 6 Model 151 Stepping 2, GenuineIntel".into();
    let mut p = SysinfoProvider::with_source(src);
    assert!(p.metrics().contains(&"cpu.name_short".to_string()));
    let muestra = p.read();
    assert!(!text(&muestra["cpu.name_short"]).is_empty());
}

#[test]
fn test_psutil_serves_network_rates_per_adapter() {
    let mut p = SysinfoProvider::fake();
    let porads: BTreeSet<String> = p
        .metrics()
        .into_iter()
        .filter(|m| m.starts_with("net.") && m.matches('.').count() == 2)
        .collect();
    assert!(!porads.is_empty(), "no publico ninguna metrica de red por adaptador");

    let m = p.read();
    for mid in &porads {
        assert!(m.contains_key(mid), "falta {mid}");
        assert!(num(&m[mid]) >= 0.0);
    }

    let cat = p.catalog();
    assert!(
        porads.iter().any(|mid| {
            let label = &cat[mid].label;
            label.contains("Ethernet") || label.contains("Wi")
        }),
        "etiquetas: {:?}",
        porads.iter().map(|m| &cat[m].label).collect::<Vec<_>>()
    );

    let grupos = p.groups();
    assert!(porads.iter().all(|mid| grupos[mid].starts_with("Red")));
}

#[test]
fn test_psutil_serves_the_clock_with_seconds() {
    let mut p = SysinfoProvider::fake();
    assert!(p.metrics().contains(&"clock.time_hms".to_string()));
    let muestra = p.read();
    let valor = text(&muestra["clock.time_hms"]);
    assert_eq!(valor.len(), 8);
    assert_eq!(valor.matches(':').count(), 2);
    for part in valor.split(':') {
        assert_eq!(part.len(), 2);
        assert!(part.chars().all(|c| c.is_ascii_digit()));
    }
}

#[test]
fn test_the_date_follows_the_machines_locale_and_not_a_hardcoded_table() {
    let mut p = SysinfoProvider::fake();
    assert!(p.probe());
    let t = 1_755_000_000.0;
    assert_eq!(p.date(t), strftime_local("%a %d %b", t).to_uppercase());
}

#[test]
fn test_an_explicit_date_format_still_wins() {
    let p = SysinfoProvider::with_source_and_date_fmt(
        FakeSysinfoSource::default(),
        Some("%Y-%m-%d".into()),
    );
    let t = 1_755_000_000.0;
    assert_eq!(p.date(t), strftime_local("%Y-%m-%d", t));
}

#[test]
fn test_psutil_load_percentages_are_rounded_to_one_decimal() {
    let mut src = FakeSysinfoSource::default();
    src.load = 24.567;
    src.mem.percent = 67.891;
    let mut p = SysinfoProvider::with_source(src);
    let sample = p.read();
    assert_eq!(num(&sample["cpu.load"]), 24.6);
    assert_eq!(num(&sample["mem.load"]), 67.9);
}


// no aplica: test_the_cim_query_decodes_as_utf8_and_not_the_ansi_codepage; necesita wmi_provider de Task 10.

#[test]
fn msr_provider_probes_false_y_explica_por_que() {
    let mut msr = MsrProvider::new();
    assert_eq!(msr.name(), "msr");
    assert_eq!(msr.unavailable_reason(), None);
    assert!(!msr.probe());
    let reason = msr.unavailable_reason().expect("debe dejar motivo");
    assert!(reason.contains("LibreHardwareMonitor"));
    assert!(reason.contains("--diagnose"));
    let metrics: BTreeSet<String> = msr.metrics().into_iter().collect();
    assert_eq!(
        metrics,
        BTreeSet::from(["cpu.power".to_string(), "cpu.fan".to_string()])
    );
    assert!(msr.read().is_empty());
}

#[test]
fn sysinfo_provider_detecta_red_activa_y_omite_loopback() {
    let mut src = FakeSysinfoSource::default();
    src.if_stats = vec![
        (
            "Loopback Pseudo-Interface 1".into(),
            NetIfStat {
                is_up: true,
                speed_mbps: 10_000,
            },
        ),
        (
            "Ethernet Desconectada".into(),
            NetIfStat {
                is_up: false,
                speed_mbps: 1000,
            },
        ),
        (
            "Ethernet".into(),
            NetIfStat {
                is_up: true,
                speed_mbps: 2000,
            },
        ),
    ];
    let mut p = SysinfoProvider::with_source(src);
    assert_eq!(text(&p.read()["net.name"]), "Ethernet · 2 Gbps");
    assert!(!p.metrics().iter().any(|m| m.contains("loopback")));

    let mut src_mbps = FakeSysinfoSource::default();
    src_mbps.if_stats = vec![(
        "Wi-Fi".into(),
        NetIfStat {
            is_up: true,
            speed_mbps: 866,
        },
    )];
    let mut p_mbps = SysinfoProvider::with_source(src_mbps);
    assert_eq!(text(&p_mbps.read()["net.name"]), "Wi-Fi · 866 Mbps");

    let mut src_none = FakeSysinfoSource::default();
    src_none.if_stats.clear();
    let mut p_none = SysinfoProvider::with_source(src_none);
    assert_eq!(text(&p_none.read()["net.name"]), "Ethernet");
}

#[test]
fn sysinfo_provider_acota_dt_minimo_y_tasas_por_adaptador() {
    let mut src = FakeSysinfoSource::default();
    src.step_seconds = 0.0; // simula lectura inmediata tras __init__ (dt = 0 -> max(0.2, 0))
    src.step_net = NetCounter {
        bytes_recv: 200,
        bytes_sent: 100,
    };
    src.step_nic = NetCounter {
        bytes_recv: 400,
        bytes_sent: 200,
    };
    src.nics = vec![(
        "Ethernet".into(),
        NetCounter {
            bytes_recv: 1000,
            bytes_sent: 500,
        },
    )];

    let mut p = SysinfoProvider::with_source(src);
    let first = p.read();
    // 200 B / 0.2 s = 1000 B/s; en la primera muestra por adaptador no hay previo -> 0.0.
    assert_eq!(num(&first["net.down"]), 1000.0);
    assert_eq!(num(&first["net.up"]), 500.0);
    assert_eq!(num(&first["net.ethernet.down"]), 0.0);
    assert_eq!(num(&first["net.ethernet.up"]), 0.0);

    let second = p.read();
    // 400 B / 0.2 s = 2000 B/s.
    assert_eq!(num(&second["net.ethernet.down"]), 2000.0);
    assert_eq!(num(&second["net.ethernet.up"]), 1000.0);
}

#[test]
fn test_net_name_preserves_adapter_table_order() {
    let mut src1 = FakeSysinfoSource::default();
    src1.if_stats = vec![
        ("Wi-Fi".into(), NetIfStat { is_up: true, speed_mbps: 100 }),
        ("Ethernet".into(), NetIfStat { is_up: true, speed_mbps: 1000 }),
    ];
    let mut p1 = SysinfoProvider::with_source(src1);
    assert_eq!(text(&p1.read()["net.name"]), "Wi-Fi · 100 Mbps");

    let mut src2 = FakeSysinfoSource::default();
    src2.if_stats = vec![
        ("Ethernet".into(), NetIfStat { is_up: true, speed_mbps: 1000 }),
        ("Wi-Fi".into(), NetIfStat { is_up: true, speed_mbps: 100 }),
    ];
    let mut p2 = SysinfoProvider::with_source(src2);
    assert_eq!(text(&p2.read()["net.name"]), "Ethernet · 1 Gbps");
}

#[test]
fn test_disconnected_adapter_is_still_declared_and_serves_rate() {
    let mut src = FakeSysinfoSource::default();
    src.nics = vec![
        ("Ethernet".into(), NetCounter { bytes_recv: 1000, bytes_sent: 500 }),
        ("Wi-Fi Desconectada".into(), NetCounter { bytes_recv: 0, bytes_sent: 0 }),
    ];
    src.if_stats = vec![
        ("Ethernet".into(), NetIfStat { is_up: true, speed_mbps: 1000 }),
        ("Wi-Fi Desconectada".into(), NetIfStat { is_up: false, speed_mbps: 0 }),
    ];
    let mut p = SysinfoProvider::with_source(src);
    let metrics = p.metrics();
    assert!(metrics.contains(&"net.wi-fi-desconectada.down".to_string()));
    assert!(metrics.contains(&"net.wi-fi-desconectada.up".to_string()));
    let sample = p.read();
    assert_eq!(num(&sample["net.wi-fi-desconectada.down"]), 0.0);
    assert_eq!(num(&sample["net.wi-fi-desconectada.up"]), 0.0);
}

#[test]
fn test_vanished_adapter_serves_absent_rate_none() {
    let mut src = FakeSysinfoSource::default();
    src.nics = vec![
        ("Ethernet".into(), NetCounter { bytes_recv: 1000, bytes_sent: 500 }),
        ("WireGuard".into(), NetCounter { bytes_recv: 2000, bytes_sent: 1000 }),
    ];
    let mut p = SysinfoProvider::with_source(src);
    let first = p.read();
    assert!(first.contains_key("net.wireguard.down"));

    // El adaptador desaparece de las lecturas subsecuentes
    p.source_mut().remove_nic("WireGuard");
    let second = p.read();
    assert_eq!(second.get("net.wireguard.down"), None);
    assert_eq!(second.get("net.wireguard.up"), None);
    assert!(second.contains_key("net.ethernet.down"));
}

#[test]
fn test_real_sysinfo_provider_net_keys() {
    let mut p = SysinfoProvider::new();
    let sample = p.read();
    let mut keys: Vec<String> = sample
        .keys()
        .filter(|k| k.starts_with("net."))
        .cloned()
        .collect();
    keys.sort();
    println!("RUST_NET_KEYS: {:?}", keys);
    assert!(keys.contains(&"net.down".to_string()));
    assert!(keys.contains(&"net.up".to_string()));
    assert!(keys.contains(&"net.name".to_string()));
}

