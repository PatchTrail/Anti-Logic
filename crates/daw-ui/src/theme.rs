//! Cohesive Logic Pro-inspired dark studio charcoal theme for Anti-Logic.
//! Uses neutral pro-audio graphite surfaces, recessed glass LCD readouts,
//! classic Logic semantic indicators (blue Mute, yellow Solo/Cycle, red Record,
//! emerald Play), and unified styles across every shipped Iced widget.

use iced::widget::{button, container, pick_list, scrollable, slider, text_input};
use iced::widget::overlay::menu;
use iced::{Background, Border, Color, Shadow, Theme, Vector};

// --- Core neutral charcoal surfaces ---
const BG_WINDOW: Color = Color::from_rgb(0.102, 0.102, 0.110);      // #1A1A1C
const BG_ROOT: Color = Color::from_rgb(0.114, 0.114, 0.122);        // #1D1D1F
const BG_WELL: Color = Color::from_rgb(0.086, 0.086, 0.094);        // #161618
const BG_LCD: Color = Color::from_rgb(0.075, 0.090, 0.102);         // #13171A
const BG_PANEL: Color = Color::from_rgb(0.145, 0.145, 0.157);       // #252528
const BG_PANEL_ALT: Color = Color::from_rgb(0.173, 0.173, 0.188);   // #2C2C30
const BG_BTN: Color = Color::from_rgb(0.204, 0.204, 0.220);         // #343438
const BG_BTN_HOVER: Color = Color::from_rgb(0.260, 0.260, 0.282);   // #424248
const BG_BTN_PRESS: Color = Color::from_rgb(0.160, 0.160, 0.176);   // #29292D

// --- Borders & bevels ---
const BORDER_DARK: Color = Color::from_rgb(0.067, 0.067, 0.075);    // #111113
const BORDER_SUBTLE: Color = Color::from_rgb(0.235, 0.235, 0.258);  // #3C3C42
const BORDER_LIGHT: Color = Color::from_rgb(0.305, 0.305, 0.333);   // #4E4E55

// --- Typography ---
/// The app brings its own fonts, so it looks the same on every computer.
pub const FONT_FILES: [&[u8]; 2] = [
    include_bytes!("../../../assets/fonts/Inter-Medium.ttf"),
    include_bytes!("../../../assets/fonts/JetBrainsMono-Medium.ttf"),
];
pub const FONT: iced::Font = medium("Inter");
/// Every digit is equally wide, so running numbers do not jump.
pub const FONT_NUMBERS: iced::Font = medium("JetBrains Mono");

const fn medium(name: &'static str) -> iced::Font {
    iced::Font { weight: iced::font::Weight::Medium, ..iced::Font::with_name(name) }
}

const TEXT_PRIMARY: Color = Color::from_rgb(0.910, 0.910, 0.925);   // #E8E8EC
const TEXT_SECONDARY: Color = Color::from_rgb(0.745, 0.745, 0.780); // #BEBEC7
const TEXT_MUTED: Color = Color::from_rgb(0.625, 0.625, 0.670);     // #A0A0AB (WCAG AA >= 4.5:1 on panel/headers)
const LCD_TEXT: Color = Color::from_rgb(0.865, 0.925, 0.955);       // #DCECF3
const LCD_TEAL: Color = Color::from_rgb(0.345, 0.855, 0.775);       // #58DAC6
const LCD_MUTED: Color = Color::from_rgb(0.555, 0.650, 0.695);      // #8EA6B1

/// Pick dark or light text with strong contrast over any colored region title bar.
pub fn contrast_fg_for(bg: Color) -> Color {
    let lum = 0.2126 * bg.r + 0.7152 * bg.g + 0.0722 * bg.b;
    if lum >= 0.42 {
        Color::from_rgb(0.06, 0.07, 0.09)
    } else {
        Color::from_rgb(0.96, 0.97, 0.99)
    }
}

pub fn tooltip_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(Color::from_rgba(0.09, 0.10, 0.12, 0.97))),
        text_color: Some(text_primary()),
        border: Border {
            color: border_light(),
            width: 1.0,
            radius: 4.0.into(),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.45),
            offset: Vector::new(0.0, 2.0),
            blur_radius: 6.0,
        },
        snap: true,
    }
}

