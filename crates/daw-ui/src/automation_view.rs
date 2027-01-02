//! Logic Pro-inspired automation lane editor canvas inside the bottom drawer.
//! Supports adding points, dragging points (coalesced undo), deleting points (right-click),
//! translucent curve fill, and choosing curve interpolation shapes (`Step`, `Linear`, `EaseIn`, `EaseOut`).

use crate::theme;
use daw_core::{AutomationCurve, AutomationLane, AutomationPoint, ClipId, ParamId, Tick, TrackId};
use iced::mouse;
use iced::widget::canvas::{self, Action, Event, Frame, Geometry, Path, Stroke, Text};
use iced::{Color, Point, Rectangle, Renderer, Theme};

const PAD_LEFT: f32 = 54.0;
const PAD_V: f32 = 16.0;

#[derive(Debug, Clone)]
pub enum AutomationMsg {
    AddOrMovePoint {
        track: TrackId,
        clip: Option<ClipId>,
        target: ParamId,
        tick: Tick,
        value: f32,
        index: Option<usize>,
    },
    DeletePoint {
        track: TrackId,
        clip: Option<ClipId>,
        target: ParamId,
        index: usize,
    },
    EndDrag,
}

#[derive(Default)]
pub struct AutomationState {
    dragging: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoPreset {
    FadeIn,
    FadeOut,
    Swell,
    Clear,
}

/// Build clean fade/swell automation points across `total_ticks`, keeping `TrackGain` capped at `target_val`.
pub fn build_fade_preset(
    preset: AutoPreset,
    min_val: f32,
    target_val: f32,
    total_ticks: i64,
    bar_ticks: i64,
) -> Vec<AutomationPoint> {
    let end = total_ticks.max(240);
    let fade = (bar_ticks * 4).max(960).min(end / 2);
    match preset {
        AutoPreset::FadeIn => vec![
            AutomationPoint { tick: Tick::ZERO, value: min_val, curve: AutomationCurve::EaseOut },
            AutomationPoint { tick: Tick(fade), value: target_val, curve: AutomationCurve::Linear },
        ],
        AutoPreset::FadeOut => vec![
            AutomationPoint { tick: Tick::ZERO, value: target_val, curve: AutomationCurve::Linear },
            AutomationPoint { tick: Tick(end - fade), value: target_val, curve: AutomationCurve::EaseIn },
            AutomationPoint { tick: Tick(end), value: min_val, curve: AutomationCurve::Linear },
        ],
        AutoPreset::Swell => vec![
            AutomationPoint { tick: Tick::ZERO, value: min_val, curve: AutomationCurve::EaseOut },
            AutomationPoint { tick: Tick(end / 2), value: target_val, curve: AutomationCurve::EaseIn },
            AutomationPoint { tick: Tick(end), value: min_val, curve: AutomationCurve::Linear },
        ],
        AutoPreset::Clear => Vec::new(),
    }
}

pub struct AutomationCanvas<'a> {
    pub track_id: TrackId,
    pub clip_id: Option<ClipId>,
    pub target: ParamId,
    pub lane: Option<&'a AutomationLane>,
    /// Optional dim reference curve (e.g. parent Track automation behind a Clip curve).
    pub ghost_lane: Option<&'a AutomationLane>,
    /// Optional flat reference value when parent track has no curve (e.g. track fader dB).
    pub ghost_flat_value: Option<f32>,
    /// Clip origin tick when editing clip-local automation (shifts ghost curve & playhead).
    pub clip_origin_tick: Tick,
    pub bpm: f64,
    pub unit_label: &'static str,
    pub min_val: f32,
    pub max_val: f32,
    pub total_beats: f32,
    pub px_per_beat: f32,
    pub playhead_tick: Tick,
    pub time_sig: (u8, u8),
    pub default_curve: AutomationCurve,
}

impl<'a> AutomationCanvas<'a> {
    fn tick_to_x(&self, t: Tick) -> f32 {
        PAD_LEFT + t.as_beats_f64() as f32 * self.px_per_beat
    }

