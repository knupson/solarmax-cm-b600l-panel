//! La ventana oculta, el ícono, el menú y el registro. Pegamento contra Win32: sin
//! lógica, que está en el módulo padre.

use std::cell::Cell;
use std::io;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::{ERROR_SUCCESS, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_SAM_FLAGS, RRF_RT_REG_DWORD,
    RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW,
    RegSetValueExW,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NOTIFY_ICON_MESSAGE, NOTIFYICONDATAW, Shell_NotifyIconW,
    ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, ChangeWindowMessageFilterEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyMenu, DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetCursorPos, GetMessageW,
    GetSystemMetrics, GetWindowLongPtrW, HICON, HMENU, IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTSIZE,
    LR_LOADFROMFILE, LR_SHARED, LoadImageW, MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR,
    MF_STRING, MSG, MSGFLT_ALLOW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
    SM_CXSMICON, SM_CYSMICON, SW_SHOWNORMAL, SetForegroundWindow, SetWindowLongPtrW,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WINDOW_EX_STYLE,
    WINDOW_STYLE, WNDCLASSW,
};
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

use super::{Bandeja, Desmonte, EntradaIcono, Item, Shell, WM_DESTROY, WM_TRAY, decir_real, evento};
use crate::app::PanelApp;

const CLAVE_ICONOS: &str = r"Control Panel\NotifyIconSettings";

// El id de "TaskbarCreated" lo asigna Windows: hay que pedirlo.
static BARRA_CREADA: AtomicU32 = AtomicU32::new(0);

struct Ventana {
    hwnd: HWND,
    icono: HICON,
    // El bombeo se corta una sola vez.
    cerrada: Cell<bool>,
}

impl Shell for Ventana {
    fn notificar(&self, accion: u32, tip: &str) -> bool {
        // WCHAR[128] con el cero final.
        let mut texto = [0u16; 128];
        for (d, s) in texto.iter_mut().take(127).zip(tip.encode_utf16()) {
            *d = s;
        }
        let nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: self.icono,
            szTip: texto,
            ..Default::default()
        };
        // SAFETY: la estructura vive durante la llamada y declara su tamaño.
        unsafe { Shell_NotifyIconW(NOTIFY_ICON_MESSAGE(accion), &nid) }.as_bool()
    }

    fn mostrar_menu(&self, items: &[Item]) -> u32 {
        // SAFETY: el menú se crea, se usa y se destruye acá; la ventana es propia.
        unsafe {
            let Ok(menu) = armar(items) else {
                return 0;
            };
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            // Sin esto el menú no se cierra al hacer clic afuera.
            let _ = SetForegroundWindow(self.hwnd);
            // TPM_RETURNCMD: el id elegido vuelve como resultado.
            let cmd = TrackPopupMenu(
                menu,
                TPM_RIGHTBUTTON | TPM_RETURNCMD,
                pt.x,
                pt.y,
                None,
                self.hwnd,
                None,
            );
            let _ = DestroyMenu(menu);
            cmd.0 as u32
        }
    }

    fn salir(&self) {
        // SAFETY: ventana propia, desde su hilo.
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }

    fn terminar_bombeo(&self) {
        if !self.cerrada.replace(true) {
            // SAFETY: sin punteros.
            unsafe { PostQuitMessage(0) };
        }
    }
}

// Los submenús quedan colgados del padre: `DestroyMenu` del raíz los libera.
unsafe fn armar(items: &[Item]) -> windows::core::Result<HMENU> {
    unsafe {
        let menu = CreatePopupMenu()?;
        for item in items {
            match item {
                Item::Separador => AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null())?,
                Item::Entrada { id, texto, gris, marcado } => {
                    let mut banderas = MF_STRING;
                    if *gris {
                        banderas |= MF_GRAYED;
                    }
                    if *marcado {
                        banderas |= MF_CHECKED;
                    }
                    AppendMenuW(menu, banderas, *id as usize, &HSTRING::from(texto.as_str()))?;
                }
                Item::Sub { texto, items } => {
                    let sub = armar(items)?;
                    let texto = HSTRING::from(texto.as_str());
                    AppendMenuW(menu, MF_STRING | MF_POPUP, sub.0 as usize, &texto)?;
                }
            }
        }
        Ok(menu)
    }
}