// --- Logic Pro semantic accents ---
const ACCENT_BLUE: Color = Color::from_rgb(0.184, 0.518, 0.961);    // #2F84F5
const ACCENT_GREEN: Color = Color::from_rgb(0.196, 0.769, 0.384);   // #32C462
const ACCENT_YELLOW: Color = Color::from_rgb(0.902, 0.722, 0.157);  // #E6B828
const ACCENT_AMBER: Color = Color::from_rgb(0.922, 0.600, 0.188);   // #EB9930
const ACCENT_RED: Color = Color::from_rgb(0.878, 0.243, 0.271);     // #E03E45

// --- Classic 8-hue Logic Pro track & region palette ---
pub const TRACK_COLORS: [Color; 8] = [
    Color::from_rgb(0.18, 0.55, 0.90), // Blue (Steel Guitar / Lead)
    Color::from_rgb(0.19, 0.72, 0.45), // Emerald (Drums / Acoustic)
    Color::from_rgb(0.91, 0.60, 0.18), // Amber (Keys / Brass)
    Color::from_rgb(0.61, 0.42, 0.91), // Purple (Strings / Pad)
    Color::from_rgb(0.15, 0.69, 0.72), // Teal (Bass / Sub)
    Color::from_rgb(0.87, 0.35, 0.47), // Rose (Vox / FX)
    Color::from_rgb(0.46, 0.75, 0.26), // Lime (Percussion / Pluck)
    Color::from_rgb(0.90, 0.43, 0.27), // Coral (Guitar 2 / Shimmer)
];

pub fn track_color(index: u8) -> Color {
    TRACK_COLORS[index as usize % TRACK_COLORS.len()]
}

/// Load an optional `<config_dir>/anti-logic/theme.json` palette override.
#[derive(serde::Serialize, serde::Deserialize)]
struct ThemeFileOverride {
    name: Option<String>,
    background: [f32; 3],
    text: [f32; 3],
    primary: [f32; 3],
    success: [f32; 3],
    warning: [f32; 3],
    danger: [f32; 3],
}

fn rgb3(v: [f32; 3]) -> Color {
    Color::from_rgb(v[0].clamp(0.0, 1.0), v[1].clamp(0.0, 1.0), v[2].clamp(0.0, 1.0))
}

fn to_rgb3(c: Color) -> [f32; 3] {
    [
        (c.r * 1000.0).round() / 1000.0,
        (c.g * 1000.0).round() / 1000.0,
        (c.b * 1000.0).round() / 1000.0,
    ]
}

thread_local! {
    /// Colours of the chosen theme. `None` is the normal one, which the constants above describe.
    static CHOSEN: std::cell::RefCell<Option<(String, iced::theme::Palette)>> = const { std::cell::RefCell::new(None) };
}

fn chosen<T>(normal: T, f: impl FnOnce(&iced::theme::Palette) -> T) -> T {
    CHOSEN.with_borrow(|c| c.as_ref().map_or(normal, |(_, p)| f(p)))
}

/// A background or line. It keeps its distance to the theme's background.
pub fn surface(r: f32, g: f32, b: f32) -> Color {
    let c = Color::from_rgb(r, g, b);
    chosen(c, |p| {
        let shift = |x: f32, to: f32, from: f32| (x + to - from).clamp(0.0, 1.0);
        let (to, from) = (p.background, BG_ROOT);
        Color::from_rgb(shift(r, to.r, from.r), shift(g, to.g, from.g), shift(b, to.b, from.b))
    })
}

/// Text that is as strong, compared to the normal text, as in the normal theme.
fn ink(c: Color) -> Color {
    chosen(c, |p| {
        let t = (c.r - BG_ROOT.r) / (TEXT_PRIMARY.r - BG_ROOT.r);
        let mix = |from: f32, to: f32| from + (to - from) * t;
        Color::from_rgb(mix(p.background.r, p.text.r), mix(p.background.g, p.text.g), mix(p.background.b, p.text.b))
    })
}

pub fn bg_window() -> Color {
    surface(BG_WINDOW.r, BG_WINDOW.g, BG_WINDOW.b)
}

