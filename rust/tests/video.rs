//! Port de `tests/test_video.py`. El proceso es falso: no hace falta ffmpeg ni lanzar nada.

use std::{
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};
use vmaxpanel::{
    layout::model::Size,
    render::video::{FfmpegProc, Spawner, VideoSource, buscar_ffmpeg, buscar_ffmpeg_en},
};

const TAM: Size = Size { width: 8, height: 4 };
const BYTES_POR_FRAME: usize = 8 * 4 * 3;

struct Tubo(Receiver<Vec<u8>>, Vec<u8>);
impl Read for Tubo {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.1.is_empty() {
            match self.0.recv() {
                Ok(d) => self.1 = d,
                Err(_) => return Ok(0),
            }
        }
        let n = buf.len().min(self.1.len());
        buf[..n].copy_from_slice(&self.1[..n]);
        self.1.drain(..n);
        Ok(n)
    }
}
struct StderrProhibido(Arc<AtomicBool>);
impl Read for StderrProhibido {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        // Con el proceso vivo, un read() real se quedaría colgado.
        while !self.0.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(20));
        }
        Ok(0)
    }
}
struct Falso {
    stdout: Option<Receiver<Vec<u8>>>,
    stop: Sender<()>,
    muerto: Arc<AtomicBool>,
}
impl FfmpegProc for Falso {
    fn take_stdout(&mut self) -> Option<Box<dyn Read + Send>> {
        Some(Box::new(Tubo(self.stdout.take()?, vec![])))
    }
    fn take_stderr(&mut self) -> Option<Box<dyn Read + Send>> {
        Some(Box::new(StderrProhibido(self.muerto.clone())))
    }
    fn kill(&mut self) -> io::Result<()> {
        self.muerto.store(true, Ordering::SeqCst);
        let _ = self.stop.send(());
        Ok(())
    }
    fn exited(&mut self) -> bool {
        self.muerto.load(Ordering::SeqCst)
    }
}