    fn x_to_tick(&self, x: f32) -> Tick {
        let beats = ((x - PAD_LEFT) / self.px_per_beat).max(0.0);
        let snapped = (beats * 4.0).round() / 4.0;
        Tick::from_beats_f64(snapped as f64)
    }

    fn val_to_y(&self, v: f32, bounds: Rectangle) -> f32 {
        let span = (self.max_val - self.min_val).max(f32::EPSILON);
        let norm = ((v - self.min_val) / span).clamp(0.0, 1.0);
        let h = (bounds.height - PAD_V * 2.0).max(20.0);
        PAD_V + (1.0 - norm) * h
    }

    fn y_to_val(&self, y: f32, bounds: Rectangle) -> f32 {
        let h = (bounds.height - PAD_V * 2.0).max(20.0);
        let norm = (1.0 - ((y - PAD_V) / h)).clamp(0.0, 1.0);
        self.min_val + norm * (self.max_val - self.min_val)
    }

    fn hit_point(&self, pos: Point, bounds: Rectangle) -> Option<usize> {
        let lane = self.lane?;
        for (i, pt) in lane.points.iter().enumerate() {
            if pt.tick < Tick::ZERO {
                continue; // hidden by a left trim
            }
            let px = self.tick_to_x(pt.tick);
            let py = self.val_to_y(pt.value, bounds);
            if (pos.x - px).hypot(pos.y - py) <= 9.0 {
                return Some(i);
            }
        }
        None
    }

    fn qbeats_per_bar(&self) -> i32 {
        let num = self.time_sig.0.max(1) as f32;
        let den = self.time_sig.1.max(1) as f32;
        (num * 4.0 / den).round().max(1.0) as i32
    }
}

