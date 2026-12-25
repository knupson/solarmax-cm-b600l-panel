//! Transporte hacia el panel.

pub mod panel_link;

pub use panel_link::{
    DEFAULT_GEOMETRY, FakeTransport, HANDSHAKE, LinkError, PID, PanelLink, PuertoSerie, SN_LEN,
    SerialTransport, Transport, VID, brightness_cmd, find_panel_ports, parse_geometry,
    puertos_del_panel,
};