pub fn bg_well() -> Color {
    surface(BG_WELL.r, BG_WELL.g, BG_WELL.b)
}

pub fn bg_lcd() -> Color {
    BG_LCD
}

pub fn bg_panel() -> Color {
    surface(BG_PANEL.r, BG_PANEL.g, BG_PANEL.b)
}

pub fn bg_panel_alt() -> Color {
    surface(BG_PANEL_ALT.r, BG_PANEL_ALT.g, BG_PANEL_ALT.b)
}

pub fn bg_btn() -> Color {
    surface(BG_BTN.r, BG_BTN.g, BG_BTN.b)
}

pub fn bg_btn_hover() -> Color {
    surface(BG_BTN_HOVER.r, BG_BTN_HOVER.g, BG_BTN_HOVER.b)
}

pub fn bg_btn_press() -> Color {
    surface(BG_BTN_PRESS.r, BG_BTN_PRESS.g, BG_BTN_PRESS.b)
}

pub fn border_dark() -> Color {
    surface(BORDER_DARK.r, BORDER_DARK.g, BORDER_DARK.b)
}

pub fn border_subtle() -> Color {
    surface(BORDER_SUBTLE.r, BORDER_SUBTLE.g, BORDER_SUBTLE.b)
}

pub fn border_light() -> Color {
    surface(BORDER_LIGHT.r, BORDER_LIGHT.g, BORDER_LIGHT.b)
}

pub fn text_primary() -> Color {
    ink(TEXT_PRIMARY)
}

pub fn text_secondary() -> Color {
    ink(TEXT_SECONDARY)
}

pub fn text_muted() -> Color {
    ink(TEXT_MUTED)
}

pub fn lcd_text() -> Color {
    LCD_TEXT
}

pub fn lcd_teal() -> Color {
    LCD_TEAL
}

pub fn lcd_muted() -> Color {
    LCD_MUTED
}

pub fn accent_blue() -> Color {
    chosen(ACCENT_BLUE, |p| p.primary)
}

pub fn accent_green() -> Color {
    chosen(ACCENT_GREEN, |p| p.success)
}

pub fn accent_yellow() -> Color {
    chosen(ACCENT_YELLOW, |p| p.warning)
}

pub fn accent_amber() -> Color {
    ACCENT_AMBER
}

pub fn accent_red() -> Color {
    chosen(ACCENT_RED, |p| p.danger)
}

fn preset_palette(preset: crate::config::ThemePreset) -> (&'static str, iced::theme::Palette) {
    match preset {
        crate::config::ThemePreset::LogicGraphite | crate::config::ThemePreset::Custom => (
            "Anti-Logic Graphite",
            iced::theme::Palette {
                background: BG_ROOT,
                text: TEXT_PRIMARY,
                primary: ACCENT_BLUE,
                success: ACCENT_GREEN,
                warning: ACCENT_YELLOW,
                danger: ACCENT_RED,
            },
        ),
        crate::config::ThemePreset::MidnightOled => (
            "Anti-Logic Midnight OLED",
            iced::theme::Palette {
                background: Color::from_rgb(0.03, 0.03, 0.04),
                text: Color::from_rgb(0.95, 0.96, 0.98),
                primary: Color::from_rgb(0.24, 0.62, 1.0),
                success: Color::from_rgb(0.20, 0.85, 0.45),
                warning: Color::from_rgb(0.98, 0.78, 0.18),
                danger: Color::from_rgb(0.95, 0.28, 0.32),
            },
        ),
        crate::config::ThemePreset::WarmAnalog => (
            "Anti-Logic Warm Analog",
            iced::theme::Palette {
                background: Color::from_rgb(0.115, 0.102, 0.094),
                text: Color::from_rgb(0.945, 0.915, 0.865),
                primary: Color::from_rgb(0.88, 0.56, 0.22),
                success: Color::from_rgb(0.35, 0.76, 0.44),
                warning: Color::from_rgb(0.96, 0.76, 0.24),
                danger: Color::from_rgb(0.88, 0.31, 0.28),
            },
        ),
    }
}

