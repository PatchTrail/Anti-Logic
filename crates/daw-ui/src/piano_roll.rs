//! Bottom-drawer piano roll editor with velocity lane, pitch-bend lane, note add/move/resize,
//! right-click delete, and per-note mute toggle.

use crate::theme;
use daw_core::{Clip, ClipId, MidiNote, NoteId, TICKS_PER_QUARTER, Tick, TrackId};
use iced::mouse;
use iced::widget::canvas::{self, Action, Event, Frame, Geometry, Path, Stroke, Text};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme};

const KEYS_W: f32 = 46.0;
const VEL_LANE_H: f32 = 46.0;
const PB_LANE_H: f32 = 38.0;
const LOW_PITCH: i32 = 48; // C3
const HIGH_PITCH: i32 = 77; // F5 (crisp 30-row studio view)

#[derive(Debug, Clone)]
pub enum PianoRollMsg {
    AddNote { track: TrackId, clip: ClipId, pitch: u8, start: Tick, length: Tick },
    DeleteNote { track: TrackId, clip: ClipId, note: NoteId },
    ToggleMuteNote { track: TrackId, clip: ClipId, note: NoteId },
    SelectNote(Option<NoteId>),
    MoveNote { track: TrackId, clip: ClipId, note: NoteId, pitch: u8, start: Tick },
    ResizeNote { track: TrackId, clip: ClipId, note: NoteId, length: Tick },
    SetVelocity { track: TrackId, clip: ClipId, note: NoteId, velocity: u8 },
    SetPitchBend { track: TrackId, clip: ClipId, rel_tick: Tick, value: i16 },
    EndEdit,
}

#[derive(Default)]
pub struct PianoRollState {
    mode: DragMode,
}

#[derive(Default)]
enum DragMode {
    #[default]
    None,
    Move { note: NoteId, offset_ticks: i64 },
    Resize { note: NoteId, start_tick: i64 },
    Velocity,
    PitchBend,
}

pub struct PianoRollCanvas<'a> {
    pub track_id: TrackId,
    pub clip: &'a Clip,
    pub selected_note: Option<NoteId>,
    pub px_per_beat: f32,
}

impl<'a> PianoRollCanvas<'a> {
    fn grid_height(&self, bounds: Rectangle) -> f32 {
        (bounds.height - VEL_LANE_H - PB_LANE_H).max(80.0)
    }

    fn row_h(&self, bounds: Rectangle) -> f32 {
        self.grid_height(bounds) / (HIGH_PITCH - LOW_PITCH + 1) as f32
    }

    fn tick_to_x(&self, t: Tick) -> f32 {
        KEYS_W + t.as_beats_f64() as f32 * self.px_per_beat
    }

    fn x_to_tick(&self, x: f32) -> Tick {
        let beats = ((x - KEYS_W) / self.px_per_beat).max(0.0);
        // Snap to 16th note (240 ticks)
        let snapped = (beats * 4.0).round() / 4.0;
        Tick::from_beats_f64(snapped as f64)
    }

    fn pitch_to_y(&self, pitch: u8, bounds: Rectangle) -> f32 {
        let rh = self.row_h(bounds);
        (HIGH_PITCH - pitch as i32) as f32 * rh
    }

    fn y_to_pitch(&self, y: f32, bounds: Rectangle) -> u8 {
        let rh = self.row_h(bounds);
        let p = HIGH_PITCH - (y / rh).floor() as i32;
        p.clamp(LOW_PITCH, HIGH_PITCH) as u8
    }

