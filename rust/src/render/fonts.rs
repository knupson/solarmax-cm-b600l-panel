//! Resolución de alias de fuentes a archivos reales por nombre de familia.
//! Port de `vmaxpanel/render/fonts.py`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::layout::model::Font;

const MAX_CARAS: u32 = 16;
const EXTS: &[&str] = &["ttf", "otf", "ttc"];
const BOLD_HINTS: &[&str] = &["bold", "bd", "black", "heavy", "semibold"];

fn stem_de(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string()
}

/// Orden de `sorted(Path)` en Windows: sin distinguir mayúsculas. Decide qué archivo gana
/// un hueco familia/variante.
fn orden_de_windows(path: &PathBuf) -> String {
    path.to_string_lossy().to_lowercase()
}

fn be16(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn be32(data: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?) as usize)
}

/// Tabla sfnt de la cara `index` (los .ttc traen un directorio por cara).
fn tabla<'a>(data: &'a [u8], index: u32, tag: &[u8; 4]) -> Option<&'a [u8]> {
    let base = if data.starts_with(b"ttcf") {
        be32(data, 12 + 4 * index as usize)?
    } else {
        0
    };
    for i in 0..be16(data, base + 4)? as usize {
        let rec = base + 12 + 16 * i;
        if data.get(rec..rec + 4)? == tag {
            let off = be32(data, rec + 8)?;
            let len = be32(data, rec + 12)?;
            return data.get(off..off.checked_add(len)?);
        }
    }
    None
}

/// Elige el registro de un nameID como `tt_face_get_name` de FreeType: manda el inglés de
/// Windows, después el de Apple y por último Unicode; el primer registro no sirve porque
/// puede estar en cualquier idioma ("Negreta" en tahomabd.ttf).
fn nombre_sfnt(name: &[u8], id: u16) -> Option<String> {
    let count = be16(name, 2)? as usize;
    let storage = be16(name, 4)? as usize;
    let (mut win, mut roman, mut mac_en, mut unicode) = (None, None, None, None);
    let mut win_en = false;
    for i in 0..count {
        let rec = 6 + 12 * i;
        let platform = be16(name, rec)?;
        let encoding = be16(name, rec + 2)?;
        let language = be16(name, rec + 4)?;
        let len = be16(name, rec + 8)? as usize;
        if be16(name, rec + 6)? != id || len == 0 {
            continue;
        }
        let start = storage + be16(name, rec + 10)? as usize;
        let Some(bytes) = name.get(start..start + len) else {
            continue;
        };
        match platform {
            0 | 2 => unicode = Some((bytes, true)),
            1 if language == 0 => mac_en = Some((bytes, false)),
            1 if encoding == 0 => roman = Some((bytes, false)),
            3 if win.is_none() || language & 0x3ff == 0x009 => {
                if matches!(encoding, 0 | 1 | 10) {
                    win = Some((bytes, true));
                    win_en = language & 0x3ff == 0x009;
                }
            }
            _ => {}
        }
    }
    let apple = mac_en.or(roman);
    let (bytes, utf16) = match (win, apple) {
        (Some(w), a) if a.is_none() || win_en => w,
        (_, Some(a)) => a,
        _ => unicode?,
    };
    // FreeType entrega ASCII: todo lo demás llega a Pillow como '?'.
    let ascii = |u: u16| {
        if (32..128).contains(&u) {
            u as u8 as char
        } else {
            '?'
        }
    };
    Some(if utf16 {
        bytes
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .take_while(|&u| u != 0)
            .map(ascii)
            .collect()
    } else {
        bytes
            .iter()
            .take_while(|&&b| b != 0)
            .map(|&b| ascii(b.into()))
            .collect()
    })
}

/// (familia, estilo) de una cara, tal como los informa `font.getname()` de Pillow.
fn nombres(data: &[u8], index: u32) -> (Option<String>, String) {
    let Some(name) = tabla(data, index, b"name") else {
        return (None, String::new());
    };
    let primero = |ids: &[u16]| ids.iter().find_map(|&id| nombre_sfnt(name, id));
    // Orden de FreeType: nombres tipográficos (16/17) antes que los heredados (1/2), y
    // los WWS (21/22) sólo si la tabla OS/2 no declara que los otros ya son WWS.
    let ya_es_wws = tabla(data, index, b"OS/2").is_some_and(|os2| {
        be16(os2, 0) != Some(0xffff) && be16(os2, 62).is_some_and(|sel| sel & 256 != 0)
    });
    let (familias, estilos): (&[u16], &[u16]) = if ya_es_wws {
        (&[16, 1], &[17, 2])
    } else {
        (&[21, 16, 1], &[22, 17, 2])
    };
    (primero(familias), primero(estilos).unwrap_or_default())
}