/// Write the active preset palette to `<config_dir>/anti-logic/theme.json` for easy customization.
pub fn export_theme_json(preset: crate::config::ThemePreset) -> Result<std::path::PathBuf, String> {
    let cfg_path = crate::config::config_path().ok_or("Config directory unavailable")?;
    let path = cfg_path.with_file_name("theme.json");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("Create config dir: {e}"))?;
    }
    let (name, pal) = preset_palette(preset);
    let data = ThemeFileOverride {
        name: Some(format!("{name} (Custom)")),
        background: to_rgb3(pal.background),
        text: to_rgb3(pal.text),
        primary: to_rgb3(pal.primary),
        success: to_rgb3(pal.success),
        warning: to_rgb3(pal.warning),
        danger: to_rgb3(pal.danger),
    };
    let json = serde_json::to_string_pretty(&data).map_err(|e| e.to_string())?;
    std::fs::write(&path, json).map_err(|e| format!("Write theme.json: {e}"))?;
    Ok(path)
}

/// Use the colours of `preset` from now on.
pub fn apply(preset: crate::config::ThemePreset) {
    use crate::config::ThemePreset;
    let own = || {
        let raw = std::fs::read_to_string(crate::config::config_path()?.with_file_name("theme.json")).ok()?;
        let file = serde_json::from_str::<ThemeFileOverride>(&raw).ok()?;
        let palette = iced::theme::Palette {
            background: rgb3(file.background),
            text: rgb3(file.text),
            primary: rgb3(file.primary),
            success: rgb3(file.success),
            warning: rgb3(file.warning),
            danger: rgb3(file.danger),
        };
        Some((file.name.unwrap_or_else(|| "My Own".into()), palette))
    };
    let colours = match preset {
        ThemePreset::LogicGraphite => None,
        ThemePreset::Custom => own(),
        ThemePreset::MidnightOled | ThemePreset::WarmAnalog => {
            let (name, palette) = preset_palette(preset);
            Some((name.to_string(), palette))
        }
    };
    CHOSEN.set(colours);
}

/// Theme for the widgets that choose their own colours.
pub fn current() -> Theme {
    let (name, palette) = CHOSEN.with_borrow(Clone::clone).unwrap_or_else(|| {
        let (name, palette) = preset_palette(crate::config::ThemePreset::LogicGraphite);
        (name.to_string(), palette)
    });
    Theme::custom(name, palette)
}

fn make_btn(
    bg: Color,
    hover: Color,
    border: Color,
    text: Color,
    radius: f32,
    status: button::Status,
) -> button::Style {
    let (background, bcol) = match status {
        button::Status::Hovered => (hover, border_light()),
        button::Status::Pressed => (bg_btn_press(), border),
        button::Status::Disabled => (Color { a: 0.40, ..bg }, Color { a: 0.40, ..border }),
        button::Status::Active => (bg, border),
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color: if matches!(status, button::Status::Disabled) {
            Color { a: 0.45, ..text }
        } else {
            text
        },
        border: Border {
            color: bcol,
            width: 1.0,
            radius: radius.into(),
        },
        shadow: Shadow::default(),
        snap: true,
    }
}

pub fn btn_neutral(_theme: &Theme, status: button::Status) -> button::Style {
    make_btn(bg_btn(), bg_btn_hover(), border_subtle(), text_primary(), 4.0, status)
}

pub fn btn_ghost(_theme: &Theme, status: button::Status) -> button::Style {
    let bg = match status {
        button::Status::Hovered => bg_btn(),
        button::Status::Pressed => bg_btn_press(),
        _ => Color::TRANSPARENT,
    };
    let border = match status {
        button::Status::Hovered | button::Status::Pressed => border_subtle(),
        _ => Color::TRANSPARENT,
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: text_secondary(),
        border: Border {
            color: border,
            width: 1.0,
            radius: 4.0.into(),
        },
        shadow: Shadow::default(),
        snap: true,
    }
}

pub fn btn_control(_theme: &Theme, status: button::Status) -> button::Style {
    make_btn(
        Color::from_rgb(0.220, 0.220, 0.240),
        Color::from_rgb(0.285, 0.285, 0.310),
        border_subtle(),
        text_primary(),
        5.0,
        status,
    )
}

