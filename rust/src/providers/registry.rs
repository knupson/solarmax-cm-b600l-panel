use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};

use crate::metrics::{MetricSpec, Sample, group_for, is_metric, spec_for};
use crate::providers::Provider;

// Más específico primero: gsa1 antes de cpulhm porque lee el sensor de placa cercano al BIOS.
pub const PROVIDER_PRIORITY: &[&str] = &[
    "gsa1", "cpulhm", "mobo", "msr", "pdh", "lhm", "smbios", "wmi", "psutil",
];

pub const NO_PROVIDER: &str = "no provider on this machine serves this metric";

/// métrica -> motivo, en el orden de Python: prioridad de provider y, detrás, lo
/// que se degradó en la última lectura.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Unavailable(Vec<(String, String)>);

impl Unavailable {
    pub fn get(&self, mid: &str) -> Option<&String> {
        self.0.iter().find(|(m, _)| m == mid).map(|(_, r)| r)
    }
    pub fn contains_key(&self, mid: &str) -> bool {
        self.get(mid).is_some()
    }
    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.0.iter().map(|(m, _)| m)
    }
    pub fn iter(&self) -> impl Iterator<Item = (&String, &String)> {
        self.0.iter().map(|(m, r)| (m, r))
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    // Como un dict: la clave que ya está conserva su lugar.
    fn set_default(&mut self, mid: &str, motivo: &str) {
        if !self.contains_key(mid) {
            self.0.push((mid.to_owned(), motivo.to_owned()));
        }
    }
    fn set(&mut self, mid: &str, motivo: &str) {
        match self.0.iter_mut().find(|(m, _)| m == mid) {
            Some(e) => e.1 = motivo.to_owned(),
            None => self.0.push((mid.to_owned(), motivo.to_owned())),
        }
    }
    fn remove(&mut self, mid: &str) {
        self.0.retain(|(m, _)| m != mid);
    }
}

impl std::ops::Index<&str> for Unavailable {
    type Output = String;
    fn index(&self, mid: &str) -> &String {
        self.get(mid).expect("métrica sin motivo")
    }
}

impl IntoIterator for Unavailable {
    type Item = (String, String);
    type IntoIter = std::vec::IntoIter<(String, String)>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

pub struct Registry {
    providers: Vec<Box<dyn Provider>>,
    available: Vec<usize>,
    reasons: Unavailable,
    resolution: BTreeMap<String, String>,
    servers: BTreeMap<String, Vec<String>>,
    // Orden de inserción de `servers` en Python (un dict): manda en `degraded`.
    served_order: Vec<String>,
    degraded: Unavailable,
}

impl Registry {
    pub fn new(providers: Vec<Box<dyn Provider>>) -> Self {
        Self::try_new(providers).unwrap_or_else(|e| panic!("{e}"))
    }

    pub fn try_new(mut providers: Vec<Box<dyn Provider>>) -> Result<Self, String> {
        // metrics() se fija una sola vez al construir el registro, igual que en Python.
        for p in &providers {
            for mid in p.metrics() {
                if !is_metric(&mid) {
                    return Err(format!(
                        "provider {:?} declares an unknown metric: {:?}",
                        p.name(),
                        mid
                    ));
                }
            }
        }

        providers.sort_by_key(|p| Self::rank(p.name()));

        let mut available = Vec::new();
        let mut reasons = Unavailable::default();
        let mut pinned_metrics: Vec<Vec<String>> = Vec::with_capacity(providers.len());

        for (idx, p) in providers.iter_mut().enumerate() {
            let probe_res = catch_unwind(AssertUnwindSafe(|| p.probe()));
            let (ok, probe_err) = match probe_res {
                Ok(ok) => (ok, None),
                Err(payload) => (
                    false,
                    Some(format!("detection failed: {}", panic_message(&payload))),
                ),
            };
            let mids = deduplicate(p.metrics());
            if ok {
                available.push(idx);
            } else {
                let reason = probe_err
                    .or_else(|| {
                        p.unavailable_reason()
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                    })
                    .unwrap_or_else(|| NO_PROVIDER.to_string());
                for mid in &mids {
                    reasons.set_default(mid, &reason);
                }
            }
            pinned_metrics.push(mids);
        }

        let mut servers: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut resolution: BTreeMap<String, String> = BTreeMap::new();

        let mut served_order = Vec::new();

        for &idx in &available {
            let pid = providers[idx].name().to_string();
            for mid in &pinned_metrics[idx] {
                if !servers.contains_key(mid) {
                    served_order.push(mid.clone());
                }
                servers.entry(mid.clone()).or_default().push(pid.clone());
                resolution.entry(mid.clone()).or_insert_with(|| pid.clone());
                reasons.remove(mid);
            }
        }

        Ok(Self {
            providers,
            available,
            reasons,
            resolution,
            servers,
            served_order,
            degraded: Unavailable::default(),
        })
    }

