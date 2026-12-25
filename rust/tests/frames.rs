use std::path::{Path, PathBuf};
use vmaxpanel::{
    layout::loader,
    metrics::{Sample, Value},
    paths::Anchor,
    render::{
        fonts::FontResolver,
        renderer::{History, Renderer},
    },
};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}
fn sample() -> Sample {
    let raw: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/frame-sample.json")).unwrap();
    raw.as_object()
        .unwrap()
        .iter()
        .filter_map(|(id, v)| {
            let value = if let Some(n) = v.as_f64() {
                Value::Num(n)
            } else if let Some(s) = v.as_str() {
                Value::Text(s.into())
            } else {
                return None;
            };
            Some((id.clone(), value))
        })
        .collect()
}

#[test]
fn generar_frames_de_paridad() {
    let root = root();
    let out = root.join("rust/target/frames-rust");
    std::fs::create_dir_all(&out).unwrap();
    let anchor = Anchor::at(&root);
    let sample = sample();
    for name in ["vitals", "apex", "apex-es", "embers"] {
        let mut layout = loader::load(anchor.profiles_dir().join(format!("{name}.json"))).unwrap();
        if layout.background.type_ == "video" {
            layout.background.type_ = "solid".into();
            layout.background.src = None;
        }
        let mut renderer = Renderer::new(layout, FontResolver::new(vec![]), &anchor);
        let frame = renderer.frame(&sample, &History::default(), 0.0);
        let reference =
            image::open(root.join(format!("rust/tests/fixtures/frames-python/{name}.png")))
                .unwrap()
                .to_rgb8();
        assert_eq!((frame.width(), frame.height()), reference.dimensions());
        let mut sums = [0_u64; 3];
        for (a, b) in frame.pixels().iter().zip(reference.pixels()) {
            let a = a.demultiply();
            let a = [a.red(), a.green(), a.blue()];
            for c in 0..3 {
                sums[c] += a[c].abs_diff(b[c]) as u64;
            }
        }
        let means = sums.map(|s| s as f64 / (frame.width() * frame.height()) as f64);
        assert!(
            means.iter().all(|m| *m <= 15.0),
            "{name}: diferencia media por canal {means:?}"
        );
        // El PNG se guarda sin rotación, como --save en Python.
        frame.save_png(out.join(format!("{name}.png"))).unwrap();
    }
}
