//! Sleek Logic-Pro-inspired dark studio theme palette for Takt DAW.

use iced::widget::container;
use iced::{Background, Border, Color, Theme};

pub const BG_ROOT: Color = Color::from_rgb(0.09, 0.10, 0.125);
pub const BG_PANEL: Color = Color::from_rgb(0.125, 0.137, 0.172);
pub const BG_PANEL_ALT: Color = Color::from_rgb(0.153, 0.169, 0.212);
pub const BG_WELL: Color = Color::from_rgb(0.075, 0.082, 0.106);
pub const BORDER_SUBTLE: Color = Color::from_rgb(0.22, 0.24, 0.30);
pub const BORDER_ACTIVE: Color = Color::from_rgb(0.29, 0.61, 0.99);

pub const TEXT_PRIMARY: Color = Color::from_rgb(0.92, 0.94, 0.97);
pub const TEXT_MUTED: Color = Color::from_rgb(0.58, 0.63, 0.72);

pub const ACCENT_BLUE: Color = Color::from_rgb(0.25, 0.61, 1.0);
pub const ACCENT_GREEN: Color = Color::from_rgb(0.20, 0.82, 0.48);
pub const ACCENT_AMBER: Color = Color::from_rgb(0.96, 0.68, 0.18);
pub const ACCENT_RED: Color = Color::from_rgb(0.96, 0.32, 0.36);

pub const TRACK_COLORS: [Color; 6] = [
    Color::from_rgb(0.28, 0.62, 1.00), // Blue
    Color::from_rgb(0.24, 0.82, 0.56), // Emerald
    Color::from_rgb(0.96, 0.64, 0.22), // Amber
    Color::from_rgb(0.72, 0.48, 0.98), // Violet
    Color::from_rgb(0.98, 0.40, 0.56), // Rose
    Color::from_rgb(0.26, 0.80, 0.86), // Cyan
];

pub fn track_color(index: u8) -> Color {
    TRACK_COLORS[index as usize % TRACK_COLORS.len()]
}

pub fn panel_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_PANEL)),
        border: Border {
            color: BORDER_SUBTLE,
            width: 1.0,
            radius: 4.0.into(),
        },
        text_color: Some(TEXT_PRIMARY),
        ..Default::default()
    }
}

pub fn well_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_WELL)),
        border: Border {
            color: BORDER_SUBTLE,
            width: 1.0,
            radius: 3.0.into(),
        },
        text_color: Some(TEXT_PRIMARY),
        ..Default::default()
    }
}

pub fn topbar_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_PANEL_ALT)),
        border: Border {
            color: BORDER_SUBTLE,
            width: 1.0,
            radius: 0.0.into(),
        },
        text_color: Some(TEXT_PRIMARY),
        ..Default::default()
    }
}
