//! Armado del registro real de esta máquina.
//!
//! Va aparte del CLI porque lo usan tres entradas (CLI, bandeja y vista previa del editor).

use std::path::Path;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Context;

use crate::paths::Anchor;
use crate::providers::wmi_provider::WmiProvider;
use crate::providers::{
    CpuLhmProvider, DEFAULT_WARMUP, Gsa1Provider, LhmProvider, MoboProvider, MsrProvider,
    PdhProvider, Registry, SidecarClient, SmbiosProvider, SysinfoProvider,
};

/// (registro, cliente). El que llama cierra los dos.
pub fn build_registry(script: &Path, warmup: f64) -> (Registry, Option<SidecarClient>) {
    let client = SidecarClient::new(script).start();
    if !client.wait_ready(warmup) {
        eprintln!(
            "warning: the sidecar delivered no data; hardware sensors will be unavailable"
        );
    }
    let registry = Registry::new(vec![
        Box::new(SysinfoProvider::new()),
        Box::new(Gsa1Provider::new(&client)),
        Box::new(PdhProvider::new(&client)),
        Box::new(LhmProvider::new(&client)),
        Box::new(SmbiosProvider::new(&client)),
        Box::new(CpuLhmProvider::new(&client)),
        Box::new(MoboProvider::new(&client)),
        Box::new(WmiProvider::new()),
        Box::new(MsrProvider::new()),
    ]);
    (registry, Some(client))
}

/// Sin sidecar: sysinfo y WMI, que no necesitan DLLs ni elevación (vista previa de layouts).
pub fn build_registry_without_sensors() -> Registry {
    Registry::new(vec![
        Box::new(SysinfoProvider::new()),
        Box::new(WmiProvider::new()),
    ])
}

fn esperar_hasta(epoch: f64) {
    let ahora = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64();
    if epoch > ahora {
        thread::sleep(Duration::from_secs_f64((epoch - ahora).min(60.0)));
    }
}

/// Escribe una muestra en JSON (`--volcar-metricas`, para la paridad con Python).
///
/// `VMAXPANEL_VOLCAR_EN` (segundos Unix) fija el instante de la lectura, para que las dos
/// versiones lean en el mismo segundo.
pub fn volcar_metricas(path: &Path) -> anyhow::Result<()> {
    let script = Anchor::from_exe()?.sidecar_script();
    let (mut registry, client) = build_registry(&script, DEFAULT_WARMUP);
    let en: Option<f64> = std::env::var("VMAXPANEL_VOLCAR_EN")
        .ok()
        .and_then(|v| v.parse().ok());

    // La primera lectura ceba las tasas (CPU, red); vale la segunda, un segundo después.
    if let Some(en) = en {
        esperar_hasta(en - 1.0);
    }
    registry.read();
    match en {
        Some(en) => esperar_hasta(en),
        None => thread::sleep(Duration::from_secs(1)),
    }
    let sample = registry.read();
    for (mid, motivo) in registry.unavailable() {
        eprintln!("no disponible: {mid}: {motivo}");
    }

    registry.close();
    if let Some(client) = client {
        client.close();
    }
    let json = serde_json::to_string_pretty(&sample)?;
    std::fs::write(path, json).with_context(|| format!("no se pudo escribir {}", path.display()))
}