pub fn btn_blue(_theme: &Theme, status: button::Status) -> button::Style {
    make_btn(
        Color::from_rgb(0.13, 0.38, 0.74),
        Color::from_rgb(0.18, 0.47, 0.88),
        accent_blue(),
        Color::WHITE,
        4.0,
        status,
    )
}

pub fn btn_green(_theme: &Theme, status: button::Status) -> button::Style {
    make_btn(
        Color::from_rgb(0.13, 0.47, 0.24),
        Color::from_rgb(0.17, 0.58, 0.30),
        accent_green(),
        Color::WHITE,
        4.0,
        status,
    )
}

pub fn btn_yellow(_theme: &Theme, status: button::Status) -> button::Style {
    make_btn(
        Color::from_rgb(0.68, 0.53, 0.08),
        Color::from_rgb(0.80, 0.63, 0.12),
        accent_yellow(),
        Color::from_rgb(0.08, 0.07, 0.03),
        4.0,
        status,
    )
}

pub fn btn_red(_theme: &Theme, status: button::Status) -> button::Style {
    make_btn(
        Color::from_rgb(0.66, 0.16, 0.19),
        Color::from_rgb(0.79, 0.21, 0.24),
        accent_red(),
        Color::WHITE,
        4.0,
        status,
    )
}

pub fn btn_tab(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        if active {
            make_btn(
                Color::from_rgb(0.16, 0.34, 0.60),
                Color::from_rgb(0.20, 0.42, 0.72),
                accent_blue(),
                Color::WHITE,
                4.0,
                status,
            )
        } else {
            make_btn(
                Color::from_rgb(0.175, 0.175, 0.192),
                bg_btn_hover(),
                border_subtle(),
                text_secondary(),
                4.0,
                status,
            )
        }
    }
}

/// Logic Pro Mute is blue when engaged.
pub fn btn_mute(muted: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |t, s| if muted { btn_blue(t, s) } else { btn_neutral(t, s) }
}

/// Logic Pro Solo is yellow/amber when engaged.
pub fn btn_solo(solo: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |t, s| if solo { btn_yellow(t, s) } else { btn_neutral(t, s) }
}

/// Logic Pro Cycle/Loop is yellow when engaged.
pub fn btn_cycle(enabled: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |t, s| if enabled { btn_yellow(t, s) } else { btn_control(t, s) }
}

pub fn btn_track(active: bool, accent: Color) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        if active {
            make_btn(
                Color::from_rgb(
                    accent.r * 0.22 + 0.145,
                    accent.g * 0.22 + 0.145,
                    accent.b * 0.22 + 0.157,
                ),
                Color::from_rgb(
                    accent.r * 0.30 + 0.165,
                    accent.g * 0.30 + 0.165,
                    accent.b * 0.30 + 0.180,
                ),
                accent,
                text_primary(),
                4.0,
                status,
            )
        } else {
            make_btn(bg_well(), bg_btn(), border_subtle(), text_secondary(), 4.0, status)
        }
    }
}

pub fn btn_pad(selected: bool, muted: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        if selected {
            make_btn(
                Color::from_rgb(0.45, 0.31, 0.11),
                Color::from_rgb(0.56, 0.39, 0.14),
                accent_amber(),
                Color::WHITE,
                5.0,
                status,
            )
        } else if muted {
            make_btn(
                Color::from_rgb(0.14, 0.14, 0.15),
                Color::from_rgb(0.19, 0.19, 0.21),
                border_subtle(),
                text_muted(),
                5.0,
                status,
            )
        } else {
            make_btn(
                Color::from_rgb(0.215, 0.215, 0.236),
                Color::from_rgb(0.275, 0.275, 0.300),
                border_light(),
                text_primary(),
                5.0,
                status,
            )
        }
    }
}

// --- Containers ---
pub fn root_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(bg_window())),
        text_color: Some(text_primary()),
        ..Default::default()
    }
}

pub fn topbar_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(bg_panel_alt())),
        border: Border {
            color: border_dark(),
            width: 1.0,
            radius: 0.0.into(),
        },
        text_color: Some(text_primary()),
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.35),
            offset: Vector::new(0.0, 1.0),
            blur_radius: 4.0,
        },
        snap: true,
    }
}

