mod support;
#[path = "support/panel.rs"]
mod panel;
#[path = "support/entorno.rs"]
mod entorno;

use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use support::TempDir;
use vmaxpanel::bundle::{self, ImportOptions};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

struct Entorno {
    _tmp: TempDir,
    root: PathBuf,
    perfil: PathBuf,
    perfiles: PathBuf,
    assets: PathBuf,
    zip: PathBuf,
}
impl Entorno {
    fn new() -> Self {
        let tmp = TempDir::new();
        let root = tmp.path().to_path_buf();
        let perfiles = root.join("profiles");
        let assets = root.join("assets");
        fs::create_dir_all(&perfiles).unwrap();
        fs::create_dir_all(&assets).unwrap();
        fs::write(
            assets.join("fondo.mp4"),
            b"not really an mp4 but it will do",
        )
        .unwrap();
        let perfil = perfiles.join("mio.json");
        fs::write(&perfil, serde_json::to_vec(&minimal()).unwrap()).unwrap();
        let zip = root.join("b.vmaxpanel");
        Self {
            _tmp: tmp,
            root,
            perfil,
            perfiles,
            assets,
            zip,
        }
    }
    fn export(&self) -> bundle::ExportInfo {
        bundle::export_profile(&self.perfil, &self.zip, &self.assets).unwrap()
    }
    fn import(&self) -> bundle::ImportInfo {
        bundle::import_bundle_with(
            &self.zip,
            &self.root.join("p2"),
            &self.root.join("a2"),
            &ImportOptions::default(),
            |_| true,
            |a, b| fs::rename(a, b),
        )
        .unwrap()
    }
    fn raw(&self, raw: Value) {
        fs::write(&self.perfil, serde_json::to_vec(&raw).unwrap()).unwrap();
    }
}
fn minimal() -> Value {
    json!({"version":1,"name":"Mio","designed_for":{"width":320,"height":1480},
        "panel":{"rotate":180,"brightness":100,"fps":1,"jpeg_quality":82},
        "fonts":{"f":{"family":"Consolas","size":14}},
        "background":{"type":"video","src":"fondo.mp4","fit":"cover","fps":30,"color":"#000000"},
        "widgets":[{"id":"a","type":"text","metric":"cpu.load","x":0,"y":0,"font":"f","color":"#FFFFFF","format":"{:.0f}"}]})
}
fn zip_at(path: &Path, files: &[(&str, Vec<u8>)]) {
    let mut z = ZipWriter::new(fs::File::create(path).unwrap());
    for (name, data) in files {
        z.start_file(*name, SimpleFileOptions::default()).unwrap();
        z.write_all(data).unwrap();
    }
    z.finish().unwrap();
}
fn bad_member(e: &Entorno, name: &str) {
    zip_at(
        &e.zip,
        &[
            ("perfil.json", serde_json::to_vec(&minimal()).unwrap()),
            (name, b"x".to_vec()),
        ],
    );
}
fn rejected(e: &Entorno) -> String {
    bundle::import_bundle(&e.zip, &e.root.join("p2"), &e.root.join("a2"), "fallar")
        .unwrap_err()
        .to_string()
}

