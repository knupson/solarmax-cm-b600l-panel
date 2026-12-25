//! El editor visual de layouts (`vmaxpanel --editor`).
//!
//! `state` es todo el comportamiento sobre el perfil, `control` la lógica de la ventana
//! sin ventana y `window` sólo dibuja. El motor toma los cambios al guardar: el archivo
//! ES el protocolo.

pub mod control;
mod dialogos;
pub mod state;
pub mod theme;
pub mod window;

use eframe::egui;

use crate::cli::Args;
use crate::paths::Anchor;

pub use control::{Abandono, Campo, EditorUi, Opcion, Respuesta, Rol, geometria_inicial};
pub use state::{
    EditorState, demo_history, demo_sample, lineas_grilla, pista_fondo, vista_tras_zoom,
    zoom_step,
};

pub fn run(args: &Args, anchor: &Anchor) -> i32 {
    let perfil = args.profile.clone().unwrap_or_else(|| anchor.default_profile());
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("VMax Panel")
        .with_inner_size([1120.0, 800.0])
        .with_min_inner_size([900.0, 600.0]);
    // El mismo ícono que la bandeja; si falta, no pasa nada.
    if let Ok(img) = image::open(anchor.assets_dir().join("vmaxpanel.ico")) {
        let img = img.into_rgba8();
        let (width, height) = img.dimensions();
        viewport = viewport.with_icon(egui::IconData { rgba: img.into_raw(), width, height });
    }
    let opciones = eframe::NativeOptions { viewport, ..Default::default() };
    let anchor = anchor.clone();
    let resultado = eframe::run_native(
        "vmaxpanel-editor",
        opciones,
        Box::new(move |cc| {
            Ok(Box::new(window::Aplicacion::con_hilos(&cc.egui_ctx, perfil, anchor)))
        }),
    );
    match resultado {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("the editor could not open: {e}");
            3
        }
    }
}
