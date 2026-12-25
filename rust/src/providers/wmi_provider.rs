//! Datos de CIM: espacio por volumen, uptime y procesos.
//!
//! Va aparte del sidecar: es CIM plano, sin elevación ni DLLs. Como en Python, se consulta
//! con un `powershell.exe` y **fuera del hilo del render**: la consulta cuesta ~550 ms en
//! reposo y el panel se reinicia tras ~2-3 s sin datos. `read()` devuelve lo último leído y
//! un hilo refresca. Sólo la primera lectura es sincrónica (arranque), porque `metrics()`
//! tiene que saber qué volúmenes existen antes de que el registro se fije.

use std::collections::BTreeMap;
use std::io::{self, Read};
use std::os::windows::process::CommandExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value as Json;

use crate::metrics::{MetricSpec, Sample, Value, spec_for};
use crate::providers::Provider;
use crate::providers::sidecar::CREATE_NO_WINDOW;

pub const TTL: f64 = 30.0;

/// Pasado este tope la lectura deja de servirse: mejor guiones que un número de hace horas.
pub const MAX_STALE: f64 = 10.0 * TTL;

/// Techo del subproceso, en segundos.
const TIMEOUT_CIM: f64 = 20.0;

pub const MEDIDAS: [&str; 4] = ["free", "used", "total", "load"];

// Un solo PowerShell para las tres consultas: arrancar el proceso cuesta más que consultar.
// Las etiquetas de volumen llevan acentos: sin forzar UTF-8 PowerShell escribe en la página
// OEM y los discos llegan rotos.
const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$vol = @(Get-CimInstance Win32_LogicalDisk -Filter "DriveType=3" | ForEach-Object {
  [pscustomobject]@{ letra = $_.DeviceID.TrimEnd(':'); etiqueta = [string]$_.VolumeName
                     libre = [math]::Round($_.FreeSpace / 1GB, 2)
                     total = [math]::Round($_.Size / 1GB, 2) } })
$os = Get-CimInstance Win32_OperatingSystem
[pscustomobject]@{
  volumenes = $vol
  uptime    = [math]::Round(((Get-Date) - $os.LastBootUpTime).TotalSeconds)
  procesos  = $os.NumberOfProcesses
} | ConvertTo-Json -Compress -Depth 4
"#;

#[derive(Debug, Clone, PartialEq)]
pub struct Volumen {
    pub letra: String,
    pub etiqueta: String,
    pub libre: f64,
    pub total: f64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct DatosCim {
    pub volumenes: Vec<Volumen>,
    pub uptime: f64,
    pub procesos: f64,
}

/// La consulta a CIM, inyectable en los tests.
pub type FuenteCim = Arc<dyn Fn() -> Result<DatosCim, String> + Send + Sync>;

/// Resultado crudo del subproceso.
pub struct SalidaCim {
    pub ok: bool,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

fn drenar(origen: Option<impl Read + Send + 'static>) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut r) = origen {
            let _ = r.read_to_end(&mut buf);
        }
        buf
    })
}

fn correr_powershell(args: &[&str]) -> io::Result<SalidaCim> {
    let mut hijo = Command::new("powershell.exe")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    // Las tuberías se vacían en hilos para que el hijo no se trabe con el buffer lleno.
    let salida = drenar(hijo.stdout.take());
    let errores = drenar(hijo.stderr.take());
    let limite = Instant::now() + Duration::from_secs_f64(TIMEOUT_CIM);
    let estado = loop {
        if let Some(estado) = hijo.try_wait()? {
            break estado;
        }
        if Instant::now() >= limite {
            let _ = hijo.kill();
            let _ = hijo.wait();
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("CIM timed out after {TIMEOUT_CIM:.0} s"),
            ));
        }
        thread::sleep(Duration::from_millis(20));
    };
    Ok(SalidaCim {
        ok: estado.success(),
        stdout: salida.join().unwrap_or_default(),
        stderr: errores.join().unwrap_or_default(),
    })
}

