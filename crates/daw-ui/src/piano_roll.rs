//! Logic Pro-inspired Piano Roll editor with auto-framed pitch windows, drum-kit key labels
//! (`36..=51`), vertical mouse-wheel scrolling, velocity lollipop lane, and pitch-bend curve.

use crate::theme;
use daw_core::{Clip, ClipId, DrumPad, MidiNote, NoteId, TICKS_PER_QUARTER, Tick, TrackId};
use iced::mouse;
use iced::widget::canvas::{self, Action, Event, Frame, Geometry, Path, Stroke, Text};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme};

const KEYS_W: f32 = 68.0;
const RULER_H: f32 = 18.0;
const VEL_LANE_H: f32 = 46.0;
const PB_LANE_H: f32 = 34.0;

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
    ScrollPitch(i32),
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
    pub time_sig: (u8, u8),
    pub accent: Color,
    pub low_pitch: i32,
    pub high_pitch: i32,
    pub drum_pads: Option<&'a [DrumPad]>,
    pub active_pitches: Vec<u8>,
}

fn note_rounded(x: f32, y: f32, w: f32, h: f32, r: f32) -> Path {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    Path::new(|b| {
        b.move_to(Point::new(x + r, y));
        b.line_to(Point::new(x + w - r, y));
        b.quadratic_curve_to(Point::new(x + w, y), Point::new(x + w, y + r));
        b.line_to(Point::new(x + w, y + h - r));
        b.quadratic_curve_to(Point::new(x + w, y + h), Point::new(x + w - r, y + h));
        b.line_to(Point::new(x + r, y + h));
        b.quadratic_curve_to(Point::new(x, y + h), Point::new(x, y + h - r));
        b.line_to(Point::new(x, y + r));
        b.quadratic_curve_to(Point::new(x, y), Point::new(x + r, y));
        b.close();
    })
}

impl<'a> PianoRollCanvas<'a> {
    fn grid_height(&self, bounds: Rectangle) -> f32 {
        (bounds.height - RULER_H - VEL_LANE_H - PB_LANE_H).max(80.0)
    }

    fn row_count(&self) -> i32 {
        (self.high_pitch - self.low_pitch + 1).max(1)
    }

    fn row_h(&self, bounds: Rectangle) -> f32 {
        self.grid_height(bounds) / self.row_count() as f32
    }

    fn tick_to_x(&self, t: Tick) -> f32 {
        KEYS_W + t.as_beats_f64() as f32 * self.px_per_beat
    }

    fn x_to_tick(&self, x: f32) -> Tick {
        let beats = ((x - KEYS_W) / self.px_per_beat).max(0.0);
        let snapped = (beats * 4.0).round() / 4.0;
        Tick::from_beats_f64(snapped as f64)
    }

    fn pitch_to_y(&self, pitch: u8, bounds: Rectangle) -> f32 {
        let rh = self.row_h(bounds);
        RULER_H + (self.high_pitch - pitch as i32) as f32 * rh
    }

    fn y_to_pitch(&self, y: f32, bounds: Rectangle) -> u8 {
        let rh = self.row_h(bounds);
        let p = self.high_pitch - ((y - RULER_H) / rh).floor() as i32;
        p.clamp(self.low_pitch, self.high_pitch) as u8
    }

