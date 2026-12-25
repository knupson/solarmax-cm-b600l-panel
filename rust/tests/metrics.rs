use vmaxpanel::metrics::*;

// no aplica: test_unavailable_is_falsy_and_singleton; Sample usa ausencia, sin objetos singleton de Python.
// no aplica: test_is_metric_rejects_a_non_string_instead_of_raising; &str impide esos argumentos al compilar.

#[test]
fn test_core_metrics_are_registered() {
    for id in [
        "cpu.load",
        "cpu.temp",
        "gpu.load",
        "mem.used",
        "net.down",
        "clock.time",
        "cpu.name",
    ] {
        assert!(METRICS.iter().any(|s| s.id == id));
    }
}
#[test]
fn test_metric_spec_shape() {
    let s = spec_for("cpu.load").unwrap();
    assert_eq!(
        (&*s.unit, &*s.kind, s.min, s.max),
        ("%", "number", Some(0.0), Some(100.0))
    );
}
#[test]
fn test_name_metrics_are_text_kind() {
    for id in ["cpu.name", "clock.time"] {
        assert_eq!(spec_for(id).unwrap().kind, "text");
    }
}
#[test]
fn test_disk_metrics_are_positional() {
    assert_eq!(disk_metric(0).unwrap(), "disk.temp.0");
    for id in ["disk.temp.0", "disk.temp.7"] {
        assert!(is_metric(id));
    }
    for id in ["disk.temp.x", "cpu.powr"] {
        assert!(!is_metric(id));
    }
}
#[test]
fn test_the_disk_name_is_a_text_metric_with_the_index_in_its_label() {
    for id in ["disk.name.0", "disk.name.7"] {
        assert!(is_metric(id));
    }
    for id in ["disk.name.x", "disk.name."] {
        assert!(!is_metric(id));
    }
    let s = spec_for("disk.name.2").unwrap();
    assert_eq!(s.kind, "text");
    assert!(s.label.contains('2'));
    assert_ne!(s.label, spec_for("disk.name.3").unwrap().label);
    assert_eq!(group_for("disk.name.0"), "Disks");
}
#[test]
fn test_mem_speed_is_a_known_metric() {
    assert!(is_metric("mem.speed"));
    let s = spec_for("mem.speed").unwrap();
    assert_eq!((&*s.kind, &*s.unit), ("number", "MT/s"));
}
#[test]
fn test_short_cpu_name_on_real_strings() {
    for (raw, expected) in [
        ("12th Gen Intel(R) Core(TM) i5-12400F", "Core i5-12400F"),
        ("Intel(R) Core(TM) i7-9750H CPU @ 2.60GHz", "Core i7-9750H"),
        ("13th Gen Intel(R) Core(TM) i9-13900K", "Core i9-13900K"),
        ("AMD Ryzen 5 5600X 6-Core Processor", "Ryzen 5 5600X"),
        ("AMD Ryzen 9 7950X3D 16-Core Processor", "Ryzen 9 7950X3D"),
        ("Intel(R) Xeon(R) E-2288G CPU @ 3.70GHz", "Xeon E-2288G"),
    ] {
        assert_eq!(short_cpu_name(raw), expected, "{raw}");
    }
}
#[test]
fn test_short_cpu_name_leaves_an_unknown_string_usable() {
    assert_eq!(short_cpu_name("Cortex-A72"), "Cortex-A72");
    assert_eq!(short_cpu_name(""), "");
    // no aplica: None no puede pasarse como &str.
}
#[test]
fn test_cpu_name_short_is_a_registered_text_metric() {
    assert!(is_metric("cpu.name_short"));
    assert_eq!(spec_for("cpu.name_short").unwrap().kind, "text");
}
#[test]
fn test_volume_metrics_are_valid_and_have_a_friendly_label() {
    assert!(is_metric("vol.C.free"));
    assert!(is_metric("vol.D.load"));
    let s = spec_for("vol.C.free").unwrap();
    assert_eq!((&*s.kind, &*s.unit), ("number", "GiB"));
    assert!(s.label.contains("C:"));
    let s = spec_for("vol.D.load").unwrap();
    assert_eq!((s.min, s.max, &*s.unit), (Some(0.0), Some(100.0), "%"));
}
#[test]
fn test_core_metrics_are_valid_per_core() {
    for id in ["core.0.temp", "core.11.load", "core.3.clock"] {
        assert!(is_metric(id));
    }
    let s = spec_for("core.3.temp").unwrap();
    assert!(s.label.contains('3'));
    assert_eq!(s.unit, "°C");
}
#[test]
fn test_fan_and_motherboard_metrics_are_valid() {
    assert!(is_metric("fan.1.rpm"));
    assert!(is_metric("mb.temp.2"));
    assert_eq!(spec_for("fan.1.rpm").unwrap().unit, "RPM");
    assert_eq!(spec_for("mb.temp.2").unwrap().unit, "°C");
}
#[test]
fn test_motherboard_sensor_names_are_text_metrics() {
    assert!(is_metric("mb.temp.name.0"));
    let s = spec_for("mb.temp.name.3").unwrap();
    assert_eq!(s.kind, "text");
    assert!(s.label.contains('3'));
    assert_eq!(group_for("mb.temp.name.0"), "Motherboard");
    assert_eq!(mb_temp_name_index("mb.temp.name.4"), Some(4));
    assert_eq!(spec_for("mb.temp.3").unwrap().kind, "number");
    for bad in ["mb.temp.name", "mb.temp.name.x", "mb.temp.name."] {
        assert!(!is_metric(bad));
        assert_eq!(mb_temp_name_index(bad), None);
    }
    // no aplica: los argumentos 7 y None quedan excluidos por &str.
}
#[test]
fn test_network_metrics_per_adapter_accept_a_slug() {
    assert!(is_metric("net.ethernet.down"));
    assert!(is_metric("net.wi-fi-2.up"));
    assert!(!is_metric("net.Ethernet 2.down"));
    assert_eq!(spec_for("net.ethernet.down").unwrap().unit, "B/s");
}
#[test]
fn test_unknown_families_are_still_rejected() {
    for bad in [
        "vol.C.inventado",
        "vol..free",
        "core.x.temp",
        "fan.rpm",
        "mb.temp",
        "net.eth.sideways",
        "vol.CC.free",
    ] {
        assert!(!is_metric(bad));
        assert_eq!(spec_for(bad), None);
    }
}
#[test]
fn test_the_slug_helper_is_reversible_enough_to_be_readable() {
    for (s, expected) in [
        ("Ethernet", "ethernet"),
        ("Wi-Fi 2", "wi-fi-2"),
        (
            "Realtek PCIe GbE Family Controller",
            "realtek-pcie-gbe-family-controller",
        ),
    ] {
        assert_eq!(slug(s), expected);
    }
}
#[test]
fn test_registered_metrics_have_unique_labels() {
    let labels: std::collections::BTreeSet<_> = METRICS.iter().map(|s| &s.label).collect();
    assert_eq!(labels.len(), METRICS.len());
}
#[test]
fn test_group_names_are_friendly_not_id_prefixes() {
    for (id, expected) in [
        ("net.down", "Network"),
        ("mem.load", "RAM"),
        ("clock.time", "Clock"),
        ("disk.temp.1", "Disks"),
        ("vol.C.free", "Disks"),
        ("core.2.temp", "CPU cores"),
        ("fan.1.rpm", "Fans"),
        ("mb.temp.0", "Motherboard"),
        ("sys.uptime", "System"),
        ("cpu.load", "CPU"),
        ("gpu.load", "GPU"),
        ("inventado.algo", "INVENTADO"),
    ] {
        assert_eq!(group_for(id), expected);
    }
}
#[test]
fn test_every_registered_metric_is_covered_by_this_file() {
    for s in METRICS.iter() {
        assert!(is_metric(&s.id));
        assert_eq!(spec_for(&s.id).as_ref(), Some(s));
        assert!(!s.label.is_empty());
        assert!(["number", "text"].contains(&s.kind.as_ref()));
        assert_ne!(group_for(&s.id), "OTRAS");
    }
}
#[test]
fn test_disk_metric_and_is_metric_agree() {
    for n in [0, 1, 7, 99] {
        assert!(is_metric(&disk_metric(n).unwrap()));
    }
    for n in [-1, -5] {
        assert!(disk_metric(n).is_err());
    }
}
#[test]
fn test_every_metric_the_shipped_profiles_use_exists() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../vmaxpanel/profiles");
    let mut count = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        count += 1;
        let raw: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let ids: Vec<_> = raw["widgets"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|w| w.get("metric"))
            .collect();
        assert!(!ids.is_empty());
        for id in ids {
            assert!(is_metric(id.as_str().unwrap()), "{}: {id}", path.display());
        }
    }
    assert!(count > 0);
}
#[test]
fn test_every_metric_spec_is_complete() {
    for s in METRICS.iter() {
        assert!(!s.label.trim().is_empty());
        assert!(!s.kind.is_empty());
        if let (Some(lo), Some(hi)) = (s.min, s.max) {
            assert!(hi > lo);
        }
    }
}
#[test]
fn test_the_motherboard_model_is_a_known_metric() {
    assert!(is_metric("mb.name"));
    assert_eq!(spec_for("mb.name").unwrap().kind, "text");
}
#[test]
fn slug_normaliza_unicode_y_omite_caracteres_sin_equivalente_ascii() {
    assert_eq!(
        slug("  Conexión — Ñandú / ﬁ ² Ａ 😀"),
        "conexion-nandu-fi-2-a"
    );
    assert_eq!(slug("a😀b"), "ab");
    assert_eq!(slug("---"), "");
}
#[test]
fn muestra_preserva_numeros_y_texto() {
    let sample = Sample::from([
        ("cpu.load".into(), Value::Num(25.0)),
        ("cpu.name".into(), Value::Text("CPU".into())),
    ]);
    assert_eq!(sample.get("cpu.temp"), None);
    assert_eq!(sample["cpu.load"], Value::Num(25.0));
}
#[test]
fn nombres_cpu_coinciden_con_python_incluidos_blancos_y_marcas() {
    let cases: Vec<(String, String)> =
        serde_json::from_str(include_str!("fixtures/cpu-python.json")).unwrap();
    for (raw, expected) in cases {
        assert_eq!(short_cpu_name(&raw), expected, "{raw:?}");
    }
}
#[test]
fn catalogo_y_familias_coinciden_con_python() {
    let cases: Vec<(String, Option<serde_json::Value>, String)> =
        serde_json::from_str(include_str!("fixtures/metrics-python.json")).unwrap();
    for (id, expected, group) in cases {
        assert_eq!(group_for(&id), group);
        assert_eq!(is_metric(&id), expected.is_some());
        match (spec_for(&id), expected) {
            (Some(s), Some(v)) => {
                assert_eq!(s.id, v["id"].as_str().unwrap());
                assert_eq!(s.label, v["label"].as_str().unwrap());
                assert_eq!(s.unit, v["unit"].as_str().unwrap());
                assert_eq!(s.kind, v["kind"].as_str().unwrap());
                assert_eq!(s.min, v["min"].as_f64());
                assert_eq!(s.max, v["max"].as_f64());
            }
            (None, None) => {}
            other => panic!("{id}: {other:?}"),
        }
    }
    assert_eq!(mb_temp_name_index("mb.temp.name.٤"), Some(4));
    assert_eq!(
        mb_temp_name_index("mb.temp.name.999999999999999999999999999999999"),
        None
    );
}
