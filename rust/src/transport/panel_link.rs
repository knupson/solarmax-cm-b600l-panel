//! Protocolo del panel HL-VMAX (ver `vmaxpanel/transport/panel_link.py`).
//!
//! ```text
//! abrir  \\.\COMx            CDC; el baud rate es irrelevante
//! TX     F0 A5 5A 0F         handshake
//! RX     <serial, 26 bytes ascii>
//! TX     AA BB <brillo 0..100> CC DD
//! TX     <JPEG>              una escritura por cuadro, sin cabecera ni marco
//! ```
//!
//! El puerto se autodetecta por VID/PID y la geometría sale del número de serie.

use std::io;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serialport::{ClearBuffer, SerialPortInfo, SerialPortType};

use crate::layout::model::Size;

pub const VID: u16 = 0x33C3;
pub const PID: u16 = 0xF101;
pub const HANDSHAKE: [u8; 4] = [0xF0, 0xA5, 0x5A, 0x0F];
pub const SN_LEN: usize = 26;

/// Respaldo para un serial que no encaja: el panel real (CM-B600L).
pub const DEFAULT_GEOMETRY: Size = Size {
    width: 320,
    height: 1480,
};

// Ningún panel conocido tiene un lado menor a 100 px: corta los anchos truncados
// que salen de un ancho real de 4 dígitos (1024 -> 024).
const MIN_PLAUSIBLE_DIM: i32 = 100;

const TIMEOUT_LECTURA: Duration = Duration::from_millis(1500);
const TIMEOUT_ESCRITURA: Duration = Duration::from_secs(8);

#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    /// No hay ningún panel enchufado (`PanelNotFound` en Python).
    #[error("{0}")]
    NotFound(String),
    /// Falla del puerto (`OSError` en Python).
    #[error("{0}")]
    Io(#[from] io::Error),
    /// Error de programación (`ValueError`): no se reintenta.
    #[error("{0}")]
    Invalid(String),
    /// Error de programación (`RuntimeError`): no se reintenta.
    #[error("{0}")]
    NotOpen(String),
}

impl LinkError {
    /// Lo que el motor resuelve reconectando.
    pub fn reintentable(&self) -> bool {
        matches!(self, Self::NotFound(_) | Self::Io(_))
    }
}

pub trait Transport: Send {
    fn write(&mut self, data: &[u8]) -> io::Result<()>;
    /// Hasta `n` bytes; menos si vence el timeout.
    fn read(&mut self, n: usize) -> io::Result<Vec<u8>>;
    fn close(&mut self);
}

/// Los puertos cuyo VID/PID es el del panel.
pub fn puertos_del_panel(puertos: &[SerialPortInfo]) -> Vec<String> {
    puertos
        .iter()
        .filter(|p| {
            matches!(&p.port_type, SerialPortType::UsbPort(u) if u.vid == VID && u.pid == PID)
        })
        .map(|p| p.port_name.clone())
        .collect()
}

pub fn find_panel_ports() -> Vec<String> {
    puertos_del_panel(&serialport::available_ports().unwrap_or_default())
}

// Equivale a `(\d{3})\s*\*\s*(\d{2,5})`: ancho de exactamente 3 dígitos, porque el
// código de modelo ("A17") se pega al ancho sin separador.
fn buscar_geometria(sn: &str) -> Option<(i32, i32)> {
    let c: Vec<char> = sn.chars().collect();
    let digito = |i: usize| c.get(i).is_some_and(char::is_ascii_digit);
    let saltar = |mut i: usize| {
        while c.get(i).is_some_and(|x| x.is_whitespace()) {
            i += 1;
        }
        i
    };
    let numero = |de: usize, a: usize| c[de..a].iter().collect::<String>().parse::<i32>().ok();
    (0..c.len()).find_map(|i| {
        if !(digito(i) && digito(i + 1) && digito(i + 2)) {
            return None;
        }
        let j = saltar(i + 3);
        if c.get(j) != Some(&'*') {
            return None;
        }
        let ini = saltar(j + 1);
        let mut fin = ini;
        while fin - ini < 5 && digito(fin) {
            fin += 1;
        }
        if fin - ini < 2 {
            return None;
        }
        Some((numero(i, i + 3)?, numero(ini, fin)?))
    })
}

pub fn parse_geometry<'a>(sn: impl Into<Option<&'a str>>) -> Size {
    if let Some(sn) = sn.into().filter(|s| !s.is_empty()) {
        if let Some((w, h)) = buscar_geometria(sn) {
            if w >= MIN_PLAUSIBLE_DIM && h >= MIN_PLAUSIBLE_DIM {
                return Size::new(w, h);
            }
        }
        eprintln!(
            "warning: could not parse the panel geometry out of the serial \"{sn}\"; falling back to {}x{}",
            DEFAULT_GEOMETRY.width, DEFAULT_GEOMETRY.height
        );
    }
    DEFAULT_GEOMETRY
}

