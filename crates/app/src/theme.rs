use gpui_kit::component::{Theme, ThemeMode};
use tablero_core::ConnectionColor;

use gpui_kit::{App, Hsla, Window, hsla, px};

/// Obeys the light or dark setting of the system.
pub fn apply(window: Option<&mut Window>, cx: &mut App) {
    Theme::sync_system_appearance(window, cx);
    paint(cx);
}

pub fn toggle(cx: &mut App) {
    let mode = if Theme::global(cx).is_dark() {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    Theme::change(mode, None, cx);
    paint(cx);
}

/// The color of a mark. It is readable on the light and on the dark background.
pub fn mark(color: ConnectionColor, cx: &App) -> Hsla {
    let hue = match color {
        ConnectionColor::Red => 0.0,
        ConnectionColor::Orange => 0.08,
        ConnectionColor::Green => 0.38,
        ConnectionColor::Blue => 0.59,
        ConnectionColor::Purple => 0.77,
    };
    let lightness = if Theme::global(cx).is_dark() {
        0.62
    } else {
        0.46
    };
    hsla(hue, 0.72, lightness, 1.)
}

/// One accent on a neutral palette. The accent marks only the main action and the selection.
fn paint(cx: &mut App) {
    Theme::update(cx, |theme| {
        let (accent, hover, active, text): (Hsla, Hsla, Hsla, Hsla) = if theme.is_dark() {
            (
                hsla(0.475, 0.42, 0.62, 1.),
                hsla(0.475, 0.42, 0.68, 1.),
                hsla(0.475, 0.42, 0.56, 1.),
                hsla(0.475, 0.50, 0.08, 1.),
            )
        } else {
            (
                hsla(0.495, 0.75, 0.25, 1.),
                hsla(0.495, 0.75, 0.21, 1.),
                hsla(0.495, 0.75, 0.18, 1.),
                hsla(0., 0., 1., 1.),
            )
        };
        theme.font_size = px(15.);
        theme.primary = accent;
        theme.primary_hover = hover;
        theme.primary_active = active;
        theme.primary_foreground = text;
        theme.button_primary = accent;
        theme.button_primary_hover = hover;
        theme.button_primary_active = active;
        theme.button_primary_foreground = text;
        theme.ring = accent;
        theme.table_active_border = accent;
        theme.table_active = accent.opacity(0.10);
        theme.sidebar_accent = accent.opacity(if theme.is_dark() { 0.24 } else { 0.14 });
        if theme.is_dark() {
            // A soft black is easier on the eyes than a pure black.
            let gray = |lightness| hsla(0.55, 0.06, lightness, 1.);
            theme.background = gray(0.105);
            theme.table = gray(0.105);
            theme.sidebar = gray(0.135);
            theme.popover = gray(0.16);
        } else {
            theme.sidebar = hsla(0.5, 0.08, 0.965, 1.);
            // The default border of a text field is almost invisible on white.
            theme.input = hsla(0.5, 0.03, 0.78, 1.);
        }
        theme.table_head = theme.background;
        theme.table_row_border = theme.border.opacity(0.5);
    });
}
