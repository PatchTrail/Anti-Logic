//! Crisp zero-dependency vector icon renderer inspired by Logic Pro control-bar glyphs.
//! Drawn natively on `iced::widget::canvas` so every icon scales sharply at any DPI
//! and adapts dynamically to semantic theme colors.

use iced::mouse;
use iced::widget::canvas::{self, Canvas, Frame, Geometry, LineCap, LineJoin, Path, Stroke};
use iced::{Color, Element, Length, Point, Rectangle, Renderer, Size, Theme};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconKind {
    // Transport
    Rewind,
    Stop,
    Play,
    Pause,
    Record,
    Cycle,
    Panic,
    // Project / Edit
    Undo,
    Redo,
    FileNew,
    FolderOpen,
    Save,
    ImportAudio,
    Bounce,
    Plugin,
    // Editors / View
    PianoRoll,
    Automation,
    SmartControls,
    Mixer,
    ZoomIn,
    ZoomOut,
    Drawer,
    // Track / Instrument badges
    SynthWave,
    DrumPads,
    SoundFontKeys,
    AudioWave,
    ClapPlug,
    // Utility
    Trash,
    Power,
    Close,
    ExternalUi,
    ChevronUp,
    ChevronDown,
    Help,
    Undock,
    Redock,
    Minimize,
    Mic,
    Lock,
    Unlock,
    Copy,
}

struct IconProgram {
    kind: IconKind,
    color: Color,
}

impl<M> canvas::Program<M> for IconProgram {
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
        let s = bounds.width.min(bounds.height);
        draw_icon(&mut frame, self.kind, Point::ORIGIN, s, self.color);
        vec![frame.into_geometry()]
    }
}

/// Render a crisp vector icon widget of size `size x size`.
pub fn icon<'a, M: 'a>(kind: IconKind, size: f32, color: Color) -> Element<'a, M> {
    Canvas::new(IconProgram { kind, color })
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .into()
}

