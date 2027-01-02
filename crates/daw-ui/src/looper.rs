//! Live MIDI Looper / Groovebox workflow helpers and compact bottom bar UI.
//!
//! Lets keyboard-only players record, overdub, quantize, clear, and mute/unmute up to 9 tracks
//! (`F1–F9`) like a standalone hardware MIDI looper — zero extra gear required.

use crate::icons::{IconKind, icon};
use crate::theme;
use crate::types::Message;
use daw_core::{MidiNote, Tick, Track};
use iced::keyboard::key::{Code, Physical};
use iced::mouse;
use iced::widget::canvas::{self, Canvas, Frame, Geometry};
use iced::widget::{button, container, row, space, text};
use iced::{Alignment, Element, Length, Point, Rectangle, Renderer, Size, Theme};

pub(crate) const LOOPER_BAR_CHOICES: &[u8] = &[1, 2, 4, 8];
pub(crate) const QUANTIZE_OPTIONS: &[(&str, i64)] = &[("1/16", 240), ("1/8", 480), ("1/4", 960)];

/// Map `F1..=F9` to track indices `0..=8` for instant live mute/unmute performance pads.
/// (`F1–F9` were intentionally unmapped from drums in `v1.4.1` for this exact role.)
pub(crate) fn track_hotkey_index(physical: Physical) -> Option<usize> {
    let Physical::Code(code) = physical else {
        return None;
    };
    match code {
        Code::F1 => Some(0),
        Code::F2 => Some(1),
        Code::F3 => Some(2),
        Code::F4 => Some(3),
        Code::F5 => Some(4),
        Code::F6 => Some(5),
        Code::F7 => Some(6),
        Code::F8 => Some(7),
        Code::F9 => Some(8),
        _ => None,
    }
}

/// Convert raw `(start_abs, end_abs)` ticks recorded during looping playback into a `(rel_start, duration)`
/// strictly contained inside `[0, loop_len)`. Safely handles loop wraps (`end_abs < start_abs`)!
pub(crate) fn wrap_note_into_loop(
    clip_start: Tick,
    loop_len: Tick,
    start_abs: Tick,
    end_abs: Tick,
) -> (Tick, Tick) {
    let len = loop_len.0.max(240);
    let raw_start = (start_abs.0 - clip_start.0).rem_euclid(len);
    let raw_dur = if end_abs.0 >= start_abs.0 {
        end_abs.0 - start_abs.0
    } else {
        // Wrapped across the loop boundary between NoteOn and NoteOff.
        (len - (start_abs.0 - clip_start.0).rem_euclid(len))
            + (end_abs.0 - clip_start.0).rem_euclid(len)
    };
    let clamped_dur = raw_dur.max(120).min((len - raw_start).max(120));
    (Tick(raw_start), Tick(clamped_dur))
}

/// Snap every note's start offset inside a loop clip to the nearest `grid_ticks`, keeping it inside `[0, loop_len)`.
pub(crate) fn quantize_clip_notes(notes: &mut [MidiNote], grid_ticks: i64, loop_len: Tick) {
    if grid_ticks <= 0 || loop_len.0 <= 0 {
        return;
    }
    let max_start = (loop_len.0 - grid_ticks).max(0);
    for n in notes {
        let snapped = ((n.start.0 + grid_ticks / 2) / grid_ticks) * grid_ticks;
        n.start = Tick(snapped.clamp(0, max_start));
        let max_len = (loop_len.0 - n.start.0).max(120);
        if n.length.0 > max_len {
            n.length = Tick(max_len);
        }
    }
}

struct LoopProgressCanvas {
    progress: f32,
    bars: u8,
    recording: bool,
}