    fn rank(id: &str) -> usize {
        PROVIDER_PRIORITY
            .iter()
            .position(|&known| known == id)
            .unwrap_or(PROVIDER_PRIORITY.len())
    }

    pub fn resolution(&self) -> BTreeMap<String, String> {
        self.resolution
            .iter()
            .filter(|(m, _)| !self.degraded.contains_key(m))
            .map(|(m, pid)| (m.clone(), pid.clone()))
            .collect()
    }

    pub fn catalog(&self) -> BTreeMap<String, MetricSpec> {
        let mut cat = BTreeMap::new();
        for mid in self.servers.keys() {
            if let Some(base) = spec_for(mid) {
                cat.insert(mid.clone(), base);
            }
        }
        for &idx in &self.available {
            let p = &self.providers[idx];
            if let Ok(extra) = catch_unwind(AssertUnwindSafe(|| p.catalog())) {
                cat.extend(extra);
            }
        }
        cat
    }

    pub fn groups(&self) -> BTreeMap<String, String> {
        let mut g = BTreeMap::new();
        for mid in self.servers.keys() {
            g.insert(mid.clone(), group_for(mid).into_owned());
        }
        for &idx in &self.available {
            let p = &self.providers[idx];
            if let Ok(extra) = catch_unwind(AssertUnwindSafe(|| p.groups())) {
                g.extend(extra);
            }
        }
        g
    }

    pub fn unavailable(&self) -> Unavailable {
        let mut out = self.reasons.clone();
        for (k, v) in self.degraded.iter() {
            out.set(k, v);
        }
        out
    }

    pub fn read(&mut self) -> Sample {
        let mut samples: BTreeMap<String, Sample> = BTreeMap::new();
        let mut errors: BTreeMap<String, String> = BTreeMap::new();

        for &idx in &self.available {
            let p = &mut self.providers[idx];
            let pid = p.name().to_string();
            match catch_unwind(AssertUnwindSafe(|| p.try_read())) {
                Ok(Ok(sample)) => {
                    samples.insert(pid, sample);
                }
                Ok(Err(err)) => {
                    errors.insert(pid.clone(), format!("provider {pid} fallo: {err}"));
                }
                Err(payload) => {
                    let msg = panic_message(&payload);
                    errors.insert(pid.clone(), format!("provider {pid} fallo: {msg}"));
                }
            }
        }

        let mut out = Sample::new();
        let mut degraded = Unavailable::default();

        for mid in &self.served_order {
            let pids = &self.servers[mid];
            let mut answered = false;
            for pid in pids {
                if let Some(sample) = samples.get(pid) {
                    self.resolution.insert(mid.clone(), pid.clone());
                    if let Some(val) = sample.get(mid) {
                        out.insert(mid.clone(), val.clone());
                    }
                    answered = true;
                    break;
                }
            }
            if !answered {
                let reason = pids
                    .iter()
                    .find_map(|pid| errors.get(pid))
                    .cloned()
                    .unwrap_or_else(|| NO_PROVIDER.to_string());
                degraded.set(mid, &reason);
            }
        }

        self.degraded = degraded;
        out
    }

    pub fn close(&mut self) {
        for p in &mut self.providers {
            let _ = catch_unwind(AssertUnwindSafe(|| p.close()));
        }
    }
}

fn deduplicate(items: Vec<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        if seen.insert(item.clone()) {
            out.push(item);
        }
    }
    out
}

fn panic_message(payload: &Box<dyn std::any::Any + Send>) -> String {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("error desconocido")
        .to_string()
}
