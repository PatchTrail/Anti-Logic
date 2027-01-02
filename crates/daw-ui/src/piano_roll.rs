//! Logic Pro-inspired Piano Roll editor with auto-framed pitch windows, drum-kit key labels
//! (`36..=51`), independent zoom (`Ctrl+Wheel` / `- + Fit`), mini-ruler playhead scrubbing,
//! `Shift+LMB` marquee selection & group editing, `Alt+LMB` quick mute sweep, non-destructive
//! note isolation preview, velocity lollipop lane, and pitch-bend curve.

use crate::theme;
use daw_core::{Clip, ClipId, DrumPad, MidiNote, NoteId, TICKS_PER_QUARTER, Tick, TrackId};
use iced::keyboard::Modifiers;
use iced::mouse;
use iced::widget::canvas::{self, Action, Event, Frame, Geometry, Path, Stroke, Text};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme};
use std::collections::HashSet;

const KEYS_W: f32 = 68.0;
const RULER_H: f32 = 20.0;
const VEL_LANE_H: f32 = 46.0;
const PB_LANE_H: f32 = 34.0;
const SCROLLBAR_H: f32 = 12.0;

#[derive(Debug, Clone)]
pub enum PianoRollMsg {
    Seek(Tick),
    AddNote { track: TrackId, clip: ClipId, pitch: u8, start: Tick, length: Tick },
    DeleteNote { track: TrackId, clip: ClipId, note: NoteId },
    ToggleMuteNote { track: TrackId, clip: ClipId, note: NoteId },
    MuteNotesSmart { track: TrackId, clip: ClipId, notes: Vec<NoteId> },
    SelectNote(Option<NoteId>),
    SetSelectedNotes(Vec<NoteId>),
    ToggleSelectNote(NoteId),
    MoveNote { track: TrackId, clip: ClipId, note: NoteId, pitch: u8, start: Tick },
    MoveNotes { track: TrackId, clip: ClipId, moves: Vec<(NoteId, u8, Tick)> },
    ResizeNote { track: TrackId, clip: ClipId, note: NoteId, length: Tick },
    SetVelocity { track: TrackId, clip: ClipId, note: NoteId, velocity: u8 },
    SetPitchBend { track: TrackId, clip: ClipId, rel_tick: Tick, value: i16 },
    ClearPitchBend { track: TrackId, clip: ClipId },
    ScrollPitch(i32),
    ScrollX(f32),
    ZoomX(f32),
    ZoomRows(i32),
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
    ScrubRuler,
    Move { note: NoteId, offset_ticks: i64 },
    MoveGroup {
        anchor_tick: i64,
        anchor_pitch: i32,
        origins: Vec<(NoteId, u8, Tick)>,
    },
    Resize { note: NoteId, start_tick: i64 },
    Velocity,
    PitchBend,
    ScrollBarX,
    MarqueeSelect { start: Point, current: Point },
    MarqueeMute { start: Point, current: Point },
}

pub struct PianoRollCanvas<'a> {
    pub track_id: TrackId,
    pub clip: &'a Clip,
    pub selected_notes: &'a HashSet<NoteId>,
    pub isolate_notes: bool,
    pub playhead_tick: Tick,
    pub recording: bool,
    pub modifiers: Modifiers,
    pub scroll_x_beats: f32,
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

fn normalize_rect(a: Point, b: Point) -> Rectangle {
    let x0 = a.x.min(b.x);
    let y0 = a.y.min(b.y);
    Rectangle::new(Point::new(x0, y0), Size::new((a.x - b.x).abs(), (a.y - b.y).abs()))
}

fn rects_intersect(a: Rectangle, b: Rectangle) -> bool {
    a.x <= b.x + b.width && a.x + a.width >= b.x && a.y <= b.y + b.height && a.y + a.height >= b.y
}

/// Shift every note in `origins` by `(delta_pitch, delta_ticks)`, but the whole group only as far as all
/// of it fits, so that chords keep their shape.
pub(crate) fn compute_group_moves(
    origins: &[(NoteId, u8, Tick)],
    delta_pitch: i32,
    delta_ticks: i64,
    min_pitch: u8,
    max_pitch: u8,
) -> Vec<(NoteId, u8, Tick)> {
    let pitches = || origins.iter().map(|o| i32::from(o.1));
    let down = (i32::from(min_pitch) - pitches().min().unwrap_or(0)).min(0);
    let up = (i32::from(max_pitch) - pitches().max().unwrap_or(0)).max(0);
    let delta_pitch = delta_pitch.clamp(down, up);
    let delta_ticks = delta_ticks.max(-origins.iter().map(|o| o.2.0).min().unwrap_or(0));
    origins.iter().map(|&(id, p, s)| (id, (i32::from(p) + delta_pitch) as u8, Tick(s.0 + delta_ticks))).collect()
}