pub fn brightness_cmd(v: i64) -> [u8; 5] {
    [0xAA, 0xBB, v.clamp(0, 100) as u8, 0xCC, 0xDD]
}

/// Lo mínimo que `SerialTransport` usa de un puerto; inyectable en tests.
pub trait PuertoSerie: Send {
    fn limpiar_entrada(&mut self) -> io::Result<()>;
    fn limpiar_salida(&mut self) -> io::Result<()>;
    /// Una sola escritura: devuelve cuánto entró antes del timeout.
    fn escribir(&mut self, data: &[u8]) -> io::Result<usize>;
    fn vaciar(&mut self) -> io::Result<()>;
    /// Una lectura: devuelve lo disponible antes de `espera` (0 si no llegó nada).
    fn leer(&mut self, buf: &mut [u8], espera: Duration) -> io::Result<usize>;
}

struct PuertoReal(Box<dyn serialport::SerialPort>);

impl PuertoSerie for PuertoReal {
    fn limpiar_entrada(&mut self) -> io::Result<()> {
        Ok(self.0.clear(ClearBuffer::Input)?)
    }

    fn limpiar_salida(&mut self) -> io::Result<()> {
        Ok(self.0.clear(ClearBuffer::Output)?)
    }

    fn escribir(&mut self, data: &[u8]) -> io::Result<usize> {
        // serialport comparte un solo timeout entre lectura y escritura.
        self.0.set_timeout(TIMEOUT_ESCRITURA)?;
        // `write` y no `write_all`: al vencer el timeout WriteFile devuelve una
        // cuenta corta, y seguir escribiendo arrancaría otros 8 s con el panel
        // ya reiniciado por su watchdog.
        self.0.write(data)
    }

    fn vaciar(&mut self) -> io::Result<()> {
        self.0.flush()
    }

    fn leer(&mut self, buf: &mut [u8], espera: Duration) -> io::Result<usize> {
        self.0.set_timeout(espera)?;
        match self.0.read(buf) {
            Err(e) if e.kind() == io::ErrorKind::TimedOut => Ok(0),
            otro => otro,
        }
    }
}

fn abrir_real(port: &str) -> io::Result<Box<dyn PuertoSerie>> {
    // pyserial levanta DTR y RTS al abrir; serialport no, hay que pedirlo.
    let mut p = serialport::new(port, 9600)
        .timeout(TIMEOUT_LECTURA)
        .dtr_on_open(true)
        .open()?;
    let _ = p.write_request_to_send(true);
    Ok(Box::new(PuertoReal(p)))
}

pub struct SerialTransport {
    puerto: Option<Box<dyn PuertoSerie>>,
    pub port: String,
}

impl SerialTransport {
    pub fn open(port: &str) -> io::Result<Self> {
        Self::con_abridor(port, abrir_real)
    }

    pub fn con_abridor(
        port: &str,
        abrir: impl FnOnce(&str) -> io::Result<Box<dyn PuertoSerie>>,
    ) -> io::Result<Self> {
        let mut puerto = abrir(port)?;
        // Abrir un COM no vacía sus buffers: si el proceso anterior murió a medio
        // handshake, read(26) devolvería esa cola como si fuera el serial.
        let _ = puerto.limpiar_entrada();
        let _ = puerto.limpiar_salida();
        Ok(Self {
            puerto: Some(puerto),
            port: port.to_owned(),
        })
    }

    fn puerto(&mut self) -> io::Result<&mut Box<dyn PuertoSerie>> {
        self.puerto
            .as_mut()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotConnected, "el puerto está cerrado"))
    }
}

impl Transport for SerialTransport {
    fn write(&mut self, data: &[u8]) -> io::Result<()> {
        let puerto = self.puerto()?;
        let escritos = puerto.escribir(data)?;
        // Como pyserial: un cuadro cortado es una falla, para que el motor
        // reconecte y repita el handshake.
        if escritos < data.len() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("write timeout: {escritos} of {} bytes", data.len()),
            ));
        }
        puerto.vaciar()
    }

    fn read(&mut self, n: usize) -> io::Result<Vec<u8>> {
        let puerto = self.puerto()?;
        let limite = Instant::now() + TIMEOUT_LECTURA;
        let mut out = vec![0; n];
        let mut leidos = 0;
        while leidos < n {
            let resta = limite.saturating_duration_since(Instant::now());
            if resta.is_zero() {
                break;
            }
            leidos += puerto.leer(&mut out[leidos..], resta)?;
        }
        out.truncate(leidos);
        Ok(out)
    }

    fn close(&mut self) {
        self.puerto = None;
    }
}

#[derive(Debug, Default)]
struct Falso {
    writes: Vec<Vec<u8>>,
    closed: bool,
    sn: Vec<u8>,
    falla: Option<String>,
    // Escrituras que todavía salen bien antes de empezar a fallar.
    restantes: usize,
}

