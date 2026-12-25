//! Port de `tests/test_panel_link.py`.

use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serialport::{SerialPortInfo, SerialPortType, UsbPortInfo};
use vmaxpanel::layout::model::Size;
use vmaxpanel::transport::*;

const SN: &str = "VMAXA170320*1480S261001155";

fn abierto() -> (FakeTransport, PanelLink) {
    let t = FakeTransport::new();
    let mut link = PanelLink::new(t.clone());
    link.open().unwrap();
    (t, link)
}

#[test]
fn test_parse_geometry_from_the_real_serial_number() {
    assert_eq!(parse_geometry(SN), Size::new(320, 1480));
}

#[test]
fn test_parse_geometry_handles_a_hypothetical_second_model() {
    // SN sintético: no corresponde a ningún dispositivo observado.
    assert_eq!(parse_geometry("VMAXB99480*1920S000000001"), Size::new(480, 1920));
}

#[test]
fn test_parse_geometry_falls_back_when_unparseable() {
    for sn in [Some(""), Some("basura"), Some("VMAX***S1"), None] {
        assert_eq!(parse_geometry(sn), Size::new(320, 1480));
    }
}

#[test]
fn test_parse_geometry_falls_back_when_the_parsed_width_is_implausible() {
    assert_eq!(parse_geometry("VMAXQ1024*768S1"), Size::new(320, 1480));
}

#[test]
fn test_brightness_command_frames_the_value() {
    assert_eq!(brightness_cmd(60), [0xAA, 0xBB, 60, 0xCC, 0xDD]);
}

#[test]
fn test_brightness_command_clamps() {
    assert_eq!(brightness_cmd(-5)[2], 0);
    assert_eq!(brightness_cmd(500)[2], 100);
}

#[test]
fn test_open_sends_the_handshake_and_returns_the_serial_number() {
    let t = FakeTransport::new();
    let mut link = PanelLink::new(t.clone());
    let sn = link.open().unwrap();
    assert_eq!(t.writes()[0], HANDSHAKE);
    assert_eq!(sn, SN);
    assert_eq!(link.geometry, Size::new(320, 1480));
}

#[test]
fn test_set_brightness_writes_the_command() {
    let (t, mut link) = abierto();
    link.set_brightness(40).unwrap();
    assert_eq!(t.writes().last().unwrap(), &[0xAA, 0xBB, 40, 0xCC, 0xDD]);
}

#[test]
fn test_send_frame_writes_the_jpeg_verbatim() {
    let (t, mut link) = abierto();
    let mut jpeg = vec![0xFF, 0xD8, 0xFF];
    jpeg.extend([0; 40]);
    jpeg.extend([0xFF, 0xD9]);
    link.send_frame(&jpeg).unwrap();
    assert_eq!(t.writes().last().unwrap(), &jpeg);
}

#[test]
fn test_send_frame_rejects_data_that_is_not_a_jpeg() {
    let (_, mut link) = abierto();
    let e = link.send_frame(b"no soy un jpeg").unwrap_err();
    assert!(matches!(e, LinkError::Invalid(_)));
    assert!(e.to_string().contains("JPEG"));
}

#[test]
fn test_send_frame_rejects_short_data_that_only_looks_like_a_jpeg_by_overlap() {
    let (_, mut link) = abierto();
    let e = link.send_frame(&[0xFF, 0xD8, 0xFF, 0xD9]).unwrap_err();
    assert!(e.to_string().contains("JPEG"));
}

#[test]
fn test_send_frame_before_open_raises() {
    let mut link = PanelLink::new(FakeTransport::new());
    let e = link.send_frame(&[0xFF, 0xD8, 0xFF, 0xFF, 0xD9]).unwrap_err();
    assert!(matches!(e, LinkError::NotOpen(_)));
    assert!(e.to_string().contains("open"));
}

#[test]
fn test_short_serial_number_read_raises() {
    let e = PanelLink::new(FakeTransport::con_sn("corto")).open().unwrap_err();
    assert!(matches!(e, LinkError::Io(_)));
    assert!(e.to_string().contains("serial"));
}

#[test]
fn test_close_closes_the_transport() {
    let t = FakeTransport::new();
    PanelLink::new(t.clone()).close();
    assert!(t.closed());
}

#[test]
fn test_write_failure_propagates_as_oserror() {
    let e = PanelLink::new(FakeTransport::que_falla("puerto tomado"))
        .open()
        .unwrap_err();
    assert!(matches!(e, LinkError::Io(_)));
}

#[test]
fn test_a_serial_number_that_is_not_printable_is_rejected() {
    let basura: Vec<u8> = (1..27).collect();
    let e = PanelLink::new(FakeTransport::con_sn(basura)).open().unwrap_err();
    assert!(e.to_string().to_lowercase().contains("serial"));
}

