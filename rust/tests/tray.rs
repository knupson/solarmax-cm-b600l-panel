// Port de tests/test_tray.py. La bandeja es pegamento contra Win32; acá va lo que es
// lógica. El shell de Windows, la app, el editor y el registro son falsos.

use std::{
    cell::{Cell, RefCell},
    io,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex},
};

use serde_json::{Value, json};
use vmaxpanel::tray::*;

#[derive(Default)]
struct FakeApp {
    estado: Value,
    perfil: PathBuf,
    perfiles: Vec<PathBuf>,
    problemas: Vec<String>,
    fps_options: Vec<(i64, String)>,
    fps: Option<f64>,
    brillos: Vec<(i64, String)>,
    brillo: Option<f64>,
    exporta: (Option<PathBuf>, String),
    pedidos: Mutex<Vec<String>>,
}

impl FakeApp {
    fn anotar(&self, pedido: String) {
        self.pedidos.lock().unwrap().push(pedido);
    }
    fn pedidos(&self) -> Vec<String> {
        self.pedidos.lock().unwrap().clone()
    }
}

impl AppBandeja for FakeApp {
    fn state(&self) -> Value {
        self.estado.clone()
    }
    fn profile_path(&self) -> PathBuf {
        self.perfil.clone()
    }
    fn problems(&self) -> Vec<String> {
        self.problemas.clone()
    }
    fn profiles(&self) -> Vec<PathBuf> {
        self.perfiles.clone()
    }
    fn set_profile(&self, path: &Path) {
        self.anotar(format!("perfil {}", path.display()));
    }
    fn fps_options(&self) -> Vec<(i64, String)> {
        self.fps_options.clone()
    }
    fn fps(&self) -> Option<f64> {
        self.fps
    }
    fn set_fps(&self, valor: i64) {
        self.anotar(format!("fps {valor}"));
    }
    fn brightness_options(&self) -> Vec<(i64, String)> {
        self.brillos.clone()
    }
    fn brightness(&self) -> Option<f64> {
        self.brillo
    }
    fn set_brightness(&self, valor: i64) {
        self.anotar(format!("brillo {valor}"));
    }
    fn toggle(&self) {
        self.anotar("toggle".into());
    }
    fn restart(&self) {
        self.anotar("restart".into());
    }
    fn export_profile(&self) -> (Option<PathBuf>, String) {
        self.anotar("export".into());
        self.exporta.clone()
    }
    fn save_screenshot(&self) -> (Option<PathBuf>, String) {
        self.anotar("captura".into());
        self.exporta.clone()
    }
}

/// Cuenta los NIM_ADD y puede rechazar los primeros N.
#[derive(Default)]
struct FakeShell {
    adds: Cell<usize>,
    fallar: usize,
    /// ¿Windows tiene el ícono? Sin él, NIM_MODIFY falla.
    puesto: Cell<bool>,
    salidas: Cell<usize>,
    mensajes: RefCell<Vec<u32>>,
}

impl Shell for FakeShell {
    fn notificar(&self, accion: u32, _tip: &str) -> bool {
        self.mensajes.borrow_mut().push(accion);
        match accion {
            NIM_ADD => {
                self.adds.set(self.adds.get() + 1);
                self.puesto.set(self.adds.get() > self.fallar);
                self.puesto.get()
            }
            NIM_MODIFY => self.puesto.get(),
            _ => {
                self.puesto.set(false);
                true
            }
        }
    }
    fn mostrar_menu(&self, _items: &[Item]) -> u32 {
        0
    }
    fn salir(&self) {
        self.salidas.set(self.salidas.get() + 1);
    }
    fn terminar_bombeo(&self) {}
}

#[derive(Default)]
struct Registro {
    dicho: Mutex<Vec<(bool, String)>>,
    abiertos: Mutex<Vec<PathBuf>>,
}

impl Registro {
    fn texto(&self, error: bool) -> String {
        let dicho = self.dicho.lock().unwrap();
        let lineas = dicho.iter().filter(|(e, _)| *e == error);
        lineas.map(|(_, t)| t.to_lowercase()).collect::<Vec<_>>().join("\n")
    }
    fn abiertos(&self) -> Vec<PathBuf> {
        self.abiertos.lock().unwrap().clone()
    }
}

