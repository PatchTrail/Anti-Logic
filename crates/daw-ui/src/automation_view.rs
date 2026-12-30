//! Interactive automation lane editor canvas inside the bottom drawer.
//! Supports adding points, dragging points (coalesced undo), deleting points (right-click),
//! and choosing curve interpolation shapes (`Step`, `Linear`, `EaseIn`, `EaseOut`).

use crate::theme;
use daw_core::{AutomationCurve, AutomationLane, AutomationPoint, ParamId, Tick, TrackId};
use iced::mouse;
use iced::widget::canvas::{self, Action, Event, Frame, Geometry, Path, Stroke, Text};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme};

const PAD_LEFT: f32 = 46.0;
const PAD_V: f32 = 14.0;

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

pub struct AutomationCanvas<'a> {
    pub track_id: TrackId,
    pub target: ParamId,
    pub lane: Option<&'a AutomationLane>,
    pub min_val: f32,
    pub max_val: f32,
    pub total_beats: f32,
    pub px_per_beat: f32,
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

        // Min / mid / max guides
        for (frac, val) in [
            (0.0_f32, self.max_val),
            (0.5_f32, (self.min_val + self.max_val) * 0.5),
            (1.0_f32, self.min_val),
        ] {
            let y = PAD_V + frac * (bounds.height - PAD_V * 2.0).max(20.0);
            frame.stroke(
                &Path::line(Point::new(PAD_LEFT, y), Point::new(bounds.width, y)),
                Stroke::default()
                    .with_color(Color::from_rgb(0.18, 0.20, 0.26))
                    .with_width(1.0),
            );
            frame.fill_text(Text {
                content: format!("{val:.1}"),
                position: Point::new(4.0, y - 7.0),
                color: theme::TEXT_MUTED,
                size: 10.0.into(),
                ..Text::default()
            });
        }

        // Beat lines
        let beats = self.total_beats.ceil() as i32;
        for b in 0..=beats {
            let x = PAD_LEFT + b as f32 * self.px_per_beat;
            if x > bounds.width {
                break;
            }
            frame.stroke(
                &Path::line(Point::new(x, 0.0), Point::new(x, bounds.height)),
                Stroke::default()
                    .with_color(if b % 4 == 0 {
                        Color::from_rgb(0.28, 0.31, 0.40)
                    } else {
                        Color::from_rgb(0.14, 0.16, 0.21)
                    })
                    .with_width(1.0),
            );
        }

        // Curve & points
        if let Some(lane) = self.lane
            && !lane.points.is_empty()
        {
            let pts: &[AutomationPoint] = &lane.points;
            let first_y = self.val_to_y(pts[0].value, bounds);
            let first_x = self.tick_to_x(pts[0].tick);
            frame.stroke(
                &Path::line(Point::new(PAD_LEFT, first_y), Point::new(first_x, first_y)),
                Stroke::default().with_color(theme::ACCENT_AMBER).with_width(2.0),
            );

            for i in 0..pts.len().saturating_sub(1) {
                let a = pts[i];
                let b = pts[i + 1];
                let ax = self.tick_to_x(a.tick);
                let bx = self.tick_to_x(b.tick);
                let steps = 16usize;
                let mut prev = Point::new(ax, self.val_to_y(a.value, bounds));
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
                    let cur = Point::new(px, py);
                    frame.stroke(
                        &Path::line(prev, cur),
                        Stroke::default().with_color(theme::ACCENT_AMBER).with_width(2.0),
                    );
                    prev = cur;
                }
            }

            let last = pts.last().unwrap();
            let last_y = self.val_to_y(last.value, bounds);
            let last_x = self.tick_to_x(last.tick);
            frame.stroke(
                &Path::line(Point::new(last_x, last_y), Point::new(bounds.width, last_y)),
                Stroke::default().with_color(theme::ACCENT_AMBER).with_width(2.0),
            );

            for pt in pts {
                let px = self.tick_to_x(pt.tick);
                let py = self.val_to_y(pt.value, bounds);
                frame.fill_rectangle(
                    Point::new(px - 4.0, py - 4.0),
                    Size::new(8.0, 8.0),
                    theme::ACCENT_BLUE,
                );
                frame.stroke(
                    &Path::rectangle(Point::new(px - 4.0, py - 4.0), Size::new(8.0, 8.0)),
                    Stroke::default().with_color(Color::WHITE).with_width(1.0),
                );
            }
        } else {
            let hint = format!(
                "Click to add automation points (curve: {:?}, right-click point to delete)",
                self.default_curve
            );
            frame.fill_text(Text {
                content: hint,
                position: Point::new(PAD_LEFT + 12.0, bounds.height * 0.5 - 6.0),
                color: theme::TEXT_MUTED,
                size: 12.0.into(),
                ..Text::default()
            });
        }

        vec![frame.into_geometry()]
    }
}
