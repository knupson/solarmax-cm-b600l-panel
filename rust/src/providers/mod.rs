pub mod msr;
pub mod registry;
pub mod sysinfo_provider;

use std::collections::BTreeMap;

use crate::metrics::{MetricSpec, Sample};

pub use msr::MsrProvider;
pub use registry::{NO_PROVIDER, PROVIDER_PRIORITY, Registry};
pub use sysinfo_provider::{
    FORMATO_FECHA, FakeSysinfoSource, MemorySample, NetCounter, NetIfStat, PsutilProvider,
    RealSysinfoSource, SysinfoProvider, SysinfoSource, strftime_local,
};

/// Contrato de un provider de sensores (sólo lectura).
pub trait Provider: Send {
    fn name(&self) -> &str;

    fn id(&self) -> &str {
        self.name()
    }

    fn unavailable_reason(&self) -> Option<&str> {
        None
    }

    fn probe(&mut self) -> bool;

    fn metrics(&self) -> Vec<String>;

    fn read(&mut self) -> Sample;

    fn try_read(&mut self) -> Result<Sample, String> {
        Ok(self.read())
    }

    // En Python catalog() devuelve id -> MetricSpec y groups() devuelve id -> dispositivo.
    fn catalog(&self) -> BTreeMap<String, MetricSpec> {
        BTreeMap::new()
    }

    fn groups(&self) -> BTreeMap<String, String> {
        BTreeMap::new()
    }

    fn close(&mut self) {}
}
