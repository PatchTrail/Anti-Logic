//! Logic Pro-inspired automation lane editor canvas inside the bottom drawer.
//! Supports adding points, dragging points (coalesced undo), deleting points (right-click),
//! translucent curve fill, and choosing curve interpolation shapes (`Step`, `Linear`, `EaseIn`, `EaseOut`).

use crate::theme;
use daw_core::{AutomationCurve, AutomationLane, AutomationPoint, ParamId, Tick, TrackId};
use iced::mouse;
use iced::widget::canvas::{self, Action, Event, Frame, Geometry, Path, Stroke, Text};
use iced::{Color, Point, Rectangle, Renderer, Theme};

const PAD_LEFT: f32 = 54.0;
const PAD_V: f32 = 16.0;

#[derive(Debug, Clone)]
pub enum AutomationMsg {
    AddOrMovePoint {
        track: TrackId,
        target: ParamId,
        tick: Tick,
        value: f32,
        index: Option<usize>,
    },
    DeletePoint {
        track: TrackId,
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
    let end = total_ticks.max(bar_ticks.max(960));
    let fade = (bar_ticks * 4).min(end / 2).max(960);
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
    pub target: ParamId,
    pub lane: Option<&'a AutomationLane>,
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
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), theme::BG_WELL);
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
                    .with_color(Color::from_rgb(0.185, 0.185, 0.205))
                    .with_width(1.0),
            );
            frame.fill_text(Text {
                content: format!("{val:.1}"),
                position: Point::new(6.0, y - 6.0),
                color: theme::TEXT_MUTED,
                size: 10.0.into(),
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
                        Color::from_rgb(0.275, 0.275, 0.300)
                    } else {
                        Color::from_rgb(0.155, 0.155, 0.170)
                    })
                    .with_width(1.0),
            );
            if is_bar && ((b / bpb) % bar_step == 0) {
                frame.fill_text(Text {
                    content: format!("{}", b / bpb + 1),
                    position: Point::new(x + 4.0, 2.0),
                    color: theme::TEXT_MUTED,
                    size: 9.5.into(),
                    ..Text::default()
                });
            }
        }

        frame.stroke(
            &Path::line(Point::new(PAD_LEFT, 0.0), Point::new(PAD_LEFT, bounds.height)),
            Stroke::default().with_color(theme::BORDER_DARK).with_width(1.2),
        );

        // Curve with translucent yellow-amber fill underneath (Logic Pro automation style)
        if let Some(lane) = self.lane
            && !lane.points.is_empty()
        {
            let pts: &[AutomationPoint] = &lane.points;
            let mut curve_pts: Vec<Point> = Vec::with_capacity(pts.len() * 16 + 4);
            let first_x = self.tick_to_x(pts[0].tick);
            let first_y = self.val_to_y(pts[0].value, bounds);
            curve_pts.push(Point::new(PAD_LEFT, first_y));
            curve_pts.push(Point::new(first_x, first_y));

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
            frame.fill(&fill, Color { a: 0.13, ..theme::ACCENT_YELLOW });

            let line = Path::new(|b| {
                b.move_to(curve_pts[0]);
                for p in &curve_pts[1..] {
                    b.line_to(*p);
                }
            });
            frame.stroke(&line, Stroke::default().with_color(theme::ACCENT_YELLOW).with_width(2.0));

            for pt in pts {
                let px = self.tick_to_x(pt.tick);
                let py = self.val_to_y(pt.value, bounds);
                frame.fill(&Path::circle(Point::new(px, py), 5.0), theme::ACCENT_YELLOW);
                frame.stroke(
                    &Path::circle(Point::new(px, py), 5.0),
                    Stroke::default().with_color(theme::BORDER_DARK).with_width(1.2),
                );
                frame.fill(&Path::circle(Point::new(px, py), 1.8), Color::WHITE);
            }
        } else {
            let hint = format!(
                "Click anywhere to add fade nodes (curve: {:?} | right-click to delete) — or click Fade In / Fade Out / Swell above",
                self.default_curve
            );
            frame.fill_text(Text {
                content: hint,
                position: Point::new(PAD_LEFT + 14.0, bounds.height * 0.5 - 6.0),
                color: theme::TEXT_MUTED,
                size: 11.5.into(),
                ..Text::default()
            });
        }

        // Live playhead line synced with the Timeline
        let ph_x = self.tick_to_x(self.playhead_tick);
        if ph_x >= PAD_LEFT && ph_x <= bounds.width {
            frame.stroke(
                &Path::line(Point::new(ph_x, 0.0), Point::new(ph_x, bounds.height)),
                Stroke::default().with_color(Color::from_rgb(0.92, 0.94, 0.96)).with_width(1.4),
            );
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
        assert!(build_fade_preset(AutoPreset::Clear, -48.0, -6.0, total, bar).is_empty());
    }
}