fn parsear_cim(texto: &str) -> Result<DatosCim, String> {
    let raiz: Json = serde_json::from_str(texto.trim()).map_err(|e| format!("CIM failed: {e}"))?;
    // ConvertTo-Json colapsa una lista de un solo elemento a un objeto.
    let lista: Vec<&Json> = match &raiz["volumenes"] {
        Json::Array(a) => a.iter().collect(),
        o @ Json::Object(_) => vec![o],
        _ => Vec::new(),
    };
    let mut volumenes = Vec::with_capacity(lista.len());
    for v in lista {
        let campo = |k: &str| {
            v[k].as_f64()
                .ok_or_else(|| format!("CIM failed: volume without {k:?}"))
        };
        volumenes.push(Volumen {
            letra: v["letra"]
                .as_str()
                .ok_or("CIM failed: volume without \"letra\"")?
                .to_string(),
            etiqueta: v["etiqueta"].as_str().unwrap_or_default().to_string(),
            libre: campo("libre")?,
            total: campo("total")?,
        });
    }
    Ok(DatosCim {
        volumenes,
        uptime: raiz["uptime"].as_f64().unwrap_or(0.0),
        procesos: raiz["procesos"].as_f64().unwrap_or(0.0),
    })
}

/// Corre el script con `correr` y devuelve los datos ya interpretados.
pub fn consultar_cim_con(
    correr: impl FnOnce(&[&str]) -> io::Result<SalidaCim>,
) -> Result<DatosCim, String> {
    let salida = correr(&[
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        SCRIPT,
    ])
    .map_err(|e| e.to_string())?;
    if !salida.ok {
        let error = String::from_utf8_lossy(&salida.stderr);
        let corto: String = error.trim().chars().take(120).collect();
        return Err(format!("CIM failed: {corto}"));
    }
    // UTF-8 con reemplazo: un byte raro cuesta un carácter y no todos los discos.
    parsear_cim(&String::from_utf8_lossy(&salida.stdout))
}

pub fn consultar_cim() -> Result<DatosCim, String> {
    consultar_cim_con(correr_powershell)
}

#[derive(Default)]
struct Cache {
    datos: Option<(Arc<DatosCim>, Instant)>,
    refrescando: bool,
    motivo: Option<String>,
}

struct Nucleo {
    fuente: FuenteCim,
    cache: Mutex<Cache>,
}

impl Nucleo {
    fn cache(&self) -> MutexGuard<'_, Cache> {
        self.cache.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// La consulta más la contabilidad. Corre en el hilo que la llame.
    fn traer(&self) -> Result<Arc<DatosCim>, String> {
        let resultado = catch_unwind(AssertUnwindSafe(|| (self.fuente)()))
            .unwrap_or_else(|_| Err("the query panicked".to_string()));
        let mut cache = self.cache();
        cache.refrescando = false;
        match resultado {
            Ok(datos) => {
                let datos = Arc::new(datos);
                cache.datos = Some((datos.clone(), Instant::now()));
                cache.motivo = None;
                Ok(datos)
            }
            // Se conserva la última lectura buena; `actual()` decide cuándo ya es vieja.
            Err(e) => {
                cache.motivo = Some(format!("could not query WMI: {e}"));
                Err(e)
            }
        }
    }
}

pub struct WmiProvider {
    nucleo: Arc<Nucleo>,
    ttl: f64,
    max_stale: f64,
    // Copia del motivo: el trait lo presta y el original vive detrás del mutex.
    motivo: Option<String>,
}

impl WmiProvider {
    pub fn new() -> Self {
        Self::with_cim(Arc::new(consultar_cim))
    }

    pub fn with_cim(fuente: FuenteCim) -> Self {
        Self {
            nucleo: Arc::new(Nucleo {
                fuente,
                cache: Mutex::new(Cache::default()),
            }),
            ttl: TTL,
            max_stale: MAX_STALE,
            motivo: None,
        }
    }

    pub fn with_ttl(mut self, ttl: f64) -> Self {
        self.ttl = ttl;
        self
    }

    pub fn with_max_stale(mut self, max_stale: f64) -> Self {
        self.max_stale = max_stale;
        self
    }

    fn refrescar_en_fondo(&self) {
        {
            let mut cache = self.nucleo.cache();
            if cache.refrescando {
                return; // con uno en vuelo alcanza
            }
            cache.refrescando = true;
        }
        let nucleo = self.nucleo.clone();
        // Hilo suelto: nunca frena el cierre del proceso.
        let lanzado = thread::Builder::new()
            .name("wmi-refresh".into())
            .spawn(move || {
                let _ = nucleo.traer(); // el fallo queda en el motivo
            });
        if lanzado.is_err() {
            self.nucleo.cache().refrescando = false;
        }
    }

