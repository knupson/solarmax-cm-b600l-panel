mod support;
use std::io::{self, Write};
use support::TempDir;
use vmaxpanel::logsetup::{Tee, run_with_log};

#[derive(Default)]
struct Writer {
    bytes: Vec<u8>,
    flushes: usize,
    fail: bool,
}
impl Write for Writer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.fail {
            return Err(io::Error::other("falla inyectada"));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.flushes += 1;
        if self.fail {
            Err(io::Error::other("falla inyectada"))
        } else {
            Ok(())
        }
    }
}

#[test]
fn tee_duplica_y_vacia_en_cada_escritura() {
    let (mut log, mut console) = (Writer::default(), Writer::default());
    {
        let mut tee = Tee::new(&mut log, Some(&mut console));
        assert_eq!(tee.write("Conexión".as_bytes()).unwrap(), "Conexión".len());
        tee.flush().unwrap();
    }
    assert_eq!(log.bytes, console.bytes);
    assert_eq!(log.flushes, 2);
    assert_eq!(console.flushes, 1);
}
#[test]
fn tee_tolera_consola_ausente_o_rota() {
    let mut log = Writer::default();
    Tee::<_, Writer>::new(&mut log, None)
        .write_all(b"sin consola")
        .unwrap();
    let mut tee = Tee::new(
        &mut log,
        Some(Writer {
            fail: true,
            ..Writer::default()
        }),
    );
    tee.write_all(b" y con consola rota").unwrap();
    tee.flush().unwrap();
    assert_eq!(log.bytes, b"sin consola y con consola rota");
}
#[test]
fn tee_propaga_la_falla_del_archivo() {
    let mut tee = Tee::<_, Writer>::new(
        Writer {
            fail: true,
            ..Writer::default()
        },
        None,
    );
    assert!(tee.write_all(b"error").is_err());
    assert!(tee.flush().is_err());
}

#[test]
fn log_duplica_stdout_stderr_anexa_y_restaura_despues_de_panic() {
    let (completed, done) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        comprobar_log();
        completed.send(()).unwrap();
    });
    done.recv_timeout(std::time::Duration::from_secs(10))
        .unwrap();
}

fn comprobar_log() {
    let dir = TempDir::new();
    let path = dir.path().join("sub/panel.log");
    assert_eq!(run_with_log(None, || 42).unwrap(), 42);
    assert!(!path.exists());
    assert_eq!(
        run_with_log(Some(&path), || {
            io::stdout().write_all("salida ñ\n".as_bytes()).unwrap();
            io::stderr().write_all(b"error de prueba\n").unwrap();
            23
        })
        .unwrap(),
        23
    );
    let first = std::fs::read_to_string(&path).unwrap();
    assert!(first.contains("salida ñ\n"));
    assert!(first.contains("error de prueba\n"));
    let panic = std::panic::catch_unwind(|| {
        let _ = run_with_log(Some(&path), || panic!("panic de prueba"));
    });
    assert!(panic.is_err());
    run_with_log(Some(&path), || {
        io::stderr().write_all(b"despues del panic\n").unwrap();
    })
    .unwrap();
    let log = std::fs::read_to_string(&path).unwrap();
    assert!(log.starts_with(&first));
    assert!(log.contains("panic de prueba"));
    assert!(log.contains("despues del panic"));
    let before = log.len();
    io::stdout().write_all(b"fuera del log\n").unwrap();
    assert_eq!(std::fs::read(&path).unwrap().len(), before);
    let bad_path = dir.path().join("directorio");
    std::fs::create_dir(&bad_path).unwrap();
    assert!(run_with_log(Some(&bad_path), || panic!("no debe ejecutarse")).is_err());
}