// Nada sale del proceso: ni hilos, ni programas, ni registro, ni esperas.
fn bandeja_con(app: Arc<FakeApp>, shell: FakeShell) -> (Bandeja<FakeShell>, Arc<Registro>) {
    let registro = Arc::new(Registro::default());
    let mut b = Bandeja::new(app, shell, None);
    b.lanzar = Box::new(|tarea| tarea());
    let r = registro.clone();
    b.decir = Arc::new(move |e, t| r.dicho.lock().unwrap().push((e, t.to_owned())));
    let r = registro.clone();
    b.abrir = Arc::new(move |p| r.abiertos.lock().unwrap().push(p.to_path_buf()));
    b.promover = Box::new(|| false);
    b.dormir = Box::new(|_| {});
    b.lanzar_editor = Box::new(|_| Err(io::Error::other("sin editor en los tests")));
    (b, registro)
}

fn bandeja(app: FakeApp) -> (Bandeja<FakeShell>, Arc<FakeApp>, Arc<Registro>) {
    let app = Arc::new(app);
    let (b, r) = bandeja_con(app.clone(), FakeShell::default());
    (b, app, r)
}

fn corriendo() -> FakeApp {
    FakeApp { estado: json!({"paused": false, "running": true}), ..Default::default() }
}

fn opciones(valores: &[i64]) -> Vec<(i64, String)> {
    valores.iter().map(|v| (*v, format!("{v}"))).collect()
}

#[derive(Clone)]
struct FakeProc(Rc<Cell<bool>>);

impl Proceso for FakeProc {
    fn vivo(&mut self) -> bool {
        self.0.get()
    }
}

#[test]
fn test_tooltip_says_paused() {
    assert!(texto_tooltip(&json!({"paused": true, "running": false})).contains("paused"));
}

#[test]
fn test_tooltip_says_stopped() {
    let tip = texto_tooltip(&json!({"paused": false, "running": false}));
    assert!(tip.to_lowercase().contains("stopped"));
}

#[test]
fn test_tooltip_shows_the_profile_and_the_frame_count() {
    let tip = texto_tooltip(&json!({
        "paused": false, "running": true, "profile": "Vitals", "frames": 1234,
        "sample": {"cpu.temp": 45.4, "gpu.temp": "n/a"},
    }));
    assert!(tip.contains("Vitals") && tip.contains("1234"), "{tip}");
    assert!(tip.contains("CPU 45°C") && !tip.contains("GPU"), "{tip}");
}

#[test]
fn test_tooltip_never_exceeds_the_win32_limit() {
    for perfil in ["P".repeat(400), "🔥".repeat(200)] {
        let tip = texto_tooltip(&json!({
            "paused": false, "running": true, "profile": perfil, "frames": 1,
        }));
        assert!(tip.encode_utf16().count() <= 127);
    }
}

#[test]
fn test_the_tray_does_not_open_a_second_editor() {
    let (mut b, _, _) = bandeja(corriendo());
    let lanzados: Rc<RefCell<Vec<FakeProc>>> = Rc::default();
    let l = lanzados.clone();
    b.lanzar_editor = Box::new(move |_| {
        let p = FakeProc(Rc::new(Cell::new(true)));
        l.borrow_mut().push(p.clone());
        Ok(Box::new(p))
    });

    b.abrir_editor();
    assert_eq!(lanzados.borrow().len(), 1);
    b.abrir_editor();
    assert_eq!(lanzados.borrow().len(), 1, "it opened a second editor with one already alive");

    lanzados.borrow()[0].0.set(false); // el usuario lo cerró
    b.abrir_editor();
    assert_eq!(lanzados.borrow().len(), 2, "it did not reopen after that one closed");
}

#[test]
fn test_the_icon_asset_ships_and_has_a_small_size_layer() {
    let ico = Path::new(env!("CARGO_MANIFEST_DIR")).join("../vmaxpanel/assets/vmaxpanel.ico");
    let datos = std::fs::read(&ico).expect("the asset is missing");
    let cuantas = u16::from_le_bytes([datos[4], datos[5]]) as usize;
    // En el directorio de un .ico, 0 quiere decir 256.
    let lado = |b: u8| if b == 0 { 256 } else { u32::from(b) };
    let tamanos: Vec<(u32, u32)> = (0..cuantas)
        .map(|i| (lado(datos[6 + 16 * i]), lado(datos[7 + 16 * i])))
        .collect();
    for t in [16, 32, 256] {
        assert!(tamanos.contains(&(t, t)), "falta la capa de {t}: {tamanos:?}");
    }
}