    /// La lectura en caché. Nunca bloquea una vez que hay una.
    fn actual(&self) -> Result<Arc<DatosCim>, String> {
        let guardado = self.nucleo.cache().datos.clone();
        let Some((datos, leido)) = guardado else {
            return self.nucleo.traer();
        };
        let edad = leido.elapsed().as_secs_f64();
        if edad >= self.ttl {
            self.refrescar_en_fondo();
        }
        if edad > self.max_stale {
            return Err(format!(
                "the WMI reading is {edad:.0} s old and the refresh is not coming back"
            ));
        }
        Ok(datos)
    }

    fn volumenes(&self) -> Vec<Volumen> {
        self.actual()
            .map(|d| d.volumenes.clone())
            .unwrap_or_default()
    }
}

impl Default for WmiProvider {
    fn default() -> Self {
        Self::new()
    }
}

/// "D: (GAMES)", o "C:" si el volumen no tiene etiqueta.
fn nombre(v: &Volumen) -> String {
    let etiqueta = v.etiqueta.trim();
    if etiqueta.is_empty() {
        format!("{}:", v.letra)
    } else {
        format!("{}: ({etiqueta})", v.letra)
    }
}

impl Provider for WmiProvider {
    fn name(&self) -> &str {
        "wmi"
    }

    fn unavailable_reason(&self) -> Option<&str> {
        self.motivo.as_deref()
    }

    fn probe(&mut self) -> bool {
        let resultado = self.actual();
        self.motivo = resultado
            .as_ref()
            .err()
            .map(|e| format!("could not query WMI: {e}"));
        self.nucleo.cache().motivo = self.motivo.clone();
        resultado.is_ok()
    }

    fn metrics(&self) -> Vec<String> {
        let mut ids = vec!["sys.uptime".to_string(), "sys.procs".to_string()];
        for v in self.volumenes() {
            ids.extend(MEDIDAS.iter().map(|m| format!("vol.{}.{m}", v.letra)));
        }
        ids
    }

    fn read(&mut self) -> Sample {
        let datos = match self.actual() {
            Ok(datos) => datos,
            Err(e) => {
                self.motivo = Some(format!("could not query WMI: {e}"));
                self.nucleo.cache().motivo = self.motivo.clone();
                return Sample::new();
            }
        };
        // Un refresco de fondo fallido se informa aunque se siga sirviendo lo anterior.
        self.motivo = self.nucleo.cache().motivo.clone();

        let mut out = Sample::new();
        out.insert("sys.uptime".into(), Value::Num(datos.uptime));
        out.insert("sys.procs".into(), Value::Num(datos.procesos));
        let redondear = |x: f64| (x * 100.0).round() / 100.0;
        for v in &datos.volumenes {
            let usado = v.total - v.libre;
            let mut poner = |medida: &str, valor: f64| {
                out.insert(format!("vol.{}.{medida}", v.letra), Value::Num(valor));
            };
            poner("free", v.libre);
            poner("total", v.total);
            poner("used", redondear(usado));
            // Con total 0 Python entrega None: acá la clave directamente no va.
            if v.total != 0.0 {
                poner("load", redondear(100.0 * usado / v.total));
            }
        }
        out
    }

    fn catalog(&self) -> BTreeMap<String, MetricSpec> {
        let mut cat = BTreeMap::new();
        for mid in ["sys.uptime", "sys.procs"] {
            if let Some(base) = spec_for(mid) {
                cat.insert(mid.to_string(), base);
            }
        }
        for v in self.volumenes() {
            let nombre = nombre(&v);
            for medida in MEDIDAS {
                let mid = format!("vol.{}.{medida}", v.letra);
                let Some(mut spec) = spec_for(&mid) else {
                    continue;
                };
                let sufijo = spec
                    .label
                    .split_once('—')
                    .map_or(spec.label.as_ref(), |(_, s)| s)
                    .trim();
                spec.label = format!("{nombre} — {sufijo}").into();
                cat.insert(mid, spec);
            }
        }
        cat
    }

    fn groups(&self) -> BTreeMap<String, String> {
        let mut g = BTreeMap::new();
        for mid in ["sys.uptime", "sys.procs"] {
            g.insert(mid.to_string(), "Sistema".to_string());
        }
        for v in self.volumenes() {
            for medida in MEDIDAS {
                g.insert(
                    format!("vol.{}.{medida}", v.letra),
                    format!("Disk {}", nombre(&v)),
                );
            }
        }
        g
    }
}
