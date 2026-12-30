//! Sleek Logic-Pro-inspired dark studio theme palette for Takt DAW.

use iced::widget::{button, container};
use iced::{Background, Border, Color, Theme};

pub const BG_ROOT: Color = Color::from_rgb(0.082, 0.090, 0.114);
pub const BG_PANEL: Color = Color::from_rgb(0.118, 0.129, 0.161);
pub const BG_PANEL_ALT: Color = Color::from_rgb(0.145, 0.160, 0.200);
pub const BG_WELL: Color = Color::from_rgb(0.068, 0.075, 0.098);
pub const BG_BTN: Color = Color::from_rgb(0.184, 0.204, 0.255);
pub const BG_BTN_HOVER: Color = Color::from_rgb(0.240, 0.266, 0.330);
pub const BORDER_SUBTLE: Color = Color::from_rgb(0.23, 0.26, 0.33);

pub const TEXT_PRIMARY: Color = Color::from_rgb(0.92, 0.94, 0.97);
pub const TEXT_MUTED: Color = Color::from_rgb(0.60, 0.65, 0.74);

pub const ACCENT_BLUE: Color = Color::from_rgb(0.25, 0.61, 1.0);
pub const ACCENT_GREEN: Color = Color::from_rgb(0.18, 0.78, 0.45);
pub const ACCENT_AMBER: Color = Color::from_rgb(0.94, 0.64, 0.14);
pub const ACCENT_RED: Color = Color::from_rgb(0.92, 0.28, 0.33);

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

fn make_btn(bg: Color, hover: Color, border: Color, text: Color, status: button::Status) -> button::Style {
    let background = match status {
        button::Status::Hovered => hover,
        button::Status::Pressed => Color { r: (bg.r * 0.85).max(0.0), g: (bg.g * 0.85).max(0.0), b: (bg.b * 0.85).max(0.0), a: 1.0 },
        button::Status::Disabled => Color { a: 0.45, ..bg },
        button::Status::Active => bg,
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color: text,
        border: Border {
            color: border,
            width: 1.0,
            radius: 4.0.into(),
        },
        ..Default::default()
    }
}

pub fn btn_neutral(_theme: &Theme, status: button::Status) -> button::Style {
    make_btn(BG_BTN, BG_BTN_HOVER, BORDER_SUBTLE, TEXT_PRIMARY, status)
}

pub fn btn_blue(_theme: &Theme, status: button::Status) -> button::Style {
    make_btn(
        Color::from_rgb(0.18, 0.42, 0.78),
        Color::from_rgb(0.24, 0.52, 0.92),
        ACCENT_BLUE,
        Color::WHITE,
        status,
    )
}

pub fn btn_green(_theme: &Theme, status: button::Status) -> button::Style {
    make_btn(
        Color::from_rgb(0.12, 0.48, 0.28),
        Color::from_rgb(0.16, 0.58, 0.34),
        ACCENT_GREEN,
        Color::WHITE,
        status,
    )
}

pub fn btn_amber(_theme: &Theme, status: button::Status) -> button::Style {
    make_btn(
        Color::from_rgb(0.56, 0.36, 0.08),
        Color::from_rgb(0.68, 0.45, 0.10),
        ACCENT_AMBER,
        Color::WHITE,
        status,
    )
}

pub fn btn_red(_theme: &Theme, status: button::Status) -> button::Style {
    make_btn(
        Color::from_rgb(0.62, 0.16, 0.20),
        Color::from_rgb(0.75, 0.20, 0.25),
        ACCENT_RED,
        Color::WHITE,
        status,
    )
}

pub fn btn_track(active: bool, accent: Color) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        if active {
            make_btn(
                Color::from_rgb(accent.r * 0.28 + 0.10, accent.g * 0.28 + 0.11, accent.b * 0.28 + 0.14),
                Color::from_rgb(accent.r * 0.36 + 0.12, accent.g * 0.36 + 0.13, accent.b * 0.36 + 0.16),
                accent,
                Color::WHITE,
                status,
            )
        } else {
            make_btn(BG_WELL, BG_BTN, BORDER_SUBTLE, TEXT_PRIMARY, status)
        }
    }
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
