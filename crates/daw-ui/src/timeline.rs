//! Multi-track timeline canvas with separate cached layers for grid, clips, and playhead.
//! Draws only visible regions, marks audio clip overlaps, and supports seeking & clip dragging.

use crate::theme;
use daw_core::{AssetKind, Clip, ClipId, Project, TICKS_PER_QUARTER, TempoMap, Tick, TrackId};
use iced::mouse;
use iced::widget::canvas::{self, Action, Cache, Event, Frame, Geometry, Path, Stroke, Text};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme};
use std::collections::HashMap;

pub const RULER_HEIGHT: f32 = 28.0;
pub const TRACK_HEIGHT: f32 = 68.0;
pub const HEADER_WIDTH: f32 = 128.0;

#[derive(Debug, Clone)]
pub enum TimelineMsg {
    Seek(Tick),
    SelectTrack(TrackId),
    SelectClip(TrackId, ClipId),
    BeginClipDrag(TrackId, ClipId),
    DragClipTo { track: TrackId, clip: ClipId, start: Tick },
    EndClipDrag,
    CreateMidiClip { track: TrackId, start: Tick },
    ScrollX(f32),
}

/// Min/max waveform peaks (downsampled) for fast audio clip rendering.
#[derive(Clone, Default)]
pub struct WaveformPeaks {
    pub buckets: Vec<(f32, f32)>,
    pub samples_per_bucket: usize,
}

impl WaveformPeaks {
    pub fn from_stereo(left: &[f32], right: &[f32], samples_per_bucket: usize) -> Self {
        let spb = samples_per_bucket.max(16);
        let len = left.len().min(right.len());
        let mut buckets = Vec::with_capacity(len.div_ceil(spb));
        let mut i = 0;
        while i < len {
            let end = (i + spb).min(len);
            let mut mn = 0.0f32;
            let mut mx = 0.0f32;
            for j in i..end {
                let s = (left[j] + right[j]) * 0.5;
                if s < mn {
                    mn = s;
                }
                if s > mx {
                    mx = s;
                }
            }
            buckets.push((mn, mx));
            i = end;
        }
        Self {
            buckets,
            samples_per_bucket: spb,
        }
    }
}

#[derive(Default)]
pub struct TimelineInteraction {
    dragging_clip: Option<(TrackId, ClipId, f32, Tick)>, // (track, clip, grab_offset_px, orig_start)
    scrubbing_ruler: bool,
}

pub struct TimelineCanvas<'a> {
    pub project: &'a Project,
    pub tempo_map: &'a TempoMap,
    pub sample_rate: u32,
    pub playhead_tick: Tick,
    pub selected_track: Option<TrackId>,
    pub selected_clip: Option<ClipId>,
    pub scroll_x_beats: f32,
    pub px_per_beat: f32,
    pub grid_cache: &'a Cache,
    pub clips_cache: &'a Cache,
    pub peaks: &'a HashMap<daw_core::AssetId, WaveformPeaks>,
}

impl<'a> TimelineCanvas<'a> {
    fn clip_len_beats(&self, clip: &Clip) -> f32 {
        match clip {
            Clip::Midi { length, .. } => length.as_beats_f64() as f32,
            Clip::Audio {
                start,
                asset,
                source_length,
                ..
            } => {
                let asset_sr = self
                    .project
                    .assets
                    .iter()
                    .find(|a| a.id == *asset)
                    .and_then(|a| match a.kind {
                        AssetKind::Audio { sample_rate, .. } => Some(sample_rate),
                        _ => None,
                    })
                    .unwrap_or(self.sample_rate);
                let start_s = self.tempo_map.tick_to_samples(*start, self.sample_rate);
                let dur_s = (*source_length as f64 * self.sample_rate as f64
                    / asset_sr.max(1) as f64)
                    .round() as u64;
                let end_tick = self.tempo_map.samples_to_tick(start_s + dur_s, self.sample_rate);
                (end_tick - *start).as_beats_f64().max(0.05) as f32
            }
        }
    }