#[test]
fn test_the_fps_submenu_offers_the_measured_options() {
    let (b, _, _) = bandeja(FakeApp {
        fps_options: vec![
            (1, "1 fps · 1% of one core".into()),
            (30, "30 fps · 17% of one core".into()),
            (60, "60 fps · 37% of one core".into()),
        ],
        fps: Some(30.0),
        ..corriendo()
    });
    let entradas = b.opciones().fps;
    let cmds: Vec<u32> = entradas.iter().map(|e| e.0).collect();
    assert_eq!(cmds, [CMD_FPS_BASE, CMD_FPS_BASE + 1, CMD_FPS_BASE + 2]);
    let marcas: Vec<bool> = entradas.iter().map(|e| e.2).collect();
    assert_eq!(marcas, [false, true, false]);
    assert!(entradas[2].1.contains("37%"));
}

#[test]
fn test_picking_an_fps_writes_it_through_the_app() {
    let (b, app, _) = bandeja(FakeApp {
        fps_options: opciones(&[1, 30, 60]),
        fps: Some(1.0),
        ..corriendo()
    });
    b.despachar(CMD_FPS_BASE + 2);
    assert_eq!(app.pedidos(), ["fps 60"]);
}

#[test]
fn test_the_fps_commands_do_not_collide_with_the_other_menu_ids() {
    let fijos = [CMD_STATE, CMD_TOGGLE, CMD_EDITOR, CMD_PROFILE, CMD_LOG, CMD_RESTART, CMD_QUIT];
    for i in 0..16 {
        assert!(!fijos.contains(&(CMD_FPS_BASE + i)));
    }
}

#[test]
fn test_the_fps_picker_is_refused_while_the_editor_is_open() {
    let (b, app, _) = bandeja(FakeApp {
        fps_options: opciones(&[1, 60]),
        fps: Some(1.0),
        ..corriendo()
    });
    *b.editor.borrow_mut() = Some(Box::new(FakeProc(Rc::new(Cell::new(true)))));
    b.despachar(CMD_FPS_BASE + 1);
    assert!(app.pedidos().is_empty(), "it wrote the profile with the editor open");
    assert!(b.editor_abierto());
    // Y el menú lo dice en vez de ofrecer perfil y fps.
    let items = menu(&app.state(), true, &b.opciones());
    let grises: Vec<&str> = items
        .iter()
        .filter_map(|i| match i {
            Item::Entrada { texto, gris: true, .. } => Some(texto.as_str()),
            _ => None,
        })
        .collect();
    assert!(grises.contains(&"Profile (close the editor first)"));
    assert!(grises.contains(&"Frames per second (close the editor first)"));
}

#[test]
fn test_the_profile_submenu_marks_the_current_one() {
    let a = PathBuf::from("x/vitals.json");
    let actual = PathBuf::from("x/apex.json");
    let (b, app, _) = bandeja(FakeApp {
        perfil: actual.clone(),
        perfiles: vec![actual, a.clone()],
        ..corriendo()
    });
    let entradas = b.opciones().perfiles;
    let nombres: Vec<&str> = entradas.iter().map(|e| e.1.as_str()).collect();
    assert_eq!(nombres, ["apex", "vitals"]);
    let marcas: Vec<bool> = entradas.iter().map(|e| e.2).collect();
    assert_eq!(marcas, [true, false]);
    b.despachar(CMD_PROFILE_BASE + 1);
    assert_eq!(app.pedidos(), [format!("perfil {}", a.display())]);
}

#[test]
fn test_the_profile_and_fps_command_ranges_do_not_overlap() {
    for i in 0..32 {
        assert!(!(CMD_FPS_BASE..CMD_FPS_BASE + 64).contains(&(CMD_PROFILE_BASE + i)));
    }
}

#[test]
fn test_the_menu_lists_the_problems_reported_by_the_app() {
    let (b, app, _) = bandeja(FakeApp {
        problemas: vec![
            "perfil rechazado: metrica desconocida 'x'".into(),
            "fuente no encontrada: Bahnschrift".into(),
            "no data: cpu.power".into(),
        ],
        ..corriendo()
    });
    let lineas = lineas_de_problemas(&app.problems());
    assert_eq!(lineas.len(), 3);
    assert!(lineas.iter().any(|l| l.contains("rechazado")));
    for l in &lineas {
        assert!(l.chars().count() <= 74, "{l}");
    }
    // Van arriba, antes de la primera acción.
    let items = menu(&app.state(), false, &b.opciones());
    let corte = items.iter().position(|i| *i == Item::Separador).unwrap();
    assert_eq!(corte, 4);
}

