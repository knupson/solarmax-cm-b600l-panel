use crate::layout::schema;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

pub const FORMATO: u32 = 1;
pub const EXT: &str = ".vmaxpanel";
pub const PERFIL: &str = "perfil.json";
pub const MANIFIESTO: &str = "bundle.json";
pub const ASSETS: &str = "assets";
pub const MAX_MIEMBRO: u64 = 512 * 1024 * 1024;
pub const MAX_TOTAL: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct BundleError(pub String);
impl From<io::Error> for BundleError {
    fn from(e: io::Error) -> Self {
        Self(e.to_string())
    }
}
impl From<zip::result::ZipError> for BundleError {
    fn from(e: zip::result::ZipError) -> Self {
        Self(format!("not a readable bundle: {e}"))
    }
}
impl From<serde_json::Error> for BundleError {
    fn from(e: serde_json::Error) -> Self {
        Self(e.to_string())
    }
}

#[derive(Debug)]
pub struct ExportInfo {
    pub assets: Vec<String>,
    pub faltantes: Vec<String>,
    pub fonts: Vec<String>,
    pub profile: PathBuf,
    pub bundle: PathBuf,
}
#[derive(Debug)]
pub struct ImportInfo {
    pub profile: PathBuf,
    pub assets: Vec<String>,
    pub fuentes_faltantes: Vec<String>,
    pub manifest: Value,
}

pub struct ImportOptions<'a> {
    pub si_existe: &'a str,
    pub max_miembro: u64,
    pub max_total: u64,
}
impl Default for ImportOptions<'_> {
    fn default() -> Self {
        Self {
            si_existe: "fallar",
            max_miembro: MAX_MIEMBRO,
            max_total: MAX_TOTAL,
        }
    }
}

fn familias(raw: &Value) -> Vec<String> {
    let mut vistas = BTreeMap::new();
    if let Some(fonts) = raw["fonts"].as_object() {
        for f in fonts.values() {
            if let Some(fam) = f["family"].as_str().filter(|s| !s.trim().is_empty()) {
                vistas
                    .entry(fam.to_lowercase())
                    .or_insert_with(|| fam.trim().to_owned());
            }
        }
    }
    vistas.into_values().collect()
}
fn validate(raw: &Value) -> Result<(), BundleError> {
    let errors = schema::validate(raw);
    if errors.is_empty() {
        Ok(())
    } else {
        Err(BundleError(format!(
            "the profile is not valid: {}",
            errors.join("; ")
        )))
    }
}
fn background_asset(raw: &Value) -> Option<String> {
    match raw["background"]["type"].as_str()? {
        "video" | "sequence" | "image" => {
            schema::safe_asset_path(raw["background"]["src"].as_str()?)
        }
        _ => None,
    }
}
fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let p = entry?.path();
        // No seguimos enlaces de directorios: podrían formar un ciclo.
        if p.is_file() {
            out.push(p);
        } else if p.is_dir() && !fs::symlink_metadata(&p)?.file_type().is_symlink() {
            collect_files(&p, out)?;
        }
    }
    Ok(())
}
fn write_member(z: &mut ZipWriter<File>, name: &str, data: &[u8]) -> Result<(), BundleError> {
    z.start_file(
        name,
        SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
    )?;
    z.write_all(data)?;
    Ok(())
}

pub fn export_profile(
    profile_path: &Path,
    destino: &Path,
    assets_dir: &Path,
) -> Result<ExportInfo, BundleError> {
    let bytes = fs::read(profile_path).map_err(|e| {
        BundleError(format!(
            "could not read the profile {}: {e}",
            profile_path.display()
        ))
    })?;
    let raw: Value = serde_json::from_slice(&bytes).map_err(|e| {
        BundleError(format!(
            "could not read the profile {}: {e}",
            profile_path.display()
        ))
    })?;
    validate(&raw)?;
    let mut incluidos = Vec::new();
    let mut faltantes = Vec::new();
    let mut files = Vec::new();
    if let Some(reference) = background_asset(&raw) {
        let origin = assets_dir.join(&reference);
        if origin.is_dir() {
            collect_files(&origin, &mut files)?;
            files.sort();
        } else if origin.is_file() {
            files.push(origin);
        }
        if files.is_empty() {
            faltantes.push(reference);
        } else {
            incluidos.push(reference);
        }
    }
    if let Some(parent) = destino.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let mut z = ZipWriter::new(File::create(destino)?);
    write_member(&mut z, PERFIL, &bytes)?;
    for p in files {
        let name = p
            .strip_prefix(assets_dir)
            .map_err(|e| BundleError(e.to_string()))?
            .to_string_lossy()
            .replace('\\', "/");
        write_member(&mut z, &format!("{ASSETS}/{name}"), &fs::read(p)?)?;
    }
    let fonts = familias(&raw);
    let manifest = json!({"format":FORMATO,"name":raw["name"],"designed_for":raw["designed_for"],
        "panel":raw["panel"],"fonts":fonts,"assets":incluidos,"widgets":raw["widgets"].as_array().map_or(0,Vec::len),
        "exported":utc_now(),"profile_file":profile_path.file_name().unwrap_or_default().to_string_lossy()});
    write_member(&mut z, MANIFIESTO, &serde_json::to_vec_pretty(&manifest)?)?;
    z.finish()?;
    Ok(ExportInfo {
        assets: incluidos,
        faltantes,
        fonts,
        profile: profile_path.into(),
        bundle: destino.into(),
    })
}

