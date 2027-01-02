//! Collapsible bottom on-screen Typing Keyboard visualizer strip.
//! Displays exact QWERTY keycap -> MIDI pitch mappings (`A`..`;`, `W/E/T/Y/U/O/P`),
//! lights up held keys in real time using the active track color, and supports
//! clicking/releasing keys directly with the mouse to audition sounds.

use crate::keyboard::{TYPING_KEYS_LAYOUT, TypingKeyboard};
use crate::theme;
use iced::mouse;
use iced::widget::canvas::{self, Action, Event, Frame, Geometry, Path, Stroke, Text};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme};

#[derive(Debug, Clone, Copy)]
pub enum KeysStripMsg {
    Press(u8),
    Release(u8),
}

#[derive(Default)]
pub struct KeysStripState {
    mouse_pitch: Option<u8>,
}

pub struct KeysStripCanvas {
    pub octave: i8,
    pub velocity: u8,
    pub held_pitches: Vec<u8>,
    pub accent: Color,
    pub drum_labels: Option<Vec<String>>,
}

impl KeysStripCanvas {
    fn base_pitch(&self) -> i16 {
        (self.octave as i16 + 1) * 12
    }

    fn key_rects(&self, bounds: Rectangle) -> (Vec<(u8, &'static str, Rectangle)>, Vec<(u8, &'static str, Rectangle)>) {
        let info_w = 132.0f32;
        let x0 = info_w;
        let total_w = (bounds.width - info_w - 8.0).max(120.0);
        let white_count = TYPING_KEYS_LAYOUT.iter().filter(|k| !k.2).count() as f32;
        let ww = total_w / white_count;
        let wh = (bounds.height - 6.0).max(24.0);
        let bw = ww * 0.56;
        let bh = wh * 0.48;
        let bp = self.base_pitch();

        let mut whites = Vec::new();
        let mut blacks = Vec::new();
        let mut wi = 0usize;
        for &(semi, cap, is_black) in TYPING_KEYS_LAYOUT {
            let pitch = (bp + semi as i16).clamp(0, 127) as u8;
            if is_black {
                let bx = x0 + wi as f32 * ww - bw * 0.5;
                blacks.push((pitch, cap, Rectangle::new(Point::new(bx, 3.0), Size::new(bw, bh))));
            } else {
                let wx = x0 + wi as f32 * ww;
                whites.push((pitch, cap, Rectangle::new(Point::new(wx, 3.0), Size::new(ww - 1.5, wh))));
                wi += 1;
            }
        }
        (whites, blacks)
    }

    fn hit_pitch(&self, pos: Point, bounds: Rectangle) -> Option<u8> {
        let (whites, blacks) = self.key_rects(bounds);
        // Check black keys first since they sit on top.
        for (pitch, _, rect) in blacks {
            if rect.contains(pos) {
                return Some(pitch);
            }
        }
        for (pitch, _, rect) in whites {
            if rect.contains(pos) {
                return Some(pitch);
            }
        }
        None
    }
}

impl canvas::Program<KeysStripMsg> for KeysStripCanvas {
    type State = KeysStripState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<KeysStripMsg>> {
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let pos = cursor.position_in(bounds)?;
                if let Some(pitch) = self.hit_pitch(pos, bounds) {
                    state.mouse_pitch = Some(pitch);
                    return Some(Action::publish(KeysStripMsg::Press(pitch)).and_capture());
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if let Some(pitch) = state.mouse_pitch.take() {
                    return Some(Action::publish(KeysStripMsg::Release(pitch)).and_capture());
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
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), theme::bg_lcd());

        // Left legend block showing live mapping hints
        frame.fill_text(Text {
            content: "Musical Typing".into(),
            position: Point::new(8.0, 5.0),
            color: theme::lcd_teal(),
            size: 11.0.into(),
            font: theme::FONT,
            ..Text::default()
        });
        frame.fill_text(Text {
            content: format!("Oct {}  ·  Vel {}", self.octave, self.velocity),
            position: Point::new(8.0, 19.0),
            color: theme::lcd_text(),
            size: 11.5.into(),
            font: theme::FONT,
            ..Text::default()
        });
        frame.fill_text(Text {
            content: if self.drum_labels.is_some() {
                "Z/X Oct · Pads 36-51".into()
            } else {
                "Z/X Oct · C/V Vel".into()
            },
            position: Point::new(8.0, 34.0),
            color: theme::lcd_muted(),
            size: 11.0.into(),
            font: theme::FONT,
            ..Text::default()
        });

        let (whites, blacks) = self.key_rects(bounds);
        let is_held = |p: u8| self.held_pitches.contains(&p) || state.mouse_pitch == Some(p);
        let note_lbl = |p: u8| -> String {
            if let Some(labels) = &self.drum_labels
                && (36..=51).contains(&p)
                && let Some(nm) = labels.get((p - 36) as usize)
                && !nm.is_empty()
            {
                return nm.clone();
            }
            TypingKeyboard::note_name(p)
        };

        for (pitch, cap, r) in whites {
            let active = is_held(pitch);
            let bg = if active {
                self.accent
            } else {
                Color::from_rgb(0.84, 0.85, 0.88)
            };
            frame.fill_rectangle(Point::new(r.x, r.y), Size::new(r.width, r.height), bg);
            frame.stroke(
                &Path::rectangle(Point::new(r.x, r.y), Size::new(r.width, r.height)),
                Stroke::default().with_color(theme::border_dark()).with_width(0.8),
            );
            frame.fill_text(Text {
                content: cap.into(),
                position: Point::new(r.x + 5.0, r.y + r.height - 25.0),
                color: if active { Color::WHITE } else { Color::from_rgb(0.14, 0.14, 0.17) },
                size: 12.0.into(),
                font: theme::FONT,
                ..Text::default()
            });
            frame.fill_text(Text {
                content: crate::timeline::truncate_canvas_text(&note_lbl(pitch), (r.width - 8.0).max(8.0), 8.5),
                position: Point::new(r.x + 5.0, r.y + r.height - 12.0),
                color: if active { Color::from_rgba(1.0, 1.0, 1.0, 0.90) } else { Color::from_rgb(0.36, 0.37, 0.42) },
                size: 10.5.into(),
                font: theme::FONT,
                ..Text::default()
            });
        }

        for (pitch, cap, r) in blacks {
            let active = is_held(pitch);
            let bg = if active {
                Color::from_rgb(
                    (self.accent.r * 0.85 + 0.15).min(1.0),
                    (self.accent.g * 0.85 + 0.15).min(1.0),
                    (self.accent.b * 0.85 + 0.15).min(1.0),
                )
            } else {
                theme::surface(0.14, 0.14, 0.16)
            };
            frame.fill_rectangle(Point::new(r.x, r.y), Size::new(r.width, r.height), bg);
            frame.stroke(
                &Path::rectangle(Point::new(r.x, r.y), Size::new(r.width, r.height)),
                Stroke::default().with_color(Color::BLACK).with_width(1.0),
            );
            let blbl = if self.drum_labels.is_some() && (36..=51).contains(&pitch) {
                format!("{cap}·{}", note_lbl(pitch))
            } else {
                cap.to_string()
            };
            frame.fill_text(Text {
                content: crate::timeline::truncate_canvas_text(&blbl, (r.width - 6.0).max(8.0), 8.5),
                position: Point::new(r.x + 4.0, r.y + r.height - 14.0),
                color: if active { Color::WHITE } else { theme::text_secondary() },
                size: 10.5.into(),
                font: theme::FONT,
                ..Text::default()
            });
        }

        vec![frame.into_geometry()]
    }
}
