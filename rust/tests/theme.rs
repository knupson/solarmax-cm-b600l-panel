//! Port de `tests/test_theme.py` sobre la paleta nueva de egui.

use eframe::egui::Theme;
use vmaxpanel::editor::theme::{Paleta, es_oscuro, palette};

fn luminancia(rgb: u32) -> f64 {
    let [_, r, g, b] = rgb.to_be_bytes();
    let lin = |c: u8| {
        let c = f64::from(c) / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

fn contraste(a: u32, b: u32) -> f64 {
    let (a, b) = (luminancia(a), luminancia(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn ambas() -> [Paleta; 2] {
    [palette(false), palette(true)]
}

// `test_both_palettes_define_every_role`: no aplica, el struct obliga a todos los roles.

#[test]
fn dark_and_light_are_really_different() {
    assert_ne!(palette(true).bg, palette(false).bg);
    assert_ne!(palette(true).text, palette(false).text);
}

#[test]
fn text_is_readable_on_its_background() {
    for p in ambas() {
        for fondo in [p.bg, p.surface, p.field] {
            assert!(contraste(p.text, fondo) >= 4.5, "{}", contraste(p.text, fondo));
        }
    }
}

#[test]
fn muted_text_is_still_legible() {
    for p in ambas() {
        assert!(contraste(p.muted, p.bg) >= 3.0);
    }
}

#[test]
fn the_primary_button_is_readable() {
    for p in ambas() {
        assert!(contraste(p.accent_text, p.accent) >= 4.5);
    }
}

#[test]
fn the_selection_is_readable_too() {
    for p in ambas() {
        assert!(contraste(p.selection_text, p.selection) >= 4.5);
    }
}

#[test]
fn windows_dark_mode_is_detected() {
    assert!(es_oscuro(Some(Theme::Dark)));
    assert!(!es_oscuro(Some(Theme::Light)));
}

#[test]
fn an_unreadable_preference_falls_back_to_light() {
    assert!(!es_oscuro(None));
}

#[test]
fn status_colours_are_readable_on_the_window() {
    for p in ambas() {
        for fondo in [p.bg, p.surface] {
            for (rol, c) in [("ok", p.ok), ("warn", p.warn), ("error", p.error)] {
                assert!(contraste(c, fondo) >= 4.5, "{rol}: {}", contraste(c, fondo));
            }
        }
    }
}