fn review_name(name: &str) -> Result<PathBuf, BundleError> {
    let clean = name.replace('\\', "/");
    // ':' también cierra los streams alternativos de NTFS, que no son assets.
    if clean.starts_with('/')
        || clean.contains(':')
        || clean.contains('\0')
        || clean.split('/').any(|s| s == "..")
        || clean
            .split('/')
            .any(|s| s != "." && (s.ends_with('.') || s.ends_with(' ')))
    {
        return Err(BundleError(format!(
            "the bundle carries a path that escapes the destination: {name:?}"
        )));
    }
    Ok(clean
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect())
}

fn resolve_missing(path: &Path) -> io::Result<PathBuf> {
    if fs::symlink_metadata(path).is_ok() {
        let canonical = fs::canonicalize(path)?;
        #[cfg(windows)]
        {
            let s = canonical.to_string_lossy();
            if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
                return Ok(PathBuf::from(format!(r"\\{rest}")));
            }
            if let Some(rest) = s.strip_prefix(r"\\?\") {
                return Ok(PathBuf::from(rest));
            }
        }
        return Ok(canonical);
    }
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("ruta sin raíz"))?;
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("ruta sin nombre"))?;
    Ok(resolve_missing(parent)?.join(name))
}
fn safe_destination(name: &str, root: &Path) -> Result<PathBuf, BundleError> {
    let rel = review_name(name)?;
    let root = std::path::absolute(root)?;
    let resolved_root = resolve_missing(&root)?;
    let resolved = resolve_missing(&root.join(&rel))?;
    if !resolved.starts_with(&resolved_root) {
        return Err(BundleError(format!(
            "the bundle carries a path that escapes the destination: {name:?}"
        )));
    }
    Ok(resolved)
}
fn review_sizes<R: Read + Seek>(
    z: &mut ZipArchive<R>,
    member: u64,
    total_limit: u64,
) -> Result<(), BundleError> {
    let mut total = 0_u64;
    for i in 0..z.len() {
        let f = z.by_index(i)?;
        if f.size() > member {
            return Err(BundleError(format!(
                "{:?} is too large ({:.0} MB): not importing",
                f.name(),
                f.size() as f64 / 1e6
            )));
        }
        total = total
            .checked_add(f.size())
            .ok_or_else(|| BundleError("the bundle expands beyond the size limit".into()))?;
    }
    if total > total_limit {
        return Err(BundleError(format!(
            "the bundle expands to {:.1} GB: not importing",
            total as f64 / 1e9
        )));
    }
    Ok(())
}
fn read_member<R: Read + Seek>(
    z: &mut ZipArchive<R>,
    name: &str,
    limit: u64,
) -> Result<Vec<u8>, BundleError> {
    let mut bytes = Vec::new();
    z.by_name(name)?
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(BundleError(format!("{name:?} is too large: not importing")));
    }
    Ok(bytes)
}
fn free_name(path: &Path) -> Result<PathBuf, BundleError> {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let suffix = path
        .extension()
        .map(|s| format!(".{}", s.to_string_lossy()))
        .unwrap_or_default();
    for i in 2..1000 {
        let p = path.with_file_name(format!("{stem}-{i}{suffix}"));
        if !p.exists() {
            return Ok(p);
        }
    }
    Err(BundleError(format!(
        "could not find a free name for {}",
        path.display()
    )))
}
/// `Path(nombre).name` de pathlib en Windows: sin unidad, sin barras finales ni
/// segmentos ".". Vacío para ".", "/" o "C:".
fn python_name(name: &str) -> String {
    let clean = name.replace('\\', "/");
    let mut chars = clean.chars();
    let has_drive = chars.next().is_some() && chars.next() == Some(':');
    let rest = if has_drive { chars.as_str() } else { &clean };
    rest.split('/')
        .rfind(|s| !s.is_empty() && *s != ".")
        .unwrap_or("")
        .to_string()
}
fn write_atomic(
    dest: &Path,
    data: &[u8],
    replace: &mut impl FnMut(&Path, &Path) -> io::Result<()>,
) -> Result<(), BundleError> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let mut name = dest.file_name().unwrap_or_default().to_os_string();
    name.push(format!(
        ".{}.{}.tmp",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let tmp = dest.with_file_name(name);
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(|e| BundleError(format!("could not write {}: {e}", dest.display())))?;
    let result = (|| {
        f.write_all(data)?;
        f.flush()?;
        drop(f);
        replace(&tmp, dest)
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(tmp);
        return Err(BundleError(format!(
            "could not write {}: {e}",
            dest.display()
        )));
    }
    Ok(())
}

pub fn import_bundle(
    origen: &Path,
    profiles_dir: &Path,
    assets_dir: &Path,
    si_existe: &str,
) -> Result<ImportInfo, BundleError> {
    let mut fonts = None;
    import_bundle_with(
        origen,
        profiles_dir,
        assets_dir,
        &ImportOptions {
            si_existe,
            ..Default::default()
        },
        |family| {
            fonts
                .get_or_insert_with(installed_families)
                .contains(&family.to_lowercase())
        },
        |a, b| fs::rename(a, b),
    )
}

pub fn import_bundle_with(
    origen: &Path,
    profiles_dir: &Path,
    assets_dir: &Path,
    options: &ImportOptions<'_>,
    mut font_available: impl FnMut(&str) -> bool,
    mut replace: impl FnMut(&Path, &Path) -> io::Result<()>,
) -> Result<ImportInfo, BundleError> {
    if !["fallar", "renombrar", "pisar"].contains(&options.si_existe) {
        return Err(BundleError(format!(
            "invalid si_existe: {:?}",
            options.si_existe
        )));
    }
    let f = File::open(origen).map_err(|e| {
        BundleError(format!(
            "{} is not a readable bundle: {e}",
            origen.display()
        ))
    })?;
    let mut z = ZipArchive::new(f)?;
    review_sizes(&mut z, options.max_miembro, options.max_total)?;
    // Como zipfile en Windows: "\\" vale por "/". El valor es el nombre crudo, el
    // que sirve para leer el miembro.
    let names: BTreeMap<String, String> = z
        .file_names()
        .map(|n| n.map(|s| (s.replace('\\', "/"), s.into_owned())))
        .collect::<Result<_, _>>()?;
    if !names.contains_key(PERFIL) {
        return Err(BundleError(format!(
            "{} has no {PERFIL}: it is not a vmaxpanel bundle",
            origen.display()
        )));
    }
    let bytes = read_member(&mut z, PERFIL, options.max_miembro)?;
    let raw: Value = serde_json::from_slice(&bytes)
        .map_err(|e| BundleError(format!("the bundle's profile is not valid JSON: {e}")))?;
    validate(&raw)?;
    let manifest: Value = if names.contains_key(MANIFIESTO) {
        serde_json::from_slice(&read_member(&mut z, MANIFIESTO, options.max_miembro)?)
            .unwrap_or_else(|_| json!({}))
    } else {
        json!({})
    };
    let fallback = format!("{}.json", raw["name"].as_str().unwrap_or("perfil"));
    let profile_name = python_name(
        manifest["profile_file"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(&fallback),
    );
    let mut dest_profile = safe_destination(&profile_name, profiles_dir)?;
    let mut planned = Vec::new();
    for (name, raw_name) in names {
        review_name(&name)?;
        if name.ends_with('/') {
            continue;
        }
        if let Some(relative) = name.strip_prefix("assets/") {
            planned.push((raw_name, safe_destination(relative, assets_dir)?));
        }
    }
    // Sin nombre, el destino es la propia carpeta de perfiles. Como en Python,
    // sólo "renombrar" sobre una carpeta existente llega a escribir, y lo hace
    // adentro: cualquier otra cosa escribiría al lado.
    let is_folder = profile_name.is_empty();
    if is_folder && !dest_profile.is_dir() {
        return Err(BundleError(format!(
            "could not write {}: the bundle gives no file name",
            dest_profile.display()
        )));
    }
    if dest_profile.exists() {
        match options.si_existe {
            "fallar" => {
                return Err(BundleError(format!(
                    "{} already exists in {}: import with 'rename' or 'overwrite' if that is what you want",
                    dest_profile.display(),
                    profiles_dir.display()
                )));
            }
            "renombrar" if is_folder => {
                let own = dest_profile.file_name().ok_or_else(|| {
                    BundleError("could not write: the bundle gives no file name".into())
                })?;
                dest_profile = free_name(&dest_profile.join(own))?;
            }
            "renombrar" => dest_profile = free_name(&dest_profile)?,
            _ if is_folder => {
                return Err(BundleError(format!(
                    "could not write {}: it is a folder",
                    dest_profile.display()
                )));
            }
            _ => (),
        }
    }
    fs::create_dir_all(profiles_dir)?;
    fs::create_dir_all(assets_dir)?;
    write_atomic(&dest_profile, &bytes, &mut replace)?;
    let mut assets = Vec::new();
    let resolved_assets = resolve_missing(&std::path::absolute(assets_dir)?)?;
    for (name, dest) in planned {
        fs::create_dir_all(
            dest.parent()
                .ok_or_else(|| BundleError("asset without parent".into()))?,
        )?;
        write_atomic(
            &dest,
            &read_member(&mut z, &name, options.max_miembro)?,
            &mut replace,
        )?;
        assets.push(
            dest.strip_prefix(&resolved_assets)
                .map_err(|e| BundleError(e.to_string()))?
                .to_string_lossy()
                .replace('\\', "/"),
        );
    }
    Ok(ImportInfo {
        profile: dest_profile,
        assets,
        fuentes_faltantes: familias(&raw)
            .into_iter()
            .filter(|f| !font_available(f))
            .collect(),
        manifest,
    })
}
pub fn describe_bundle(origen: &Path) -> Result<Value, BundleError> {
    let mut z = ZipArchive::new(File::open(origen).map_err(|e| {
        BundleError(format!(
            "{} is not a readable bundle: {e}",
            origen.display()
        ))
    })?)?;
    review_sizes(&mut z, MAX_MIEMBRO, MAX_TOTAL)?;
    if !z.file_names().any(|n| n.is_ok_and(|s| s == MANIFIESTO)) {
        return Err(BundleError(format!(
            "{} has no {MANIFIESTO}",
            origen.display()
        )));
    }
    serde_json::from_slice(&read_member(&mut z, MANIFIESTO, MAX_MIEMBRO)?).map_err(|e| {
        BundleError(format!(
            "{} is not a readable bundle: {e}",
            origen.display()
        ))
    })
}

fn utc_now() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let days = (seconds / 86400) as i64 + 719468;
    let era = days / 146097;
    let doe = days - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}+00:00",
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60
    )
}