/// Archivo de fuente y la cara (face index) en su interior.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Cara {
    pub path: PathBuf,
    pub index: u32,
}

impl Cara {
    pub fn new(path: impl Into<PathBuf>, index: u32) -> Self {
        Self {
            path: path.into(),
            index,
        }
    }

    /// Obtiene el nombre de familia y estilo de la fuente leyendo su tabla de nombres.
    pub fn get_name(&self) -> (String, String) {
        let data = std::fs::read(&self.path).unwrap_or_default();
        self.nombre_en(&data)
    }

    /// Calcula el ancho de avance horizontal de una cadena para el tamaño indicado.
    pub fn get_length(&self, text: &str, size: f32) -> f32 {
        std::fs::read(&self.path).map_or(0.0, |data| self.largo_en(&data, text, size))
    }

    fn nombre_en(&self, data: &[u8]) -> (String, String) {
        let (family, style) = nombres(data, self.index);
        (family.unwrap_or_else(|| stem_de(&self.path)), style)
    }

    /// Igual que `font.getlength` de Pillow sin raqm: suma, sin kerning, el avance de cada
    /// glifo redondeado a píxel entero con la aritmética 16.16 / 26.6 de FreeType.
    fn largo_en(&self, data: &[u8], text: &str, size: f32) -> f32 {
        let Some(font) = swash::FontRef::from_index(data, self.index as usize) else {
            return 0.0;
        };
        let upem = i64::from(font.metrics(&[]).units_per_em);
        if upem == 0 {
            return 0.0;
        }
        let size = size.round().max(1.0) as i64;
        let scale = (((size * 64) << 16) + upem / 2) / upem;
        let charmap = font.charmap();
        let glyphs = font.glyph_metrics(&[]);
        let total: i64 = text
            .chars()
            .map(|ch| {
                let units = glyphs.advance_width(charmap.map(ch)) as i64;
                let adv26_6 = (units * scale + 0x8000) >> 16;
                (adv26_6 + 32) >> 6
            })
            .sum();
        total as f32
    }
}

/// Fuente resuelta: cara, tamaño efectivo y eventual familia sustituta usada.
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    pub cara: Cara,
    pub size: f32,
    pub substituted: Option<String>,
    data: FontData,
}

/// Bytes del archivo de fuente, compartidos entre todos los tamaños que lo usan.
#[derive(Clone, PartialEq)]
struct FontData(Arc<Vec<u8>>);

impl std::fmt::Debug for FontData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "FontData({} bytes)", self.0.len())
    }
}

impl Resolved {
    pub fn get_name(&self) -> (String, String) {
        self.cara.nombre_en(&self.data.0)
    }

    pub fn get_length(&self, text: &str) -> f32 {
        self.cara.largo_en(&self.data.0, text, self.size)
    }

    /// El archivo completo de la fuente, ya en memoria; `cara.index` dice qué cara usar.
    pub fn data(&self) -> Arc<Vec<u8>> {
        self.data.0.clone()
    }
}

/// Determina si una variante es negrita. El estilo declarado por la fuente manda;
/// el nombre de archivo es solo el fallback.
pub fn is_bold(style: &str, stem: &str) -> bool {
    let style_l = style.trim().to_lowercase();
    if !style_l.is_empty() {
        BOLD_HINTS.iter().any(|h| style_l.contains(h))
    } else {
        let stem_l = stem.to_lowercase();
        BOLD_HINTS.iter().any(|h| stem_l.contains(h))
    }
}

/// Cómo se lista un directorio de fuentes; inyectable para simular uno ilegible.
type Listador = Box<dyn Fn(&Path) -> std::io::Result<Vec<PathBuf>> + Send + Sync>;

fn listar(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    Ok(std::fs::read_dir(dir)?.flatten().map(|e| e.path()).collect())
}

/// Resuelve fuentes buscando primero en directorios extra, luego en assets/fonts y finalmente
/// en directorios del sistema (Windows).
pub struct FontResolver {
    dirs: Vec<PathBuf>,
    listador: Listador,
    bundled_dirs: Vec<PathBuf>,
    index: Mutex<Option<HashMap<String, HashMap<String, Cara>>>>,
    cache: Mutex<HashMap<(String, u32, bool), Resolved>>,
    archivos: Mutex<HashMap<PathBuf, Arc<Vec<u8>>>>,
    missing: Mutex<Vec<String>>,
    substitutions: Mutex<HashMap<String, String>>,
    unreadable_dirs: Mutex<HashSet<PathBuf>>,
}

