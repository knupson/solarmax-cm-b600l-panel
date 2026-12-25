//! El aspecto del editor: una paleta clara u oscura ("banco de trabajo" grafito con acento
//! verde azulado) volcada a los `Visuals` de egui. Los colores son datos, así que el
//! contraste se prueba con números.

use eframe::egui::{self, Color32, Stroke};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Paleta {
    pub bg: u32,
    pub surface: u32,
    pub field: u32,
    pub text: u32,
    pub muted: u32,
    pub accent: u32,
    /// Texto sobre `accent` (botón Save): el acento oscuro es claro, no sirve el blanco.
    pub accent_text: u32,
    pub border: u32,
    pub selection: u32,
    pub selection_text: u32,
    pub ok: u32,
    pub warn: u32,
    pub error: u32,
}

const CLARA: Paleta = Paleta {
    bg: 0xF3F4F6,
    surface: 0xFFFFFF,
    field: 0xFFFFFF,
    text: 0x171A1F,
    muted: 0x55606C,
    accent: 0x0B6E63,
    accent_text: 0xFFFFFF,
    border: 0xC9CFD6,
    selection: 0x0B6E63,
    selection_text: 0xF5FFFD,
    ok: 0x0F6B33,
    warn: 0x855000,
    error: 0xB3261E,
};

const OSCURA: Paleta = Paleta {
    bg: 0x111317,
    surface: 0x181B21,
    field: 0x22262E,
    text: 0xE8EBEF,
    muted: 0x9AA4B0,
    accent: 0x4CC2B0,
    accent_text: 0x05201C,
    border: 0x2E353F,
    selection: 0x1D574F,
    selection_text: 0xF2FFFC,
    ok: 0x6FD39A,
    warn: 0xF2B544,
    error: 0xFF8A80,
};

pub fn palette(oscuro: bool) -> Paleta {
    if oscuro { OSCURA } else { CLARA }
}

/// ¿Oscuro? Si Windows no dice nada, claro: una app oscura que nadie pidió puede ser
/// ilegible.
pub fn es_oscuro(sistema: Option<egui::Theme>) -> bool {
    sistema == Some(egui::Theme::Dark)
}

pub fn color(rgb: u32) -> Color32 {
    let [_, r, g, b] = rgb.to_be_bytes();
    Color32::from_rgb(r, g, b)
}

fn visuals(oscuro: bool) -> egui::Visuals {
    let p = palette(oscuro);
    let c = color;
    let mut v = if oscuro { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.panel_fill = c(p.bg);
    v.window_fill = c(p.surface);
    v.extreme_bg_color = c(p.field);
    v.faint_bg_color = c(p.surface);
    v.selection.bg_fill = c(p.selection);
    v.selection.stroke = Stroke::new(1.0, c(p.selection_text));
    v.hyperlink_color = c(p.accent);
    v.warn_fg_color = c(p.warn);
    v.error_fg_color = c(p.error);
    v.weak_text_color = Some(c(p.muted));
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = c(p.surface);
    w.noninteractive.bg_stroke = Stroke::new(1.0, c(p.border));
    w.noninteractive.fg_stroke = Stroke::new(1.0, c(p.text));
    for estado in [&mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        estado.fg_stroke = Stroke::new(1.0, c(p.text));
        estado.bg_fill = c(p.field);
        estado.weak_bg_fill = c(p.surface);
    }
    w.inactive.bg_stroke = Stroke::new(1.0, c(p.border));
    w.hovered.bg_stroke = Stroke::new(1.0, c(p.accent));
    w.hovered.weak_bg_fill = c(p.field);
    w.active.bg_stroke = Stroke::new(1.5, c(p.accent));
    v
}

/// Aplica los dos temas; egui elige según Windows (y pinta la barra de título).
pub fn apply(ctx: &egui::Context) {
    ctx.set_visuals_of(egui::Theme::Dark, visuals(true));
    ctx.set_visuals_of(egui::Theme::Light, visuals(false));
    ctx.options_mut(|o| {
        o.fallback_theme = egui::Theme::Light;
        // Ctrl+0 es "ajustar la vista previa", no el zoom de toda la interfaz.
        o.zoom_with_keyboard = false;
    });
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 4.0);
        s.spacing.interact_size.y = 24.0;
    });
}

/// Segoe UI leída de Windows en tiempo de ejecución (no se distribuye); si no está, la
/// fuente de egui.
pub fn fuentes(ctx: &egui::Context) {
    let Some(windir) = std::env::var_os("WINDIR") else { return };
    let Ok(datos) = std::fs::read(std::path::Path::new(&windir).join("Fonts").join("segoeui.ttf"))
    else {
        return;
    };
    let mut f = egui::FontDefinitions::default();
    f.font_data
        .insert("segoe".to_string(), std::sync::Arc::new(egui::FontData::from_owned(datos)));
    if let Some(familia) = f.families.get_mut(&egui::FontFamily::Proportional) {
        familia.insert(0, "segoe".to_string());
    }
    ctx.set_fonts(f);
}
