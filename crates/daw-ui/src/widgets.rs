//! Reusable lightweight UI helpers and the master peak meter canvas.

use crate::icons::{IconKind, icon};
use crate::theme;
use crate::types::Message;
use daw_core::{DeviceKind, Track};
use iced::mouse;
use iced::widget::canvas::{self, Frame, Geometry};
use iced::widget::{button, row, text, tooltip};
use iced::{Element, Point, Rectangle, Renderer, Size, Theme};
use std::time::Duration;

pub(crate) struct MeterProgram {
    pub(crate) peak_l: f32,
    pub(crate) peak_r: f32,
}

impl canvas::Program<Message> for MeterProgram {
    type State = ();
    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), theme::bg_lcd());
        let segs = 16usize;
        let gap = 2.0f32;
        let inner_w = (bounds.width - 10.0).max(8.0);
        let seg_w = ((inner_w - gap * (segs as f32 - 1.0)) / segs as f32).max(2.0);
        let bar_h = ((bounds.height - 8.0) * 0.5).max(3.0);

        for (row_i, peak) in [self.peak_l, self.peak_r].iter().enumerate() {
            let y = 3.0 + row_i as f32 * (bar_h + 2.0);
            let frac = peak.clamp(0.0, 1.0);
            for s in 0..segs {
                let x = 5.0 + s as f32 * (seg_w + gap);
                let threshold = (s as f32 + 0.5) / segs as f32;
                let lit = frac >= threshold;
                let base = if s >= 14 {
                    theme::accent_red()
                } else if s >= 11 {
                    theme::accent_yellow()
                } else {
                    theme::accent_green()
                };
                let color = if lit {
                    base
                } else {
                    iced::Color { a: 0.14, ..base }
                };
                frame.fill_rectangle(Point::new(x, y), Size::new(seg_w, bar_h), color);
            }
        }
        vec![frame.into_geometry()]
    }
}

pub(crate) fn peak_db_label(peak: f32) -> String {
    if peak <= 0.0005 {
        "-inf dB".into()
    } else {
        format!("{:+.1} dB", 20.0 * peak.log10())
    }
}

/// What the loudness of a song means, next to the -14 LUFS that Spotify and YouTube play at.
pub(crate) fn loudness_hint(lufs: f32, true_peak: f32) -> (&'static str, iced::Color) {
    if true_peak > 1.0 {
        ("Peaks too high: may distort. Turn the master down.", theme::accent_red())
    } else if lufs <= daw_engine::SILENCE_LUFS {
        ("Play the song to measure it", theme::text_muted())
    } else if lufs > -9.0 {
        ("Very loud: streaming services will turn it down", theme::accent_yellow())
    } else if lufs >= -16.0 {
        ("Good level for Spotify and YouTube", theme::accent_green())
    } else {
        ("Quiet next to songs on Spotify or YouTube", theme::text_muted())
    }
}

pub(crate) fn track_icon_kind(track: &Track) -> IconKind {
    match track.instrument.as_ref().map(|d| &d.kind) {
        Some(DeviceKind::BuiltinSynth(_)) => IconKind::SynthWave,
        Some(DeviceKind::DrumSampler { .. }) => IconKind::DrumPads,
        Some(DeviceKind::SoundFont { .. }) => IconKind::SoundFontKeys,
        Some(DeviceKind::Clap { .. }) => IconKind::ClapPlug,
        _ => IconKind::AudioWave,
    }
}

pub(crate) fn icon_btn<'a>(
    kind: IconKind,
    color: iced::Color,
    msg: Message,
    style: impl Fn(&Theme, button::Status) -> button::Style + 'a,
    pad: [u16; 2],
) -> Element<'a, Message> {
    button(icon(kind, 14.0, color))
        .style(style)
        .padding(pad)
        .on_press(msg)
        .into()
}

pub(crate) fn icon_label_btn<'a>(
    kind: IconKind,
    label: &'a str,
    color: iced::Color,
    msg: Message,
    style: impl Fn(&Theme, button::Status) -> button::Style + 'a,
) -> Element<'a, Message> {
    button(
        row![icon(kind, 12.0, color), text(label).size(12.5)]
            .spacing(4)
            .align_y(iced::Alignment::Center),
    )
    .style(style)
    .padding([5, 8])
    .on_press(msg)
    .into()
}

/// Attach a short lingering hover descriptor (shows after ~550 ms without clicking)
/// so buttons and icons stay clean while explaining their purpose on hover.
pub(crate) fn with_tooltip<'a>(
    el: impl Into<Element<'a, Message>>,
    tip: &'a str,
) -> Element<'a, Message> {
    tooltip(
        el,
        text(tip).size(12.0).color(theme::text_primary()),
        tooltip::Position::Bottom,
    )
    .delay(Duration::from_millis(550))
    .gap(5.0)
    .padding(6.0)
    .snap_within_viewport(true)
    .style(theme::tooltip_style)
    .into()
}