impl Default for FontResolver {
    fn default() -> Self {
        Self::new(Vec::new())
    }
}

impl FontResolver {
    pub fn new(extra_dirs: Vec<PathBuf>) -> Self {
        Self::with_lister(extra_dirs, listar)
    }

    /// Como `new`, pero listando los directorios con `listador`.
    pub fn with_lister(
        extra_dirs: Vec<PathBuf>,
        listador: impl Fn(&Path) -> std::io::Result<Vec<PathBuf>> + Send + Sync + 'static,
    ) -> Self {
        let mut bundled_dirs = Vec::new();
        for b in &[
            PathBuf::from("vmaxpanel/assets/fonts"),
            PathBuf::from("assets/fonts"),
            PathBuf::from("../vmaxpanel/assets/fonts"),
            PathBuf::from("../assets/fonts"),
        ] {
            if b.is_dir() {
                bundled_dirs.push(b.clone());
            }
        }

        let mut system_dirs = Vec::new();
        if let Ok(windir) = std::env::var("WINDIR") {
            let p = PathBuf::from(windir).join("Fonts");
            if p.is_dir() {
                system_dirs.push(p);
            }
        }
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let p = PathBuf::from(local)
                .join("Microsoft")
                .join("Windows")
                .join("Fonts");
            if p.is_dir() {
                system_dirs.push(p);
            }
        }

        // Precedencia: extra_dirs > bundled > system
        let mut dirs = extra_dirs;
        dirs.extend(bundled_dirs.clone());
        dirs.extend(system_dirs);

