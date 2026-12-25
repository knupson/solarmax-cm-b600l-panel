//! Diálogos de archivo de Windows (IFileDialog). Son modales, como los de Tkinter.

use std::path::PathBuf;

use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree,
};
use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, FileSaveDialog, IFileDialog,
    IFileOpenDialog, IFileSaveDialog, SIGDN_FILESYSPATH,
};
use windows::core::{HSTRING, Interface, PCWSTR};

/// (nombre, patrones separados por `;`)
pub type Filtro = (&'static str, &'static str);

pub enum Pedido {
    Abrir { titulo: &'static str, filtros: Vec<Filtro> },
    Carpeta { titulo: &'static str },
    Guardar { titulo: &'static str, nombre: String, extension: &'static str, filtros: Vec<Filtro> },
}

/// `None` si se canceló o el diálogo no pudo abrirse.
pub fn mostrar(pedido: &Pedido) -> Option<PathBuf> {
    // SAFETY: COM en el hilo de la interfaz; las cadenas viven hasta que vuelve `Show`.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let (dialogo, titulo, filtros): (IFileDialog, &str, &[Filtro]) = match pedido {
            Pedido::Abrir { titulo, filtros } => (abrir()?, titulo, filtros),
            Pedido::Carpeta { titulo } => (abrir()?, titulo, &[]),
            Pedido::Guardar { titulo, filtros, .. } => {
                let d: IFileSaveDialog =
                    CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
                (d.cast().ok()?, titulo, filtros)
            }
        };
        dialogo.SetTitle(&HSTRING::from(titulo)).ok()?;
        let cadenas: Vec<(HSTRING, HSTRING)> =
            filtros.iter().map(|(n, p)| (HSTRING::from(*n), HSTRING::from(*p))).collect();
        let specs: Vec<COMDLG_FILTERSPEC> = cadenas
            .iter()
            .map(|(n, p)| COMDLG_FILTERSPEC {
                pszName: PCWSTR(n.as_ptr()),
                pszSpec: PCWSTR(p.as_ptr()),
            })
            .collect();
        if !specs.is_empty() {
            dialogo.SetFileTypes(&specs).ok()?;
        }
        let mut opciones = dialogo.GetOptions().ok()? | FOS_FORCEFILESYSTEM;
        if matches!(pedido, Pedido::Carpeta { .. }) {
            opciones |= FOS_PICKFOLDERS;
        }
        dialogo.SetOptions(opciones).ok()?;
        if let Pedido::Guardar { nombre, extension, .. } = pedido {
            dialogo.SetFileName(&HSTRING::from(nombre.as_str())).ok()?;
            dialogo.SetDefaultExtension(&HSTRING::from(*extension)).ok()?;
        }
        dialogo.Show(Some(GetActiveWindow())).ok()?;
        let elegido = dialogo.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let ruta = elegido.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(elegido.0 as *const _));
        ruta
    }
}

unsafe fn abrir() -> Option<IFileDialog> {
    // SAFETY: el llamador ya inicializó COM.
    let d: IFileOpenDialog =
        unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }.ok()?;
    d.cast().ok()
}