#[test]
fn test_no_problems_shows_a_single_ok_line() {
    assert!(lineas_de_problemas(&[]).is_empty());
}

#[test]
fn test_too_many_problems_are_capped_with_a_counter() {
    let problemas: Vec<String> = (0..20).map(|i| format!("problema {i}")).collect();
    let lineas = lineas_de_problemas(&problemas);
    assert!(lineas.len() <= 5);
    assert!(lineas.last().unwrap().contains("16"));
}

#[test]
fn test_the_brightness_submenu_marks_the_current_value() {
    let (b, app, _) = bandeja(FakeApp {
        brillos: opciones(&[25, 50, 100]),
        brillo: Some(50.0),
        ..corriendo()
    });
    let marcas: Vec<bool> = b.opciones().brillo.iter().map(|e| e.2).collect();
    assert_eq!(marcas, [false, true, false]);
    b.despachar(CMD_BRIGHT_BASE + 2);
    assert_eq!(app.pedidos(), ["brillo 100"]);
}

#[test]
fn test_the_export_command_reaches_the_app() {
    let destino = PathBuf::from("salidas/x.vmaxpanel");
    let (b, app, registro) = bandeja(FakeApp {
        exporta: (Some(destino), "exportado a x.vmaxpanel".into()),
        ..corriendo()
    });
    b.despachar(CMD_EXPORT);
    assert_eq!(app.pedidos(), ["export"]);
    assert_eq!(registro.abiertos(), [PathBuf::from("salidas")]);
    assert!(registro.texto(false).contains("x.vmaxpanel"));
}

#[test]
fn test_a_failed_export_does_not_open_anything() {
    let (b, _, registro) = bandeja(FakeApp {
        exporta: (None, "could not export: the profile is not valid".into()),
        ..corriendo()
    });
    b.despachar(CMD_EXPORT);
    assert!(registro.abiertos().is_empty());
    assert!(registro.texto(false).contains("could not"));
}

// --- el ícono tiene que existir de verdad ---

fn con_shell(fallar: usize) -> (Bandeja<FakeShell>, Arc<Registro>) {
    let shell = FakeShell { fallar, ..Default::default() };
    bandeja_con(Arc::new(corriendo()), shell)
}

#[test]
fn test_a_rejected_icon_is_retried_and_reported() {
    let (b, registro) = con_shell(2);
    b.agregar_icono();
    assert!(b.shell.adds.get() >= 3, "no reintentó");
    assert!(b.icono_puesto());
    assert!(registro.texto(false).contains("tray"));
}

#[test]
fn test_an_icon_that_never_gets_accepted_says_so() {
    let (b, registro) = con_shell(99);
    b.agregar_icono();
    assert!(!b.icono_puesto());
    // A stderr: es una falla, y el log de la bandeja junta las dos salidas.
    let salida = registro.texto(true);
    assert!(salida.contains("could not"));
    assert!(salida.contains("vmaxpanel --editor"), "with no icon, say the plan B");
}

#[test]
fn test_the_icon_is_added_again_when_explorer_restarts() {
    const BARRA_CREADA: u32 = 0xC123;
    let (b, _) = con_shell(0);
    b.agregar_icono();
    assert_eq!(b.shell.adds.get(), 1);
    // La barra nueva no tiene el ícono viejo.
    b.shell.puesto.set(false);
    b.atender(evento(BARRA_CREADA, 0, BARRA_CREADA).unwrap());
    assert_eq!(b.shell.adds.get(), 2, "it did not put the icon back");
}

// --- que el ícono se VEA, no sólo que exista ---

fn entrada_icono(subclave: &str, exe: &str, tip: &str, promovido: Option<u32>) -> EntradaIcono {
    EntradaIcono {
        subclave: subclave.into(),
        exe: exe.into(),
        tooltip: tip.into(),
        promovido,
    }
}

fn promover(entradas: Vec<EntradaIcono>) -> (bool, Vec<(String, u32)>) {
    let mut escritos = Vec::new();
    let puesto = promover_icono(
        r"C:\py\pythonw.exe",
        "VMax Panel",
        || Ok(entradas),
        |k, v| {
            escritos.push((k.to_owned(), v));
            Ok(())
        },
    );
    (puesto, escritos)
}