pub fn lcd_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(bg_lcd())),
        border: Border {
            color: Color::from_rgb(0.04, 0.04, 0.05),
            width: 1.0,
            radius: 5.0.into(),
        },
        text_color: Some(lcd_text()),
        shadow: Shadow {
            color: Color::from_rgba(1.0, 1.0, 1.0, 0.06),
            offset: Vector::new(0.0, 1.0),
            blur_radius: 0.0,
        },
        snap: true,
    }
}

pub fn panel_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(bg_panel())),
        border: Border {
            color: border_subtle(),
            width: 1.0,
            radius: 5.0.into(),
        },
        text_color: Some(text_primary()),
        ..Default::default()
    }
}

pub fn card_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(Color::from_rgb(0.168, 0.168, 0.184))),
        border: Border {
            color: border_subtle(),
            width: 1.0,
            radius: 5.0.into(),
        },
        text_color: Some(text_primary()),
        ..Default::default()
    }
}

pub fn well_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(bg_well())),
        border: Border {
            color: border_dark(),
            width: 1.0,
            radius: 4.0.into(),
        },
        text_color: Some(text_primary()),
        ..Default::default()
    }
}

pub fn divider_v_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(border_subtle())),
        ..Default::default()
    }
}

// --- Sliders (brushed silver Logic-style caps & crisp tracks) ---
pub fn slider_style(accent: Color) -> impl Fn(&Theme, slider::Status) -> slider::Style {
    move |_theme, status| {
        let active_col = match status {
            slider::Status::Hovered | slider::Status::Dragged => {
                Color::from_rgb((accent.r + 0.10).min(1.0), (accent.g + 0.10).min(1.0), (accent.b + 0.10).min(1.0))
            }
            slider::Status::Active => accent,
        };
        let handle_bg = match status {
            slider::Status::Dragged => Color::WHITE,
            slider::Status::Hovered => Color::from_rgb(0.90, 0.90, 0.93),
            slider::Status::Active => Color::from_rgb(0.76, 0.76, 0.80),
        };
        slider::Style {
            rail: slider::Rail {
                backgrounds: (
                    Background::Color(active_col),
                    Background::Color(bg_well()),
                ),
                width: 4.0,
                border: Border {
                    color: border_dark(),
                    width: 1.0,
                    radius: 2.0.into(),
                },
            },
            handle: slider::Handle {
                shape: slider::HandleShape::Circle { radius: 6.0 },
                background: Background::Color(handle_bg),
                border_width: 1.0,
                border_color: border_dark(),
            },
        }
    }
}

pub fn fader_style(_theme: &Theme, status: slider::Status) -> slider::Style {
    let cap = match status {
        slider::Status::Dragged => Color::from_rgb(0.95, 0.95, 0.98),
        slider::Status::Hovered => Color::from_rgb(0.86, 0.86, 0.90),
        slider::Status::Active => Color::from_rgb(0.72, 0.72, 0.76),
    };
    slider::Style {
        rail: slider::Rail {
            backgrounds: (
                Background::Color(accent_green()),
                Background::Color(bg_well()),
            ),
            width: 5.0,
            border: Border {
                color: border_dark(),
                width: 1.0,
                radius: 2.5.into(),
            },
        },
        handle: slider::Handle {
            shape: slider::HandleShape::Rectangle {
                width: 11,
                border_radius: 2.5.into(),
            },
            background: Background::Color(cap),
            border_width: 1.0,
            border_color: border_dark(),
        },
    }
}

// --- Text inputs ---
pub fn text_input_style(_theme: &Theme, status: text_input::Status) -> text_input::Style {
    let (bg, border) = match status {
        text_input::Status::Focused { .. } => (bg_lcd(), accent_blue()),
        text_input::Status::Hovered => (Color::from_rgb(0.115, 0.115, 0.128), border_light()),
        text_input::Status::Disabled => (bg_well(), border_dark()),
        text_input::Status::Active => (bg_well(), border_subtle()),
    };
    text_input::Style {
        background: Background::Color(bg),
        border: Border {
            color: border,
            width: 1.0,
            radius: 4.0.into(),
        },
        icon: text_muted(),
        placeholder: text_muted(),
        value: text_primary(),
        selection: Color { a: 0.45, ..accent_blue() },
    }
}

