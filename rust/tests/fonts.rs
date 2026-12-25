use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use vmaxpanel::layout::model::Font;
use vmaxpanel::render::fonts::{Cara, FontResolver};

fn win_fonts_dir() -> PathBuf {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".to_string());
    PathBuf::from(windir).join("Fonts")
}

fn has_win_font(name: &str) -> bool {
    win_fonts_dir().join(name).exists()
}

#[test]
fn test_resolves_a_system_font_by_family() {
    let r = FontResolver::default();
    let f = r.resolve(&Font::new("Consolas", 20, false, vec![]), 1.0);
    assert!(f.get_name().0.to_lowercase().contains("consolas"));
    assert!(r.missing().is_empty());
}

#[test]
fn test_bold_variant_differs_from_regular() {
    let r = FontResolver::default();
    let reg = r.resolve(&Font::new("Consolas", 40, false, vec![]), 1.0);
    let bold = r.resolve(&Font::new("Consolas", 40, true, vec![]), 1.0);
    assert_ne!(reg.get_name(), bold.get_name());
    assert_eq!(bold.get_name().1.to_lowercase(), "bold");
}

#[test]
fn test_missing_family_falls_back_and_is_reported() {
    let r = FontResolver::default();
    let f = r.resolve(&Font::new("NoExisteEstaFuente", 20, false, vec![]), 1.0);
    assert!(!f.cara.path.as_os_str().is_empty());
    assert!(r.missing().contains(&"NoExisteEstaFuente".to_string()));
}

#[test]
fn test_scale_multiplies_the_size() {
    let r = FontResolver::default();
    let small = r.resolve(&Font::new("Consolas", 20, false, vec![]), 1.0);
    let big = r.resolve(&Font::new("Consolas", 20, false, vec![]), 2.0);
    assert_eq!(small.size, 20.0);
    assert_eq!(big.size, 40.0);
    assert!(big.get_length("M") > small.get_length("M") * 1.5);
}

#[test]
fn test_scale_never_produces_a_zero_size() {
    let f = FontResolver::default().resolve(&Font::new("Consolas", 8, false, vec![]), 0.01);
    assert!(f.size >= 1.0);
}

#[test]
fn test_resolution_is_cached() {
    let r = FontResolver::default();
    let font = Font::new("Consolas", 20, false, vec![]);
    assert_eq!(r.resolve(&font, 1.0), r.resolve(&font, 1.0));
}

