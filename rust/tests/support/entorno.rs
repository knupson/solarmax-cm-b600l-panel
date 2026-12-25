// Un `cli::Env` con todo lo externo falso: nada toca tareas, procesos ni puertos.
#![allow(dead_code)]

use std::{
    ffi::{OsStr, OsString},
    io::{self, Write},
    path::Path,
    sync::{Arc, Mutex},
};
use vmaxpanel::cli::{self, Env};
use vmaxpanel::install::DiagnosticInputs;
use vmaxpanel::paths::Anchor;
use vmaxpanel::transport::{FakeTransport, PanelLink};

use crate::panel::{Puertos, instancia_libre, registro};

#[derive(Clone, Default)]
pub struct Captura(Arc<Mutex<Vec<u8>>>);

impl Captura {
    pub fn texto(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

impl Write for Captura {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub struct Entorno {
    pub env: Env,
    out: Captura,
    err: Captura,
    puertos: Puertos,
    pedidos: Arc<Mutex<Vec<bool>>>,
    pub llamadas: Arc<Mutex<Vec<Vec<String>>>>,
}

impl Entorno {
    pub fn new(root: &Path) -> Self {
        let (out, err) = (Captura::default(), Captura::default());
        let puertos: Puertos = Arc::default();
        let pedidos: Arc<Mutex<Vec<bool>>> = Arc::default();
        let llamadas: Arc<Mutex<Vec<Vec<String>>>> = Arc::default();
        let mut env = Env::real(Anchor::at(root));
        env.out = Box::new(out.clone());
        env.err = Box::new(err.clone());
        let c = llamadas.clone();
        env.runner = Box::new(move |argv| {
            c.lock().unwrap().push(argv.to_vec());
            (0, String::new())
        });
        env.listar = Box::new(Vec::new);
        env.matar = Box::new(|_| panic!("un test no mata procesos"));
        env.diagnostico = Box::new(|anchor, _, _| DiagnosticInputs {
            sensors_dll: anchor.lib_dir().join("LibreHardwareMonitorLib.dll"),
            ..Default::default()
        });
        env.vivo = Box::new(|_| true);
        let p = pedidos.clone();
        env.registro = Box::new(move |sensores| {
            p.lock().unwrap().push(sensores);
            (registro(), None)
        });
        let t = puertos.clone();
        env.link = Box::new(move |_| {
            let t = t.clone();
            Arc::new(move || {
                let falso = FakeTransport::new();
                t.lock().unwrap().push(falso.clone());
                Ok(PanelLink::new(falso))
            })
        });
        env.instancia = Box::new(instancia_libre);
        Self {
            env,
            out,
            err,
            puertos,
            pedidos,
            llamadas,
        }
    }

    pub fn run(&mut self, args: &[&OsStr]) -> i32 {
        let args: Vec<OsString> = args.iter().map(|a| a.to_os_string()).collect();
        cli::run(&args, &mut self.env)
    }
    pub fn out(&self) -> String {
        self.out.texto()
    }
    pub fn err(&self) -> String {
        self.err.texto()
    }
    pub fn puertos(&self) -> Vec<FakeTransport> {
        self.puertos.lock().unwrap().clone()
    }
    /// Qué registros se pidieron: `true` = con sidecar.
    pub fn pedidos(&self) -> Vec<bool> {
        self.pedidos.lock().unwrap().clone()
    }
}
