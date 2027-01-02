//! Zoomed interactive Audio Waveform Editor shown in the bottom drawer when an Audio clip is selected.
//! Supports non-destructive left/right trim brackets, interior slip dragging, draggable Clip Gain line,
//! reversed waveform preview, fade wedges, and live synced playhead.

use crate::theme;
use crate::timeline::WaveformPeaks;
use daw_core::{ClipId, TrackId, db_to_linear};
use iced::mouse;
use iced::widget::canvas::{self, Action, Event, Frame, Geometry, Path, Stroke, Text};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme};

pub const GAIN_MIN_DB: f32 = -24.0;
pub const GAIN_MAX_DB: f32 = 12.0;

const PAD_H: f32 = 16.0;
const PAD_V: f32 = 22.0;

#[derive(Debug, Clone)]
pub enum WaveformMsg {
    TrimLeft { track: TrackId, clip: ClipId, source_offset: u64, source_length: u64 },
    TrimRight { track: TrackId, clip: ClipId, source_length: u64 },
    Slip { track: TrackId, clip: ClipId, source_offset: u64 },
    SetGainDb { track: TrackId, clip: ClipId, gain_db: f32 },
    EndDrag,
}

#[derive(Default, Clone, Copy)]
enum WaveDrag {
    #[default]
    None,
    LeftTrim,
    RightTrim,
    Slip { grab_x: f32, start_offset: u64 },
    GainLine,
}

#[derive(Default)]
pub struct WaveformState {
    drag: WaveDrag,
}

/// Map `gain_db` in `[GAIN_MIN_DB, GAIN_MAX_DB]` to vertical pixel `y` inside `[y_top, y_bot]`.
pub fn gain_db_to_y(gain_db: f32, y_top: f32, y_bot: f32) -> f32 {
    let norm = ((gain_db - GAIN_MIN_DB) / (GAIN_MAX_DB - GAIN_MIN_DB)).clamp(0.0, 1.0);
    y_bot - norm * (y_bot - y_top).max(1.0)
}

/// Inverse of `gain_db_to_y`, snapped cleanly to `0.5 dB` increments.
pub fn y_to_gain_db(y: f32, y_top: f32, y_bot: f32) -> f32 {
    let norm = ((y_bot - y) / (y_bot - y_top).max(1.0)).clamp(0.0, 1.0);
    let raw = GAIN_MIN_DB + norm * (GAIN_MAX_DB - GAIN_MIN_DB);
    (raw * 2.0).round() * 0.5
}

pub struct WaveformEditorCanvas<'a> {
    pub track_id: TrackId,
    pub clip_id: ClipId,
    pub peaks: Option<&'a WaveformPeaks>,
    pub total_frames: u64,
    pub source_offset: u64,
    pub source_length: u64,
    pub gain_db: f32,
    pub reversed: bool,
    pub fade_in_frac: f32,
    pub fade_out_frac: f32,
    pub playhead_frac: Option<f32>,
    pub sample_rate: u32,
    pub accent: Color,
    pub locked: bool,
}

impl<'a> WaveformEditorCanvas<'a> {
    /// Window start as drawn. Reversed clips show the whole file mirrored, like the timeline does, so
    /// the left bracket is always what is heard first.
    fn view_offset(&self) -> u64 {
        if self.reversed {
            self.total_frames.saturating_sub(self.source_offset + self.source_length)
        } else {
            self.source_offset
        }
    }

    fn trim_left_msg(&self, frame: u64) -> WaveformMsg {
        let min_len = 256u64.min(self.total_frames);
        let end = (self.view_offset() + self.source_length).min(self.total_frames);
        let new_off = frame.min(end.saturating_sub(min_len));
        let new_len = end.saturating_sub(new_off).max(min_len);
        self.trim_msg(new_off, new_len, !self.reversed)
    }

    fn trim_right_msg(&self, frame: u64) -> WaveformMsg {
        let min_len = 256u64.min(self.total_frames);
        let start = self.view_offset();
        let lo = start.saturating_add(min_len).min(self.total_frames);
        let new_len = frame.clamp(lo, self.total_frames).saturating_sub(start).max(1);
        self.trim_msg(start, new_len, self.reversed)
    }

    /// Translate a drawn window back to source frames; `moves_source_start` picks the edge that moved.
    fn trim_msg(&self, view_off: u64, source_length: u64, moves_source_start: bool) -> WaveformMsg {
        let (track, clip) = (self.track_id, self.clip_id);
        if moves_source_start {
            let source_offset = if self.reversed {
                self.total_frames.saturating_sub(view_off + source_length)
            } else {
                view_off
            };
            WaveformMsg::TrimLeft { track, clip, source_offset, source_length }
        } else {
            WaveformMsg::TrimRight { track, clip, source_length }
        }
    }

