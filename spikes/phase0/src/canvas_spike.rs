//! Phase 0 Spike: `iced 0.14.0` (`wgpu`, `canvas`) rendering 10,000 MIDI notes with separate
//! cached layers (grid, clips/notes, playhead) and viewport culling during an automated pan & zoom sweep.

use iced::mouse;
use iced::widget::canvas::{self, Cache, Canvas, Frame, Geometry, Path, Stroke};
use iced::widget::{column, container, text};
use iced::{Color, Element, Length, Point, Rectangle, Renderer, Size, Subscription, Theme};
use std::time::Instant;

const NOTE_COUNT: usize = 10_000;
const TARGET_FRAMES: usize = 180;

#[derive(Clone, Copy)]
struct Note {
    x: f32, // beats
    y: f32, // pitch 0..127
    w: f32, // beats
    color_idx: u8,
}

struct State {
    notes: Vec<Note>,
    grid_cache: Cache,
    notes_cache: Cache,
    scroll_x: f32,
    zoom_x: f32, // pixels per beat
    playhead: f32,
    frame_idx: usize,
    last_frame: Option<Instant>,
    frame_times_ms: Vec<f64>,
    reported: bool,
}

#[derive(Debug, Clone)]
enum Msg {
    Tick,
}

impl Default for State {
    fn default() -> Self {
        let mut notes = Vec::with_capacity(NOTE_COUNT);
        let mut seed = 0x1234_5678_u64;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 33) as f32) / (u32::MAX as f32 * 0.5)
        };
        for i in 0..NOTE_COUNT {
            let bar = (i / 16) as f32;
            let beat = bar * 4.0 + (i % 16) as f32 * 0.25 + next() * 0.05;
            let pitch = 36.0 + ((i * 7 + (next() * 24.0) as usize) % 48) as f32;
            let len = 0.2 + next() * 0.8;
            notes.push(Note {
                x: beat,
                y: pitch,
                w: len,
                color_idx: (i % 4) as u8,
            });
        }
        Self {
            notes,
            grid_cache: Cache::default(),
            notes_cache: Cache::default(),
            scroll_x: 0.0,
            zoom_x: 48.0,
            playhead: 0.0,
            frame_idx: 0,
            last_frame: None,
            frame_times_ms: Vec::with_capacity(TARGET_FRAMES),
            reported: false,
        }
    }
}

impl State {
    fn update(&mut self, _msg: Msg) -> iced::Task<Msg> {
        let now = Instant::now();
        if let Some(prev) = self.last_frame {
            self.frame_times_ms.push(now.duration_since(prev).as_secs_f64() * 1000.0);
        }
        self.last_frame = Some(now);
        self.frame_idx += 1;

        // Sweep pan & zoom every frame to stress cache redraw + viewport culling.
        let t = self.frame_idx as f32 / TARGET_FRAMES as f32;
        self.scroll_x = (t * std::f32::consts::TAU).sin().abs() * 600.0;
        self.zoom_x = 12.0 + (t * std::f32::consts::PI * 2.0).cos().abs() * 84.0;
        self.playhead = self.scroll_x + 4.0 + (self.frame_idx as f32 * 0.1) % 24.0;
        self.grid_cache.clear();
        self.notes_cache.clear();

        if self.frame_idx >= TARGET_FRAMES && !self.reported {
            self.reported = true;
            let mut sorted = self.frame_times_ms.clone();
            sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let avg = sorted.iter().sum::<f64>() / sorted.len().max(1) as f64;
            let p50 = sorted[sorted.len() / 2];
            let p95 = sorted[(sorted.len() * 95 / 100).min(sorted.len() - 1)];
            let p99 = sorted[(sorted.len() * 99 / 100).min(sorted.len() - 1)];
            let max = *sorted.last().unwrap_or(&0.0);
            println!(
                "canvas_spike ({NOTE_COUNT} notes, {} frames pan+zoom): avg={avg:.2} ms, p50={p50:.2} ms, p95={p95:.2} ms, p99={p99:.2} ms, max={max:.2} ms | {}",
                sorted.len(),
                if p95 < 16.7 { "PASS (<16.7ms p95)" } else { "SLOW (>=16.7ms p95)" }
            );
            return iced::exit();
        }
        iced::Task::none()
    }

    fn subscription(&self) -> Subscription<Msg> {
        iced::window::frames().map(|_| Msg::Tick)
    }

    fn view(&self) -> Element<'_, Msg> {
        let info = text(format!(
            "Phase 0 Canvas Spike | {NOTE_COUNT} notes | frame {}/{TARGET_FRAMES} | scroll={:.1} zoom={:.1}px/beat",
            self.frame_idx, self.scroll_x, self.zoom_x
        ))
        .size(14);
        let c = Canvas::new(self).width(Length::Fill).height(Length::Fill);
        container(column![info, c].spacing(4))
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(8)
            .into()
    }
}

impl canvas::Program<Msg> for State {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let beat_w = self.zoom_x;
        let vis_start = self.scroll_x;
        let vis_end = vis_start + bounds.width / beat_w;
        let row_h = (bounds.height / 52.0).max(4.0);

        let grid = self.grid_cache.draw(renderer, bounds.size(), |frame| {
            frame.fill_rectangle(Point::ORIGIN, bounds.size(), Color::from_rgb8(24, 26, 32));
            let first_beat = vis_start.floor() as i32;
            let last_beat = vis_end.ceil() as i32;
            for b in first_beat..=last_beat {
                let x = (b as f32 - vis_start) * beat_w;
                let color = if b % 4 == 0 {
                    Color::from_rgb8(58, 62, 74)
                } else {
                    Color::from_rgb8(36, 39, 48)
                };
                frame.stroke(
                    &Path::line(Point::new(x, 0.0), Point::new(x, bounds.height)),
                    Stroke::default().with_color(color).with_width(1.0),
                );
            }
        });

        let palette = [
            Color::from_rgb8(76, 175, 255),
            Color::from_rgb8(116, 208, 134),
            Color::from_rgb8(255, 168, 76),
            Color::from_rgb8(186, 132, 255),
        ];

        let notes_geo = self.notes_cache.draw(renderer, bounds.size(), |frame| {
            for n in &self.notes {
                if n.x + n.w < vis_start || n.x > vis_end {
                    continue;
                }
                let x = (n.x - vis_start) * beat_w;
                let w = (n.w * beat_w).max(2.0);
                let y = bounds.height - (n.y - 34.0) * row_h;
                frame.fill_rectangle(
                    Point::new(x, y),
                    Size::new(w, (row_h - 1.0).max(2.0)),
                    palette[n.color_idx as usize],
                );
            }
        });

        let mut ph_frame = Frame::new(renderer, bounds.size());
        let px = (self.playhead - vis_start) * beat_w;
        if px >= 0.0 && px <= bounds.width {
            ph_frame.stroke(
                &Path::line(Point::new(px, 0.0), Point::new(px, bounds.height)),
                Stroke::default()
                    .with_color(Color::from_rgb8(255, 92, 92))
                    .with_width(2.0),
            );
        }

        vec![grid, notes_geo, ph_frame.into_geometry()]
    }
}

fn main() -> iced::Result {
    iced::application(State::default, State::update, State::view)
        .title("Takt Phase 0 Canvas Spike (10k notes)")
        .subscription(State::subscription)
        .window_size(Size::new(1280.0, 720.0))
        .theme(Theme::Dark)
        .run()
}