impl<'a> canvas::Program<AutomationMsg> for AutomationCanvas<'a> {
    type State = AutomationState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<AutomationMsg>> {
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                let pos = cursor.position_in(bounds)?;
                if let Some(idx) = self.hit_point(pos, bounds) {
                    return Some(
                        Action::publish(AutomationMsg::DeletePoint {
                            track: self.track_id,
                            clip: self.clip_id,
                            target: self.target.clone(),
                            index: idx,
                        })
                        .and_capture(),
                    );
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let pos = cursor.position_in(bounds)?;
                if pos.x < PAD_LEFT {
                    return None;
                }
                if let Some(idx) = self.hit_point(pos, bounds) {
                    state.dragging = Some(idx);
                    return Some(Action::capture());
                }
                let tick = self.x_to_tick(pos.x);
                let value = self.y_to_val(pos.y, bounds);
                return Some(
                    Action::publish(AutomationMsg::AddOrMovePoint {
                        track: self.track_id,
                        clip: self.clip_id,
                        target: self.target.clone(),
                        tick,
                        value,
                        index: None,
                    })
                    .and_capture(),
                );
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if let Some(idx) = state.dragging
                    && let Some(pos) = cursor.position_in(bounds)
                {
                    let tick = self.x_to_tick(pos.x);
                    let value = self.y_to_val(pos.y, bounds);
                    return Some(Action::publish(AutomationMsg::AddOrMovePoint {
                        track: self.track_id,
                        clip: self.clip_id,
                        target: self.target.clone(),
                        tick,
                        value,
                        index: Some(idx),
                    }));
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if state.dragging.take().is_some() {
                    return Some(Action::publish(AutomationMsg::EndDrag).and_capture());
                }
            }
            _ => {}
        }
        None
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
        let bottom_y = bounds.height - PAD_V;

        // Horizontal value axis guides
        for (frac, val) in [
            (0.0_f32, self.max_val),
            (0.5_f32, (self.min_val + self.max_val) * 0.5),
            (1.0_f32, self.min_val),
        ] {
            let y = PAD_V + frac * (bounds.height - PAD_V * 2.0).max(20.0);
            frame.stroke(
                &Path::line(Point::new(PAD_LEFT, y), Point::new(bounds.width, y)),
                Stroke::default()
                    .with_color(theme::surface(0.185, 0.185, 0.205))
                    .with_width(1.0),
            );
            frame.fill_text(Text {
                content: format!("{val:.1}"),
                position: Point::new(6.0, y - 6.0),
                color: theme::text_muted(),
                size: 11.5.into(),
                font: theme::FONT,
                ..Text::default()
            });
        }

        // Subtle unity / center line (0 dB or 0.0 pan) when the range crosses zero
        if self.min_val < -0.01 && self.max_val > 0.01 {
            let y0 = self.val_to_y(0.0, bounds);
            frame.stroke(
                &Path::line(Point::new(PAD_LEFT, y0), Point::new(bounds.width, y0)),
                Stroke::default()
                    .with_color(Color::from_rgba(0.60, 0.72, 0.88, 0.28))
                    .with_width(1.0),
            );
            frame.fill_text(Text {
                content: "0.0".into(),
                position: Point::new(6.0, y0 - 6.0),
                color: Color::from_rgba(0.68, 0.78, 0.92, 0.7),
                size: 11.0.into(),
                font: theme::FONT,
                ..Text::default()
            });
        }

        // Bar & beat lines (skip crowded beat subdivisions when zoomed out to show a whole song)
        let bpb = self.qbeats_per_bar();
        let beats = self.total_beats.ceil() as i32;
        let show_beats = self.px_per_beat >= 14.0;
        let bar_step = if self.px_per_beat < 5.0 { 4 } else if self.px_per_beat < 10.0 { 2 } else { 1 };
        for b in 0..=beats {
            let x = PAD_LEFT + b as f32 * self.px_per_beat;
            if x > bounds.width {
                break;
            }
            let is_bar = b % bpb == 0;
            if !is_bar && !show_beats {
                continue;
            }
            frame.stroke(
                &Path::line(Point::new(x, 0.0), Point::new(x, bounds.height)),
                Stroke::default()
                    .with_color(if is_bar {
                        theme::surface(0.275, 0.275, 0.300)
                    } else {
                        theme::surface(0.155, 0.155, 0.170)
                    })
                    .with_width(1.0),
            );
            if is_bar && ((b / bpb) % bar_step == 0) {
                frame.fill_text(Text {
                    content: format!("{}", b / bpb + 1),
                    position: Point::new(x + 4.0, 2.0),
                    color: theme::text_muted(),
                    size: 11.0.into(),
                    font: theme::FONT,
                    ..Text::default()
                });
            }
        }

        frame.stroke(
            &Path::line(Point::new(PAD_LEFT, 0.0), Point::new(PAD_LEFT, bounds.height)),
            Stroke::default().with_color(theme::border_dark()).with_width(1.2),
        );

        // Optional parent Track reference line behind Clip automation (hidden during Raw Clip Preview)
        if let Some(gl) = self.ghost_lane
            && !gl.points.is_empty()
        {
            let ghost_color = Color::from_rgba(0.45, 0.72, 0.96, 0.55);
            let samples = 64usize;
            let total_t = (self.total_beats * 960.0).max(1.0);
            let mut prev: Option<Point> = None;
            for s in 0..=samples {
                let frac = s as f32 / samples as f32;
                let abs_tick = Tick(self.clip_origin_tick.0 + (frac * total_t).round() as i64);
                if let Some(v) = gl.evaluate(abs_tick) {
                    let x = PAD_LEFT + frac * self.total_beats * self.px_per_beat;
                    let y = self.val_to_y(v, bounds);
                    let p = Point::new(x, y);
                    if let Some(p0) = prev
                        && s % 2 == 1
                    {
                        frame.stroke(
                            &Path::line(p0, p),
                            Stroke::default().with_color(ghost_color).with_width(1.4),
                        );
                    }
                    prev = Some(p);
                }
            }
            frame.fill_text(Text {
                content: "Track".into(),
                position: Point::new(PAD_LEFT + 6.0, PAD_V + 2.0),
                color: Color::from_rgba(0.55, 0.78, 0.98, 0.72),
                size: 11.0.into(),
                font: theme::FONT,
                ..Text::default()
            });
        } else if let Some(fv) = self.ghost_flat_value {
            let y = self.val_to_y(fv, bounds);
            let ghost_color = Color::from_rgba(0.45, 0.72, 0.96, 0.38);
            let mut x = PAD_LEFT;
            while x < bounds.width {
                let x2 = (x + 8.0).min(bounds.width);
                frame.stroke(
                    &Path::line(Point::new(x, y), Point::new(x2, y)),
                    Stroke::default().with_color(ghost_color).with_width(1.2),
                );
                x += 14.0;
            }
        }

        // Curve with translucent yellow-amber fill underneath (Logic Pro automation style)
        if let Some(lane) = self.lane
            && !lane.points.is_empty()
        {
            let pts: &[AutomationPoint] = &lane.points;
            let mut curve_pts: Vec<Point> = Vec::with_capacity(pts.len() * 16 + 4);
            // Points hidden by a left trim sit before tick 0: start from the curve's value at the edge.
            let edge_val = lane.evaluate(Tick::ZERO).unwrap_or(pts[0].value);
            curve_pts.push(Point::new(PAD_LEFT, self.val_to_y(edge_val, bounds)));
            if pts[0].tick >= Tick::ZERO {
                curve_pts.push(Point::new(self.tick_to_x(pts[0].tick), self.val_to_y(pts[0].value, bounds)));
            }

            for i in 0..pts.len().saturating_sub(1) {
                let a = pts[i];
                let b = pts[i + 1];
                let ax = self.tick_to_x(a.tick);
                let bx = self.tick_to_x(b.tick);
                let steps = 16usize;
                for s in 1..=steps {
                    let t = s as f32 / steps as f32;
                    let shaped = match a.curve {
                        AutomationCurve::Step => if s == steps { 1.0 } else { 0.0 },
                        AutomationCurve::Linear => t,
                        AutomationCurve::EaseIn => t * t,
                        AutomationCurve::EaseOut => 1.0 - (1.0 - t) * (1.0 - t),
                    };
                    let px = ax + (bx - ax) * t;
                    if px < PAD_LEFT {
                        continue;
                    }
                    let py = self.val_to_y(a.value + (b.value - a.value) * shaped, bounds);
                    curve_pts.push(Point::new(px, py));
                }
            }
            let last = pts.last().unwrap();
            let last_y = self.val_to_y(last.value, bounds);
            curve_pts.push(Point::new(bounds.width, last_y));

            let fill = Path::new(|b| {
                b.move_to(Point::new(PAD_LEFT, bottom_y));
                for p in &curve_pts {
                    b.line_to(*p);
                }
                b.line_to(Point::new(bounds.width, bottom_y));
                b.close();
            });
            frame.fill(&fill, Color { a: 0.13, ..theme::accent_yellow() });

            let line = Path::new(|b| {
                b.move_to(curve_pts[0]);
                for p in &curve_pts[1..] {
                    b.line_to(*p);
                }
            });
            frame.stroke(&line, Stroke::default().with_color(theme::accent_yellow()).with_width(2.0));

            for pt in pts.iter().filter(|p| p.tick >= Tick::ZERO) {
                let px = self.tick_to_x(pt.tick);
                let py = self.val_to_y(pt.value, bounds);
                frame.fill(&Path::circle(Point::new(px, py), 5.0), theme::accent_yellow());
                frame.stroke(
                    &Path::circle(Point::new(px, py), 5.0),
                    Stroke::default().with_color(theme::border_dark()).with_width(1.2),
                );
                frame.fill(&Path::circle(Point::new(px, py), 1.8), Color::WHITE);
            }
        } else {
            let hint = if self.clip_id.is_some() {
                format!(
                    "Click to add clip points (curve: {:?} | right-click delete) — moves with this clip",
                    self.default_curve
                )
            } else {
                format!(
                    "Click anywhere to add fade nodes (curve: {:?} | right-click to delete) — or click Fade In / Fade Out / Swell above",
                    self.default_curve
                )
            };
            frame.fill_text(Text {
                content: hint,
                position: Point::new(PAD_LEFT + 14.0, bounds.height * 0.5 - 6.0),
                color: theme::text_muted(),
                size: 13.0.into(),
                font: theme::FONT,
                ..Text::default()
            });
        }

        // Live playhead line synced with the Timeline (shifted to clip-local time when editing a clip)
        let local_ph = if self.clip_id.is_some() {
            let rel = self.playhead_tick.0 - self.clip_origin_tick.0;
            let clip_len_ticks = (self.total_beats * 960.0).round() as i64;
            (rel >= 0 && rel <= clip_len_ticks).then_some(Tick(rel))
        } else {
            Some(self.playhead_tick)
        };
        if let Some(ph_t) = local_ph {
            let ph_x = self.tick_to_x(ph_t);
            if ph_x >= PAD_LEFT && ph_x <= bounds.width {
                frame.stroke(
                    &Path::line(Point::new(ph_x, 0.0), Point::new(ph_x, bounds.height)),
                    Stroke::default().with_color(Color::from_rgb(0.92, 0.94, 0.96)).with_width(1.4),
                );
            }
        }

        // Live hover / drag readout pill: `(seconds, value)` so edits feel exact
        if let Some(pos) = cursor.position_in(bounds)
            && pos.x >= PAD_LEFT
        {
            let t = self.x_to_tick(pos.x);
            let v = self.y_to_val(pos.y, bounds);
            let sec = t.as_beats_f64() * 60.0 / self.bpm.max(20.0);
            let unit = self.unit_label;
            let label = if state.dragging.is_some() {
                format!("Drag: {sec:.2}s  |  {v:+.1}{unit}")
            } else {
                format!("{sec:.2}s  |  {v:+.1}{unit}")
            };
            let rx = (bounds.width - 150.0).max(PAD_LEFT + 6.0);
            frame.fill_rectangle(
                Point::new(rx, 4.0),
                iced::Size::new(142.0, 17.0),
                Color::from_rgba(0.08, 0.09, 0.11, 0.85),
            );
            frame.fill_text(Text {
                content: label,
                position: Point::new(rx + 6.0, 6.0),
                color: if state.dragging.is_some() { theme::accent_yellow() } else { theme::text_primary() },
                size: 11.5.into(),
                font: theme::FONT,
                ..Text::default()
            });
        }

        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fade_presets_stay_within_song_and_respect_target_level() {
        let bar = 3840;
        let total = 52 * bar;
        let fin = build_fade_preset(AutoPreset::FadeIn, -48.0, -6.0, total, bar);
        assert_eq!(fin.len(), 2);
        assert_eq!(fin[0].tick, Tick::ZERO);
        assert_eq!(fin[0].value, -48.0);
        assert_eq!(fin[1].tick, Tick(4 * bar));
        assert_eq!(fin[1].value, -6.0);

        let fout = build_fade_preset(AutoPreset::FadeOut, -48.0, -6.0, total, bar);
        assert_eq!(fout.len(), 3);
        assert_eq!(fout[1].tick, Tick(48 * bar));
        assert_eq!(fout[2].tick, Tick(52 * bar));
        assert_eq!(fout[2].value, -48.0);

        let sw = build_fade_preset(AutoPreset::Swell, -48.0, -6.0, total, bar);
        assert_eq!(sw[1].tick, Tick(26 * bar));
        assert_eq!(sw[1].value, -6.0);
        // Short clips: fades stay inside the clip and never stack points on one tick.
        for p in [AutoPreset::FadeIn, AutoPreset::FadeOut, AutoPreset::Swell] {
            let pts = build_fade_preset(p, -48.0, 0.0, 480, 240);
            assert!(pts.windows(2).all(|w| w[0].tick < w[1].tick) && pts.last().unwrap().tick <= Tick(480));
        }
        assert!(build_fade_preset(AutoPreset::Clear, -48.0, -6.0, total, bar).is_empty());
    }
}