    fn region_rect(&self, bounds: Rectangle) -> (f32, f32, f32, f32) {
        let plot_w = (bounds.width - PAD_H * 2.0).max(20.0);
        let y_top = PAD_V;
        let y_bot = (bounds.height - PAD_V).max(y_top + 24.0);
        let total = self.total_frames.max(1) as f32;
        let off = self.view_offset();
        let rx0 = PAD_H + (off as f32 / total) * plot_w;
        let rx1 = PAD_H + ((off + self.source_length) as f32 / total) * plot_w;
        (rx0.clamp(PAD_H, PAD_H + plot_w), rx1.clamp(PAD_H, PAD_H + plot_w), y_top, y_bot)
    }

    fn x_to_frame(&self, x: f32, bounds: Rectangle) -> u64 {
        let plot_w = (bounds.width - PAD_H * 2.0).max(20.0);
        let frac = ((x - PAD_H) / plot_w).clamp(0.0, 1.0);
        (frac * self.total_frames as f32).round() as u64
    }

    fn hit_zone(&self, pos: Point, bounds: Rectangle) -> WaveDrag {
        let (rx0, rx1, y_top, y_bot) = self.region_rect(bounds);
        if (pos.x - rx0).abs() <= 7.0 && pos.y >= y_top && pos.y <= y_bot {
            return WaveDrag::LeftTrim;
        }
        if (pos.x - rx1).abs() <= 7.0 && pos.y >= y_top && pos.y <= y_bot {
            return WaveDrag::RightTrim;
        }
        let gy = gain_db_to_y(self.gain_db, y_top + 4.0, y_bot - 4.0);
        if pos.x > rx0 + 7.0 && pos.x < rx1 - 7.0 && (pos.y - gy).abs() <= 6.0 {
            return WaveDrag::GainLine;
        }
        if pos.x > rx0 + 7.0 && pos.x < rx1 - 7.0 && pos.y >= y_top && pos.y <= y_bot {
            return WaveDrag::Slip { grab_x: pos.x, start_offset: self.source_offset };
        }
        WaveDrag::None
    }
}