#[test]
fn test_the_icon_promotes_itself_when_windows_hid_it_by_default() {
    let (puesto, escritos) = promover(vec![
        entrada_icono("222", r"C:\another\app.exe", "Otra cosa", None),
        entrada_icono("111", r"C:\py\pythonw.exe", "VMax Panel - detenido", None),
    ]);
    assert!(puesto);
    assert_eq!(escritos, [("111".to_owned(), 1)], "it promoted the wrong entry, or none");
}

#[test]
fn test_an_icon_the_user_hid_on_purpose_is_left_alone() {
    let (puesto, escritos) =
        promover(vec![entrada_icono("111", r"C:\py\pythonw.exe", "VMax Panel", Some(0))]);
    assert!(!puesto);
    assert!(escritos.is_empty());
}

#[test]
fn test_an_already_visible_icon_is_not_rewritten() {
    let (puesto, escritos) =
        promover(vec![entrada_icono("111", r"C:\py\pythonw.exe", "VMax Panel", Some(1))]);
    assert!(!puesto);
    assert!(escritos.is_empty());
}

#[test]
fn test_promoting_never_raises_if_the_registry_is_not_there() {
    let leer = || Err(io::Error::other("the key does not exist"));
    assert!(!promover_icono("x", "y", leer, |_, _| Ok(())));
}

#[test]
fn test_after_promoting_the_icon_is_added_again() {
    let (mut b, _) = con_shell(0);
    b.promover = Box::new(|| true);
    b.agregar_icono();
    assert_eq!(b.shell.adds.get(), 2, "it did not add the icon again after promoting it");
    assert!(b.shell.mensajes.borrow().contains(&NIM_DELETE), "there would be two");
}

#[test]
fn test_without_promotion_the_icon_is_added_once() {
    let (b, _) = con_shell(0);
    b.agregar_icono();
    assert_eq!(b.shell.adds.get(), 1);
}

// Windows 10+ manda TaskbarCreated también al cambiar el DPI, con el ícono puesto.
#[test]
fn con_el_icono_todavia_puesto_solo_se_modifica() {
    let (b, registro) = con_shell(0);
    b.agregar_icono();
    b.shell.mensajes.borrow_mut().clear();
    b.atender(Evento::BarraCreada);
    assert_eq!(*b.shell.mensajes.borrow(), [NIM_MODIFY]);
    assert!(b.icono_puesto());
    assert!(registro.texto(true).is_empty());
}

#[test]
fn una_salida_por_panico_borra_el_icono_y_destruye_la_ventana() {
    let (b, _) = con_shell(0);
    b.agregar_icono();
    let caida = catch_unwind(AssertUnwindSafe(|| {
        let _desmonte = Desmonte(&b);
        panic!("explosion de prueba");
    }));
    assert!(caida.is_err());
    assert_eq!(b.shell.mensajes.borrow().last(), Some(&NIM_DELETE));
    assert_eq!(b.shell.salidas.get(), 1);
}

#[test]
fn tras_un_cierre_normal_no_se_desmonta_otra_vez() {
    let (b, _) = con_shell(0);
    b.agregar_icono();
    {
        let _desmonte = Desmonte(&b);
        b.atender(Evento::Destruir);
        b.shell.mensajes.borrow_mut().clear();
    }
    assert!(b.shell.mensajes.borrow().is_empty());
    assert_eq!(b.shell.salidas.get(), 0);
}

/// Un editor que ya terminó, con ese código.
struct Terminado(i32);

impl Proceso for Terminado {
    fn vivo(&mut self) -> bool {
        false
    }
    fn fallo(&mut self) -> Option<i32> {
        (self.0 != 0).then_some(self.0)
    }
}

#[test]
fn un_editor_que_sale_con_error_queda_en_el_log_una_sola_vez() {
    let (b, _, registro) = bandeja(corriendo());
    *b.editor.borrow_mut() = Some(Box::new(Terminado(101)));
    b.atender(Evento::Refrescar);
    b.atender(Evento::Refrescar);
    assert!(!b.editor_abierto());
    assert_eq!(registro.texto(true), "the editor exited with code 101");
}

#[test]
fn un_editor_que_se_cierra_bien_no_dice_nada() {
    let (b, _, registro) = bandeja(corriendo());
    *b.editor.borrow_mut() = Some(Box::new(Terminado(0)));
    assert!(!b.editor_abierto());
    assert!(registro.texto(true).is_empty());
}
