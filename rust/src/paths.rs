//! Dónde vive cada archivo. Todo cuelga de la carpeta del `.exe`, que va en la raíz del repo
//! (o del zip de release): así la versión Python y la de Rust leen y escriben los mismos
//! archivos mientras conviven.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Anchor {
    root: PathBuf,
}

impl Anchor {
    /// La carpeta del ejecutable en uso.
    pub fn from_exe() -> std::io::Result<Anchor> {
        Ok(Anchor::from_exe_path(&std::env::current_exe()?))
    }

    /// La carpeta de ese ejecutable.
    pub fn from_exe_path(exe: &Path) -> Anchor {
        Anchor::at(exe.parent().map(Path::to_path_buf).unwrap_or_default())
    }

    /// Una raíz explícita. Los tests la usan para no tocar nunca la del repo.
    pub fn at(root: impl Into<PathBuf>) -> Anchor {
        Anchor { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn package(&self) -> PathBuf {
        self.root.join("vmaxpanel")
    }

    pub fn profiles_dir(&self) -> PathBuf {
        self.package().join("profiles")
    }

    pub fn assets_dir(&self) -> PathBuf {
        self.package().join("assets")
    }

    pub fn lib_dir(&self) -> PathBuf {
        self.package().join("lib")
    }

    pub fn sidecar_script(&self) -> PathBuf {
        self.package().join("sensors.ps1")
    }

    pub fn default_profile(&self) -> PathBuf {
        self.profiles_dir().join("vitals.json")
    }

    pub fn status_path(&self) -> PathBuf {
        self.root.join("vmaxpanel-estado.json")
    }

    pub fn prefs_path(&self) -> PathBuf {
        self.root.join("vmaxpanel-prefs.json")
    }

    pub fn log_path(&self) -> PathBuf {
        self.root.join("vmaxpanel.log")
    }

    pub fn exports_dir(&self) -> PathBuf {
        self.root.join("perfiles-exportados")
    }

    pub fn captures_dir(&self) -> PathBuf {
        self.root.join("capturas")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchor_resuelve_las_rutas_de_hoy() {
        let a = Anchor::at("X");
        let x = Path::new("X");
        assert_eq!(a.status_path(), x.join("vmaxpanel-estado.json"));
        assert_eq!(a.prefs_path(), x.join("vmaxpanel-prefs.json"));
        assert_eq!(a.log_path(), x.join("vmaxpanel.log"));
        assert_eq!(a.profiles_dir(), x.join("vmaxpanel").join("profiles"));
        assert_eq!(a.assets_dir(), x.join("vmaxpanel").join("assets"));
        assert_eq!(a.sidecar_script(), x.join("vmaxpanel").join("sensors.ps1"));
        assert_eq!(a.lib_dir(), x.join("vmaxpanel").join("lib"));
        assert_eq!(a.default_profile(), x.join("vmaxpanel").join("profiles").join("vitals.json"));
        assert_eq!(a.exports_dir(), x.join("perfiles-exportados"));
        assert_eq!(a.captures_dir(), x.join("capturas"));
    }
}