#[test]
fn test_exporting_puts_the_profile_and_its_asset_in_the_zip() {
    let e = Entorno::new();
    let info = e.export();
    let mut z = ZipArchive::new(fs::File::open(&e.zip).unwrap()).unwrap();
    for name in ["perfil.json", "assets/fondo.mp4", "bundle.json"] {
        assert!(z.by_name(name).is_ok());
    }
    assert_eq!(info.assets, ["fondo.mp4"]);
}
#[test]
fn test_the_manifest_records_what_the_profile_needs() {
    let e = Entorno::new();
    e.export();
    let m = bundle::describe_bundle(&e.zip).unwrap();
    assert_eq!(m["name"], "Mio");
    assert_eq!(m["designed_for"], json!({"width":320,"height":1480}));
    assert_eq!(m["fonts"], json!(["Consolas"]));
    assert_eq!(m["format"], bundle::FORMATO);
    assert!(m["exported"].as_str().unwrap().ends_with("+00:00"));
}
#[test]
fn test_exporting_an_invalid_profile_refuses() {
    let e = Entorno::new();
    fs::write(&e.perfil, b"{ no").unwrap();
    assert!(
        bundle::export_profile(&e.perfil, &e.zip, &e.assets)
            .unwrap_err()
            .to_string()
            .contains("profile")
    );
    e.raw(json!({"name":"x"}));
    assert!(bundle::export_profile(&e.perfil, &e.zip, &e.assets).is_err());
}
#[test]
fn test_a_missing_asset_is_reported_but_does_not_block_the_export() {
    let e = Entorno::new();
    fs::remove_file(e.assets.join("fondo.mp4")).unwrap();
    let i = e.export();
    assert_eq!(i.faltantes, ["fondo.mp4"]);
    assert!(i.assets.is_empty());
}
#[test]
fn test_a_sequence_folder_is_exported_whole() {
    let e = Entorno::new();
    fs::create_dir(e.assets.join("cuadros")).unwrap();
    for n in 0..3 {
        fs::write(e.assets.join(format!("cuadros/{n}.png")), b"x").unwrap();
    }
    let mut raw = minimal();
    raw["background"]["type"] = json!("sequence");
    raw["background"]["src"] = json!("cuadros");
    e.raw(raw);
    e.export();
    let z = ZipArchive::new(fs::File::open(&e.zip).unwrap()).unwrap();
    assert_eq!(
        z.file_names()
            .filter(|n| n.as_ref().is_ok_and(|s| s.starts_with("assets/cuadros/")))
            .count(),
        3
    );
}
#[test]
fn test_importing_restores_the_profile_and_the_asset() {
    let e = Entorno::new();
    e.export();
    let i = e.import();
    assert_eq!(i.profile.file_name().unwrap(), "mio.json");
    assert_eq!(
        fs::read(e.root.join("a2/fondo.mp4")).unwrap(),
        b"not really an mp4 but it will do"
    );
}
#[test]
fn test_importing_validates_before_writing_anything() {
    let e = Entorno::new();
    zip_at(
        &e.zip,
        &[
            ("perfil.json", br#"{"name":"x"}"#.to_vec()),
            ("assets/algo.bin", b"x".to_vec()),
        ],
    );
    rejected(&e);
    assert!(!e.root.join("p2").exists());
    assert!(!e.root.join("a2").exists());
}
#[test]
fn test_an_entry_that_escapes_the_destination_is_refused() {
    let e = Entorno::new();
    for n in ["assets/../../escapado.txt", r"assets/..\..\escapado.txt"] {
        bad_member(&e, n);
        assert!(rejected(&e).contains("escapes"));
        assert!(!e.root.join("p2").exists());
    }
}
#[test]
fn test_an_absolute_entry_is_refused() {
    let e = Entorno::new();
    for n in ["C:/Windows/system32/algo.dll", "/tmp/x", r"\\server\x"] {
        bad_member(&e, n);
        assert!(rejected(&e).contains("escapes"));
    }
}
#[test]
fn test_an_oversized_member_is_refused() {
    let e = Entorno::new();
    bad_member(&e, "assets/x");
    let o = ImportOptions {
        max_miembro: 100,
        ..Default::default()
    };
    let err = bundle::import_bundle_with(
        &e.zip,
        &e.root.join("p2"),
        &e.root.join("a2"),
        &o,
        |_| true,
        |a, b| fs::rename(a, b),
    )
    .unwrap_err();
    assert!(err.to_string().contains("too large"));
}
#[test]
fn test_importing_does_not_overwrite_by_default() {
    let e = Entorno::new();
    e.export();
    assert!(
        bundle::import_bundle(&e.zip, &e.perfiles, &e.assets, "fallar")
            .unwrap_err()
            .to_string()
            .contains("already exists")
    );
}
#[test]
fn test_importing_can_rename_instead_of_overwriting() {
    let e = Entorno::new();
    e.export();
    let i = bundle::import_bundle(&e.zip, &e.perfiles, &e.assets, "renombrar").unwrap();
    assert_eq!(i.profile.file_name().unwrap(), "mio-2.json");
    assert!(e.perfil.exists());
}
#[test]
fn test_importing_can_overwrite_when_asked() {
    let e = Entorno::new();
    e.export();
    e.raw(json!({"roto":true}));
    let i = bundle::import_bundle(&e.zip, &e.perfiles, &e.assets, "pisar").unwrap();
    assert_eq!(i.profile, e.perfil);
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&e.perfil).unwrap()).unwrap()["name"],
        "Mio"
    );
}
#[test]
fn test_importing_reports_the_fonts_that_are_missing_here() {
    let e = Entorno::new();
    let mut raw = minimal();
    raw["fonts"]["f"]["family"] = json!("NoExisteEnNingunaMaquina");
    e.raw(raw);
    e.export();
    let i = bundle::import_bundle_with(
        &e.zip,
        &e.root.join("p2"),
        &e.root.join("a2"),
        &ImportOptions::default(),
        |_| false,
        |a, b| fs::rename(a, b),
    )
    .unwrap();
    assert_eq!(i.fuentes_faltantes, ["NoExisteEnNingunaMaquina"]);
}
#[test]
fn test_the_destination_folders_are_created_if_needed() {
    let e = Entorno::new();
    e.export();
    bundle::import_bundle(
        &e.zip,
        &e.root.join("nuevo/p"),
        &e.root.join("nuevo/a"),
        "fallar",
    )
    .unwrap();
    assert!(e.root.join("nuevo/p/mio.json").exists());
}
#[test]
fn test_a_zip_that_is_not_a_bundle_is_refused() {
    let e = Entorno::new();
    zip_at(&e.zip, &[("hola.txt", b"x".to_vec())]);
    assert!(rejected(&e).contains("perfil.json"));
}
#[test]
fn test_a_file_that_is_not_a_zip_is_refused() {
    let e = Entorno::new();
    fs::write(&e.zip, b"esto no es un zip").unwrap();
    assert!(rejected(&e).contains("bundle"));
}
#[test]
fn test_a_roundtrip_keeps_the_profile_byte_identical() {
    let e = Entorno::new();
    e.export();
    assert_eq!(
        fs::read(e.import().profile).unwrap(),
        fs::read(&e.perfil).unwrap()
    );
}
// El CLI usa las carpetas del ancla: `<root>/vmaxpanel/{profiles,assets}`.
fn cli_en(root: &Path, args: &[&std::ffi::OsStr]) -> (entorno::Entorno, i32) {
    let mut c = entorno::Entorno::new(root);
    let code = c.run(args);
    (c, code)
}
fn cli_exporta(e: &Entorno, salida: &Path) -> (entorno::Entorno, i32) {
    let assets = e.root.join("vmaxpanel/assets");
    fs::create_dir_all(&assets).unwrap();
    fs::copy(e.assets.join("fondo.mp4"), assets.join("fondo.mp4")).unwrap();
    cli_en(
        &e.root,
        &[
            "--profile".as_ref(),
            e.perfil.as_os_str(),
            "--exportar".as_ref(),
            salida.as_os_str(),
        ],
    )
}
#[test]
fn test_the_cli_exports_the_current_profile() {
    let e = Entorno::new();
    let salida = e.root.join("salida.vmaxpanel");
    let (c, code) = cli_exporta(&e, &salida);
    assert_eq!(code, 0, "{}", c.out());
    assert!(salida.exists());
    assert!(c.out().contains("fondo.mp4"));
}
#[test]
fn test_the_cli_import_reports_where_it_landed() {
    let e = Entorno::new();
    e.export();
    let destino = e.root.join("destino");
    let (c, code) = cli_en(&destino, &["--importar".as_ref(), e.zip.as_os_str()]);
    assert_eq!(code, 0, "{}", c.out());
    assert!(destino.join("vmaxpanel/profiles/mio.json").exists());
    assert!(c.out().contains("mio.json"));
}
#[test]
fn test_the_cli_import_of_a_broken_bundle_fails_loudly() {
    let e = Entorno::new();
    let falso = e.root.join("x.vmaxpanel");
    fs::write(&falso, b"no soy un zip").unwrap();
    let (c, code) = cli_en(&e.root, &["--importar".as_ref(), falso.as_os_str()]);
    assert_eq!(code, 2);
    assert!(c.out().to_lowercase().contains("bundle"));
}
#[test]
fn test_the_cli_export_refuses_to_overwrite_silently() {
    let e = Entorno::new();
    let salida = e.root.join("s.vmaxpanel");
    assert_eq!(cli_exporta(&e, &salida).1, 0);
    let (c, code) = cli_exporta(&e, &salida);
    assert_eq!(code, 2);
    assert!(c.out().contains("already exists"));
}
#[test]
fn test_a_profile_with_crlf_survives_the_roundtrip() {
    let e = Entorno::new();
    fs::write(
        &e.perfil,
        serde_json::to_string_pretty(&minimal())
            .unwrap()
            .replace('\n', "\r\n"),
    )
    .unwrap();
    e.export();
    let bytes = fs::read(e.import().profile).unwrap();
    assert_eq!(bytes, fs::read(&e.perfil).unwrap());
    assert!(bytes.windows(2).any(|w| w == b"\r\n"));
}
fn atomic_failure(asset: bool) {
    let e = Entorno::new();
    e.export();
    let dest = if asset {
        e.assets.join("fondo.mp4")
    } else {
        e.perfil.clone()
    };
    fs::write(&dest, b"contenido anterior").unwrap();
    let o = ImportOptions {
        si_existe: "pisar",
        ..Default::default()
    };
    assert!(
        bundle::import_bundle_with(
            &e.zip,
            &e.perfiles,
            &e.assets,
            &o,
            |_| true,
            |a, b| {
                if b == dest {
                    Err(std::io::Error::other("disco lleno justo ahora"))
                } else {
                    fs::rename(a, b)
                }
            }
        )
        .is_err()
    );
    assert_eq!(fs::read(dest).unwrap(), b"contenido anterior");
    for dir in [&e.perfiles, &e.assets] {
        assert!(
            !fs::read_dir(dir).unwrap().any(|p| p
                .unwrap()
                .path()
                .extension()
                .is_some_and(|e| e == "tmp"))
        );
    }
}
#[test]
fn test_importing_over_a_live_profile_is_atomic() {
    atomic_failure(false);
}
#[test]
fn test_an_asset_is_also_written_atomically() {
    atomic_failure(true);
}