    fn hit_note<'b>(&self, pos: Point, bounds: Rectangle, notes: &'b [MidiNote]) -> Option<(&'b MidiNote, bool)> {
        let rh = self.row_h(bounds);
        for n in notes.iter().rev() {
            if (n.pitch as i32) < self.low_pitch || (n.pitch as i32) > self.high_pitch {
                continue;
            }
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

    fn qbeats_per_bar(&self) -> i32 {
        let num = self.time_sig.0.max(1) as f32;
        let den = self.time_sig.1.max(1) as f32;
        (num * 4.0 / den).round().max(1.0) as i32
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
        let vel_top = RULER_H + gh;
        let pb_top = vel_top + VEL_LANE_H;

        match event {
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                if let Some(pos) = cursor.position_in(bounds)
                    && pos.y >= RULER_H
                    && pos.y < vel_top
                    && self.drum_pads.is_none()
                {
                    let dy = match delta {
                        mouse::ScrollDelta::Lines { y, .. } => (*y * 2.0).round() as i32,
                        mouse::ScrollDelta::Pixels { y, .. } => (*y / 18.0).round() as i32,
                    };
                    if dy != 0 {
                        return Some(Action::publish(PianoRollMsg::ScrollPitch(dy)).and_capture());
                    }
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                let pos = cursor.position_in(bounds)?;
                if pos.y >= RULER_H && pos.y < vel_top
                    && let Some((n, _)) = self.hit_note(pos, bounds, notes)
                {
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
                if pos.y >= RULER_H && pos.y < vel_top
                    && let Some((n, _)) = self.hit_note(pos, bounds, notes)
                {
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
                if pos.x < KEYS_W || pos.y < RULER_H {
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
                        let new_pitch = self.y_to_pitch(pos.y.clamp(RULER_H, vel_top - 1.0), bounds);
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
        let vel_top = RULER_H + gh;
        let pb_top = vel_top + VEL_LANE_H;
        let bpb = self.qbeats_per_bar();

        // Top mini ruler
        frame.fill_rectangle(Point::ORIGIN, Size::new(bounds.width, RULER_H), theme::BG_PANEL_ALT);
        frame.stroke(
            &Path::line(Point::new(0.0, RULER_H), Point::new(bounds.width, RULER_H)),
            Stroke::default().with_color(theme::BORDER_DARK).with_width(1.0),
        );
        frame.fill_text(Text {
            content: if self.drum_pads.is_some() { "DRUMS".into() } else { "PITCH".into() },
            position: Point::new(8.0, 3.0),
            color: theme::TEXT_MUTED,
            size: 9.5.into(),
            ..Text::default()
        });

        // Pitch rows + piano keys / drum pad labels
        for p in self.low_pitch..=self.high_pitch {
            let y = RULER_H + (self.high_pitch - p) as f32 * rh;
            let is_black = matches!(p % 12, 1 | 3 | 6 | 8 | 10);
            let is_active = self.active_pitches.contains(&(p as u8));
            let row_bg = if is_active {
                Color { a: 0.24, ..self.accent }
            } else if self.drum_pads.is_some() {
                if p % 2 == 0 {
                    Color::from_rgb(0.118, 0.118, 0.128)
                } else {
                    Color::from_rgb(0.100, 0.100, 0.110)
                }
            } else if is_black {
                Color::from_rgb(0.090, 0.090, 0.098)
            } else {
                Color::from_rgb(0.122, 0.122, 0.132)
            };
            frame.fill_rectangle(Point::new(KEYS_W, y), Size::new((bounds.width - KEYS_W).max(0.0), rh), row_bg);
            frame.stroke(
                &Path::line(Point::new(KEYS_W, y + rh), Point::new(bounds.width, y + rh)),
                Stroke::default().with_color(Color::from_rgba(0.0, 0.0, 0.0, 0.35)).with_width(0.8),
            );

            if let Some(pads) = self.drum_pads {
                let target_idx = (p - 36).clamp(0, 15) as u8;
                let lbl = pads
                    .iter()
                    .find(|pad| pad.index == target_idx)
                    .map(|pad| pad.name.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| Self::note_name(p as u8));
                frame.fill_rectangle(
                    Point::new(0.0, y),
                    Size::new(KEYS_W, rh),
                    if p % 2 == 0 { Color::from_rgb(0.185, 0.185, 0.202) } else { Color::from_rgb(0.160, 0.160, 0.175) },
                );
                frame.fill_rectangle(Point::new(0.0, y + 1.0), Size::new(3.0, (rh - 2.0).max(1.0)), self.accent);
                frame.fill_text(Text {
                    content: lbl,
                    position: Point::new(7.0, y + (rh * 0.5 - 5.5).max(0.0)),
                    color: theme::TEXT_PRIMARY,
                    size: (rh.min(11.0) - 0.5).max(8.5).into(),
                    ..Text::default()
                });
            } else {
                frame.fill_rectangle(
                    Point::new(0.0, y),
                    Size::new(KEYS_W, rh),
                    if is_active {
                        self.accent
                    } else if is_black {
                        Color::from_rgb(0.135, 0.135, 0.148)
                    } else {
                        Color::from_rgb(0.82, 0.82, 0.85)
                    },
                );
                if p % 12 == 0 {
                    frame.fill_text(Text {
                        content: Self::note_name(p as u8),
                        position: Point::new(6.0, y + (rh * 0.5 - 5.0).max(-1.0)),
                        color: Color::from_rgb(0.10, 0.10, 0.12),
                        size: 9.0.into(),
                        ..Text::default()
                    });
                }
            }
            frame.stroke(
                &Path::line(Point::new(0.0, y + rh), Point::new(KEYS_W, y + rh)),
                Stroke::default().with_color(theme::BORDER_DARK).with_width(0.8),
            );
        }

        frame.stroke(
            &Path::line(Point::new(KEYS_W, 0.0), Point::new(KEYS_W, bounds.height)),
            Stroke::default().with_color(theme::BORDER_DARK).with_width(1.2),
        );

        // Bar & beat gridlines
        let total_beats = (clip_len.as_beats_f64().ceil() as i32).max(8);
        for b in 0..=total_beats {
            let x = KEYS_W + b as f32 * self.px_per_beat;
            if x > bounds.width {
                break;
            }
            let is_bar = b % bpb == 0;
            frame.stroke(
                &Path::line(Point::new(x, RULER_H), Point::new(x, bounds.height)),
                Stroke::default()
                    .with_color(if is_bar {
                        Color::from_rgb(0.275, 0.275, 0.300)
                    } else {
                        Color::from_rgb(0.165, 0.165, 0.180)
                    })
                    .with_width(1.0),
            );
            if is_bar {
                frame.fill_text(Text {
                    content: format!("{}", b / bpb + 1),
                    position: Point::new(x + 4.0, 3.0),
                    color: theme::TEXT_SECONDARY,
                    size: 10.0.into(),
                    ..Text::default()
                });
            }
        }

        // Notes (track-colored rounded pills modulated by velocity)
        for n in notes {
            if (n.pitch as i32) < self.low_pitch || (n.pitch as i32) > self.high_pitch {
                continue;
            }
            let x = self.tick_to_x(n.start);
            let w = (n.length.as_beats_f64() as f32 * self.px_per_beat).max(6.0);
            let y = self.pitch_to_y(n.pitch, bounds);
            let sel = self.selected_note == Some(n.id);
            let col = if n.muted {
                Color::from_rgba(0.42, 0.42, 0.46, 0.55)
            } else {
                let vf = 0.48 + 0.52 * (n.velocity as f32 / 127.0);
                Color::from_rgb(
                    (self.accent.r * vf + 0.08).min(1.0),
                    (self.accent.g * vf + 0.08).min(1.0),
                    (self.accent.b * vf + 0.08).min(1.0),
                )
            };
            let pill = note_rounded(x, y + 0.8, w, (rh - 1.6).max(2.5), 2.5);
            frame.fill(&pill, col);
            frame.stroke(
                &pill,
                Stroke::default()
                    .with_color(if sel { Color::WHITE } else { Color::from_rgba(0.0, 0.0, 0.0, 0.55) })
                    .with_width(if sel { 1.6 } else { 0.9 }),
            );
        }

        // Velocity lollipop lane
        frame.fill_rectangle(Point::new(0.0, vel_top), Size::new(bounds.width, VEL_LANE_H), theme::BG_PANEL);
        frame.stroke(
            &Path::line(Point::new(0.0, vel_top), Point::new(bounds.width, vel_top)),
            Stroke::default().with_color(theme::BORDER_DARK).with_width(1.2),
        );
        frame.fill_text(Text {
            content: "VELOCITY".into(),
            position: Point::new(8.0, vel_top + 6.0),
            color: theme::TEXT_MUTED,
            size: 9.5.into(),
            ..Text::default()
        });
        for n in notes {
            let x = self.tick_to_x(n.start) + 2.5;
            let frac = n.velocity as f32 / 127.0;
            let bar_h = frac * (VEL_LANE_H - 10.0);
            let top_y = vel_top + VEL_LANE_H - bar_h - 3.0;
            let vc = if n.muted {
                theme::TEXT_MUTED
            } else if frac > 0.82 {
                theme::ACCENT_RED
            } else if frac > 0.55 {
                theme::ACCENT_AMBER
            } else {
                theme::ACCENT_GREEN
            };
            frame.stroke(
                &Path::line(Point::new(x, vel_top + VEL_LANE_H - 2.0), Point::new(x, top_y)),
                Stroke::default().with_color(vc).with_width(2.0),
            );
            frame.fill(&Path::circle(Point::new(x, top_y), 3.0), vc);
        }

        // Pitch-bend lane
        frame.fill_rectangle(Point::new(0.0, pb_top), Size::new(bounds.width, PB_LANE_H), theme::BG_WELL);
        frame.stroke(
            &Path::line(Point::new(0.0, pb_top), Point::new(bounds.width, pb_top)),
            Stroke::default().with_color(theme::BORDER_DARK).with_width(1.0),
        );
        let center_y = pb_top + PB_LANE_H * 0.5;
        frame.stroke(
            &Path::line(Point::new(KEYS_W, center_y), Point::new(bounds.width, center_y)),
            Stroke::default().with_color(theme::BORDER_SUBTLE).with_width(1.0),
        );
        frame.fill_text(Text {
            content: "PITCH BEND".into(),
            position: Point::new(8.0, pb_top + 6.0),
            color: theme::TEXT_MUTED,
            size: 9.0.into(),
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
                    Stroke::default().with_color(theme::ACCENT_YELLOW).with_width(2.0),
                );
                prev = Point::new(x, y);
            }
        }

        vec![frame.into_geometry()]
    }
}