/// Draw an icon directly into an existing Canvas `Frame` (used in Timeline track headers).
pub fn draw_icon(frame: &mut Frame, kind: IconKind, origin: Point, s: f32, color: Color) {
    let p = |x: f32, y: f32| Point::new(origin.x + x * s, origin.y + y * s);
    let st = |w: f32| {
        Stroke::default()
            .with_color(color)
            .with_width((w * s).max(1.1))
            .with_line_cap(LineCap::Round)
            .with_line_join(LineJoin::Round)
    };

    match kind {
        IconKind::Rewind => {
            frame.stroke(&Path::line(p(0.22, 0.24), p(0.22, 0.76)), st(0.11));
            let tri = Path::new(|b| {
                b.move_to(p(0.80, 0.22));
                b.line_to(p(0.32, 0.50));
                b.line_to(p(0.80, 0.78));
                b.close();
            });
            frame.fill(&tri, color);
        }
        IconKind::Stop => {
            frame.fill_rectangle(p(0.22, 0.22), Size::new(0.56 * s, 0.56 * s), color);
        }
        IconKind::Play => {
            let tri = Path::new(|b| {
                b.move_to(p(0.26, 0.18));
                b.line_to(p(0.82, 0.50));
                b.line_to(p(0.26, 0.82));
                b.close();
            });
            frame.fill(&tri, color);
        }
        IconKind::Pause => {
            frame.fill_rectangle(p(0.24, 0.20), Size::new(0.19 * s, 0.60 * s), color);
            frame.fill_rectangle(p(0.57, 0.20), Size::new(0.19 * s, 0.60 * s), color);
        }
        IconKind::Record => {
            frame.fill(&Path::circle(p(0.50, 0.50), 0.30 * s), color);
        }
        IconKind::Cycle => {
            let path = Path::new(|b| {
                b.move_to(p(0.22, 0.42));
                b.line_to(p(0.22, 0.30));
                b.line_to(p(0.74, 0.30));
                b.move_to(p(0.62, 0.18));
                b.line_to(p(0.76, 0.30));
                b.line_to(p(0.62, 0.42));

                b.move_to(p(0.78, 0.58));
                b.line_to(p(0.78, 0.70));
                b.line_to(p(0.26, 0.70));
                b.move_to(p(0.38, 0.58));
                b.line_to(p(0.24, 0.70));
                b.line_to(p(0.38, 0.82));
            });
            frame.stroke(&path, st(0.10));
        }
        IconKind::Panic => {
            frame.stroke(&Path::line(p(0.50, 0.18), p(0.50, 0.56)), st(0.12));
            frame.fill(&Path::circle(p(0.50, 0.77), 0.08 * s), color);
        }
        IconKind::Undo => {
            let path = Path::new(|b| {
                b.move_to(p(0.36, 0.22));
                b.line_to(p(0.18, 0.40));
                b.line_to(p(0.36, 0.58));
                b.move_to(p(0.20, 0.40));
                b.line_to(p(0.64, 0.40));
                b.quadratic_curve_to(p(0.84, 0.40), p(0.84, 0.60));
                b.quadratic_curve_to(p(0.84, 0.78), p(0.62, 0.78));
                b.line_to(p(0.38, 0.78));
            });
            frame.stroke(&path, st(0.10));
        }
        IconKind::Redo => {
            let path = Path::new(|b| {
                b.move_to(p(0.64, 0.22));
                b.line_to(p(0.82, 0.40));
                b.line_to(p(0.64, 0.58));
                b.move_to(p(0.80, 0.40));
                b.line_to(p(0.36, 0.40));
                b.quadratic_curve_to(p(0.16, 0.40), p(0.16, 0.60));
                b.quadratic_curve_to(p(0.16, 0.78), p(0.38, 0.78));
                b.line_to(p(0.62, 0.78));
            });
            frame.stroke(&path, st(0.10));
        }
        IconKind::FileNew => {
            let path = Path::new(|b| {
                b.move_to(p(0.24, 0.14));
                b.line_to(p(0.60, 0.14));
                b.line_to(p(0.78, 0.32));
                b.line_to(p(0.78, 0.86));
                b.line_to(p(0.24, 0.86));
                b.close();
                b.move_to(p(0.58, 0.14));
                b.line_to(p(0.58, 0.34));
                b.line_to(p(0.78, 0.34));
            });
            frame.stroke(&path, st(0.09));
        }
        IconKind::FolderOpen => {
            let path = Path::new(|b| {
                b.move_to(p(0.14, 0.30));
                b.line_to(p(0.14, 0.78));
                b.line_to(p(0.86, 0.78));
                b.line_to(p(0.86, 0.34));
                b.line_to(p(0.48, 0.34));
                b.line_to(p(0.40, 0.22));
                b.line_to(p(0.14, 0.22));
                b.close();
            });
            frame.stroke(&path, st(0.09));
        }
        IconKind::Save => {
            let path = Path::new(|b| {
                b.move_to(p(0.18, 0.18));
                b.line_to(p(0.70, 0.18));
                b.line_to(p(0.84, 0.32));
                b.line_to(p(0.84, 0.82));
                b.line_to(p(0.18, 0.82));
                b.close();
                b.move_to(p(0.32, 0.18));
                b.line_to(p(0.32, 0.42));
                b.line_to(p(0.64, 0.42));
                b.line_to(p(0.64, 0.18));
                b.move_to(p(0.30, 0.82));
                b.line_to(p(0.30, 0.56));
                b.line_to(p(0.72, 0.56));
                b.line_to(p(0.72, 0.82));
            });
            frame.stroke(&path, st(0.085));
        }
        IconKind::ImportAudio => {
            let path = Path::new(|b| {
                b.move_to(p(0.50, 0.16));
                b.line_to(p(0.50, 0.62));
                b.move_to(p(0.32, 0.44));
                b.line_to(p(0.50, 0.62));
                b.line_to(p(0.68, 0.44));
                b.move_to(p(0.18, 0.66));
                b.line_to(p(0.18, 0.82));
                b.line_to(p(0.82, 0.82));
                b.line_to(p(0.82, 0.66));
            });
            frame.stroke(&path, st(0.095));
        }
        IconKind::Bounce => {
            let path = Path::new(|b| {
                b.move_to(p(0.50, 0.62));
                b.line_to(p(0.50, 0.16));
                b.move_to(p(0.32, 0.34));
                b.line_to(p(0.50, 0.16));
                b.line_to(p(0.68, 0.34));
                b.move_to(p(0.18, 0.66));
                b.line_to(p(0.18, 0.82));
                b.line_to(p(0.82, 0.82));
                b.line_to(p(0.82, 0.66));
            });
            frame.stroke(&path, st(0.095));
        }
        IconKind::Plugin | IconKind::ClapPlug => {
            let path = Path::new(|b| {
                b.move_to(p(0.36, 0.16));
                b.line_to(p(0.36, 0.36));
                b.move_to(p(0.64, 0.16));
                b.line_to(p(0.64, 0.36));
                b.move_to(p(0.24, 0.36));
                b.line_to(p(0.76, 0.36));
                b.line_to(p(0.76, 0.50));
                b.quadratic_curve_to(p(0.76, 0.72), p(0.50, 0.72));
                b.quadratic_curve_to(p(0.24, 0.72), p(0.24, 0.50));
                b.close();
                b.move_to(p(0.50, 0.72));
                b.line_to(p(0.50, 0.86));
            });
            frame.stroke(&path, st(0.09));
        }
        IconKind::PianoRoll => {
            frame.stroke(&Path::rectangle(p(0.12, 0.22), Size::new(0.76 * s, 0.56 * s)), st(0.085));
            frame.fill_rectangle(p(0.22, 0.36), Size::new(0.22 * s, 0.11 * s), color);
            frame.fill_rectangle(p(0.50, 0.54), Size::new(0.28 * s, 0.11 * s), color);
            frame.fill_rectangle(p(0.54, 0.34), Size::new(0.22 * s, 0.10 * s), color);
        }
        IconKind::Automation => {
            let path = Path::new(|b| {
                b.move_to(p(0.14, 0.74));
                b.line_to(p(0.36, 0.34));
                b.line_to(p(0.64, 0.58));
                b.line_to(p(0.86, 0.24));
            });
            frame.stroke(&path, st(0.095));
            for (x, y) in [(0.14, 0.74), (0.36, 0.34), (0.64, 0.58), (0.86, 0.24)] {
                frame.fill(&Path::circle(p(x, y), 0.085 * s), color);
            }
        }
        IconKind::SmartControls => {
            for (cx, cy, hx, hy) in [
                (0.32, 0.50, 0.42, 0.38),
                (0.70, 0.50, 0.62, 0.36),
            ] {
                frame.stroke(&Path::circle(p(cx, cy), 0.19 * s), st(0.085));
                frame.stroke(&Path::line(p(cx, cy), p(hx, hy)), st(0.085));
            }
        }
        IconKind::Mixer => {
            for (x, knob) in [(0.24, 0.62), (0.50, 0.34), (0.76, 0.52)] {
                frame.stroke(&Path::line(p(x, 0.16), p(x, 0.84)), st(0.07));
                frame.stroke(&Path::line(p(x - 0.10, knob), p(x + 0.10, knob)), st(0.14));
            }
        }
        IconKind::ZoomIn => {
            frame.stroke(&Path::circle(p(0.44, 0.44), 0.26 * s), st(0.095));
            frame.stroke(&Path::line(p(0.64, 0.64), p(0.86, 0.86)), st(0.11));
            frame.stroke(&Path::line(p(0.33, 0.44), p(0.55, 0.44)), st(0.085));
            frame.stroke(&Path::line(p(0.44, 0.33), p(0.44, 0.55)), st(0.085));
        }
        IconKind::ZoomOut => {
            frame.stroke(&Path::circle(p(0.44, 0.44), 0.26 * s), st(0.095));
            frame.stroke(&Path::line(p(0.64, 0.64), p(0.86, 0.86)), st(0.11));
            frame.stroke(&Path::line(p(0.33, 0.44), p(0.55, 0.44)), st(0.085));
        }
        IconKind::Drawer => {
            frame.stroke(&Path::rectangle(p(0.14, 0.18), Size::new(0.72 * s, 0.64 * s)), st(0.085));
            frame.stroke(&Path::line(p(0.14, 0.56), p(0.86, 0.56)), st(0.085));
            frame.fill_rectangle(p(0.16, 0.58), Size::new(0.68 * s, 0.22 * s), Color { a: 0.35, ..color });
        }
        IconKind::SynthWave => {
            let path = Path::new(|b| {
                b.move_to(p(0.12, 0.68));
                b.line_to(p(0.34, 0.28));
                b.line_to(p(0.34, 0.68));
                b.line_to(p(0.62, 0.28));
                b.line_to(p(0.62, 0.68));
                b.line_to(p(0.88, 0.28));
            });
            frame.stroke(&path, st(0.10));
        }
        IconKind::DrumPads => {
            for r in 0..2 {
                for c in 0..2 {
                    let x = 0.18 + c as f32 * 0.36;
                    let y = 0.18 + r as f32 * 0.36;
                    frame.fill_rectangle(p(x, y), Size::new(0.28 * s, 0.28 * s), color);
                }
            }
        }
        IconKind::SoundFontKeys => {
            frame.stroke(&Path::rectangle(p(0.14, 0.22), Size::new(0.72 * s, 0.56 * s)), st(0.085));
            frame.stroke(&Path::line(p(0.38, 0.22), p(0.38, 0.78)), st(0.07));
            frame.stroke(&Path::line(p(0.62, 0.22), p(0.62, 0.78)), st(0.07));
            frame.fill_rectangle(p(0.30, 0.22), Size::new(0.16 * s, 0.34 * s), color);
            frame.fill_rectangle(p(0.54, 0.22), Size::new(0.16 * s, 0.34 * s), color);
        }
        IconKind::AudioWave => {
            for (x, h) in [(0.16, 0.24), (0.33, 0.56), (0.50, 0.74), (0.67, 0.48), (0.84, 0.26)] {
                let y1 = 0.50 - h * 0.5;
                let y2 = 0.50 + h * 0.5;
                frame.stroke(&Path::line(p(x, y1), p(x, y2)), st(0.10));
            }
        }
        IconKind::Trash => {
            let path = Path::new(|b| {
                b.move_to(p(0.22, 0.28));
                b.line_to(p(0.78, 0.28));
                b.move_to(p(0.38, 0.28));
                b.line_to(p(0.38, 0.16));
                b.line_to(p(0.62, 0.16));
                b.line_to(p(0.62, 0.28));
                b.move_to(p(0.28, 0.28));
                b.line_to(p(0.32, 0.84));
                b.line_to(p(0.68, 0.84));
                b.line_to(p(0.72, 0.28));
            });
            frame.stroke(&path, st(0.09));
        }
        IconKind::Power => {
            frame.stroke(&Path::line(p(0.50, 0.16), p(0.50, 0.48)), st(0.11));
            let path = Path::new(|b| {
                b.move_to(p(0.30, 0.30));
                b.quadratic_curve_to(p(0.14, 0.54), p(0.30, 0.74));
                b.quadratic_curve_to(p(0.50, 0.90), p(0.70, 0.74));
                b.quadratic_curve_to(p(0.86, 0.54), p(0.70, 0.30));
            });
            frame.stroke(&path, st(0.10));
        }
        IconKind::Close => {
            frame.stroke(&Path::line(p(0.24, 0.24), p(0.76, 0.76)), st(0.11));
            frame.stroke(&Path::line(p(0.76, 0.24), p(0.24, 0.76)), st(0.11));
        }
        IconKind::ExternalUi => {
            let path = Path::new(|b| {
                b.move_to(p(0.56, 0.18));
                b.line_to(p(0.82, 0.18));
                b.line_to(p(0.82, 0.44));
                b.move_to(p(0.82, 0.18));
                b.line_to(p(0.44, 0.56));
                b.move_to(p(0.42, 0.24));
                b.line_to(p(0.18, 0.24));
                b.line_to(p(0.18, 0.82));
                b.line_to(p(0.76, 0.82));
                b.line_to(p(0.76, 0.58));
            });
            frame.stroke(&path, st(0.09));
        }
        IconKind::ChevronUp => {
            let path = Path::new(|b| {
                b.move_to(p(0.22, 0.64));
                b.line_to(p(0.50, 0.34));
                b.line_to(p(0.78, 0.64));
            });
            frame.stroke(&path, st(0.11));
        }
        IconKind::ChevronDown => {
            let path = Path::new(|b| {
                b.move_to(p(0.22, 0.36));
                b.line_to(p(0.50, 0.66));
                b.line_to(p(0.78, 0.36));
            });
            frame.stroke(&path, st(0.11));
        }
        IconKind::Help => {
            frame.stroke(&Path::circle(p(0.50, 0.50), 0.36 * s), st(0.085));
            let q = Path::new(|b| {
                b.move_to(p(0.38, 0.38));
                b.quadratic_curve_to(p(0.42, 0.25), p(0.54, 0.26));
                b.quadratic_curve_to(p(0.66, 0.27), p(0.64, 0.41));
                b.quadratic_curve_to(p(0.63, 0.50), p(0.50, 0.53));
                b.line_to(p(0.50, 0.61));
            });
            frame.stroke(&q, st(0.09));
            frame.fill(&Path::circle(p(0.50, 0.72), 0.055 * s), color);
        }
        IconKind::Undock => {
            let path = Path::new(|b| {
                b.move_to(p(0.18, 0.34));
                b.line_to(p(0.66, 0.34));
                b.line_to(p(0.66, 0.82));
                b.line_to(p(0.18, 0.82));
                b.close();
                b.move_to(p(0.36, 0.34));
                b.line_to(p(0.36, 0.18));
                b.line_to(p(0.84, 0.18));
                b.line_to(p(0.84, 0.66));
                b.line_to(p(0.66, 0.66));
            });
            frame.stroke(&path, st(0.085));
        }
        IconKind::Redock => {
            let path = Path::new(|b| {
                b.move_to(p(0.16, 0.18));
                b.line_to(p(0.84, 0.18));
                b.line_to(p(0.84, 0.82));
                b.line_to(p(0.16, 0.82));
                b.close();
                b.move_to(p(0.42, 0.18));
                b.line_to(p(0.42, 0.82));
            });
            frame.stroke(&path, st(0.085));
            frame.fill_rectangle(p(0.18, 0.20), Size::new(0.22 * s, 0.60 * s), Color { a: 0.45, ..color });
        }
        IconKind::Minimize => {
            frame.stroke(&Path::line(p(0.20, 0.72), p(0.80, 0.72)), st(0.11));
        }
        IconKind::Mic => {
            let cap = Path::new(|b| {
                b.move_to(p(0.36, 0.24));
                b.line_to(p(0.36, 0.48));
                b.line_to(p(0.64, 0.48));
                b.line_to(p(0.64, 0.24));
                b.close();
            });
            frame.fill(&Path::circle(p(0.50, 0.24), 0.14 * s), color);
            frame.fill(&cap, color);
            frame.fill(&Path::circle(p(0.50, 0.48), 0.14 * s), color);
            let cradle = Path::new(|b| {
                b.move_to(p(0.26, 0.48));
                b.line_to(p(0.26, 0.56));
                b.line_to(p(0.38, 0.68));
                b.line_to(p(0.62, 0.68));
                b.line_to(p(0.74, 0.56));
                b.line_to(p(0.74, 0.48));
                b.move_to(p(0.50, 0.68));
                b.line_to(p(0.50, 0.84));
                b.move_to(p(0.34, 0.84));
                b.line_to(p(0.66, 0.84));
            });
            frame.stroke(&cradle, st(0.08));
        }
        IconKind::Lock => {
            frame.stroke(
                &Path::new(|b| {
                    b.move_to(p(0.32, 0.46));
                    b.line_to(p(0.32, 0.30));
                    b.quadratic_curve_to(p(0.32, 0.14), p(0.50, 0.14));
                    b.quadratic_curve_to(p(0.68, 0.14), p(0.68, 0.30));
                    b.line_to(p(0.68, 0.46));
                }),
                st(0.095),
            );
            frame.fill(&Path::rectangle(p(0.20, 0.45), Size::new(0.60 * s, 0.42 * s)), color);
        }
        IconKind::Unlock => {
            frame.stroke(
                &Path::new(|b| {
                    b.move_to(p(0.32, 0.46));
                    b.line_to(p(0.32, 0.28));
                    b.quadratic_curve_to(p(0.32, 0.12), p(0.50, 0.12));
                    b.quadratic_curve_to(p(0.68, 0.12), p(0.68, 0.26));
                }),
                st(0.095),
            );
            frame.stroke(
                &Path::rectangle(p(0.20, 0.45), Size::new(0.60 * s, 0.42 * s)),
                st(0.09),
            );
        }
        IconKind::Copy => {
            frame.stroke(
                &Path::new(|b| {
                    b.move_to(p(0.32, 0.28));
                    b.line_to(p(0.32, 0.14));
                    b.line_to(p(0.84, 0.14));
                    b.line_to(p(0.84, 0.66));
                    b.line_to(p(0.70, 0.66));
                }),
                st(0.085),
            );
            frame.stroke(
                &Path::rectangle(p(0.16, 0.30), Size::new(0.54 * s, 0.54 * s)),
                st(0.09),
            );
        }
    }
}