#[test]
fn importa_fixture_exportado_por_python() {
    let e = Entorno::new();
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/vitals-python.vmaxpanel");
    let i =
        bundle::import_bundle(&fixture, &e.root.join("p2"), &e.root.join("a2"), "fallar").unwrap();
    assert!(i.profile.is_file());
    assert_eq!(fs::read(i.profile).unwrap(), {
        use std::io::Read;
        let mut z = ZipArchive::new(fs::File::open(fixture).unwrap()).unwrap();
        let mut b = Vec::new();
        z.by_name("perfil.json")
            .unwrap()
            .read_to_end(&mut b)
            .unwrap();
        b
    });
}
#[test]
fn rechaza_total_excesivo_y_politica_invalida() {
    let e = Entorno::new();
    e.export();
    let o = ImportOptions {
        max_total: 10,
        ..Default::default()
    };
    assert!(
        bundle::import_bundle_with(
            &e.zip,
            &e.root.join("p2"),
            &e.root.join("a2"),
            &o,
            |_| true,
            |a, b| fs::rename(a, b)
        )
        .unwrap_err()
        .to_string()
        .contains("expands")
    );
    assert!(bundle::import_bundle(&e.zip, &e.perfiles, &e.assets, "otra").is_err());
}

#[test]
fn rechaza_todos_los_nombres_antes_de_instalar_assets_validos() {
    let e = Entorno::new();
    for name in [
        "z/../afuera",
        r"assets/x:stream",
        "assets/.. /afuera",
        "assets/x.",
    ] {
        zip_at(
            &e.zip,
            &[
                ("perfil.json", serde_json::to_vec(&minimal()).unwrap()),
                ("assets/primero", b"bueno".to_vec()),
                (name, b"malo".to_vec()),
            ],
        );
        assert!(rejected(&e).contains("escapes"));
        assert!(!e.root.join("p2").exists());
        assert!(!e.root.join("a2").exists());
    }
}