fn installed_families() -> BTreeSet<String> {
    let mut dirs = vec![
        PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into()))
            .join("Fonts"),
    ];
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(local).join("Microsoft/Windows/Fonts"));
    }
    let mut result = BTreeSet::new();
    for dir in dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.extension().is_some_and(|e| {
                ["ttf", "otf", "ttc"]
                    .iter()
                    .any(|s| e.eq_ignore_ascii_case(s))
            }) {
                continue;
            }
            if let Ok(bytes) = fs::read(path) {
                font_families(&bytes, &mut result);
            }
        }
    }
    result
}
fn font_families(bytes: &[u8], out: &mut BTreeSet<String>) {
    fn u16_at(b: &[u8], n: usize) -> Option<usize> {
        Some(u16::from_be_bytes(b.get(n..n.checked_add(2)?)?.try_into().ok()?) as usize)
    }
    fn u32_at(b: &[u8], n: usize) -> Option<usize> {
        Some(u32::from_be_bytes(b.get(n..n.checked_add(4)?)?.try_into().ok()?) as usize)
    }
    let parse = |base: usize, out: &mut BTreeSet<String>| -> Option<()> {
        let count = u16_at(bytes, base.checked_add(4)?)?;
        for i in 0..count {
            let t = base.checked_add(12 + 16 * i)?;
            if bytes.get(t..t.checked_add(4)?)? != b"name" {
                continue;
            }
            let offset = u32_at(bytes, t + 8)?;
            let b = bytes.get(offset..offset.checked_add(u32_at(bytes, t + 12)?)?)?;
            let count = u16_at(b, 2)?;
            let start = u16_at(b, 4)?;
            for i in 0..count {
                let p = 6 + 12 * i;
                if ![1, 16].contains(&u16_at(b, p + 6)?) {
                    continue;
                }
                let a = start + u16_at(b, p + 10)?;
                let s = b.get(a..a.checked_add(u16_at(b, p + 8)?)?)?;
                let family = if [0, 3].contains(&u16_at(b, p)?) {
                    String::from_utf16_lossy(
                        &s.chunks_exact(2)
                            .map(|c| u16::from_be_bytes([c[0], c[1]]))
                            .collect::<Vec<_>>(),
                    )
                } else {
                    String::from_utf8_lossy(s).into_owned()
                };
                out.insert(family.to_lowercase());
            }
        }
        Some(())
    };
    if bytes.starts_with(b"ttcf") {
        for i in 0..u32_at(bytes, 8).unwrap_or(0).min(bytes.len() / 4) {
            if let Some(base) = u32_at(bytes, 12 + 4 * i) {
                parse(base, out);
            }
        }
    } else {
        parse(0, out);
    }
}