/// Return IDs of all visible notes intersecting a screen-space marquee rectangle.
pub(crate) fn notes_in_rect(
    notes: &[MidiNote],
    rect: Rectangle,
    scroll_x_beats: f32,
    px_per_beat: f32,
    low_pitch: i32,
    high_pitch: i32,
    row_h: f32,
) -> Vec<NoteId> {
    notes
        .iter()
        .filter(|n| (n.pitch as i32) >= low_pitch && (n.pitch as i32) <= high_pitch)
        .filter(|n| {
            let x = KEYS_W + (n.start.as_beats_f64() as f32 - scroll_x_beats) * px_per_beat;
            let w = (n.length.as_beats_f64() as f32 * px_per_beat).max(6.0);
            let y = RULER_H + (high_pitch - n.pitch as i32) as f32 * row_h;
            rects_intersect(Rectangle::new(Point::new(x, y), Size::new(w, row_h)), rect)
        })
        .map(|n| n.id)
        .collect()
}

impl<'a> PianoRollCanvas<'a> {
    fn grid_height(&self, bounds: Rectangle) -> f32 {
        (bounds.height - RULER_H - VEL_LANE_H - PB_LANE_H - SCROLLBAR_H).max(80.0)
    }

    fn row_count(&self) -> i32 {
        (self.high_pitch - self.low_pitch + 1).max(1)
    }

    fn row_h(&self, bounds: Rectangle) -> f32 {
        self.grid_height(bounds) / self.row_count() as f32
    }

    fn tick_to_x(&self, t: Tick) -> f32 {
        KEYS_W + (t.as_beats_f64() as f32 - self.scroll_x_beats) * self.px_per_beat
    }

    fn x_to_tick(&self, x: f32) -> Tick {
        let beats = ((x - KEYS_W) / self.px_per_beat + self.scroll_x_beats).max(0.0);
        // The grid belongs to the song: a clip may begin between two lines.
        let origin = self.origin_beats();
        let snapped = ((f64::from(beats) + origin) * 4.0).round() / 4.0 - origin;
        Tick::from_beats_f64(if snapped < 0.0 { snapped + 0.25 } else { snapped })
    }

    /// Song position of the clip's tick 0, in quarter notes.
    fn origin_beats(&self) -> f64 {
        match self.clip {
            Clip::Midi { start, content_offset_ticks, .. } => {
                (start.0 - content_offset_ticks.0.max(0)) as f64 / TICKS_PER_QUARTER as f64
            }
            Clip::Audio { .. } => 0.0,
        }
    }

