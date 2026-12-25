use vmaxpanel::layout::model::{Rule, TextWidget};
use vmaxpanel::metrics::Value;
use vmaxpanel::render::text_format::*;

fn text_widget(format: &str, humanize: &str, rules: Vec<Rule>) -> TextWidget {
    TextWidget {
        id: "w".to_string(),
        x: 10,
        y: 10,
        metric: "cpu.load".to_string(),
        font: "m".to_string(),
        color: "#FFFFFF".to_string(),
        format: format.to_string(),
        align: "left".to_string(),
        humanize: humanize.to_string(),
        rules,
    }
}

fn default_widget() -> TextWidget {
    text_widget("{:.1f}%", "none", Vec::new())
}

#[test]
fn test_format_value_formats_numbers() {
    let w = default_widget();
    assert_eq!(format_value(&w, Some(&Value::Num(12.34))), "12.3%");
}

#[test]
fn test_format_value_dashes_none_and_unavailable() {
    let w = default_widget();
    assert_eq!(format_value(&w, None), "--%");
}

#[test]
fn test_format_value_keeps_the_suffix_outside_the_field() {
    let w = text_widget("{:.0f} MHz", "none", Vec::new());
    assert_eq!(format_value(&w, Some(&Value::Num(4080.0))), "4080 MHz");
    assert_eq!(format_value(&w, None), "-- MHz");
}

#[test]
fn test_format_value_passes_text_metrics_through() {
    let mut w = text_widget("{}", "none", Vec::new());
    w.metric = "cpu.name".to_string();
    assert_eq!(
        format_value(&w, Some(&Value::Text("INTEL CORE i5".to_string()))),
        "INTEL CORE i5"
    );
}

#[test]
fn test_format_value_survives_a_type_mismatch() {
    let w = text_widget("{:.1f}", "none", Vec::new());
    assert_eq!(
        format_value(&w, Some(&Value::Text("no numerico".to_string()))),
        "--"
    );
}

#[test]
fn test_color_for_applies_the_first_matching_rule() {
    let w = text_widget(
        "{:.1f}%",
        "none",
        vec![
            Rule::new(">", 85.0, "#FF4444"),
            Rule::new(">", 60.0, "#FFAA00"),
        ],
    );
    assert_eq!(color_for(&w, Some(&Value::Num(40.0))), "#FFFFFF");
    assert_eq!(color_for(&w, Some(&Value::Num(70.0))), "#FFAA00");
    assert_eq!(color_for(&w, Some(&Value::Num(90.0))), "#FF4444");
}

#[test]
fn test_color_for_ignores_rules_on_unavailable() {
    let w = text_widget(
        "{:.1f}%",
        "none",
        vec![Rule::new(">", 85.0, "#FF4444")],
    );
    assert_eq!(color_for(&w, None), "#FFFFFF");
}

#[test]
fn test_format_value_dashes_survive_a_repr_conversion() {
    let w = text_widget("{!r} MHz", "none", Vec::new());
    assert_eq!(format_value(&w, None), "-- MHz");
}

#[test]
fn test_format_value_dashes_survive_a_str_conversion() {
    let w = text_widget("{!s} MHz", "none", Vec::new());
    assert_eq!(format_value(&w, None), "-- MHz");
}

#[test]
fn test_human_rate_scales_the_unit() {
    assert_eq!(human_rate(500.0), "500 B/s");
    assert_eq!(human_rate(2048.0), "2 KB/s");
    assert_eq!(human_rate(5.0 * 1_048_576.0), "5.0 MB/s");
}

#[test]
fn test_humanize_rate_replaces_the_format() {
    let mut w = text_widget("{}", "rate", Vec::new());
    w.metric = "net.down".to_string();
    assert_eq!(format_value(&w, Some(&Value::Num(1258291.0))), "1.2 MB/s");
}

#[test]
fn test_humanize_dashes_on_missing_value() {
    let mut w = text_widget("{}", "rate", Vec::new());
    w.metric = "net.down".to_string();
    assert_eq!(format_value(&w, None), DASH);
}

#[test]
fn test_humanize_bytes_uses_binary_units() {
    let mut w = text_widget("{}", "bytes", Vec::new());
    w.metric = "mem.used".to_string();
    assert_eq!(
        format_value(&w, Some(&Value::Num(3221225472.0))),
        "3.0 GiB"
    );
}

#[test]
fn test_unknown_humanizer_falls_back_to_format() {
    let w = text_widget("{:.0f}", "inventado", Vec::new());
    assert_eq!(format_value(&w, Some(&Value::Num(7.0))), "7");
}

#[test]
fn test_human_duration_reads_like_a_person_says_it() {
    assert_eq!(human_duration(45.0), "45s");
    assert_eq!(human_duration(90.0), "1m 30s");
    assert_eq!(human_duration(3600.0), "1h 0m");
    assert_eq!(human_duration(33098.0), "9h 11m");
    assert_eq!(human_duration(90000.0), "1d 1h");
    assert_eq!(human_duration(0.0), "0s");
}

#[test]
fn test_humanize_duration_is_available_to_a_text_widget() {
    let mut w = text_widget("{}", "duration", Vec::new());
    w.metric = "sys.uptime".to_string();
    assert_eq!(format_value(&w, Some(&Value::Num(33098.0))), "9h 11m");
    assert_eq!(format_value(&w, None), DASH);
}

// Python: "{0:.0f} W".format(1234.5) == "1234 W"
#[test]
fn test_an_explicit_field_index_zero_is_accepted() {
    let w = text_widget("{0:.0f} W", "none", Vec::new());
    assert_eq!(format_value(&w, Some(&Value::Num(1234.5))), "1234 W");
}
