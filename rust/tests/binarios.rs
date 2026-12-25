// Los dos ejecutables, como python/pythonw: el de consola es el CLI (PowerShell y cmd
// esperan y reciben su código); el de ventana lo usan la tarea, la bandeja y el editor.
use std::{fs, process::Command};

const CONSOLA: u16 = 3;
const GRAFICO: u16 = 2;

// El campo Subsystem de la cabecera PE: 68 bytes dentro de la cabecera opcional.
fn subsistema(exe: &str) -> u16 {
    let b = fs::read(exe).unwrap();
    let pe = u32::from_le_bytes(b[0x3c..0x40].try_into().unwrap()) as usize;
    let campo = pe + 24 + 68;
    u16::from_le_bytes(b[campo..campo + 2].try_into().unwrap())
}

#[cfg(windows)]
#[test]
fn hay_un_binario_de_consola_y_uno_de_ventana() {
    assert_eq!(subsistema(env!("CARGO_BIN_EXE_vmaxpanel")), CONSOLA);
    assert_eq!(subsistema(env!("CARGO_BIN_EXE_vmaxpanelw")), GRAFICO);
}

#[test]
fn los_dos_devuelven_el_codigo_y_escriben_en_la_salida_redirigida() {
    for exe in [env!("CARGO_BIN_EXE_vmaxpanel"), env!("CARGO_BIN_EXE_vmaxpanelw")] {
        // Junto al exe de prueba no corre ningún motor: la respuesta es 1.
        let r = Command::new(exe).arg("--estado").output().unwrap();
        assert_eq!(r.status.code(), Some(1), "{exe}");
        assert!(!r.stdout.is_empty(), "{exe}");
    }
}