impl<'a> canvas::Program<WaveformMsg> for WaveformEditorCanvas<'a> {
    type State = WaveformState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<WaveformMsg>> {
        if self.locked || self.total_frames == 0 {
            return None;
        }
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let pos = cursor.position_in(bounds)?;
                let zone = self.hit_zone(pos, bounds);
                if !matches!(zone, WaveDrag::None) {
                    state.drag = zone;
                    return Some(Action::capture());
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if matches!(state.drag, WaveDrag::None) {
                    return None;
                }
                let pos = cursor.position_from(bounds.position())?;
                let (_rx0, _rx1, y_top, y_bot) = self.region_rect(bounds);
                match state.drag {
                    WaveDrag::LeftTrim => {
                        return Some(Action::publish(self.trim_left_msg(self.x_to_frame(pos.x, bounds))));
                    }
                    WaveDrag::RightTrim => {
                        return Some(Action::publish(self.trim_right_msg(self.x_to_frame(pos.x, bounds))));
                    }
                    WaveDrag::Slip { grab_x, start_offset } => {
                        let plot_w = (bounds.width - PAD_H * 2.0).max(20.0);
                        let dir = if self.reversed { -1.0 } else { 1.0 };
                        let delta_frames = (dir * (pos.x - grab_x) / plot_w * self.total_frames as f32).round() as i64;
                        let max_off = self.total_frames.saturating_sub(self.source_length) as i64;
                        let new_off = (start_offset as i64 + delta_frames).clamp(0, max_off) as u64;
                        return Some(Action::publish(WaveformMsg::Slip {
                            track: self.track_id,
                            clip: self.clip_id,
                            source_offset: new_off,
                        }));
                    }
                    WaveDrag::GainLine => {
                        let db = y_to_gain_db(pos.y, y_top + 4.0, y_bot - 4.0);
                        return Some(Action::publish(WaveformMsg::SetGainDb {
                            track: self.track_id,
                            clip: self.clip_id,
                            gain_db: db,
                        }));
                    }
                    WaveDrag::None => {}
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if !matches!(state.drag, WaveDrag::None) {
                    state.drag = WaveDrag::None;
                    return Some(Action::publish(WaveformMsg::EndDrag).and_capture());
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
        let active = match state.drag {
            WaveDrag::None => cursor.position_in(bounds).map(|p| self.hit_zone(p, bounds)).unwrap_or(WaveDrag::None),
            other => other,
        };
        match active {
            WaveDrag::LeftTrim | WaveDrag::RightTrim => mouse::Interaction::ResizingHorizontally,
            WaveDrag::GainLine => mouse::Interaction::ResizingVertically,
            WaveDrag::Slip { .. } => mouse::Interaction::Grab,
            WaveDrag::None => mouse::Interaction::default(),
        }
    }

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), theme::bg_well());
        let plot_w = (bounds.width - PAD_H * 2.0).max(20.0);
        let (rx0, rx1, y_top, y_bot) = self.region_rect(bounds);
        let h = (y_bot - y_top).max(24.0);
        let mid_y = y_top + h * 0.5;
        let amp_h = h * 0.44;
        let sr = self.sample_rate.max(1) as f32;

        // Active region highlight backdrop
        frame.fill_rectangle(
            Point::new(rx0, y_top),
            Size::new((rx1 - rx0).max(1.0), h),
            Color { a: 0.14, ..self.accent },
        );

        // Center zero-crossing axis
        frame.stroke(
            &Path::line(Point::new(PAD_H, mid_y), Point::new(PAD_H + plot_w, mid_y)),
            Stroke::default().with_color(Color::from_rgba(0.65, 0.70, 0.78, 0.22)).with_width(1.0),
        );

        // Full asset waveform (dimmed outside active trim window, bright + gain-scaled + reversed inside)
        if let Some(pk) = self.peaks
            && !pk.buckets.is_empty()
            && self.total_frames > 0
        {
            let gain_lin = db_to_linear(self.gain_db).clamp(0.0, 2.5);
            let cols = plot_w as usize;
            let active_start = self.view_offset();
            let active_end = active_start + self.source_length;
            for c in (0..cols).step_by(2) {
                let px = PAD_H + c as f32;
                let frac = (c as f32 / plot_w).clamp(0.0, 1.0);
                let raw_frame = frac * self.total_frames as f32;
                let in_active = raw_frame >= active_start as f32 && raw_frame <= active_end as f32;
                let sample_frame = if self.reversed { self.total_frames as f32 - raw_frame } else { raw_frame };
                let bi = (sample_frame as usize / pk.samples_per_bucket.max(1)).min(pk.buckets.len() - 1);
                let (mn, mx) = pk.buckets[bi];
                let scale = if in_active { gain_lin } else { 1.0 };
                let y1 = (mid_y - mx * scale * amp_h).clamp(y_top, y_bot);
                let y2 = (mid_y - mn * scale * amp_h).clamp(y_top, y_bot);
                let col = if in_active {
                    Color::from_rgba(0.94, 0.96, 1.0, 0.88)
                } else {
                    Color::from_rgba(0.55, 0.58, 0.65, 0.28)
                };
                frame.stroke(
                    &Path::line(Point::new(px, y1), Point::new(px, y2.max(y1 + 1.0))),
                    Stroke::default().with_color(col).with_width(1.3),
                );
            }
        }

        // Shade trimmed-out regions
        if rx0 > PAD_H {
            frame.fill_rectangle(
                Point::new(PAD_H, y_top),
                Size::new(rx0 - PAD_H, h),
                Color::from_rgba(0.03, 0.03, 0.04, 0.55),
            );
        }
        if rx1 < PAD_H + plot_w {
            frame.fill_rectangle(
                Point::new(rx1, y_top),
                Size::new(PAD_H + plot_w - rx1, h),
                Color::from_rgba(0.03, 0.03, 0.04, 0.55),
            );
        }

        // Subtle fade-in / fade-out overlays inside active region
        let rw = (rx1 - rx0).max(1.0);
        if self.fade_in_frac > 0.002 {
            let fx = rx0 + self.fade_in_frac.clamp(0.0, 1.0) * rw;
            let tri = Path::new(|b| {
                b.move_to(Point::new(rx0, y_top));
                b.line_to(Point::new(fx, y_top));
                b.line_to(Point::new(rx0, y_bot));
                b.close();
            });
            frame.fill(&tri, Color::from_rgba(0.02, 0.03, 0.05, 0.44));
        }
        if self.fade_out_frac > 0.002 {
            let fx = rx1 - self.fade_out_frac.clamp(0.0, 1.0) * rw;
            let tri = Path::new(|b| {
                b.move_to(Point::new(fx, y_top));
                b.line_to(Point::new(rx1, y_top));
                b.line_to(Point::new(rx1, y_bot));
                b.close();
            });
            frame.fill(&tri, Color::from_rgba(0.02, 0.03, 0.05, 0.44));
        }

        // Draggable left / right trim brackets
        for bx in [rx0, rx1] {
            frame.stroke(
                &Path::line(Point::new(bx, y_top), Point::new(bx, y_bot)),
                Stroke::default().with_color(self.accent).with_width(2.4),
            );
            frame.fill_rectangle(
                Point::new(bx - 3.5, mid_y - 16.0),
                Size::new(7.0, 32.0),
                self.accent,
            );
        }

        // Draggable horizontal amber Clip Gain line inside active window
        let gy = gain_db_to_y(self.gain_db, y_top + 4.0, y_bot - 4.0);
        frame.stroke(
            &Path::line(Point::new(rx0 + 2.0, gy), Point::new(rx1 - 2.0, gy)),
            Stroke::default().with_color(theme::accent_yellow()).with_width(1.9),
        );
        let gain_tag = format!("{:+.1} dB", self.gain_db);
        frame.fill_text(Text {
            content: gain_tag,
            position: Point::new((rx0 + 8.0).min((rx1 - 52.0).max(PAD_H + 4.0)), (gy - 14.0).max(y_top + 2.0)),
            color: theme::accent_yellow(),
            size: 11.5.into(),
            font: theme::FONT,
            ..Text::default()
        });

        // Live playhead inside active region
        if let Some(pf) = self.playhead_frac {
            let ph_x = rx0 + pf.clamp(0.0, 1.0) * rw;
            frame.stroke(
                &Path::line(Point::new(ph_x, y_top), Point::new(ph_x, y_bot)),
                Stroke::default().with_color(Color::from_rgb(0.95, 0.96, 0.98)).with_width(1.5),
            );
        }

        // Bottom time & hint strip
        let start_s = self.source_offset as f32 / sr;
        let len_s = self.source_length as f32 / sr;
        let total_s = self.total_frames as f32 / sr;
        let rev_txt = if self.reversed { "  [REVERSED]" } else { "" };
        let status = if !matches!(state.drag, WaveDrag::None) {
            format!("Window: {start_s:.2}s – {:.2}s ({len_s:.2}s of {total_s:.2}s)  |  Gain {:+.1} dB{rev_txt}", start_s + len_s, self.gain_db)
        } else if cursor.position_in(bounds).is_some() {
            format!("Drag edges to trim  •  Drag interior to slip  •  Drag yellow line for Gain  |  {len_s:.2}s / {total_s:.2}s{rev_txt}")
        } else {
            format!("{start_s:.2}s – {:.2}s ({len_s:.2}s of {total_s:.2}s){rev_txt}", start_s + len_s)
        };
        frame.fill_text(Text {
            content: status,
            position: Point::new(PAD_H, bounds.height - 15.0),
            color: theme::text_muted(),
            size: 11.5.into(),
            font: theme::FONT,
            ..Text::default()
        });

        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor(source_offset: u64, source_length: u64, reversed: bool) -> WaveformEditorCanvas<'static> {
        WaveformEditorCanvas {
            track_id: TrackId(1), clip_id: ClipId(2), peaks: None, total_frames: 10_000,
            source_offset, source_length, gain_db: 0.0, reversed, fade_in_frac: 0.0, fade_out_frac: 0.0,
            playhead_frac: None, sample_rate: 48_000, accent: Color::WHITE, locked: false,
        }
    }