/// `guion` escribe en el stdout falso; al volver, el stdout se cierra (EOF).
fn spawner(
    guion: impl FnOnce(&Sender<Vec<u8>>, &Receiver<()>) + Send + 'static,
) -> (Spawner, Arc<AtomicBool>) {
    let muerto = Arc::new(AtomicBool::new(false));
    let m = muerto.clone();
    let spawn: Spawner = Box::new(move || {
        let (tx, rx) = channel();
        let (stop, parar) = channel();
        thread::spawn(move || guion(&tx, &parar));
        Ok(Box::new(Falso { stdout: Some(rx), stop, muerto: m }))
    });
    (spawn, muerto)
}
fn colores(colores: &'static [[u8; 3]]) -> (Spawner, Arc<AtomicBool>) {
    spawner(move |tx, parar| {
        for c in colores.iter().cycle() {
            if tx.send(c.repeat(8 * 4)).is_err()
                || parar.recv_timeout(Duration::from_millis(5)).is_ok()
            {
                return;
            }
        }
    })
}
fn mudo() -> (Spawner, Arc<AtomicBool>) {
    spawner(|_tx, parar| {
        let _ = parar.recv_timeout(Duration::from_secs(30));
    })
}
fn fuente(spawn: Spawner) -> VideoSource {
    let mut v = VideoSource::new(Path::new("x.mp4"), TAM, spawn);
    v.start();
    v
}
fn esperar(mut pred: impl FnMut() -> bool, limite: Duration) -> bool {
    let fin = Instant::now() + limite;
    while Instant::now() < fin {
        if pred() {
            return true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    false
}
const CINCO: Duration = Duration::from_secs(5);
fn color(v: &mut VideoSource) -> Option<[u8; 3]> {
    let p = v.frame()?.pixel(0, 0)?.demultiply();
    Some([p.red(), p.green(), p.blue()])
}

#[test]
fn test_the_first_frame_call_waits_for_the_decoder() {
    let (spawn, _) = spawner(|tx, parar| {
        thread::sleep(Duration::from_millis(150));
        let _ = tx.send([255, 0, 0].repeat(32));
        let _ = parar.recv_timeout(CINCO);
    });
    let mut v = fuente(spawn);
    assert_eq!(color(&mut v), Some([255, 0, 0]));
}

#[test]
fn test_frame_waits_only_once_when_no_frame_ever_arrives() {
    let (spawn, _) = mudo();
    let mut v = fuente(spawn);
    v.espera_primero = Duration::from_millis(300);
    let t0 = Instant::now();
    assert!(v.frame().is_none());
    assert!(t0.elapsed() >= Duration::from_millis(250));
    let t1 = Instant::now();
    for _ in 0..5 {
        assert!(v.frame().is_none());
    }
    assert!(t1.elapsed() < Duration::from_millis(100));
}

#[test]
fn test_frames_arrive_and_advance() {
    let (spawn, _) = colores(&[[255, 0, 0], [0, 255, 0]]);
    let mut v = fuente(spawn);
    let mut vistos = std::collections::BTreeSet::new();
    esperar(
        || {
            vistos.extend(color(&mut v));
            vistos.len() >= 2
        },
        CINCO,
    );
    assert_eq!(vistos, [[0, 255, 0], [255, 0, 0]].into());
}

#[test]
fn test_the_frame_is_the_requested_size() {
    let (spawn, _) = colores(&[[9, 9, 9]]);
    let mut v = fuente(spawn);
    assert!(esperar(|| v.frame().is_some(), CINCO));
    let f = v.frame().unwrap();
    assert_eq!((f.width(), f.height()), (8, 4));
}

#[test]
fn test_a_partial_frame_is_never_shown() {
    let (seguir, puerta) = channel::<()>();
    let (spawn, _) = spawner(move |tx, parar| {
        let _ = tx.send(vec![0x11; 40]);
        let _ = puerta.recv_timeout(CINCO);
        let _ = tx.send(vec![0x11; BYTES_POR_FRAME - 40]);
        let _ = parar.recv_timeout(CINCO);
    });
    let mut v = fuente(spawn);
    v.espera_primero = Duration::ZERO;
    thread::sleep(Duration::from_millis(100));
    assert!(v.frame().is_none(), "mostró un cuadro incompleto");
    seguir.send(()).unwrap();
    assert!(esperar(|| v.frame().is_some(), CINCO));
    assert_eq!(color(&mut v), Some([17, 17, 17]));
}

#[test]
fn test_close_terminates_and_waits() {
    let (spawn, muerto) = colores(&[[1, 2, 3]]);
    let mut v = fuente(spawn);
    assert!(esperar(|| v.frame().is_some(), CINCO));
    v.close();
    assert!(muerto.load(Ordering::SeqCst), "ffmpeg sigue vivo después de close()");
    assert!(!v.is_running());
}

#[test]
fn close_mientras_se_lanza_no_deja_huerfano() {
    let (spawn, muerto) = mudo();
    let (lanzando, visto) = channel();
    let lento: Spawner = Box::new(move || {
        lanzando.send(()).unwrap();
        thread::sleep(Duration::from_millis(200));
        spawn()
    });
    let mut v = fuente(lento);
    visto.recv_timeout(CINCO).unwrap();
    v.close();
    assert!(muerto.load(Ordering::SeqCst));
    assert!(!v.is_running());
}

#[test]
fn test_a_missing_ffmpeg_reports_how_to_fix_it() {
    let spawn: Spawner = Box::new(|| Err(io::Error::new(io::ErrorKind::NotFound, "ffmpeg")));
    let mut v = fuente(spawn);
    assert!(esperar(|| !v.warnings().is_empty(), CINCO));
    let aviso = v.warnings().join(" ").to_lowercase();
    assert!(aviso.contains("ffmpeg") && aviso.contains("winget"));
    assert!(v.frame().is_none());
}

fn carpeta(nombre: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("vmax-video-{}-{nombre}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn test_buscar_ffmpeg_prefers_the_bundled_one() {
    let (lib, otro) = (carpeta("lib"), carpeta("path"));
    for d in [&lib, &otro] {
        std::fs::write(d.join("ffmpeg.exe"), b"").unwrap();
    }
    assert_eq!(
        buscar_ffmpeg_en(&lib, Some(otro.into_os_string())),
        Some(lib.join("ffmpeg.exe"))
    );
}

#[test]
fn test_buscar_ffmpeg_returns_none_when_there_is_none() {
    let vacia = carpeta("vacia");
    assert_eq!(buscar_ffmpeg_en(&vacia, Some(vacia.clone().into_os_string())), None);
    assert_eq!(buscar_ffmpeg_en(&vacia, None), None);
}

fn aviso_real(nombre: &str) -> Vec<String> {
    assert!(buscar_ffmpeg().is_some(), "falta ffmpeg en el PATH");
    let ruta = carpeta(nombre).join("no-existe.mp4");
    let mut v = VideoSource::ffmpeg(&ruta, Size::new(8, 8), 30.0, "X".into());
    v.start();
    assert!(esperar(|| !v.warnings().is_empty(), Duration::from_secs(10)));
    v.close();
    v.warnings()
}

#[test]
#[ignore = "necesita ffmpeg"]
fn test_a_file_ffmpeg_cannot_open_says_so_instead_of_that_it_ended() {
    let aviso = aviso_real("abrir").join(" ");
    assert!(aviso.contains("could not open") && aviso.contains("no-existe.mp4"), "{aviso}");
    assert!(!aviso.contains("termino"));
}

#[test]
#[ignore = "necesita ffmpeg"]
fn test_the_reason_ffmpeg_gives_is_included() {
    let avisos = aviso_real("motivo");
    assert!(
        avisos.iter().any(|w| w.to_lowercase().contains("no such")),
        "{avisos:?}"
    );
}

#[test]
fn test_reading_the_reason_does_not_hang_on_a_live_process() {
    // Cierra stdout enseguida y sigue vivo.
    let (spawn, _) = spawner(|_tx, _parar| {});
    let mut v = fuente(spawn);
    assert!(
        esperar(|| !v.warnings().is_empty(), Duration::from_secs(10)),
        "el hilo lector se colgó leyendo stderr"
    );
    v.close();
    assert!(!v.is_running());
}