#[test]
fn test_extra_dirs_are_indexed() {
    let tmp_dir = std::env::temp_dir().join("vmaxpanel_test_extra_dirs");
    let _ = std::fs::create_dir_all(&tmp_dir);

    let r = FontResolver::default();
    let consolas_entry = &r.index()["consolas"]["regular"];
    let copia_path = tmp_dir.join("copia.ttf");
    let _ = std::fs::copy(&consolas_entry.path, &copia_path);

    let r2 = FontResolver::new(vec![tmp_dir.clone()]);
    assert_eq!(r2.index()["consolas"]["regular"].path, copia_path);
    assert!(r2.missing().is_empty());

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_nonexistent_extra_dir_does_not_crash() {
    let tmp = Path::new("no-existe-esta-carpeta-12345");
    let r = FontResolver::new(vec![tmp.to_path_buf()]);
    let f = r.resolve(&Font::new("Consolas", 20, false, vec![]), 1.0);
    assert!(f.get_name().0.to_lowercase().contains("consolas"));
    assert!(r.index().contains_key("consolas"));
}

#[test]
fn test_unlistable_dir_is_skipped_once_and_index_is_still_cached() {
    let tmp_dir = std::env::temp_dir().join("vmaxpanel_test_unlistable");
    let _ = std::fs::create_dir_all(&tmp_dir);
    let intentos = Arc::new(AtomicUsize::new(0));
    let (roto, cuenta) = (tmp_dir.clone(), intentos.clone());

    let r = FontResolver::with_lister(vec![tmp_dir.clone()], move |d: &Path| {
        if d == roto {
            cuenta.fetch_add(1, Ordering::SeqCst);
            return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        }
        Ok(std::fs::read_dir(d)?.flatten().map(|e| e.path()).collect())
    });

    assert!(r.index().contains_key("consolas"));
    r.resolve(&Font::new("Consolas", 20, false, vec![]), 1.0);
    r.resolve(&Font::new("NoExiste", 20, false, vec![]), 1.0);
    assert!(r.index().contains_key("consolas"));
    assert_eq!(intentos.load(Ordering::SeqCst), 1);
    assert_eq!(r.unreadable_dirs(), [tmp_dir.clone()].into());

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_unreadable_font_file_does_not_break_the_whole_index() {
    let tmp_dir = std::env::temp_dir().join("vmaxpanel_test_unreadable_file");
    let _ = std::fs::create_dir_all(&tmp_dir);
    let _ = std::fs::write(tmp_dir.join("roto.ttf"), b"");

    let r = FontResolver::new(vec![tmp_dir.clone()]);
    assert!(r.index().contains_key("consolas"));
    let f = r.resolve(&Font::new("Consolas", 20, false, vec![]), 1.0);
    assert!(f.get_name().0.to_lowercase().contains("consolas"));

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_is_available_is_a_pure_query_independent_of_resolve() {
    let r = FontResolver::default();
    assert!(r.is_available("Consolas"));
    assert!(!r.is_available("NoExisteEstaFuente"));

    r.resolve(&Font::new("NoExisteEstaFuente", 20, false, vec![]), 1.0);
    assert!(!r.is_available("NoExisteEstaFuente"));

    r.resolve(&Font::new("Consolas", 20, false, vec![]), 1.0);
    r.resolve(&Font::new("Consolas", 20, false, vec![]), 1.0);
    assert!(r.is_available("Consolas"));
}

#[test]
fn test_filename_bold_hint_does_not_override_explicit_regular_style() {
    assert!(!FontResolver::is_bold("Regular", "ERASBD"));
    assert!(!FontResolver::is_bold("Regular", "webdings"));
    assert!(!FontResolver::is_bold("Regular", "consola"));
    assert!(FontResolver::is_bold("Bold", "consolab"));
    assert!(FontResolver::is_bold("", "somethingbold"));
}

// no aplica: test_missing_is_documented_as_the_wrong_channel (verifica docstrings de Python)
// no aplica: test_warnings_do_not_duplicate_a_family_by_casing (prueba Renderer::warnings que corresponde a Task 6)

#[test]
fn test_a_family_that_only_exists_as_a_later_face_is_indexed() {
    if !has_win_font("msgothic.ttc") {
        eprintln!("skip: msgothic.ttc no presente");
        return;
    }
    let r = FontResolver::default();
    assert!(r.is_available("MS UI Gothic"));
    assert!(r.is_available("MS PGothic"));
}

#[test]
fn test_the_bold_face_of_a_ttc_resolves_to_that_face() {
    if !has_win_font("Nirmala.ttc") {
        eprintln!("skip: Nirmala.ttc no presente");
        return;
    }
    let r = FontResolver::default();
    let negrita = r.resolve(&Font::new("Nirmala UI", 20, true, vec![]), 1.0);
    assert_eq!(negrita.get_name().1.to_lowercase(), "bold");
}

#[test]
fn test_the_index_remembers_which_face_of_the_file_it_was() {
    if !has_win_font("cambria.ttc") {
        eprintln!("skip: cambria.ttc no presente");
        return;
    }
    let r = FontResolver::default();
    let cara = &r.index()["cambria math"]["regular"];
    assert_eq!(
        cara.path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap()
            .to_lowercase(),
        "cambria.ttc"
    );
    assert_eq!(cara.index, 1);
}

#[test]
fn test_a_font_falls_back_to_the_next_family_in_the_list() {
    let r = FontResolver::default();
    let f = Font::new(
        "NoExisteEnNingunaParte",
        20,
        false,
        vec!["TampocoExiste".to_string(), "Consolas".to_string()],
    );
    let resuelta = r.resolve(&f, 1.0);
    assert!(resuelta.get_name().0.to_lowercase().contains("consol"));
}

#[test]
fn test_the_first_family_that_exists_wins() {
    let r = FontResolver::default();
    let f = Font::new("Consolas", 20, false, vec!["Arial".to_string()]);
    assert!(r.resolve(&f, 1.0).get_name().0.to_lowercase().contains("consol"));
}

#[test]
fn test_a_family_with_no_fallback_that_exists_still_wins() {
    let r = FontResolver::default();
    let f = Font::new("Consolas", 20, false, vec![]);
    assert!(r.resolve(&f, 1.0).get_name().0.to_lowercase().contains("consol"));
}

#[test]
fn test_when_nothing_in_the_chain_exists_it_is_reported() {
    let r = FontResolver::default();
    let f = Font::new("NoExiste1", 20, false, vec!["NoExiste2".to_string()]);
    r.resolve(&f, 1.0);
    assert!(r.missing().iter().any(|m| m.contains("NoExiste1")));
}

#[test]
fn test_the_substitution_that_was_used_is_reported() {
    let r = FontResolver::default();
    let f = Font::new(
        "NoExisteEnNingunaParte",
        20,
        false,
        vec!["Consolas".to_string()],
    );
    r.resolve(&f, 1.0);
    let sust = r.substitutions();
    assert!(
        sust.get("NoExisteEnNingunaParte")
            .unwrap_or(&"".to_string())
            .to_lowercase()
            .starts_with("consol")
    );
}

#[test]
fn test_a_compound_regular_style_is_not_treated_as_bold() {
    assert!(!FontResolver::is_bold("Regular Italic", "ERASBD"));
    assert!(!FontResolver::is_bold("Italic", "ERASBD"));
    assert!(!FontResolver::is_bold("Light Italic", "algobd"));
    assert!(FontResolver::is_bold("Bold Italic", "cualquiera"));
    assert!(FontResolver::is_bold("Semibold Condensed", "x"));
}

#[test]
fn test_a_font_file_that_cannot_be_opened_falls_back_without_raising() {
    // Python: el TTF se corrompe (o desaparece) después de indexar y resolve() cae a otra
    // fuente que sí abre, sin reventar.
    for (nombre, roto) in [("basura", Some(&b"no es una fuente"[..])), ("borrado", None)] {
        let tmp_dir = std::env::temp_dir().join(format!("vmaxpanel_test_roto_{nombre}"));
        let _ = std::fs::create_dir_all(&tmp_dir);
        let copia = tmp_dir.join("copia.ttf");
        std::fs::copy(win_fonts_dir().join("consola.ttf"), &copia).unwrap();
        let r = FontResolver::new(vec![tmp_dir.clone()]);
        assert_eq!(r.index()["consolas"]["regular"].path, copia);
        match roto {
            Some(bytes) => std::fs::write(&copia, bytes).unwrap(),
            None => std::fs::remove_file(&copia).unwrap(),
        }

        let f = r.resolve(&Font::new("Consolas", 20, false, vec![]), 1.0);
        assert_ne!(f.cara.path, copia, "{nombre}");
        assert!(f.cara.path.is_file(), "{nombre}");
        assert_eq!(f.get_name().0, "Segoe UI", "{nombre}");
        assert!(f.get_length("CPU") > 0.0, "{nombre}");
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}

// Pillow: ImageFont.truetype("tahomabd.ttf", 12).getname() == ('Tahoma', 'Bold')
#[test]
fn test_names_come_from_the_english_records_not_the_first_language() {
    if !has_win_font("tahomabd.ttf") {
        eprintln!("skip: tahomabd.ttf no presente");
        return;
    }
    let cara = Cara::new(win_fonts_dir().join("tahomabd.ttf"), 0);
    assert_eq!(cara.get_name(), ("Tahoma".to_string(), "Bold".to_string()));
}

// sorted(Path) de Python ignora mayúsculas en Windows: gil_____ va antes que gili____.
#[test]
fn test_files_are_scanned_case_insensitively_like_python() {
    if !has_win_font("GIL_____.TTF") || !has_win_font("GILI____.TTF") {
        eprintln!("skip: Gill Sans MT no presente");
        return;
    }
    let cara = FontResolver::default().index()["gill sans mt"]["regular"].clone();
    let nombre = cara.path.file_name().unwrap().to_string_lossy().to_lowercase();
    assert_eq!(nombre, "gil_____.ttf");
}

fn fixture_index() -> serde_json::Value {
    serde_json::from_str(include_str!("fixtures/font-index-python.json")).unwrap()
}

fn expandir(ruta: &str) -> PathBuf {
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let windir = std::env::var("WINDIR").unwrap_or_default();
    let bundled = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../vmaxpanel/assets/fonts")
        .to_string_lossy()
        .into_owned();
    PathBuf::from(
        ruta.replace("%LOCALAPPDATA%", &local)
            .replace("%WINDIR%", &windir)
            .replace("%BUNDLED%", &bundled),
    )
}

fn normal(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/").to_lowercase()
}

// Fixture generada con rust/tools/indice_fuentes_python.py.
#[test]
fn test_index_matches_python_entry_by_entry() {
    let fixture = fixture_index();
    let mut esperado = std::collections::BTreeMap::new();
    let mut ausentes = std::collections::BTreeSet::new();
    for (familia, slots) in fixture["index"].as_object().unwrap() {
        for (slot, cara) in slots.as_object().unwrap() {
            let path = expandir(cara[0].as_str().unwrap());
            let clave = format!("{familia}|{slot}");
            if path.exists() {
                esperado.insert(clave, (normal(&path), cara[1].as_u64().unwrap()));
            } else {
                ausentes.insert(clave);
            }
        }
    }
    let mut obtenido = std::collections::BTreeMap::new();
    for (familia, slots) in FontResolver::default().index() {
        for (slot, cara) in slots {
            let clave = format!("{familia}|{slot}");
            // Sólo lo que la fixture conoce: otra máquina (el runner de CI) trae
            // familias que ésta no tenía, y eso no es una diferencia con Python.
            if esperado.contains_key(&clave) {
                obtenido.insert(clave, (normal(&cara.path), u64::from(cara.index)));
            }
        }
    }
    let distintas: Vec<String> = esperado
        .keys()
        .chain(obtenido.keys())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .filter(|k| esperado.get(*k) != obtenido.get(*k))
        .map(|k| format!("{k}: python={:?} rust={:?}", esperado.get(k), obtenido.get(k)))
        .collect();
    assert!(distintas.is_empty(), "{}", distintas.join("\n"));
}

#[test]
fn test_typographic_styles_are_not_families_of_their_own() {
    let r = FontResolver::default();
    for (familia, disponible) in fixture_index()["available"].as_object().unwrap() {
        assert_eq!(r.is_available(familia), disponible.as_bool().unwrap(), "{familia}");
    }
}

// Pillow: ImageFont.truetype("segoeuil.ttf", 12).getname() == ('Segoe UI', 'Light')
#[test]
fn test_typographic_names_win_over_the_legacy_ones() {
    if !has_win_font("segoeuil.ttf") {
        eprintln!("skip: segoeuil.ttf no presente");
        return;
    }
    let cara = Cara::new(win_fonts_dir().join("segoeuil.ttf"), 0);
    assert_eq!(cara.get_name(), ("Segoe UI".to_string(), "Light".to_string()));
}

// font.getlength("CPU 58 °C") de Pillow 13 (FreeType con hinting, sin raqm).
#[test]
fn test_get_length_matches_pillow_getlength() {
    let casos: [(&str, u32, f32); 9] = [
        ("consola.ttf", 14, 72.0),
        ("consola.ttf", 28, 135.0),
        ("consola.ttf", 72, 360.0),
        ("segoeui.ttf", 14, 65.0),
        ("segoeui.ttf", 28, 126.0),
        ("segoeui.ttf", 72, 324.0),
        ("framdcn.ttf", 14, 56.0),
        ("framdcn.ttf", 28, 111.0),
        ("framdcn.ttf", 72, 288.0),
    ];
    for (archivo, size, esperado) in casos {
        if !has_win_font(archivo) {
            eprintln!("skip: {archivo} no presente");
            continue;
        }
        let cara = Cara::new(win_fonts_dir().join(archivo), 0);
        assert_eq!(cara.get_length("CPU 58 °C", size as f32), esperado, "{archivo} {size}");
    }
}

#[test]
fn test_resolved_face_keeps_the_file_in_memory() {
    let tmp_dir = std::env::temp_dir().join("vmaxpanel_test_cache_bytes");
    let _ = std::fs::create_dir_all(&tmp_dir);
    let copia = tmp_dir.join("copia.ttf");
    std::fs::copy(win_fonts_dir().join("consola.ttf"), &copia).unwrap();
    let r = FontResolver::new(vec![tmp_dir.clone()]);
    let f = r.resolve(&Font::new("Consolas", 28, false, vec![]), 1.0);
    let otro = r.resolve(&Font::new("Consolas", 14, false, vec![]), 1.0);
    assert_eq!(f.cara.path, copia);
    std::fs::remove_file(&copia).unwrap();

    assert_eq!(f.get_length("CPU 58 °C"), 135.0);
    assert_eq!(f.get_name().0, "Consolas");
    // Los dos tamaños comparten los mismos bytes.
    assert!(Arc::ptr_eq(&f.data(), &otro.data()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

// Python guarda las familias faltantes en un set.
#[test]
fn test_missing_families_are_reported_once() {
    let r = FontResolver::default();
    for (familia, size) in [("NoExisteB", 20), ("NoExisteA", 20), ("NoExisteB", 30), ("noexisteb", 40)] {
        r.resolve(&Font::new(familia, size, false, vec![]), 1.0);
    }
    r.resolve(&Font::new("NoExisteA", 20, true, vec![]), 1.0);
    // Sin repetidos y en orden de primera aparición; las mayúsculas cuentan, como en el set.
    assert_eq!(r.missing(), ["NoExisteB", "NoExisteA", "noexisteb"]);
}

#[test]
fn test_scaled_size_rounds_half_to_even_like_python() {
    let r = FontResolver::default();
    for (design, expected) in [(13, 6.0), (21, 10.0), (25, 12.0)] {
        let f = r.resolve(&Font::new("Consolas", design, false, vec![]), 0.5);
        assert_eq!(f.size, expected, "size {design} a escala 0,5");
    }
}
