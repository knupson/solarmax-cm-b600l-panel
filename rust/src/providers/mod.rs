pub mod msr;
pub mod registry;
pub mod setup;
pub mod sidecar;
pub mod sidecar_providers;
pub mod sysinfo_provider;
pub mod wmi_provider;

use std::collections::BTreeMap;

use crate::metrics::{MetricSpec, Sample};

pub use msr::MsrProvider;
pub use registry::{NO_PROVIDER, PROVIDER_PRIORITY, Registry, Unavailable};
pub use setup::{build_registry, build_registry_without_sensors, volcar_metricas};
pub use sidecar::{
    BACKOFF, CREATE_NO_WINDOW, DEFAULT_WARMUP, FakeProc, KILL_TIMEOUT, RealSidecarProcess,
    SALIDA_ORDENADA, STALE_AFTER, SidecarClient, SidecarProcess, VirtualClock, kill_proc,
    nombre_evento, pedir_salida,
};
pub use sidecar_providers::{
    CpuLhmProvider, Gsa1Provider, LhmProvider, MoboProvider, NOMBRES_POR_PLACA, PdhProvider,
    SmbiosProvider,
};
pub use sysinfo_provider::{
    FORMATO_FECHA, FakeSysinfoSource, MemorySample, NetCounter, NetIfStat, PsutilProvider,
    RealSysinfoSource, SysinfoProvider, SysinfoSource, strftime_local,
};
pub use wmi_provider::WmiProvider;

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