    fn hit_note<'b>(&self, pos: Point, bounds: Rectangle, notes: &'b [MidiNote]) -> Option<(&'b MidiNote, bool)> {
        let rh = self.row_h(bounds);
        for n in notes.iter().rev() {
            let x = self.tick_to_x(n.start);
            let w = (n.length.as_beats_f64() as f32 * self.px_per_beat).max(6.0);
            let y = self.pitch_to_y(n.pitch, bounds);
            if pos.x >= x && pos.x <= x + w && pos.y >= y && pos.y <= y + rh {
                let is_edge = pos.x >= x + w - 7.0;
                return Some((n, is_edge));
            }
        }
        None
    }

    fn note_name(pitch: u8) -> String {
        const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
        let name = NAMES[(pitch % 12) as usize];
        let oct = (pitch as i32 / 12) - 1;
        format!("{name}{oct}")
    }
}

impl<'a> canvas::Program<PianoRollMsg> for PianoRollCanvas<'a> {
    type State = PianoRollState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<PianoRollMsg>> {
        let Clip::Midi { id: clip_id, length: clip_len, notes, .. } = self.clip else {
            return None;
        };
        let gh = self.grid_height(bounds);
        let vel_top = gh;
        let pb_top = gh + VEL_LANE_H;

        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                let pos = cursor.position_in(bounds)?;
                if pos.y < gh && let Some((n, _)) = self.hit_note(pos, bounds, notes) {
                    return Some(
                        Action::publish(PianoRollMsg::DeleteNote {
                            track: self.track_id,
                            clip: *clip_id,
                            note: n.id,
                        })
                        .and_capture(),
                    );
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Middle)) => {
                let pos = cursor.position_in(bounds)?;
                if pos.y < gh && let Some((n, _)) = self.hit_note(pos, bounds, notes) {
                    return Some(
                        Action::publish(PianoRollMsg::ToggleMuteNote {
                            track: self.track_id,
                            clip: *clip_id,
                            note: n.id,
                        })
                        .and_capture(),
                    );
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let pos = cursor.position_in(bounds)?;
                if pos.x < KEYS_W {
                    return None;
                }
                if pos.y >= pb_top {
                    state.mode = DragMode::PitchBend;
                    let rel = self.x_to_tick(pos.x);
                    let norm = 1.0 - ((pos.y - pb_top) / PB_LANE_H).clamp(0.0, 1.0);
                    let val = ((norm * 2.0 - 1.0) * 8191.0).round() as i16;
                    return Some(
                        Action::publish(PianoRollMsg::SetPitchBend {
                            track: self.track_id,
                            clip: *clip_id,
                            rel_tick: rel,
                            value: val,
                        })
                        .and_capture(),
                    );
                }
                if pos.y >= vel_top {
                    state.mode = DragMode::Velocity;
                    let t = self.x_to_tick(pos.x);
                    if let Some(n) = notes.iter().min_by_key(|n| (n.start.0 - t.0).abs()) {
                        let norm = 1.0 - ((pos.y - vel_top) / VEL_LANE_H).clamp(0.0, 1.0);
                        let vel = (norm * 127.0).round().clamp(1.0, 127.0) as u8;
                        return Some(
                            Action::publish(PianoRollMsg::SetVelocity {
                                track: self.track_id,
                                clip: *clip_id,
                                note: n.id,
                                velocity: vel,
                            })
                            .and_capture(),
                        );
                    }
                    return Some(Action::capture());
                }
                if let Some((n, is_edge)) = self.hit_note(pos, bounds, notes) {
                    if is_edge {
                        state.mode = DragMode::Resize {
                            note: n.id,
                            start_tick: n.start.0,
                        };
                    } else {
                        let cur_tick = self.x_to_tick(pos.x).0;
                        state.mode = DragMode::Move {
                            note: n.id,
                            offset_ticks: cur_tick - n.start.0,
                        };
                    }
                    return Some(Action::publish(PianoRollMsg::SelectNote(Some(n.id))).and_capture());
                } else {
                    let pitch = self.y_to_pitch(pos.y, bounds);
                    let start = Tick(self.x_to_tick(pos.x).0.min(clip_len.0.saturating_sub(240)));
                    return Some(
                        Action::publish(PianoRollMsg::AddNote {
                            track: self.track_id,
                            clip: *clip_id,
                            pitch,
                            start,
                            length: Tick(TICKS_PER_QUARTER / 2),
                        })
                        .and_capture(),
                    );
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let pos = cursor.position_in(bounds)?;
                match state.mode {
                    DragMode::None => {}
                    DragMode::Move { note, offset_ticks } => {
                        let new_start = Tick((self.x_to_tick(pos.x).0 - offset_ticks).max(0));
                        let new_pitch = self.y_to_pitch(pos.y.min(gh - 1.0), bounds);
                        return Some(Action::publish(PianoRollMsg::MoveNote {
                            track: self.track_id,
                            clip: *clip_id,
                            note,
                            pitch: new_pitch,
                            start: new_start,
                        }));
                    }
                    DragMode::Resize { note, start_tick } => {
                        let end = self.x_to_tick(pos.x).0;
                        let new_len = Tick((end - start_tick).max(240));
                        return Some(Action::publish(PianoRollMsg::ResizeNote {
                            track: self.track_id,
                            clip: *clip_id,
                            note,
                            length: new_len,
                        }));
                    }
                    DragMode::Velocity => {
                        let t = self.x_to_tick(pos.x);
                        if let Some(n) = notes.iter().min_by_key(|n| (n.start.0 - t.0).abs()) {
                            let norm = 1.0 - ((pos.y - vel_top) / VEL_LANE_H).clamp(0.0, 1.0);
                            let vel = (norm * 127.0).round().clamp(1.0, 127.0) as u8;
                            return Some(Action::publish(PianoRollMsg::SetVelocity {
                                track: self.track_id,
                                clip: *clip_id,
                                note: n.id,
                                velocity: vel,
                            }));
                        }
                    }
                    DragMode::PitchBend => {
                        let rel = self.x_to_tick(pos.x);
                        let norm = 1.0 - ((pos.y - pb_top) / PB_LANE_H).clamp(0.0, 1.0);
                        let val = ((norm * 2.0 - 1.0) * 8191.0).round() as i16;
                        return Some(Action::publish(PianoRollMsg::SetPitchBend {
                            track: self.track_id,
                            clip: *clip_id,
                            rel_tick: rel,
                            value: val,
                        }));
                    }
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if !matches!(state.mode, DragMode::None) {
                    state.mode = DragMode::None;
                    return Some(Action::publish(PianoRollMsg::EndEdit).and_capture());
                }
            }
            _ => {}
        }
        None
    }

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), theme::BG_WELL);

        let Clip::Midi { length: clip_len, notes, pitch_bend, .. } = self.clip else {
            return vec![frame.into_geometry()];
        };
        let gh = self.grid_height(bounds);
        let rh = self.row_h(bounds);
        let vel_top = gh;
        let pb_top = gh + VEL_LANE_H;

        // Horizontal pitch rows + piano key strip
        for p in LOW_PITCH..=HIGH_PITCH {
            let y = (HIGH_PITCH - p) as f32 * rh;
            let is_black = matches!(p % 12, 1 | 3 | 6 | 8 | 10);
            frame.fill_rectangle(
                Point::new(KEYS_W, y),
                Size::new((bounds.width - KEYS_W).max(0.0), rh),
                if is_black {
                    Color::from_rgb(0.070, 0.076, 0.098)
                } else {
                    Color::from_rgb(0.096, 0.104, 0.134)
                },
            );
            frame.fill_rectangle(
                Point::new(0.0, y),
                Size::new(KEYS_W, rh),
                if is_black {
                    Color::from_rgb(0.11, 0.12, 0.15)
                } else {
                    Color::from_rgb(0.84, 0.86, 0.90)
                },
            );
            if p % 12 == 0 {
                frame.fill_text(Text {
                    content: Self::note_name(p as u8),
                    position: Point::new(4.0, (y - 1.5).max(0.0)),
                    color: Color::from_rgb(0.08, 0.09, 0.12),
                    size: 9.5.into(),
                    ..Text::default()
                });
            }
        }

        // Beat gridlines
        let total_beats = (clip_len.as_beats_f64().ceil() as i32).max(8);
        for b in 0..=total_beats {
            let x = KEYS_W + b as f32 * self.px_per_beat;
            if x > bounds.width {
                break;
            }
            frame.stroke(
                &Path::line(Point::new(x, 0.0), Point::new(x, bounds.height)),
                Stroke::default()
                    .with_color(if b % 4 == 0 {
                        Color::from_rgb(0.28, 0.31, 0.40)
                    } else {
                        Color::from_rgb(0.16, 0.18, 0.24)
                    })
                    .with_width(1.0),
            );
        }

        // Notes
        for n in notes {
            let x = self.tick_to_x(n.start);
            let w = (n.length.as_beats_f64() as f32 * self.px_per_beat).max(6.0);
            let y = self.pitch_to_y(n.pitch, bounds);
            let sel = self.selected_note == Some(n.id);
            let col = if n.muted {
                Color::from_rgba(0.45, 0.48, 0.55, 0.55)
            } else {
                let vel_boost = 0.45 + 0.55 * (n.velocity as f32 / 127.0);
                Color::from_rgb(0.22 * vel_boost + 0.08, 0.56 * vel_boost + 0.10, 0.98)
            };
            frame.fill_rectangle(Point::new(x, y + 0.5), Size::new(w, (rh - 1.0).max(2.0)), col);
            frame.stroke(
                &Path::rectangle(Point::new(x, y + 0.5), Size::new(w, (rh - 1.0).max(2.0))),
                Stroke::default()
                    .with_color(if sel { Color::WHITE } else { Color::from_rgba(0.0, 0.0, 0.0, 0.45) })
                    .with_width(if sel { 1.5 } else { 1.0 }),
            );
        }

        // Velocity lane
        frame.fill_rectangle(Point::new(0.0, vel_top), Size::new(bounds.width, VEL_LANE_H), theme::BG_PANEL);
        frame.fill_text(Text {
            content: "VEL".into(),
            position: Point::new(8.0, vel_top + 6.0),
            color: theme::TEXT_MUTED,
            size: 10.0.into(),
            ..Text::default()
        });
        for n in notes {
            let x = self.tick_to_x(n.start) + 2.0;
            let bar_h = (n.velocity as f32 / 127.0) * (VEL_LANE_H - 6.0);
            frame.fill_rectangle(
                Point::new(x, vel_top + VEL_LANE_H - bar_h - 2.0),
                Size::new(5.0, bar_h.max(2.0)),
                if n.muted { theme::TEXT_MUTED } else { theme::ACCENT_GREEN },
            );
        }

        // Pitch-bend lane
        frame.fill_rectangle(Point::new(0.0, pb_top), Size::new(bounds.width, PB_LANE_H), theme::BG_WELL);
        let center_y = pb_top + PB_LANE_H * 0.5;
        frame.stroke(
            &Path::line(Point::new(KEYS_W, center_y), Point::new(bounds.width, center_y)),
            Stroke::default().with_color(theme::BORDER_SUBTLE).with_width(1.0),
        );
        frame.fill_text(Text {
            content: "BEND".into(),
            position: Point::new(6.0, pb_top + 6.0),
            color: theme::TEXT_MUTED,
            size: 10.0.into(),
            ..Text::default()
        });
        if !pitch_bend.is_empty() {
            let mut pts = pitch_bend.clone();
            pts.sort_by_key(|p| p.0);
            let mut prev = Point::new(KEYS_W, center_y);
            for (rt, val) in pts {
                let x = self.tick_to_x(rt);
                let y = center_y - (val as f32 / 8192.0) * (PB_LANE_H * 0.42);
                frame.stroke(
                    &Path::line(prev, Point::new(x, y)),
                    Stroke::default().with_color(theme::ACCENT_AMBER).with_width(2.0),
                );
                prev = Point::new(x, y);
            }
        }

        vec![frame.into_geometry()]
    }
}