#[test]
fn tolera_manifiesto_ausente_o_roto_y_no_instala_extras() {
    let e = Entorno::new();
    for with_manifest in [false, true] {
        let mut files = vec![
            ("perfil.json", serde_json::to_vec(&minimal()).unwrap()),
            ("futuro.txt", b"extra".to_vec()),
        ];
        if with_manifest {
            files.push(("bundle.json", b"{roto".to_vec()));
        }
        zip_at(&e.zip, &files);
        let info = bundle::import_bundle_with(
            &e.zip,
            &e.root.join("p2"),
            &e.root.join("a2"),
            &ImportOptions {
                si_existe: "pisar",
                ..Default::default()
            },
            |_| true,
            |a, b| fs::rename(a, b),
        )
        .unwrap();
        assert_eq!(info.profile.file_name().unwrap(), "Mio.json");
        assert_eq!(info.manifest, json!({}));
        assert!(info.assets.is_empty());
        assert!(!e.root.join("futuro.txt").exists());
    }
}

#[test]
fn secuencia_vacia_se_reporta_y_fuentes_se_deduplican_sin_distinguir_mayusculas() {
    let e = Entorno::new();
    fs::create_dir(e.assets.join("vacia")).unwrap();
    let mut raw = minimal();
    raw["background"]["type"] = json!("sequence");
    raw["background"]["src"] = json!("vacia");
    raw["fonts"]["otra"] = json!({"family":"consolas","size":16});
    e.raw(raw);
    let info = e.export();
    assert_eq!(info.faltantes, ["vacia"]);
    assert!(info.assets.is_empty());
    assert_eq!(info.fonts, ["Consolas"]);
}