/// Transporte de prueba. Los clones comparten estado, para inspeccionarlo después
/// de entregarlo a un `PanelLink`.
#[derive(Debug, Clone)]
pub struct FakeTransport(Arc<Mutex<Falso>>);

impl Default for FakeTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeTransport {
    pub fn new() -> Self {
        Self::con_sn("VMAXA170320*1480S261001155")
    }

    /// `sn` admite bytes que no son texto: la forma de una lectura sucia.
    pub fn con_sn(sn: impl AsRef<[u8]>) -> Self {
        Self(Arc::new(Mutex::new(Falso {
            sn: sn.as_ref().to_vec(),
            ..Falso::default()
        })))
    }

    pub fn que_falla(mensaje: &str) -> Self {
        Self::que_falla_tras(0, mensaje)
    }

    /// Acepta `ok` escrituras y después falla siempre.
    pub fn que_falla_tras(ok: usize, mensaje: &str) -> Self {
        let t = Self::new();
        {
            let mut f = t.estado();
            f.falla = Some(mensaje.to_owned());
            f.restantes = ok;
        }
        t
    }

    fn estado(&self) -> MutexGuard<'_, Falso> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn writes(&self) -> Vec<Vec<u8>> {
        self.estado().writes.clone()
    }

    pub fn closed(&self) -> bool {
        self.estado().closed
    }
}

impl Transport for FakeTransport {
    fn write(&mut self, data: &[u8]) -> io::Result<()> {
        let mut f = self.estado();
        if let Some(mensaje) = f.falla.clone() {
            if f.restantes == 0 {
                return Err(io::Error::other(mensaje));
            }
            f.restantes -= 1;
        }
        f.writes.push(data.to_vec());
        Ok(())
    }

    fn read(&mut self, n: usize) -> io::Result<Vec<u8>> {
        let mut f = self.estado();
        let n = n.min(f.sn.len());
        Ok(f.sn.drain(..n).collect())
    }

    fn close(&mut self) {
        self.estado().closed = true;
    }
}

pub struct PanelLink {
    t: Box<dyn Transport>,
    pub serial_number: Option<String>,
    pub geometry: Size,
}

impl PanelLink {
    pub fn new(transport: impl Transport + 'static) -> Self {
        Self {
            t: Box::new(transport),
            serial_number: None,
            geometry: DEFAULT_GEOMETRY,
        }
    }

    /// Con varios paneles toma el primero.
    pub fn autodetect(port: Option<&str>) -> Result<Self, LinkError> {
        let port = match port {
            Some(p) => p.to_owned(),
            None => find_panel_ports().into_iter().next().ok_or_else(|| {
                LinkError::NotFound(format!(
                    "no HL-VMAX panel found (VID_{VID:04X}/PID_{PID:04X}). Check that it is plugged in and that LCD Control has not taken it."
                ))
            })?,
        };
        Ok(Self::new(SerialTransport::open(&port)?))
    }

    pub fn open(&mut self) -> Result<String, LinkError> {
        self.t.write(&HANDSHAKE)?;
        let raw = self.t.read(SN_LEN)?;
        if raw.len() != SN_LEN {
            return Err(io::Error::other(format!(
                "the panel returned a serial of unexpected length ({} of {SN_LEN} bytes); it may be held by another process",
                raw.len()
            ))
            .into());
        }
        let sn = String::from_utf8_lossy(&raw).into_owned();
        // Bytes de control o basura: lectura sucia. Mejor reintentar que aceptarlo.
        if !raw.iter().all(|b| (32..127).contains(b)) {
            return Err(io::Error::other(format!(
                "the panel returned something that is not a serial number ({sn:?}): it may be a dirty read from the port, or another device"
            ))
            .into());
        }
        self.geometry = parse_geometry(sn.as_str());
        self.serial_number = Some(sn.clone());
        Ok(sn)
    }

    pub fn set_brightness(&mut self, v: i64) -> Result<(), LinkError> {
        Ok(self.t.write(&brightness_cmd(v))?)
    }

    pub fn send_frame(&mut self, jpeg: &[u8]) -> Result<(), LinkError> {
        if self.serial_number.is_none() {
            return Err(LinkError::NotOpen(
                "open() has to be called before sending frames".into(),
            ));
        }
        // El largo mínimo evita aprobar FF D8 FF D9, donde cabecera y cierre se solapan.
        if jpeg.len() < 5 || !jpeg.starts_with(&[0xFF, 0xD8, 0xFF]) || !jpeg.ends_with(&[0xFF, 0xD9])
        {
            return Err(LinkError::Invalid(
                "the frame is not a complete JPEG (it has to start with FFD8FF and end with FFD9)"
                    .into(),
            ));
        }
        Ok(self.t.write(jpeg)?)
    }

    pub fn close(&mut self) {
        self.t.close();
    }
}