#[test]
fn test_a_real_serial_number_still_opens() {
    let mut link = PanelLink::new(FakeTransport::new());
    assert!(link.open().unwrap().starts_with("VMAX"));
    assert_eq!(link.geometry, Size::new(320, 1480));
}

struct SerialFalso(Arc<Mutex<Vec<&'static str>>>);

impl PuertoSerie for SerialFalso {
    fn limpiar_entrada(&mut self) -> io::Result<()> {
        self.0.lock().unwrap().push("in");
        Ok(())
    }
    fn limpiar_salida(&mut self) -> io::Result<()> {
        self.0.lock().unwrap().push("out");
        Ok(())
    }
    fn escribir(&mut self, data: &[u8]) -> io::Result<usize> {
        Ok(data.len())
    }
    fn vaciar(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn leer(&mut self, _: &mut [u8], _: Duration) -> io::Result<usize> {
        Ok(0)
    }
}

#[test]
fn test_the_port_buffers_are_cleared_before_the_handshake() {
    let hechos = Arc::new(Mutex::new(Vec::new()));
    let h = hechos.clone();
    let mut t = SerialTransport::con_abridor("COM9", |_| Ok(Box::new(SerialFalso(h)))).unwrap();
    assert_eq!(*hechos.lock().unwrap(), ["in", "out"]);
    t.close();
}

/// Entrega los bytes de a pedazos, como un puerto real.
struct PorPedazos(Vec<u8>);

impl PuertoSerie for PorPedazos {
    fn limpiar_entrada(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn limpiar_salida(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn escribir(&mut self, data: &[u8]) -> io::Result<usize> {
        Ok(data.len())
    }
    fn vaciar(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn leer(&mut self, buf: &mut [u8], _: Duration) -> io::Result<usize> {
        let n = buf.len().min(7).min(self.0.len());
        buf[..n].copy_from_slice(&self.0[..n]);
        self.0.drain(..n);
        Ok(n)
    }
}

#[test]
fn lectura_fragmentada_se_junta_hasta_n_bytes() {
    let t = SerialTransport::con_abridor("COM9", |_| {
        Ok(Box::new(PorPedazos(SN.as_bytes().to_vec())))
    })
    .unwrap();
    assert_eq!(PanelLink::new(t).open().unwrap(), SN);
}

#[test]
fn solo_el_vid_pid_del_panel_es_candidato() {
    let usb = |nombre: &str, vid, pid| SerialPortInfo {
        port_name: nombre.into(),
        port_type: SerialPortType::UsbPort(UsbPortInfo {
            vid,
            pid,
            serial_number: None,
            manufacturer: None,
            product: None,
        }),
    };
    let lista = [
        usb("COM1", 0x1234, PID),
        usb("COM3", VID, PID),
        usb("COM4", VID, 0x0001),
        SerialPortInfo {
            port_name: "COM5".into(),
            port_type: SerialPortType::Unknown,
        },
        usb("COM7", VID, PID),
    ];
    assert_eq!(puertos_del_panel(&lista), ["COM3", "COM7"]);
    assert!(puertos_del_panel(&[]).is_empty());
}

/// Como `WriteFile` al vencer el timeout: informa éxito con menos bytes.
struct EscribeAMedias {
    llamadas: Arc<Mutex<Vec<usize>>>,
    serie: PorPedazos,
}

impl PuertoSerie for EscribeAMedias {
    fn limpiar_entrada(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn limpiar_salida(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn escribir(&mut self, data: &[u8]) -> io::Result<usize> {
        self.llamadas.lock().unwrap().push(data.len());
        Ok(data.len().min(100))
    }
    fn vaciar(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn leer(&mut self, buf: &mut [u8], espera: Duration) -> io::Result<usize> {
        self.serie.leer(buf, espera)
    }
}

#[test]
fn una_escritura_parcial_es_un_error_reintentable_y_no_se_completa_despues() {
    let llamadas = Arc::new(Mutex::new(Vec::new()));
    let puerto = EscribeAMedias {
        llamadas: llamadas.clone(),
        serie: PorPedazos(SN.as_bytes().to_vec()),
    };
    let t = SerialTransport::con_abridor("COM9", |_| Ok(Box::new(puerto))).unwrap();
    let mut link = PanelLink::new(t);
    link.open().unwrap();
    llamadas.lock().unwrap().clear();

    let mut jpeg = vec![0; 5000];
    jpeg[..3].copy_from_slice(&[0xFF, 0xD8, 0xFF]);
    jpeg[4998..].copy_from_slice(&[0xFF, 0xD9]);
    let error = link.send_frame(&jpeg).unwrap_err();

    assert!(error.reintentable(), "{error:?}");
    assert!(error.to_string().contains("100 of 5000"), "{error}");
    // Una sola escritura por cuadro: el resto no gotea con otro timeout.
    assert_eq!(*llamadas.lock().unwrap(), [5000]);
}