unsafe extern "system" fn al_mensaje(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: el puntero lo pone `run`, y `Desmonte` destruye la ventana antes de que
    // se suelte la bandeja.
    let bandeja =
        unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Bandeja<Ventana>).as_ref() };
    if let Some(bandeja) = bandeja
        && let Some(ev) = evento(msg, lp.0, BARRA_CREADA.load(Ordering::Relaxed))
    {
        // Un pánico no puede cruzar la frontera de Win32.
        if catch_unwind(AssertUnwindSafe(|| bandeja.atender(ev))).is_err() {
            decir_real(true, "tray: a panic while handling a window message");
        }
        if msg != WM_DESTROY {
            return LRESULT(0);
        }
    }
    // SAFETY: argumentos tal como llegaron.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn ancha(ruta: &Path) -> Vec<u16> {
    ruta.as_os_str().encode_wide().chain([0]).collect()
}

fn cargar_icono(ruta: &Path) -> HICON {
    // SAFETY: la ruta vive durante la llamada; IDI_APPLICATION es un recurso del sistema.
    unsafe {
        if ruta.exists() {
            // Al tamaño chico exacto: reducir la capa de 32 px la vuelve ilegible.
            let chico = |m| match GetSystemMetrics(m) {
                0 => 16,
                n => n,
            };
            let ruta = ancha(ruta);
            if let Ok(h) = LoadImageW(
                None,
                PCWSTR(ruta.as_ptr()),
                IMAGE_ICON,
                chico(SM_CXSMICON),
                chico(SM_CYSMICON),
                LR_LOADFROMFILE,
            ) {
                return HICON(h.0);
            }
        }
        LoadImageW(None, IDI_APPLICATION, IMAGE_ICON, 0, 0, LR_DEFAULTSIZE | LR_SHARED)
            .map(|h| HICON(h.0))
            .unwrap_or_default()
    }
}

fn crear_ventana() -> windows::core::Result<HWND> {
    // SAFETY: clase propia con un manejador estático; la ventana nunca se muestra.
    unsafe {
        BARRA_CREADA.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Relaxed);
        let instancia = GetModuleHandleW(None)?.into();
        let clase = WNDCLASSW {
            lpfnWndProc: Some(al_mensaje),
            hInstance: instancia,
            lpszClassName: w!("VMaxPanelTray"),
            ..Default::default()
        };
        if RegisterClassW(&clase) == 0 {
            return Err(windows::core::Error::from_thread());
        }
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("VMaxPanelTray"),
            w!("VMax Panel"),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instancia),
            None,
        )?;
        // La bandeja corre elevada y explorer no: sin esto el aviso podría no llegar.
        let _ = ChangeWindowMessageFilterEx(
            hwnd,
            BARRA_CREADA.load(Ordering::Relaxed),
            MSGFLT_ALLOW,
            None,
        );
        Ok(hwnd)
    }
}

pub(super) fn run(
    app: Arc<PanelApp>,
    log_path: Option<PathBuf>,
    icono: &Path,
) -> windows::core::Result<()> {
    let hwnd = crear_ventana()?;
    let ventana = Ventana { hwnd, icono: cargar_icono(icono), cerrada: Cell::new(false) };
    let bandeja = Box::new(Bandeja::new(app.clone(), ventana, log_path));
    // SAFETY: la caja sobrevive al bombeo y el puntero se borra antes de soltarla.
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, &*bandeja as *const Bandeja<Ventana> as isize);
    }
    // Se sueltan al revés: primero el ícono y la ventana, después el motor. El motor
    // SIEMPRE se baja: si no, el puerto y el sidecar quedan tomados.
    let _motor = BajarMotor(app.clone());
    let _desmonte = Desmonte(&*bandeja);
    bandeja.agregar_icono();
    // Si ya hay otro motor, la app lo avisa y la bandeja queda para reintentar.
    let _ = app.start();
    // Lo único que confirma en el log que la bandeja llegó a levantar el motor.
    let estado = app.state();
    let mut faltan: Vec<&String> =
        estado["unavailable"].as_object().map(|m| m.keys().collect()).unwrap_or_default();
    faltan.sort();
    decir_real(
        false,
        &format!(
            "tray up (hwnd={}); profile {}; unavailable metrics: {faltan:?}",
            hwnd.0 as usize, estado["profile"]
        ),
    );
    let mut msg = MSG::default();
    // SAFETY: bombeo estándar del hilo que creó la ventana.
    unsafe {
        loop {
            match GetMessageW(&mut msg, None, 0, 0).0 {
                0 => return Ok(()),
                // -1: con un error no hay mensaje que despachar.
                -1 => return Err(windows::core::Error::from_thread()),
                _ => {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
    }
}

struct BajarMotor(Arc<PanelApp>);

impl Drop for BajarMotor {
    fn drop(&mut self) {
        self.0.stop();
    }
}

pub(super) fn shell_open(ruta: &Path) -> bool {
    let ruta = ancha(ruta);
    // SAFETY: cadenas terminadas en cero que viven durante la llamada.
    let r = unsafe {
        ShellExecuteW(None, w!("open"), PCWSTR(ruta.as_ptr()), None, None, SW_SHOWNORMAL)
    };
    r.0 as usize > 32
}

fn abrir_clave(padre: HKEY, ruta: &str, acceso: REG_SAM_FLAGS) -> io::Result<HKEY> {
    let mut clave = HKEY::default();
    // SAFETY: la salida es un HKEY local.
    let r = unsafe { RegOpenKeyExW(padre, &HSTRING::from(ruta), None, acceso, &mut clave) };
    if r != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(r.0 as i32));
    }
    Ok(clave)
}