fn zip_con_profile_file(e: &Entorno, profile_file: &str) {
    zip_at(
        &e.zip,
        &[
            ("perfil.json", serde_json::to_vec(&minimal()).unwrap()),
            (
                "bundle.json",
                serde_json::to_vec(&json!({"profile_file": profile_file})).unwrap(),
            ),
        ],
    );
}
fn importar_en_p2(e: &Entorno, si_existe: &str) -> Result<bundle::ImportInfo, bundle::BundleError> {
    bundle::import_bundle(&e.zip, &e.root.join("p2"), &e.root.join("a2"), si_existe)
}
fn hijos(dir: &Path) -> Vec<String> {
    let mut v: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|f| f.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn un_profile_file_sin_nombre_nunca_escribe_fuera_de_la_carpeta_de_perfiles() {
    for name in [".", "./", "/", "C:"] {
        let e = Entorno::new();
        fs::create_dir(e.root.join("p2")).unwrap();
        zip_con_profile_file(&e, name);
        let antes = hijos(&e.root);
        assert!(importar_en_p2(&e, "fallar").is_err(), "{name}");
        assert!(importar_en_p2(&e, "pisar").is_err(), "{name}");
        assert_eq!(hijos(&e.root), antes, "{name}");
        // Python: _nombre_libre(profiles_dir, profiles_dir.name)
        let info = importar_en_p2(&e, "renombrar").unwrap();
        assert_eq!(info.profile.file_name().unwrap(), "p2-2", "{name}");
        assert_eq!(hijos(&e.root.join("p2")), ["p2-2"], "{name}");
        assert!(!e.root.join("p2-2").exists(), "{name}");
    }
}

#[test]
fn un_profile_file_sin_nombre_falla_si_la_carpeta_de_perfiles_no_existe() {
    for si_existe in ["fallar", "renombrar", "pisar"] {
        let e = Entorno::new();
        zip_con_profile_file(&e, ".");
        let antes = hijos(&e.root);
        assert!(importar_en_p2(&e, si_existe).is_err(), "{si_existe}");
        assert!(!e.root.join("p2").is_file(), "{si_existe}");
        assert!(!e.root.join("p2-2").exists(), "{si_existe}");
        let despues: Vec<_> = hijos(&e.root)
            .into_iter()
            .filter(|n| n != "p2" && n != "a2")
            .collect();
        assert_eq!(despues, antes, "{si_existe}");
    }
}

#[test]
fn el_nombre_del_perfil_se_calcula_como_path_name_de_python() {
    for name in ["x/", "x/.", "x//", r"a\x\", "C:x"] {
        let e = Entorno::new();
        fs::create_dir(e.root.join("p2")).unwrap();
        zip_con_profile_file(&e, name);
        importar_en_p2(&e, "renombrar").unwrap();
        importar_en_p2(&e, "renombrar").unwrap();
        assert_eq!(hijos(&e.root.join("p2")), ["x", "x-2"], "{name}");
        assert!(!e.root.join("p2-2").exists(), "{name}");
    }
    for name in ["..", "x/.."] {
        let e = Entorno::new();
        zip_con_profile_file(&e, name);
        assert!(importar_en_p2(&e, "renombrar").is_err(), "{name}");
        assert!(!e.root.join("p2").exists(), "{name}");
    }
}

#[test]
fn un_miembro_con_barra_invertida_se_instala_como_en_python() {
    let e = Entorno::new();
    zip_at(
        &e.zip,
        &[
            ("perfil.json", serde_json::to_vec(&minimal()).unwrap()),
            (r"assets\x", b"uno".to_vec()),
            (r"assets\sub\y", b"dos".to_vec()),
        ],
    );
    // Si el escritor normalizara el nombre, el test no probaría nada.
    let z = ZipArchive::new(fs::File::open(&e.zip).unwrap()).unwrap();
    assert!(z.file_names().any(|n| n.is_ok_and(|n| n == r"assets\x")));
    let info = importar_en_p2(&e, "fallar").unwrap();
    assert_eq!(info.assets, ["sub/y", "x"]);
    assert_eq!(fs::read(e.root.join("a2/x")).unwrap(), b"uno");
    assert_eq!(fs::read(e.root.join("a2/sub/y")).unwrap(), b"dos");
}

#[test]
fn la_barra_invertida_no_abre_un_zip_slip() {
    for name in [r"assets\..\afuera", r"assets\..\..\afuera", r"\assets\x"] {
        let e = Entorno::new();
        bad_member(&e, name);
        assert!(rejected(&e).contains("escapes"), "{name}");
        assert!(!e.root.join("a2").exists(), "{name}");
    }
}