    fn x_to_tick(&self, x: f32) -> Tick {
        let beats = ((x - HEADER_WIDTH) / self.px_per_beat + self.scroll_x_beats).max(0.0);
        // Snap to 1/4 beat (16th note)
        let snapped = (beats * 4.0).round() / 4.0;
        Tick::from_beats_f64(snapped as f64)
    }

    fn tick_to_x(&self, tick: Tick) -> f32 {
        HEADER_WIDTH + (tick.as_beats_f64() as f32 - self.scroll_x_beats) * self.px_per_beat
    }

    fn hit_clip(&self, pos: Point) -> Option<(TrackId, ClipId, Tick)> {
        if pos.x < HEADER_WIDTH || pos.y < RULER_HEIGHT {
            return None;
        }
        let track_idx = ((pos.y - RULER_HEIGHT) / TRACK_HEIGHT) as usize;
        let track = self.project.tracks.get(track_idx)?;
        for clip in track.clips.iter().rev() {
            let cx = self.tick_to_x(clip.start());
            let cw = (self.clip_len_beats(clip) * self.px_per_beat).max(8.0);
            if pos.x >= cx && pos.x <= cx + cw {
                return Some((track.id, clip.id(), clip.start()));
            }
        }
        None
    }
}

impl<'a> canvas::Program<TimelineMsg> for TimelineCanvas<'a> {
    type State = TimelineInteraction;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<TimelineMsg>> {
        match event {
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                if let Some(pos) = cursor.position_in(bounds) {
                    let _ = pos;
                    let dx = match delta {
                        mouse::ScrollDelta::Lines { x, y } => if x.abs() > 0.01 { -*x * 2.0 } else { -*y * 1.5 },
                        mouse::ScrollDelta::Pixels { x, y } => if x.abs() > 0.1 { -*x / 48.0 } else { -*y / 48.0 },
                    };
                    let next = (self.scroll_x_beats + dx).max(0.0);
                    return Some(Action::publish(TimelineMsg::ScrollX(next)));
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let pos = cursor.position_in(bounds)?;
                if pos.y < RULER_HEIGHT && pos.x >= HEADER_WIDTH {
                    state.scrubbing_ruler = true;
                    return Some(Action::publish(TimelineMsg::Seek(self.x_to_tick(pos.x))).and_capture());
                }
                if pos.y >= RULER_HEIGHT && pos.x < HEADER_WIDTH {
                    let idx = ((pos.y - RULER_HEIGHT) / TRACK_HEIGHT) as usize;
                    if let Some(t) = self.project.tracks.get(idx) {
                        return Some(Action::publish(TimelineMsg::SelectTrack(t.id)).and_capture());
                    }
                }
                if let Some((tid, cid, start)) = self.hit_clip(pos) {
                    let cx = self.tick_to_x(start);
                    state.dragging_clip = Some((tid, cid, pos.x - cx, start));
                    return Some(Action::publish(TimelineMsg::SelectClip(tid, cid)).and_capture());
                } else if pos.y >= RULER_HEIGHT && pos.x >= HEADER_WIDTH {
                    let idx = ((pos.y - RULER_HEIGHT) / TRACK_HEIGHT) as usize;
                    if let Some(t) = self.project.tracks.get(idx) {
                        let start = self.x_to_tick(pos.x);
                        let bar_ticks = self.project.time_sig.0 as i64 * TICKS_PER_QUARTER;
                        let snapped = Tick((start.0 / bar_ticks) * bar_ticks);
                        return Some(
                            Action::publish(TimelineMsg::CreateMidiClip {
                                track: t.id,
                                start: snapped,
                            })
                            .and_capture(),
                        );
                    }
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let pos = cursor.position_in(bounds)?;
                if state.scrubbing_ruler {
                    return Some(Action::publish(TimelineMsg::Seek(self.x_to_tick(pos.x))));
                }
                if let Some((tid, cid, grab_dx, _)) = state.dragging_clip {
                    let new_start = self.x_to_tick(pos.x - grab_dx);
                    return Some(Action::publish(TimelineMsg::DragClipTo {
                        track: tid,
                        clip: cid,
                        start: new_start,
                    }));
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if state.scrubbing_ruler {
                    state.scrubbing_ruler = false;
                    return Some(Action::capture());
                }
                if state.dragging_clip.take().is_some() {
                    return Some(Action::publish(TimelineMsg::EndClipDrag).and_capture());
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
        let vis_beats = ((bounds.width - HEADER_WIDTH).max(0.0)) / self.px_per_beat;
        let vis_start = self.scroll_x_beats;
        let vis_end = vis_start + vis_beats;
        let bpb = self.project.time_sig.0.max(1) as i32;

        // Layer 1: cached grid, ruler, and track lanes
        let grid = self.grid_cache.draw(renderer, bounds.size(), |frame| {
            frame.fill_rectangle(Point::ORIGIN, bounds.size(), theme::BG_WELL);
            frame.fill_rectangle(
                Point::ORIGIN,
                Size::new(bounds.width, RULER_HEIGHT),
                theme::BG_PANEL_ALT,
            );

            // Track lane backgrounds & headers
            for (idx, track) in self.project.tracks.iter().enumerate() {
                let y = RULER_HEIGHT + idx as f32 * TRACK_HEIGHT;
                if y > bounds.height {
                    break;
                }
                let is_sel = self.selected_track == Some(track.id);
                let lane_bg = if is_sel {
                    Color::from_rgb(0.115, 0.132, 0.172)
                } else if idx % 2 == 0 {
                    Color::from_rgb(0.085, 0.094, 0.120)
                } else {
                    Color::from_rgb(0.075, 0.082, 0.106)
                };
                frame.fill_rectangle(
                    Point::new(HEADER_WIDTH, y),
                    Size::new((bounds.width - HEADER_WIDTH).max(0.0), TRACK_HEIGHT),
                    lane_bg,
                );
                frame.fill_rectangle(
                    Point::new(0.0, y),
                    Size::new(HEADER_WIDTH, TRACK_HEIGHT),
                    if is_sel { theme::BG_PANEL_ALT } else { theme::BG_PANEL },
                );
                // Color strip
                frame.fill_rectangle(
                    Point::new(0.0, y),
                    Size::new(5.0, TRACK_HEIGHT),
                    theme::track_color(track.color_index),
                );
                frame.fill_text(Text {
                    content: track.name.clone(),
                    position: Point::new(12.0, y + 12.0),
                    color: theme::TEXT_PRIMARY,
                    size: 13.0.into(),
                    ..Text::default()
                });
                let inst_lbl = track
                    .instrument
                    .as_ref()
                    .map(|d| d.display_name())
                    .unwrap_or_else(|| "Audio".into());
                frame.fill_text(Text {
                    content: inst_lbl,
                    position: Point::new(12.0, y + 32.0),
                    color: theme::TEXT_MUTED,
                    size: 11.0.into(),
                    ..Text::default()
                });
                // Horizontal separator
                frame.stroke(
                    &Path::line(Point::new(0.0, y + TRACK_HEIGHT), Point::new(bounds.width, y + TRACK_HEIGHT)),
                    Stroke::default().with_color(theme::BORDER_SUBTLE).with_width(1.0),
                );
            }

            // Vertical bar & beat gridlines (culled to visible range)
            let first = vis_start.floor() as i32;
            let last = vis_end.ceil() as i32;
            for b in first..=last {
                let x = HEADER_WIDTH + (b as f32 - vis_start) * self.px_per_beat;
                let is_bar = b % bpb == 0;
                let color = if is_bar {
                    Color::from_rgb(0.27, 0.30, 0.38)
                } else {
                    Color::from_rgb(0.15, 0.17, 0.22)
                };
                frame.stroke(
                    &Path::line(Point::new(x, RULER_HEIGHT), Point::new(x, bounds.height)),
                    Stroke::default().with_color(color).with_width(1.0),
                );
                if is_bar {
                    let bar_num = b / bpb + 1;
                    frame.fill_text(Text {
                        content: format!("{bar_num}"),
                        position: Point::new(x + 4.0, 6.0),
                        color: theme::TEXT_MUTED,
                        size: 12.0.into(),
                        ..Text::default()
                    });
                    frame.stroke(
                        &Path::line(Point::new(x, 0.0), Point::new(x, RULER_HEIGHT)),
                        Stroke::default().with_color(theme::BORDER_SUBTLE).with_width(1.0),
                    );
                }
            }
            // Header divider
            frame.stroke(
                &Path::line(Point::new(HEADER_WIDTH, 0.0), Point::new(HEADER_WIDTH, bounds.height)),
                Stroke::default().with_color(theme::BORDER_SUBTLE).with_width(1.0),
            );
            frame.fill_text(Text {
                content: "TRACKS".into(),
                position: Point::new(12.0, 7.0),
                color: theme::TEXT_MUTED,
                size: 11.0.into(),
                ..Text::default()
            });
        });

        // Layer 2: cached clips layer (culled to visible range)
        let clips = self.clips_cache.draw(renderer, bounds.size(), |frame| {
            for (idx, track) in self.project.tracks.iter().enumerate() {
                let y = RULER_HEIGHT + idx as f32 * TRACK_HEIGHT + 4.0;
                let h = TRACK_HEIGHT - 8.0;
                if y > bounds.height {
                    break;
                }
                let base_color = theme::track_color(track.color_index);

                // Detect audio clip overlaps for visual warning badge
                let mut audio_spans: Vec<(f32, f32, ClipId)> = track
                    .clips
                    .iter()
                    .filter(|c| matches!(c, Clip::Audio { .. }))
                    .map(|c| {
                        let s = c.start().as_beats_f64() as f32;
                        (s, s + self.clip_len_beats(c), c.id())
                    })
                    .collect();
                audio_spans.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut overlapping: Vec<(f32, f32)> = Vec::new();
                for i in 0..audio_spans.len().saturating_sub(1) {
                    if audio_spans[i].1 > audio_spans[i + 1].0 {
                        overlapping.push((audio_spans[i + 1].0, audio_spans[i].1.min(audio_spans[i + 1].1)));
                    }
                }

                for clip in &track.clips {
                    let s_beats = clip.start().as_beats_f64() as f32;
                    let len_beats = self.clip_len_beats(clip);
                    if s_beats + len_beats < vis_start || s_beats > vis_end {
                        continue;
                    }
                    let x = HEADER_WIDTH + (s_beats - vis_start) * self.px_per_beat;
                    let w = (len_beats * self.px_per_beat).max(8.0);
                    let clipped_x = x.max(HEADER_WIDTH);
                    let clipped_w = (x + w - clipped_x).max(0.0);
                    if clipped_w <= 0.0 {
                        continue;
                    }
                    let selected = self.selected_clip == Some(clip.id());

                    // Clip body
                    frame.fill_rectangle(
                        Point::new(clipped_x, y),
                        Size::new(clipped_w, h),
                        Color { a: 0.24, ..base_color },
                    );
                    // Title strip
                    frame.fill_rectangle(
                        Point::new(clipped_x, y),
                        Size::new(clipped_w, 16.0),
                        Color { a: if selected { 0.85 } else { 0.58 }, ..base_color },
                    );
                    frame.fill_text(Text {
                        content: if clip.name().is_empty() {
                            match clip {
                                Clip::Midi { .. } => "MIDI".into(),
                                Clip::Audio { .. } => "Audio".into(),
                            }
                        } else {
                            clip.name().to_string()
                        },
                        position: Point::new(clipped_x + 5.0, y + 2.0),
                        color: Color::from_rgb(0.05, 0.06, 0.08),
                        size: 11.0.into(),
                        ..Text::default()
                    });

                    // Mini content preview
                    match clip {
                        Clip::Midi { notes, length, .. } => {
                            let clip_len = length.0.max(1) as f32;
                            for n in notes {
                                let nx = x + (n.start.0 as f32 / clip_len) * w;
                                let nw = ((n.length.0 as f32 / clip_len) * w).max(2.0);
                                if nx + nw < HEADER_WIDTH || nx > bounds.width {
                                    continue;
                                }
                                let ny = y + 19.0 + (1.0 - (n.pitch as f32 - 30.0).clamp(0.0, 60.0) / 60.0) * (h - 24.0);
                                frame.fill_rectangle(
                                    Point::new(nx.max(HEADER_WIDTH), ny),
                                    Size::new(nw.min(bounds.width - nx.max(HEADER_WIDTH)), 3.0),
                                    if n.muted {
                                        Color::from_rgba(0.6, 0.6, 0.6, 0.4)
                                    } else {
                                        Color { a: 0.9, ..base_color }
                                    },
                                );
                            }
                        }
                        Clip::Audio {
                            asset,
                            source_offset,
                            source_length,
                            ..
                        } => {
                            if let Some(pk) = self.peaks.get(asset)
                                && !pk.buckets.is_empty()
                            {
                                let mid_y = y + 16.0 + (h - 16.0) * 0.5;
                                let amp_h = (h - 20.0) * 0.46;
                                let cols = clipped_w as usize;
                                for c in (0..cols).step_by(2) {
                                    let px = clipped_x + c as f32;
                                    let frac = ((px - x) / w).clamp(0.0, 1.0);
                                    let frame_idx = *source_offset as f32 + frac * (*source_length as f32);
                                    let bi = (frame_idx as usize / pk.samples_per_bucket)
                                        .min(pk.buckets.len() - 1);
                                    let (mn, mx) = pk.buckets[bi];
                                    let y1 = mid_y - mx * amp_h;
                                    let y2 = mid_y - mn * amp_h;
                                    frame.stroke(
                                        &Path::line(Point::new(px, y1), Point::new(px, y2.max(y1 + 1.0))),
                                        Stroke::default()
                                            .with_color(Color { a: 0.85, ..base_color })
                                            .with_width(1.5),
                                    );
                                }
                            }
                        }
                    }

                    // Selection border
                    frame.stroke(
                        &Path::rectangle(Point::new(clipped_x, y), Size::new(clipped_w, h)),
                        Stroke::default()
                            .with_color(if selected { Color::WHITE } else { base_color })
                            .with_width(if selected { 2.0 } else { 1.0 }),
                    );
                }

                // Mark audio clip overlap takeover zones in amber.
                for (os, oe) in overlapping {
                    if oe < vis_start || os > vis_end {
                        continue;
                    }
                    let ox = (HEADER_WIDTH + (os - vis_start) * self.px_per_beat).max(HEADER_WIDTH);
                    let ow = ((oe - os) * self.px_per_beat).max(4.0);
                    frame.fill_rectangle(
                        Point::new(ox, y),
                        Size::new(ow, h),
                        Color::from_rgba(0.96, 0.68, 0.18, 0.25),
                    );
                    frame.stroke(
                        &Path::line(Point::new(ox, y), Point::new(ox, y + h)),
                        Stroke::default().with_color(theme::ACCENT_AMBER).with_width(2.0),
                    );
                }
            }
        });

        // Layer 3: uncached dynamic playhead + loop region overlay
        let mut dyn_frame = Frame::new(renderer, bounds.size());
        if self.project.loop_enabled {
            let ls = self.tick_to_x(self.project.loop_start).max(HEADER_WIDTH);
            let le = self.tick_to_x(self.project.loop_end).min(bounds.width);
            if le > ls {
                dyn_frame.fill_rectangle(
                    Point::new(ls, 0.0),
                    Size::new(le - ls, 6.0),
                    theme::ACCENT_AMBER,
                );
                dyn_frame.fill_rectangle(
                    Point::new(ls, RULER_HEIGHT),
                    Size::new(le - ls, (bounds.height - RULER_HEIGHT).max(0.0)),
                    Color::from_rgba(0.96, 0.68, 0.18, 0.05),
                );
            }
        }
        let ph_x = self.tick_to_x(self.playhead_tick);
        if ph_x >= HEADER_WIDTH && ph_x <= bounds.width {
            dyn_frame.stroke(
                &Path::line(Point::new(ph_x, 0.0), Point::new(ph_x, bounds.height)),
                Stroke::default().with_color(theme::ACCENT_RED).with_width(2.0),
            );
            dyn_frame.fill_rectangle(
                Point::new(ph_x - 4.0, 0.0),
                Size::new(8.0, 8.0),
                theme::ACCENT_RED,
            );
        }

        vec![grid, clips, dyn_frame.into_geometry()]
    }
}