fn texto(clave: HKEY, nombre: PCWSTR) -> String {
    let mut buf = [0u16; 1024];
    let mut bytes = size_of_val(&buf) as u32;
    // SAFETY: el tamaño declarado es el del búfer.
    let r = unsafe {
        RegGetValueW(
            clave,
            None,
            nombre,
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if r != ERROR_SUCCESS {
        return String::new();
    }
    let largo = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..largo])
}

fn numero(clave: HKEY, nombre: PCWSTR) -> Option<u32> {
    let mut valor = 0u32;
    let mut bytes = 4u32;
    // SAFETY: el búfer es un u32 y así se declara.
    let r = unsafe {
        RegGetValueW(
            clave,
            None,
            nombre,
            RRF_RT_REG_DWORD,
            None,
            Some((&mut valor as *mut u32).cast()),
            Some(&mut bytes),
        )
    };
    (r == ERROR_SUCCESS).then_some(valor)
}

pub(super) fn leer_entradas_icono() -> io::Result<Vec<EntradaIcono>> {
    let raiz = abrir_clave(HKEY_CURRENT_USER, CLAVE_ICONOS, KEY_READ)?;
    let mut fuera = Vec::new();
    for i in 0.. {
        let mut nombre = [0u16; 256];
        let mut largo = nombre.len() as u32;
        // SAFETY: `largo` es la capacidad del búfer.
        let r = unsafe {
            RegEnumKeyExW(
                raiz,
                i,
                Some(PWSTR(nombre.as_mut_ptr())),
                &mut largo,
                None,
                None,
                None,
                None,
            )
        };
        if r != ERROR_SUCCESS {
            break;
        }
        let subclave = String::from_utf16_lossy(&nombre[..largo as usize]);
        let Ok(clave) = abrir_clave(raiz, &subclave, KEY_READ) else {
            continue;
        };
        fuera.push(EntradaIcono {
            exe: texto(clave, w!("ExecutablePath")),
            tooltip: texto(clave, w!("InitialTooltip")),
            promovido: numero(clave, w!("IsPromoted")),
            subclave,
        });
        // SAFETY: clave abierta arriba.
        let _ = unsafe { RegCloseKey(clave) };
    }
    // SAFETY: ídem.
    let _ = unsafe { RegCloseKey(raiz) };
    Ok(fuera)
}

pub(super) fn escribir_promovido(subclave: &str, valor: u32) -> io::Result<()> {
    let ruta = format!(r"{CLAVE_ICONOS}\{subclave}");
    let clave = abrir_clave(HKEY_CURRENT_USER, &ruta, KEY_SET_VALUE)?;
    // SAFETY: cuatro bytes de un DWORD.
    let r = unsafe {
        RegSetValueExW(clave, w!("IsPromoted"), None, REG_DWORD, Some(&valor.to_le_bytes()))
    };
    // SAFETY: clave abierta arriba.
    let _ = unsafe { RegCloseKey(clave) };
    if r != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(r.0 as i32));
    }
    Ok(())
}
