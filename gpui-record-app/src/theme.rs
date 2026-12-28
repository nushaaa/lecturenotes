//! Central palette and shared styling for the app's light theme.
//!
//! All colours used by the UI are defined here; screens reference these
//! constants instead of hard-coding hex values.

use gpui_kit::component::Theme;
use gpui_kit::prelude::*;
use gpui_kit::{App, Div, Hsla, div, px, rgb};

// Surfaces and borders
pub const BACKGROUND: u32 = 0xF7F8FA;
pub const PANEL: u32 = 0xFFFFFF;
pub const BORDER: u32 = 0xD1D5DB;
pub const SOFT_BG: u32 = 0xF3F4F6;
pub const TRACK: u32 = 0xE5E7EB;

// Text
pub const TEXT: u32 = 0x1F2937;
pub const SECONDARY_TEXT: u32 = 0x4B5563;
pub const DISABLED_TEXT: u32 = 0x6B7280;
pub const WHITE: u32 = 0xFFFFFF;

// Accents and actions
pub const PRIMARY: u32 = 0x0F766E;
pub const PRIMARY_HOVER: u32 = 0x115E59;
pub const STOP: u32 = 0xB91C1C;
pub const STOP_HOVER: u32 = 0x991B1B;

// Consistent spacing and corner rounding
pub const PAD: f32 = 20.0;
pub const GAP: f32 = 16.0;
pub const RADIUS: f32 = 10.0;
pub const RADIUS_SM: f32 = 8.0;
pub const METER_WIDTH: f32 = 440.0;

/// Windows system font; DirectWrite falls back to Nirmala UI for Malayalam.
pub const FONT: &str = ".SystemUIFont";
pub const MONO_FONT: &str = "Consolas";

/// Convert a palette hex value into an `Hsla` colour for component theming.
pub fn hsla(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// Apply the light palette to gpui-kit components so their inputs, buttons,
/// text editor, and scrollbars match our own views.
pub fn configure(cx: &mut App) {
    Theme::update(cx, |theme| {
        theme.background = hsla(BACKGROUND);
        theme.foreground = hsla(TEXT);
        theme.secondary_foreground = hsla(SECONDARY_TEXT);
        theme.muted_foreground = hsla(DISABLED_TEXT);
        theme.border = hsla(BORDER);
        theme.input = hsla(BORDER);
        theme.caret = hsla(PRIMARY);
        theme.primary = hsla(PRIMARY);
        theme.primary_hover = hsla(PRIMARY_HOVER);
        theme.primary_foreground = hsla(WHITE);
        theme.button = hsla(PANEL);
        theme.button_foreground = hsla(TEXT);
        theme.button_hover = hsla(SOFT_BG);
        theme.button_active = hsla(TRACK);
        theme.button_primary = hsla(PRIMARY);
        theme.button_primary_hover = hsla(PRIMARY_HOVER);
        theme.button_primary_active = hsla(PRIMARY_HOVER);
        theme.button_primary_foreground = hsla(WHITE);
        theme.button_danger = hsla(STOP);
        theme.button_danger_hover = hsla(STOP_HOVER);
        theme.button_danger_active = hsla(STOP_HOVER);
        theme.button_danger_foreground = hsla(WHITE);
        theme.radius = px(RADIUS_SM);
        theme.font_family = FONT.into();
    });
}

/// A white panel with a light border and rounded corners.
pub fn panel() -> Div {
    div()
        .bg(rgb(PANEL))
        .border_1()
        .border_color(rgb(BORDER))
        .rounded(px(RADIUS))
}

/// A selectable option row: teal with white text when selected, clearly greyed
/// (but still readable) when disabled, and white with dark text otherwise.
pub fn option(enabled: bool, active: bool) -> Div {
    let (bg, border, fg) = if !enabled {
        (rgb(SOFT_BG), rgb(TRACK), rgb(DISABLED_TEXT))
    } else if active {
        (rgb(PRIMARY), rgb(PRIMARY), rgb(WHITE))
    } else {
        (rgb(PANEL), rgb(BORDER), rgb(TEXT))
    };
    div()
        .px(px(14.))
        .py(px(10.))
        .rounded(px(RADIUS_SM))
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_color(fg)
}