pub fn lcd_input_style(_theme: &Theme, status: text_input::Status) -> text_input::Style {
    let border = match status {
        text_input::Status::Focused { .. } => lcd_teal(),
        text_input::Status::Hovered => border_light(),
        _ => Color::from_rgba(1.0, 1.0, 1.0, 0.08),
    };
    text_input::Style {
        background: Background::Color(Color::from_rgb(0.06, 0.075, 0.088)),
        border: Border {
            color: border,
            width: 1.0,
            radius: 3.0.into(),
        },
        icon: lcd_muted(),
        placeholder: lcd_muted(),
        value: lcd_teal(),
        selection: Color { a: 0.40, ..lcd_teal() },
    }
}

// --- Pick Lists & Dropdown Menus ---
pub fn pick_list_style(_theme: &Theme, status: pick_list::Status) -> pick_list::Style {
    let (bg, border) = match status {
        pick_list::Status::Opened { .. } => (bg_btn_hover(), accent_blue()),
        pick_list::Status::Hovered => (bg_btn_hover(), border_light()),
        pick_list::Status::Active => (bg_btn(), border_subtle()),
    };
    pick_list::Style {
        text_color: text_primary(),
        placeholder_color: text_muted(),
        handle_color: text_secondary(),
        background: Background::Color(bg),
        border: Border {
            color: border,
            width: 1.0,
            radius: 4.0.into(),
        },
    }
}

pub fn menu_style(_theme: &Theme) -> menu::Style {
    menu::Style {
        background: Background::Color(Color::from_rgb(0.165, 0.165, 0.180)),
        border: Border {
            color: border_light(),
            width: 1.0,
            radius: 5.0.into(),
        },
        text_color: text_primary(),
        selected_text_color: Color::WHITE,
        selected_background: Background::Color(accent_blue()),
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.45),
            offset: Vector::new(0.0, 4.0),
            blur_radius: 10.0,
        },
    }
}

// --- Scrollables ---
pub fn scrollable_style(_theme: &Theme, status: scrollable::Status) -> scrollable::Style {
    let scroller_color = match status {
        scrollable::Status::Dragged { .. } => Color::from_rgb(0.55, 0.55, 0.60),
        scrollable::Status::Hovered { .. } => Color::from_rgb(0.42, 0.42, 0.47),
        scrollable::Status::Active { .. } => Color::from_rgb(0.30, 0.30, 0.34),
    };
    let rail = scrollable::Rail {
        background: Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.16))),
        border: Border::default(),
        scroller: scrollable::Scroller {
            background: Background::Color(scroller_color),
            border: Border {
                color: border_dark(),
                width: 0.5,
                radius: 4.0.into(),
            },
        },
    };
    scrollable::Style {
        container: container::Style::default(),
        vertical_rail: rail,
        horizontal_rail: rail,
        gap: Some(Background::Color(Color::TRANSPARENT)),
        auto_scroll: scrollable::AutoScroll {
            background: Background::Color(bg_panel_alt()),
            border: Border {
                color: border_light(),
                width: 1.0,
                radius: 4.0.into(),
            },
            shadow: Shadow::default(),
            icon: text_primary(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ThemePreset;

    #[test]
    fn a_theme_changes_every_kind_of_colour_and_the_normal_one_brings_them_back() {
        let all = || [bg_panel(), border_subtle(), text_primary(), text_muted(), accent_blue(), surface(0.2, 0.2, 0.2)];
        let normal = all();
        assert_eq!(normal[0], BG_PANEL);
        for preset in [ThemePreset::MidnightOled, ThemePreset::WarmAnalog] {
            apply(preset);
            assert!(all().iter().zip(&normal).all(|(a, b)| a != b), "{preset}");
            assert!(text_muted().g - bg_panel().g > 0.35, "readable in {preset}");
        }
        apply(ThemePreset::LogicGraphite);
        assert_eq!(all(), normal);
    }
}
