use serde_json::Value;
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

pub const PERIODO: f64 = 5.0;
pub const VIEJO: f64 = 30.0;

pub struct StatusFile {
    path: PathBuf,
    clock: Box<dyn Fn() -> f64 + Send + Sync>,
}

impl StatusFile {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self::with_clock(path, || {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs_f64()
        })
    }

    pub fn with_clock(
        path: impl Into<PathBuf>,
        clock: impl Fn() -> f64 + Send + Sync + 'static,
    ) -> Self {
        Self {
            path: path.into(),
            clock: Box::new(clock),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn write(&self, state: &Value) -> bool {
        let Some(mut data) = state.as_object().cloned() else {
            return false;
        };
        data.insert("ts".into(), Value::from((self.clock)()));
        data.insert("pid".into(), Value::from(std::process::id()));
        let Ok(bytes) = serde_json::to_vec(&data) else {
            return false;
        };
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let Some(name) = self.path.file_name() else {
            return false;
        };
        let mut tmp_name = name.to_os_string();
        tmp_name.push(format!(
            ".{}.{}.tmp",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let tmp = self.path.with_file_name(tmp_name);
        let result = (|| -> std::io::Result<()> {
            let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
            file.write_all(&bytes)?;
            file.flush()?;
            drop(file);
            // rename reemplaza el destino atómicamente también en Windows.
            fs::rename(&tmp, &self.path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result.is_ok()
    }

    pub fn read(&self) -> Option<Value> {
        serde_json::from_slice(&fs::read(&self.path).ok()?).ok()
    }
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(v) => *v,
        Value::Number(v) => v.as_f64().is_some_and(|n| n != 0.0),
        Value::String(v) => !v.is_empty(),
        Value::Array(v) => !v.is_empty(),
        Value::Object(v) => !v.is_empty(),
    }
}

fn display(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn fallback(v: &Value, default: &str) -> String {
    if truthy(v) {
        display(v)
    } else {
        default.into()
    }
}

fn fps(v: &Value) -> String {
    let Some(n) = v.as_f64() else {
        return "?".into();
    };
    if n == 0.0 {
        return if n.is_sign_negative() {
            "-0".into()
        } else {
            "0".into()
        };
    }
    // :g en Python usa seis cifras significativas y decide el exponente después de redondear.
    let scientific = format!("{n:.5e}");
    let (mantissa, exponent) = scientific.split_once('e').unwrap();
    let exp: i32 = exponent.parse().unwrap();
    if !(-4..6).contains(&exp) {
        format!(
            "{}e{exp:+03}",
            mantissa.trim_end_matches('0').trim_end_matches('.')
        )
    } else {
        let decimals = (5 - exp).max(0) as usize;
        let fixed = format!("{n:.decimals$}");
        if decimals == 0 {
            fixed
        } else {
            fixed.trim_end_matches('0').trim_end_matches('.').into()
        }
    }
}

pub fn describe(state: &Value, now: f64, alive: bool) -> (String, i32) {
    if !truthy(state) {
        return ("the panel is not running (there is no status file). Start it with the PanelVitals task or with 'vmaxpanelw.exe --bandeja'.".into(), 1);
    }
    let timestamp = state["ts"]
        .as_f64()
        .or_else(|| state["ts"].as_str()?.parse().ok())
        .unwrap_or(0.0);
    let age = (now - timestamp).max(0.0);
    let pid = display(&state["pid"]);
    let running = truthy(&state["running"]);
    let mut lines = Vec::new();
    if !alive {
        lines.push(format!("process {pid}, which wrote this, NO LONGER EXISTS: what follows is the last snapshot before it went away."));
    }
    let head = if truthy(&state["paused"]) {
        "PAUSED (the port is free)"
    } else if running {
        "drawing"
    } else {
        "STOPPED"
    };
    lines.push(format!(
        "{head} - profile {}, panel {}, {} frames, {} fps",
        fallback(&state["profile"], "?"),
        fallback(&state["panel"], "?"),
        fallback(&state["frames"], "0"),
        fps(&state["fps"])
    ));
    if truthy(&state["reconnects"]) {
        lines.push(format!("{} reconnection(s) since it started - the panel re-does the handshake on each one, which looks like a restart", display(&state["reconnects"])));
    }
    lines.push(format!("published {age:.0} s ago (pid {pid})"));
    if age > VIEJO && running {
        lines.push(format!("CAREFUL: it should publish every {PERIODO:.0} s. At {age:.0} s behind, the engine may be stuck."));
    }
    if let Some(problems) = state["problems"].as_array() {
        for problem in problems {
            lines.push(format!("  - {}", display(problem)));
        }
    }
    // cli.py calcula el código sólo con running, aunque el proceso ya no exista.
    (lines.join("\n"), if running { 0 } else { 1 })
}
