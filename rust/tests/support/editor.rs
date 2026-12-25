// Perfil de prueba del editor: una copia de vitals.json con el ancla en una carpeta temporal.
#![allow(dead_code)]

use std::path::PathBuf;

use serde_json::Value;
use vmaxpanel::editor::EditorState;
use vmaxpanel::paths::Anchor;

use crate::support::TempDir;

pub const VITALS: &str = include_str!("../../../vmaxpanel/profiles/vitals.json");

pub fn estado() -> (TempDir, EditorState) {
    let tmp = TempDir::new();
    // Se copia TAL CUAL, con su formato: los tests de guardado comparan contra esto.
    let ruta: PathBuf = tmp.path().join("editando.json");
    std::fs::write(&ruta, VITALS).unwrap();
    let st = EditorState::new(ruta, Anchor::at(tmp.path()));
    (tmp, st)
}

pub fn en_disco(st: &EditorState) -> Value {
    serde_json::from_str(&std::fs::read_to_string(&st.path).unwrap()).unwrap()
}

pub fn widget<'a>(raw: &'a Value, id: &str) -> &'a Value {
    raw["widgets"].as_array().unwrap().iter().find(|w| w["id"] == id).unwrap()
}