    #[test]
    fn trims_cut_the_side_that_is_dragged() {
        // Forward: left bracket moves the source start, right bracket the length.
        assert!(matches!(editor(1_000, 4_000, false).trim_left_msg(2_000),
            WaveformMsg::TrimLeft { source_offset: 2_000, source_length: 3_000, .. }));
        assert!(matches!(editor(1_000, 4_000, false).trim_right_msg(4_000),
            WaveformMsg::TrimRight { source_length: 3_000, .. }));
        // Reversed: drawn window is 5000..9000 and the left bracket is the END of the source window.
        assert!(matches!(editor(1_000, 4_000, true).trim_left_msg(6_000),
            WaveformMsg::TrimRight { source_length: 3_000, .. }));
        assert!(matches!(editor(1_000, 4_000, true).trim_right_msg(8_000),
            WaveformMsg::TrimLeft { source_offset: 2_000, source_length: 3_000, .. }));
        // Window at the very end of the file, shorter than the minimum: must not panic.
        let _ = editor(9_900, 100, false).trim_right_msg(9_950);
    }

    #[test]
    fn gain_line_roundtrips_cleanly() {
        for db in [-24.0_f32, -12.0, -3.5, 0.0, 6.0, 12.0] {
            let y = gain_db_to_y(db, 20.0, 180.0);
            let back = y_to_gain_db(y, 20.0, 180.0);
            assert!((back - db).abs() <= 0.5, "expected {db}, got {back}");
        }
    }
}
