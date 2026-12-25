use crate::metrics::Sample;
use crate::providers::Provider;

pub const MSR_UNAVAILABLE_REASON: &str =
    "comes from the optional LibreHardwareMonitor DLL, which is not installed: see `--diagnose`";

#[derive(Debug, Default, Clone)]
pub struct MsrProvider {
    unavailable_reason: Option<String>,
}

impl MsrProvider {
    pub fn new() -> Self {
        Self {
            unavailable_reason: None,
        }
    }
}

impl Provider for MsrProvider {
    fn name(&self) -> &str {
        "msr"
    }

    fn unavailable_reason(&self) -> Option<&str> {
        self.unavailable_reason.as_deref()
    }

    fn probe(&mut self) -> bool {
        self.unavailable_reason = Some(MSR_UNAVAILABLE_REASON.to_string());
        false
    }

    fn metrics(&self) -> Vec<String> {
        vec!["cpu.power".into(), "cpu.fan".into()]
    }

    fn read(&mut self) -> Sample {
        Sample::new()
    }
}