        Self {
            dirs,
            listador: Box::new(listador),
            bundled_dirs,
            index: Mutex::new(None),
            cache: Mutex::new(HashMap::new()),
            archivos: Mutex::new(HashMap::new()),
            missing: Mutex::new(Vec::new()),
            substitutions: Mutex::new(HashMap::new()),
            unreadable_dirs: Mutex::new(HashSet::new()),
        }
    }

    pub fn is_bold(style: &str, stem: &str) -> bool {
        is_bold(style, stem)
    }

    pub fn unreadable_dirs(&self) -> HashSet<PathBuf> {
        self.ensure_index();
        self.unreadable_dirs.lock().unwrap().clone()
    }

    pub fn is_available(&self, family: &str) -> bool {
        self.ensure_index();
        let idx = self.index.lock().unwrap();
        idx.as_ref()
            .map_or(false, |m| m.contains_key(&family.to_lowercase()))
    }

    pub fn missing(&self) -> Vec<String> {
        self.missing.lock().unwrap().clone()
    }

    pub fn substitutions(&self) -> HashMap<String, String> {
        self.substitutions.lock().unwrap().clone()
    }

    pub fn index(&self) -> HashMap<String, HashMap<String, Cara>> {
        self.ensure_index();
        self.index.lock().unwrap().as_ref().unwrap().clone()
    }

    fn ensure_index(&self) {
        let mut idx_guard = self.index.lock().unwrap();
        if idx_guard.is_none() {
            *idx_guard = Some(self.build_index());
        }
    }

    fn build_index(&self) -> HashMap<String, HashMap<String, Cara>> {
        let mut idx: HashMap<String, HashMap<String, Cara>> = HashMap::new();

        for d in &self.dirs {
            if !d.is_dir() {
                continue;
            }
            let mut paths = match (self.listador)(d) {
                Ok(p) => p,
                Err(_) => {
                    self.unreadable_dirs.lock().unwrap().insert(d.clone());
                    continue;
                }
            };

            paths.sort_by_cached_key(orden_de_windows);

            for path in paths {
                if !path.is_file() {
                    continue;
                }
                let ext = path
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                if !EXTS.contains(&ext.as_str()) {
                    continue;
                }

                for (cara, family, style) in Self::caras(&path) {
                    let stem = path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("");
                    let slot = if Self::is_bold(&style, stem) {
                        "bold"
                    } else {
                        "regular"
                    };
                    let fam_lower = family.to_lowercase();
                    let entry = idx.entry(fam_lower).or_default();
                    entry.entry(slot.to_string()).or_insert(cara);
                }
            }
        }

        idx
    }

    fn caras(path: &Path) -> Vec<(Cara, String, String)> {
        let mut res = Vec::new();
        let data = match std::fs::read(path) {
            Ok(d) => d,
            Err(_) => return res,
        };

        for i in 0..MAX_CARAS {
            if swash::FontRef::from_index(&data, i as usize).is_none() {
                break;
            }
            let (family, style) = nombres(&data, i);
            let family = family.unwrap_or_else(|| stem_de(path));
            res.push((Cara::new(path.to_path_buf(), i), family, style));
        }
        res
    }

    pub fn resolve(&self, font: &Font, scale: f32) -> Resolved {
        // Como `round()` de Python: el medio va al par.
        let size = (font.size as f32 * scale).round_ties_even().max(1.0);
        let key = (font.family.to_lowercase(), size as u32, font.bold);
        {
            let cache = self.cache.lock().unwrap();
            if let Some(res) = cache.get(&key) {
                return res.clone();
            }
        }

        let (elegida, substituted) = self.pick_cara(font);
        // Se abre de verdad: el archivo pudo romperse o desaparecer después de indexar.
        let (cara, data) = elegida
            .and_then(|c| self.abrir(c))
            .unwrap_or_else(|| self.ultimo_recurso());
        let resolved = Resolved {
            cara,
            size,
            substituted,
            data: FontData(data),
        };

        self.cache.lock().unwrap().insert(key, resolved.clone());
        resolved
    }

    fn pick_cara(&self, font: &Font) -> (Option<Cara>, Option<String>) {
        if let Some(c) = self.cara_de(&font.family, font.bold) {
            return (Some(c), None);
        }
        {
            let mut missing = self.missing.lock().unwrap();
            if !missing.contains(&font.family) {
                missing.push(font.family.clone());
            }
        }
        for alt in &font.fallbacks {
            if let Some(c) = self.cara_de(alt, font.bold) {
                self.substitutions
                    .lock()
                    .unwrap()
                    .insert(font.family.clone(), alt.clone());
                return (Some(c), Some(alt.clone()));
            }
        }
        (self.first_bundled().or_else(|| self.any_system_mono()), None)
    }

    /// Lee la cara si se puede abrir y trae las tablas sin las que no hay ni medidas ni
    /// glifos. Los bytes quedan en memoria: medir texto no vuelve al disco.
    fn abrir(&self, cara: Cara) -> Option<(Cara, Arc<Vec<u8>>)> {
        let mut archivos = self.archivos.lock().unwrap();
        let data = match archivos.get(&cara.path) {
            Some(data) => data.clone(),
            None => Arc::new(std::fs::read(&cara.path).ok()?),
        };
        swash::FontRef::from_index(&data, cara.index as usize)?;
        for tag in [b"head", b"hhea", b"hmtx", b"cmap"] {
            tabla(&data, cara.index, tag)?;
        }
        archivos.insert(cara.path.clone(), data.clone());
        Some((cara, data))
    }

    /// Lo que se usa cuando la cara elegida no abre. Pillow tiene una fuente embebida
    /// (Aileron); acá va la primera de Windows que abra.
    fn ultimo_recurso(&self) -> (Cara, Arc<Vec<u8>>) {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".to_string());
        let fonts = PathBuf::from(windir).join("Fonts");
        ["segoeui.ttf", "arial.ttf", "tahoma.ttf"]
            .iter()
            .find_map(|f| self.abrir(Cara::new(fonts.join(f), 0)))
            .unwrap_or_else(|| (Cara::new(fonts.join("segoeui.ttf"), 0), Arc::default()))
    }

    fn cara_de(&self, family: &str, bold: bool) -> Option<Cara> {
        self.ensure_index();
        let idx = self.index.lock().unwrap();
        let map = idx.as_ref()?;
        let entry = map.get(&family.to_lowercase())?;
        let slot = if bold { "bold" } else { "regular" };
        if let Some(c) = entry.get(slot) {
            return Some(c.clone());
        }
        entry.values().next().cloned()
    }

    fn first_bundled(&self) -> Option<Cara> {
        for b in &self.bundled_dirs {
            if b.is_dir() {
                if let Ok(entries) = std::fs::read_dir(b) {
                    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
                    paths.sort_by_cached_key(orden_de_windows);
                    for p in paths {
                        if p.is_file() {
                            let ext = p
                                .extension()
                                .and_then(|s| s.to_str())
                                .unwrap_or("")
                                .to_lowercase();
                            if EXTS.contains(&ext.as_str()) {
                                return Some(Cara::new(p, 0));
                            }
                        }
                    }
                }
            }
        }
        None
    }

    fn any_system_mono(&self) -> Option<Cara> {
        self.ensure_index();
        let idx = self.index.lock().unwrap();
        let map = idx.as_ref()?;
        for fam in &["consolas", "cascadia mono", "courier new", "dejavu sans mono"] {
            if let Some(entry) = map.get(*fam) {
                return entry
                    .get("regular")
                    .or_else(|| entry.values().next())
                    .cloned();
            }
        }
        map.values().next().and_then(|e| e.values().next()).cloned()
    }
}