impl canvas::Program<Message> for LoopProgressCanvas {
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
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), theme::BG_LCD);
        let fill_w = (bounds.width * self.progress.clamp(0.0, 1.0)).max(0.0);
        let fill_col = if self.recording {
            theme::ACCENT_RED
        } else {
            theme::ACCENT_GREEN
        };
        if fill_w > 0.5 {
            frame.fill_rectangle(
                Point::ORIGIN,
                Size::new(fill_w, bounds.height),
                iced::Color { a: 0.45, ..fill_col },
            );
            frame.fill_rectangle(
                Point::new((fill_w - 2.0).max(0.0), 0.0),
                Size::new(2.0, bounds.height),
                fill_col,
            );
        }
        // Subtle bar divider ticks
        let bars = self.bars.max(1) as usize;
        for b in 1..bars {
            let x = bounds.width * (b as f32 / bars as f32);
            frame.fill_rectangle(
                Point::new(x, 0.0),
                Size::new(1.0, bounds.height),
                theme::BORDER_SUBTLE,
            );
        }
        vec![frame.into_geometry()]
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_looper_bar<'a>(
    tracks: &'a [Track],
    selected_track: Option<daw_core::TrackId>,
    recording: bool,
    playing: bool,
    loop_bars: u8,
    loop_progress: f32,
    quantize_idx: usize,
    win_w: f32,
) -> Element<'a, Message> {
    let compact = win_w < 1380.0;
    let rec_label = if recording { "OVERDUB [R]" } else { "LOOP REC [R]" };
    let mut left = row![
        crate::widgets::with_tooltip(
            button(
                row![
                    icon(IconKind::Record, 11.0, if recording { iced::Color::WHITE } else { theme::ACCENT_RED }),
                    text(rec_label).size(12.0),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .style(if recording { theme::btn_red } else { theme::btn_control })
            .padding([4, 9])
            .on_press(Message::ToggleLoopRecord),
            "Overdub live MIDI inside Cycle range (R)",
        ),
        text("Bars:").size(11.0).color(theme::TEXT_MUTED),
    ]
    .spacing(3)
    .align_y(Alignment::Center);

    for &b in LOOPER_BAR_CHOICES {
        let active = loop_bars == b;
        left = left.push(
            button(text(format!("{b}")).size(11.5))
                .style(if active { theme::btn_blue } else { theme::btn_control })
                .padding([3, 6])
                .on_press(Message::SetLooperBars(b)),
        );
    }

    let q_label = QUANTIZE_OPTIONS.get(quantize_idx).map(|o| o.0).unwrap_or("1/16");
    left = left
        .push(
            Canvas::new(LoopProgressCanvas {
                progress: if playing { loop_progress } else { 0.0 },
                bars: loop_bars,
                recording,
            })
            .width(Length::Fixed(if compact { 68.0 } else { 108.0 }))
            .height(Length::Fixed(20.0)),
        )
        .push(crate::widgets::with_tooltip(
            button(text(format!("Quantize {q_label}")).size(11.5))
                .style(theme::btn_control)
                .padding([3, 7])
                .on_press(Message::QuantizeActiveClip),
            "Snap notes in active clip to grid (Q)",
        ))
        .push(crate::widgets::with_tooltip(
            button(text("Grid").size(11.0))
                .style(theme::btn_control)
                .padding([3, 5])
                .on_press(Message::CycleQuantizeGrid),
            "Cycle quantize grid division",
        ))
        .push(crate::widgets::with_tooltip(
            button(text("Clear Notes").size(11.5))
                .style(theme::btn_control)
                .padding([3, 7])
                .on_press(Message::ClearActiveLoopClip),
            "Erase notes in active loop clip (Shift+R)",
        ))
        .push(crate::widgets::with_tooltip(
            button(text("Clear Cycle").size(11.5))
                .style(theme::btn_control)
                .padding([3, 7])
                .on_press(Message::ClearLoop),
            "Turn off yellow global Cycle region",
        ));

    let mut pads = row![text("Mute:").size(11.0).color(theme::TEXT_MUTED)]
        .spacing(3)
        .align_y(Alignment::Center);
    for (idx, t) in tracks.iter().take(9).enumerate() {
        let is_sel = selected_track == Some(t.id);
        let col = theme::track_color(t.color_index);
        let label = if compact {
            format!("F{}", idx + 1)
        } else {
            let short = crate::timeline::truncate_canvas_text(&t.name, 72.0, 9.5);
            format!("F{} {short}", idx + 1)
        };
        let dot_col = if t.strip.muted {
            theme::TEXT_MUTED
        } else {
            col
        };
        let is_muted = t.strip.muted;
        pads = pads.push(
            button(
                row![
                    container(space::horizontal().width(5))
                        .width(Length::Fixed(5.0))
                        .height(Length::Fixed(5.0))
                        .style(move |_| container::Style {
                            background: Some(iced::Background::Color(dot_col)),
                            border: iced::Border { radius: 2.5.into(), ..Default::default() },
                            ..Default::default()
                        }),
                    text(label).size(11.0),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .style(move |th, st| {
                if is_muted {
                    theme::btn_mute(true)(th, st)
                } else if is_sel {
                    theme::btn_track(true, col)(th, st)
                } else {
                    theme::btn_control(th, st)
                }
            })
            .padding([3, 6])
            .on_press(Message::ToggleMute(t.id)),
        );
    }

    container(
        row![left, space::horizontal(), pads]
            .spacing(8)
            .align_y(Alignment::Center),
    )
    .padding([5, 10])
    .width(Length::Fill)
    .style(theme::topbar_style)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::NoteId;

    #[test]
    fn f1_to_f9_map_to_track_indices_0_to_8() {
        assert_eq!(track_hotkey_index(Physical::Code(Code::F1)), Some(0));
        assert_eq!(track_hotkey_index(Physical::Code(Code::F5)), Some(4));
        assert_eq!(track_hotkey_index(Physical::Code(Code::F9)), Some(8));
        assert_eq!(track_hotkey_index(Physical::Code(Code::F10)), None);
        assert_eq!(track_hotkey_index(Physical::Code(Code::Digit1)), None);
    }

    #[test]
    fn wrapped_note_handles_normal_and_boundary_crossing() {
        let len = Tick(15_360); // 4 bars in 4/4
        let (s1, d1) = wrap_note_into_loop(Tick(0), len, Tick(960), Tick(1440));
        assert_eq!((s1.0, d1.0), (960, 480));
        // Started near end of bar 4 (15000), released after wrapping to bar 1 (300)
        let (s2, d2) = wrap_note_into_loop(Tick(0), len, Tick(15_000), Tick(300));
        assert_eq!(s2.0, 15_000);
        assert_eq!(d2.0, 360); // Clamped cleanly to loop end so it never overflows clip!
    }

    #[test]
    fn quantize_snaps_notes_inside_loop_bounds() {
        let len = Tick(3840);
        let mut notes = vec![
            MidiNote { id: NoteId(1), pitch: 60, start: Tick(210), length: Tick(300), velocity: 100, muted: false },
            MidiNote { id: NoteId(2), pitch: 64, start: Tick(3790), length: Tick(600), velocity: 100, muted: false },
        ];
        quantize_clip_notes(&mut notes, 240, len);
        assert_eq!(notes[0].start.0, 240);
        assert_eq!(notes[1].start.0, 3600);
        assert_eq!(notes[1].length.0, 240);
    }
}