    fn max_scroll_beats(&self, clip_len: Tick, bounds: Rectangle) -> f32 {
        let vis = ((bounds.width - KEYS_W).max(80.0)) / self.px_per_beat.max(1.0);
        let span = clip_len.as_beats_f64() as f32 + 4.0;
        (span - vis).max(0.0)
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
        let Clip::Midi { id: clip_id, start: clip_start, length: clip_len, content_offset_ticks, notes, pitch_bend, .. } = self.clip else {
            return None;
        };
        let span_end = Tick(content_offset_ticks.0 + clip_len.0);
        let gh = self.grid_height(bounds);
        let vel_top = RULER_H + gh;
        let pb_top = vel_top + VEL_LANE_H;
        let sb_top = pb_top + PB_LANE_H;

        match event {
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                if let Some(pos) = cursor.position_in(bounds) {
                    let (dx_raw, dy_raw) = match delta {
                        mouse::ScrollDelta::Lines { x, y } => (-*x * 2.0, *y),
                        mouse::ScrollDelta::Pixels { x, y } => (-*x / 40.0, *y / 24.0),
                    };
                    if self.modifiers.control() && dy_raw.abs() > 0.01 {
                        let factor = if dy_raw > 0.0 { 1.18 } else { 1.0 / 1.18 };
                        return Some(Action::publish(PianoRollMsg::ZoomX(factor)).and_capture());
                    }
                    if self.modifiers.alt() && self.drum_pads.is_none() && dy_raw.abs() > 0.01 {
                        let step = if dy_raw > 0.0 { -4 } else { 4 };
                        return Some(Action::publish(PianoRollMsg::ZoomRows(step)).and_capture());
                    }
                    let max_sx = self.max_scroll_beats(span_end, bounds);
                    if dx_raw.abs() > 0.01 {
                        let next = (self.scroll_x_beats + dx_raw).clamp(0.0, max_sx);
                        return Some(Action::publish(PianoRollMsg::ScrollX(next)).and_capture());
                    }
                    if (self.modifiers.shift() || self.drum_pads.is_some()) && dy_raw.abs() > 0.01 {
                        let next = (self.scroll_x_beats - dy_raw * 2.0).clamp(0.0, max_sx);
                        return Some(Action::publish(PianoRollMsg::ScrollX(next)).and_capture());
                    }
                    if pos.y >= RULER_H && pos.y < vel_top && self.drum_pads.is_none() {
                        let dy = match delta {
                            mouse::ScrollDelta::Lines { y, .. } => (*y * 2.0).round() as i32,
                            mouse::ScrollDelta::Pixels { y, .. } => (*y / 18.0).round() as i32,
                        };
                        if dy != 0 {
                            return Some(Action::publish(PianoRollMsg::ScrollPitch(dy)).and_capture());
                        }
                    }
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                let pos = cursor.position_in(bounds)?;
                if pos.y >= pb_top && pos.y < sb_top && pos.x >= KEYS_W && !pitch_bend.is_empty() {
                    let msg = PianoRollMsg::ClearPitchBend { track: self.track_id, clip: *clip_id };
                    return Some(Action::publish(msg).and_capture());
                }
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
                if pos.x < KEYS_W {
                    return None;
                }
                // Mini-ruler scrubbing moves the arrangement playhead straight from the Piano Roll
                if pos.y < RULER_H {
                    state.mode = DragMode::ScrubRuler;
                    let rel = self.x_to_tick(pos.x);
                    return Some(
                        Action::publish(PianoRollMsg::Seek(Tick((clip_start.0 + rel.0 - content_offset_ticks.0).max(0))))
                            .and_capture(),
                    );
                }
                // Horizontal scrollbar beneath Pitch Bend lane
                if pos.y >= sb_top {
                    state.mode = DragMode::ScrollBarX;
                    let track_w = (bounds.width - KEYS_W).max(1.0);
                    let frac = ((pos.x - KEYS_W) / track_w).clamp(0.0, 1.0);
                    let max_sx = self.max_scroll_beats(span_end, bounds);
                    let next = (frac * max_sx).clamp(0.0, max_sx);
                    return Some(Action::publish(PianoRollMsg::ScrollX(next)).and_capture());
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
                // Shift + LMB drag: marquee select box (Shift-click on a note toggles it in selection)
                if self.modifiers.shift() {
                    if let Some((n, _)) = self.hit_note(pos, bounds, notes) {
                        return Some(Action::publish(PianoRollMsg::ToggleSelectNote(n.id)).and_capture());
                    }
                    state.mode = DragMode::MarqueeSelect { start: pos, current: pos };
                    return Some(Action::capture());
                }
                // Alt + LMB drag: quick mute sweep box
                if self.modifiers.alt() {
                    state.mode = DragMode::MarqueeMute { start: pos, current: pos };
                    return Some(Action::capture());
                }
                if let Some((n, is_edge)) = self.hit_note(pos, bounds, notes) {
                    if is_edge {
                        state.mode = DragMode::Resize {
                            note: n.id,
                            start_tick: n.start.0,
                        };
                        return Some(Action::publish(PianoRollMsg::SelectNote(Some(n.id))).and_capture());
                    } else if self.selected_notes.contains(&n.id) && self.selected_notes.len() > 1 {
                        let origins: Vec<(NoteId, u8, Tick)> = notes
                            .iter()
                            .filter(|m| self.selected_notes.contains(&m.id))
                            .map(|m| (m.id, m.pitch, m.start))
                            .collect();
                        state.mode = DragMode::MoveGroup {
                            anchor_tick: self.x_to_tick(pos.x).0,
                            anchor_pitch: self.y_to_pitch(pos.y, bounds) as i32,
                            origins,
                        };
                        return Some(Action::capture());
                    } else {
                        let cur_tick = self.x_to_tick(pos.x).0;
                        state.mode = DragMode::Move {
                            note: n.id,
                            offset_ticks: cur_tick - n.start.0,
                        };
                        return Some(Action::publish(PianoRollMsg::SelectNote(Some(n.id))).and_capture());
                    }
                } else {
                    let pitch = self.y_to_pitch(pos.y, bounds);
                    let start = Tick(self.x_to_tick(pos.x).0.min(span_end.0.saturating_sub(240)));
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
                let pos = cursor.position_from(bounds.position())?;
                match &mut state.mode {
                    DragMode::None => {}
                    DragMode::ScrubRuler => {
                        let rel = self.x_to_tick(pos.x.max(KEYS_W));
                        return Some(Action::publish(PianoRollMsg::Seek(Tick(
                            (clip_start.0 + rel.0 - content_offset_ticks.0).max(0),
                        ))));
                    }
                    DragMode::ScrollBarX => {
                        let track_w = (bounds.width - KEYS_W).max(1.0);
                        let frac = ((pos.x - KEYS_W) / track_w).clamp(0.0, 1.0);
                        let max_sx = self.max_scroll_beats(span_end, bounds);
                        return Some(Action::publish(PianoRollMsg::ScrollX((frac * max_sx).clamp(0.0, max_sx))));
                    }
                    DragMode::MarqueeSelect { current, .. } | DragMode::MarqueeMute { current, .. } => {
                        *current = Point::new(
                            pos.x.clamp(KEYS_W, bounds.width),
                            pos.y.clamp(RULER_H, vel_top),
                        );
                        return Some(Action::request_redraw());
                    }
                    DragMode::Move { note, offset_ticks } => {
                        let new_start = Tick((self.x_to_tick(pos.x.max(KEYS_W)).0 - *offset_ticks).max(0));
                        let new_pitch = self.y_to_pitch(pos.y.clamp(RULER_H, vel_top - 1.0), bounds);
                        return Some(Action::publish(PianoRollMsg::MoveNote {
                            track: self.track_id,
                            clip: *clip_id,
                            note: *note,
                            pitch: new_pitch,
                            start: new_start,
                        }));
                    }
                    DragMode::MoveGroup { anchor_tick, anchor_pitch, origins } => {
                        let cur_tick = self.x_to_tick(pos.x.max(KEYS_W)).0;
                        let cur_pitch = self.y_to_pitch(pos.y.clamp(RULER_H, vel_top - 1.0), bounds) as i32;
                        let moves = compute_group_moves(
                            origins,
                            cur_pitch - *anchor_pitch,
                            cur_tick - *anchor_tick,
                            0,
                            127,
                        );
                        return Some(Action::publish(PianoRollMsg::MoveNotes {
                            track: self.track_id,
                            clip: *clip_id,
                            moves,
                        }));
                    }
                    DragMode::Resize { note, start_tick } => {
                        let end = self.x_to_tick(pos.x.max(KEYS_W)).0;
                        let new_len = Tick((end - *start_tick).max(240));
                        return Some(Action::publish(PianoRollMsg::ResizeNote {
                            track: self.track_id,
                            clip: *clip_id,
                            note: *note,
                            length: new_len,
                        }));
                    }
                    DragMode::Velocity => {
                        let t = self.x_to_tick(pos.x.max(KEYS_W));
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
                        let rel = self.x_to_tick(pos.x.max(KEYS_W));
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
                match std::mem::take(&mut state.mode) {
                    DragMode::None => {}
                    DragMode::ScrubRuler | DragMode::ScrollBarX => return Some(Action::capture()),
                    DragMode::MarqueeSelect { start, current } => {
                        let rect = normalize_rect(start, current);
                        let ids = notes_in_rect(
                            notes,
                            rect,
                            self.scroll_x_beats,
                            self.px_per_beat,
                            self.low_pitch,
                            self.high_pitch,
                            self.row_h(bounds),
                        );
                        return Some(Action::publish(PianoRollMsg::SetSelectedNotes(ids)).and_capture());
                    }
                    DragMode::MarqueeMute { start, current } => {
                        let rect = normalize_rect(start, current);
                        let ids = notes_in_rect(
                            notes,
                            rect,
                            self.scroll_x_beats,
                            self.px_per_beat,
                            self.low_pitch,
                            self.high_pitch,
                            self.row_h(bounds),
                        );
                        if !ids.is_empty() {
                            return Some(
                                Action::publish(PianoRollMsg::MuteNotesSmart {
                                    track: self.track_id,
                                    clip: *clip_id,
                                    notes: ids,
                                })
                                .and_capture(),
                            );
                        }
                        return Some(Action::capture());
                    }
                    DragMode::Move { .. }
                    | DragMode::MoveGroup { .. }
                    | DragMode::Resize { .. }
                    | DragMode::Velocity
                    | DragMode::PitchBend => {
                        return Some(Action::publish(PianoRollMsg::EndEdit).and_capture());
                    }
                }
            }
            _ => {}
        }
        None
    }

    fn mouse_interaction(
        &self,
        state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        match state.mode {
            DragMode::Resize { .. } => return mouse::Interaction::ResizingHorizontally,
            DragMode::MarqueeSelect { .. } | DragMode::MarqueeMute { .. } => return mouse::Interaction::Crosshair,
            DragMode::Move { .. } | DragMode::MoveGroup { .. } => return mouse::Interaction::Grabbing,
            DragMode::ScrubRuler => return mouse::Interaction::Pointer,
            _ => {}
        }
        if let Some(pos) = cursor.position_in(bounds)
            && pos.x >= KEYS_W
        {
            if pos.y < RULER_H {
                return mouse::Interaction::Pointer;
            }
            if self.modifiers.shift() || self.modifiers.alt() {
                return mouse::Interaction::Crosshair;
            }
            if let Clip::Midi { notes, .. } = self.clip
                && let Some((_, is_edge)) = self.hit_note(pos, bounds, notes)
            {
                return if is_edge {
                    mouse::Interaction::ResizingHorizontally
                } else {
                    mouse::Interaction::Grab
                };
            }
        }
        mouse::Interaction::default()
    }

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), theme::bg_well());

        let Clip::Midi { start: clip_start, length: clip_len, content_offset_ticks, notes, pitch_bend, .. } = self.clip else {
            return vec![frame.into_geometry()];
        };
        let trim_lo = content_offset_ticks.0.max(0);
        let trim_hi = trim_lo + clip_len.0.max(0);
        let span_end = Tick(trim_hi);
        let gh = self.grid_height(bounds);
        let rh = self.row_h(bounds);
        let vel_top = RULER_H + gh;
        let pb_top = vel_top + VEL_LANE_H;
        let sb_top = pb_top + PB_LANE_H;
        let bpb = self.qbeats_per_bar();
        let isolating = self.isolate_notes && !self.selected_notes.is_empty();

        // Top mini ruler (clickable/draggable to scrub playhead)
        frame.fill_rectangle(Point::ORIGIN, Size::new(bounds.width, RULER_H), theme::bg_panel_alt());
        frame.stroke(
            &Path::line(Point::new(0.0, RULER_H), Point::new(bounds.width, RULER_H)),
            Stroke::default().with_color(theme::border_dark()).with_width(1.0),
        );
        frame.fill_text(Text {
            content: if self.drum_pads.is_some() { "Drums".into() } else { "Pitch".into() },
            position: Point::new(8.0, 4.0),
            color: theme::text_muted(),
            size: 11.0.into(),
            font: theme::FONT,
            ..Text::default()
        });

        // Low rows have no room for every name: drums that are played come first.
        let mut named: Vec<i32> = Vec::new();
        if self.drum_pads.is_some() {
            let played = |p: i32| notes.iter().any(|n| i32::from(n.pitch) == p);
            let rows = self.low_pitch..=self.high_pitch;
            for p in rows.clone().filter(|p| played(*p)).chain(rows.filter(|p| !played(*p))) {
                if named.iter().all(|q| (p - q).abs() as f32 * rh >= 11.5) {
                    named.push(p);
                }
            }
        }

        // Pitch rows + piano keys / drum pad labels
        for p in self.low_pitch..=self.high_pitch {
            let y = RULER_H + (self.high_pitch - p) as f32 * rh;
            let is_black = matches!(p % 12, 1 | 3 | 6 | 8 | 10);
            let is_active = self.active_pitches.contains(&(p as u8));
            let row_bg = if is_active {
                Color { a: 0.24, ..self.accent }
            } else if self.drum_pads.is_some() {
                if p % 2 == 0 {
                    theme::surface(0.118, 0.118, 0.128)
                } else {
                    theme::surface(0.100, 0.100, 0.110)
                }
            } else if is_black {
                theme::surface(0.090, 0.090, 0.098)
            } else {
                theme::surface(0.122, 0.122, 0.132)
            };
            frame.fill_rectangle(Point::new(KEYS_W, y), Size::new((bounds.width - KEYS_W).max(0.0), rh), row_bg);
            frame.stroke(
                &Path::line(Point::new(KEYS_W, y + rh), Point::new(bounds.width, y + rh)),
                Stroke::default().with_color(Color::from_rgba(0.0, 0.0, 0.0, 0.35)).with_width(0.8),
            );

            if let Some(pads) = self.drum_pads {
                let target_idx = (p - self.low_pitch).clamp(0, 15) as u8;
                let lbl = pads
                    .iter()
                    .find(|pad| pad.index == target_idx)
                    .map(|pad| pad.name.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| Self::note_name(p as u8));
                frame.fill_rectangle(
                    Point::new(0.0, y),
                    Size::new(KEYS_W, rh),
                    if p % 2 == 0 { theme::surface(0.185, 0.185, 0.202) } else { theme::surface(0.160, 0.160, 0.175) },
                );
                frame.fill_rectangle(Point::new(0.0, y + 1.0), Size::new(3.0, (rh - 2.0).max(1.0)), self.accent);
                if named.contains(&p) {
                    frame.fill_text(Text {
                        content: crate::timeline::truncate_canvas_text(&lbl, KEYS_W - 9.0, 11.0),
                        position: Point::new(7.0, y + rh * 0.5),
                        color: theme::text_primary(),
                        size: 11.0.into(),
                        font: theme::FONT,
                        align_y: iced::alignment::Vertical::Center,
                        ..Text::default()
                    });
                }
            } else {
                frame.fill_rectangle(
                    Point::new(0.0, y),
                    Size::new(KEYS_W, rh),
                    if is_active {
                        self.accent
                    } else if is_black {
                        theme::surface(0.135, 0.135, 0.148)
                    } else {
                        Color::from_rgb(0.82, 0.82, 0.85)
                    },
                );
                if p % 12 == 0 && y + 10.0 <= vel_top {
                    let ly = (y + (rh * 0.5 - 5.0).max(0.0)).min((vel_top - 10.5).max(RULER_H));
                    frame.fill_text(Text {
                        content: Self::note_name(p as u8),
                        position: Point::new(6.0, ly),
                        color: theme::surface(0.10, 0.10, 0.12),
                        size: 11.0.into(),
                        font: theme::FONT,
                        ..Text::default()
                    });
                }
            }
            frame.stroke(
                &Path::line(Point::new(0.0, y + rh), Point::new(KEYS_W, y + rh)),
                Stroke::default().with_color(theme::border_dark()).with_width(0.8),
            );
        }

        frame.stroke(
            &Path::line(Point::new(KEYS_W, 0.0), Point::new(KEYS_W, bounds.height)),
            Stroke::default().with_color(theme::border_dark()).with_width(1.2),
        );

        // Bar & beat gridlines (scrolled horizontally, clipped cleanly at KEYS_W)
        let origin = self.origin_beats();
        let first_beat = (f64::from(self.scroll_x_beats) + origin).floor() as i32;
        let vis_beats = ((bounds.width - KEYS_W).max(0.0) / self.px_per_beat).ceil() as i32 + 2;
        let last_beat = first_beat + vis_beats;
        for b in first_beat..=last_beat {
            let in_clip = f64::from(b) - origin;
            if in_clip < 0.0 {
                continue;
            }
            let x = KEYS_W + (in_clip as f32 - self.scroll_x_beats) * self.px_per_beat;
            if x < KEYS_W - 0.5 {
                continue;
            }
            if x > bounds.width {
                break;
            }
            let is_bar = b.rem_euclid(bpb) == 0;
            frame.stroke(
                &Path::line(Point::new(x, RULER_H), Point::new(x, sb_top)),
                Stroke::default()
                    .with_color(if is_bar {
                        theme::surface(0.275, 0.275, 0.300)
                    } else {
                        theme::surface(0.165, 0.165, 0.180)
                    })
                    .with_width(1.0),
            );
            if is_bar {
                let bar_num = b.div_euclid(bpb) + 1;
                frame.fill_text(Text {
                    content: format!("{bar_num}"),
                    position: Point::new(x + 4.0, 4.0),
                    color: theme::text_secondary(),
                    size: 11.5.into(),
                    font: theme::FONT,
                    ..Text::default()
                });
            }
        }

        // Non-destructive trim window shading (left & right hidden regions stay visible & dimmed)
        if trim_lo > 0 {
            let left_trim_x = self.tick_to_x(Tick(trim_lo)).clamp(KEYS_W, bounds.width);
            if left_trim_x > KEYS_W {
                frame.fill_rectangle(
                    Point::new(KEYS_W, RULER_H),
                    Size::new(left_trim_x - KEYS_W, sb_top - RULER_H),
                    Color::from_rgba(0.0, 0.0, 0.0, 0.36),
                );
            }
            frame.stroke(
                &Path::line(Point::new(left_trim_x, RULER_H), Point::new(left_trim_x, sb_top)),
                Stroke::default()
                    .with_color(Color::from_rgba(0.95, 0.96, 1.0, 0.45))
                    .with_width(1.2),
            );
        }
        let clip_end_x = self.tick_to_x(span_end).max(KEYS_W);
        if clip_end_x < bounds.width {
            frame.fill_rectangle(
                Point::new(clip_end_x, RULER_H),
                Size::new(bounds.width - clip_end_x, sb_top - RULER_H),
                Color::from_rgba(0.0, 0.0, 0.0, 0.36),
            );
            frame.stroke(
                &Path::line(Point::new(clip_end_x, RULER_H), Point::new(clip_end_x, sb_top)),
                Stroke::default()
                    .with_color(Color::from_rgba(0.95, 0.96, 1.0, 0.45))
                    .with_width(1.2),
            );
        }

        // Notes (track-colored rounded pills modulated by velocity, dimmed if muted, non-isolated, or trimmed out)
        for n in notes {
            if (n.pitch as i32) < self.low_pitch || (n.pitch as i32) > self.high_pitch {
                continue;
            }
            let x = self.tick_to_x(n.start);
            let w = (n.length.as_beats_f64() as f32 * self.px_per_beat).max(6.0);
            if x + w < KEYS_W || x > bounds.width {
                continue;
            }
            let cx = x.max(KEYS_W);
            let cw = (x + w - cx).max(1.0);
            let y = self.pitch_to_y(n.pitch, bounds);
            let sel = self.selected_notes.contains(&n.id);
            let silenced_by_iso = isolating && !sel;
            let trimmed_out = n.start.0 + n.length.0 <= trim_lo || n.start.0 >= trim_hi;
            let col = if n.muted || silenced_by_iso || trimmed_out {
                Color::from_rgba(
                    0.42,
                    0.42,
                    0.46,
                    if trimmed_out { 0.32 } else if n.muted { 0.42 } else { 0.28 },
                )
            } else {
                let vf = 0.48 + 0.52 * (n.velocity as f32 / 127.0);
                Color::from_rgb(
                    (self.accent.r * vf + 0.08).min(1.0),
                    (self.accent.g * vf + 0.08).min(1.0),
                    (self.accent.b * vf + 0.08).min(1.0),
                )
            };
            let pill = note_rounded(cx, y + 0.8, cw, (rh - 1.6).max(2.5), 2.5);
            frame.fill(&pill, col);
            frame.stroke(
                &pill,
                Stroke::default()
                    .with_color(if sel {
                        if self.isolate_notes { theme::accent_yellow() } else { Color::WHITE }
                    } else {
                        Color::from_rgba(0.0, 0.0, 0.0, 0.55)
                    })
                    .with_width(if sel { 1.8 } else { 0.9 }),
            );
        }

        // Velocity lollipop lane
        frame.fill_rectangle(Point::new(0.0, vel_top), Size::new(bounds.width, VEL_LANE_H), theme::bg_panel());
        frame.stroke(
            &Path::line(Point::new(0.0, vel_top), Point::new(bounds.width, vel_top)),
            Stroke::default().with_color(theme::border_dark()).with_width(1.2),
        );
        frame.fill_text(Text {
            content: "Velocity".into(),
            position: Point::new(8.0, vel_top + 6.0),
            color: theme::text_muted(),
            size: 11.0.into(),
            font: theme::FONT,
            ..Text::default()
        });
        for n in notes {
            let x = self.tick_to_x(n.start) + 2.5;
            if x < KEYS_W || x > bounds.width {
                continue;
            }
            let frac = n.velocity as f32 / 127.0;
            let bar_h = frac * (VEL_LANE_H - 10.0);
            let top_y = vel_top + VEL_LANE_H - bar_h - 3.0;
            let vc = if n.muted || (isolating && !self.selected_notes.contains(&n.id)) {
                theme::text_muted()
            } else if frac > 0.82 {
                theme::accent_red()
            } else if frac > 0.55 {
                theme::accent_amber()
            } else {
                theme::accent_green()
            };
            frame.stroke(
                &Path::line(Point::new(x, vel_top + VEL_LANE_H - 2.0), Point::new(x, top_y)),
                Stroke::default().with_color(vc).with_width(2.0),
            );
            frame.fill(&Path::circle(Point::new(x, top_y), 3.0), vc);
        }

        // Pitch-bend lane
        frame.fill_rectangle(Point::new(0.0, pb_top), Size::new(bounds.width, PB_LANE_H), theme::bg_well());
        frame.stroke(
            &Path::line(Point::new(0.0, pb_top), Point::new(bounds.width, pb_top)),
            Stroke::default().with_color(theme::border_dark()).with_width(1.0),
        );
        let center_y = pb_top + PB_LANE_H * 0.5;
        frame.stroke(
            &Path::line(Point::new(KEYS_W, center_y), Point::new(bounds.width, center_y)),
            Stroke::default().with_color(theme::border_subtle()).with_width(1.0),
        );
        frame.fill_text(Text {
            content: "Pitch Bend".into(),
            position: Point::new(8.0, pb_top + 6.0),
            color: theme::text_muted(),
            size: 11.0.into(),
            font: theme::FONT,
            ..Text::default()
        });
        if !pitch_bend.is_empty() {
            let mut pts = pitch_bend.clone();
            pts.sort_by_key(|p| p.0);
            let mut prev = Point::new(KEYS_W, center_y);
            // Each position holds until the next one, which is how it sounds.
            let curve = Path::new(|path| {
                let mut started = false;
                for (rt, val) in pts {
                    let to = Point::new(self.tick_to_x(rt), center_y - (val as f32 / 8192.0) * (PB_LANE_H * 0.42));
                    if to.x <= KEYS_W {
                        prev.y = to.y;
                        continue;
                    }
                    if !std::mem::replace(&mut started, true) {
                        path.move_to(prev);
                    }
                    let x = to.x.min(bounds.width);
                    path.line_to(Point::new(x, prev.y));
                    prev = Point::new(x, to.y);
                    if to.x > bounds.width {
                        break;
                    }
                    path.line_to(prev);
                }
                if !started {
                    path.move_to(prev);
                }
                path.line_to(Point::new(bounds.width, prev.y));
            });
            frame.stroke(&curve, Stroke::default().with_color(theme::accent_yellow()).with_width(2.0));
        }

        // Active marquee overlay (Shift = blue select box, Alt = amber quick-mute sweep)
        match state.mode {
            DragMode::MarqueeSelect { start, current } => {
                let r = normalize_rect(start, current);
                frame.fill_rectangle(
                    r.position(),
                    r.size(),
                    Color { a: 0.16, ..theme::accent_blue() },
                );
                frame.stroke(
                    &Path::rectangle(r.position(), r.size()),
                    Stroke::default().with_color(theme::accent_blue()).with_width(1.4),
                );
            }
            DragMode::MarqueeMute { start, current } => {
                let r = normalize_rect(start, current);
                frame.fill_rectangle(
                    r.position(),
                    r.size(),
                    Color { a: 0.18, ..theme::accent_amber() },
                );
                frame.stroke(
                    &Path::rectangle(r.position(), r.size()),
                    Stroke::default().with_color(theme::accent_amber()).with_width(1.6),
                );
            }
            _ => {}
        }

        // Horizontal scrollbar beneath Pitch Bend lane
        frame.fill_rectangle(Point::new(0.0, sb_top), Size::new(bounds.width, SCROLLBAR_H), theme::bg_panel_alt());
        frame.stroke(
            &Path::line(Point::new(0.0, sb_top), Point::new(bounds.width, sb_top)),
            Stroke::default().with_color(theme::border_dark()).with_width(1.0),
        );
        let sb_track_w = (bounds.width - KEYS_W).max(1.0);
        let vis_f = (sb_track_w / self.px_per_beat.max(1.0)).max(0.5);
        let total_f = (span_end.as_beats_f64() as f32 + 4.0).max(vis_f);
        let thumb_w = (sb_track_w * (vis_f / total_f)).clamp(32.0, sb_track_w);
        let max_sx = (total_f - vis_f).max(0.0);
        let scroll_frac = if max_sx > 0.001 {
            (self.scroll_x_beats / max_sx).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let thumb_x = KEYS_W + scroll_frac * (sb_track_w - thumb_w);
        frame.fill(
            &note_rounded(thumb_x, sb_top + 2.5, thumb_w, SCROLLBAR_H - 5.0, 3.0),
            Color::from_rgba(0.75, 0.78, 0.85, if max_sx > 0.001 { 0.45 } else { 0.18 }),
        );
        frame.fill_text(Text {
            content: "Scroll".into(),
            position: Point::new(8.0, sb_top + 1.0),
            color: theme::text_muted(),
            size: 10.5.into(),
            font: theme::FONT,
            ..Text::default()
        });

        // Live moveable Playhead inside Piano Roll
        let rel_ph = self.playhead_tick.0 - clip_start.0 + trim_lo;
        if rel_ph >= 0 {
            let ph_x = self.tick_to_x(Tick(rel_ph));
            if ph_x >= KEYS_W && ph_x <= bounds.width {
                let ph_col = if self.recording {
                    theme::accent_red()
                } else {
                    Color::from_rgb(0.92, 0.94, 0.96)
                };
                frame.stroke(
                    &Path::line(Point::new(ph_x, 12.0), Point::new(ph_x, sb_top)),
                    Stroke::default().with_color(ph_col).with_width(1.5),
                );
                let head = Path::new(|b| {
                    b.move_to(Point::new(ph_x - 5.5, 1.5));
                    b.line_to(Point::new(ph_x + 5.5, 1.5));
                    b.line_to(Point::new(ph_x + 5.5, 9.0));
                    b.line_to(Point::new(ph_x, 15.0));
                    b.line_to(Point::new(ph_x - 5.5, 9.0));
                    b.close();
                });
                frame.fill(&head, ph_col);
            }
        }

        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_in_rect_selects_only_intersecting_notes() {
        let notes = vec![
            MidiNote { id: NoteId(1), pitch: 60, start: Tick(0), length: Tick(960), velocity: 100, muted: false },
            MidiNote { id: NoteId(2), pitch: 64, start: Tick(960), length: Tick(960), velocity: 100, muted: false },
            MidiNote { id: NoteId(3), pitch: 72, start: Tick(0), length: Tick(960), velocity: 100, muted: false },
        ];
        // px_per_beat = 100, scroll_x_beats = 0, high = 72, low = 48, row_h = 10
        let rect = Rectangle::new(Point::new(KEYS_W + 20.0, RULER_H + 75.0), Size::new(150.0, 60.0));
        let hit = notes_in_rect(&notes, rect, 0.0, 100.0, 48, 72, 10.0);
        // Pitch 64 -> y = RULER_H + 80; Pitch 60 -> y = RULER_H + 120; Pitch 72 -> y = RULER_H (excluded)
        assert_eq!(hit, vec![NoteId(1), NoteId(2)]);
        // When scrolled forward by 1 beat, note 1 shifts off to the left of `rect` while note 2 lands right inside it
        let hit_scrolled = notes_in_rect(&notes, rect, 1.0, 100.0, 48, 72, 10.0);
        assert_eq!(hit_scrolled, vec![NoteId(2)]);
    }

    #[test]
    fn compute_group_moves_clamps_without_losing_spacing() {
        let origins = vec![(NoteId(1), 60, Tick(480)), (NoteId(2), 64, Tick(960))];
        let moved = compute_group_moves(&origins, 3, -600, 36, 84);
        assert_eq!(moved, vec![(NoteId(1), 63, Tick(0)), (NoteId(2), 67, Tick(480))]);
        let moved = compute_group_moves(&origins, 40, 0, 0, 90);
        assert_eq!(moved, vec![(NoteId(1), 86, Tick(480)), (NoteId(2), 90, Tick(960))]);
    }
}
