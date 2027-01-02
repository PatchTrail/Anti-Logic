//! Logic Pro-inspired multi-track timeline canvas with separate cached layers for
//! grid/headers, rounded regions, and dynamic playhead/cycle bar.
//! Supports accurate time signatures (4/4, 3/4, 6/8), inline track M/S toggles,
//! instrument vector icons, waveform peaks, and overlap warnings.

use crate::icons::{IconKind, draw_icon};
use crate::theme;
use daw_core::{AssetKind, Clip, ClipId, DeviceKind, Project, TICKS_PER_QUARTER, TempoMap, Tick, TrackId};
use iced::mouse;
use iced::widget::canvas::{self, Action, Cache, Event, Frame, Geometry, LineJoin, Path, Stroke, Text};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme};
use std::collections::HashMap;

pub const RULER_HEIGHT: f32 = 30.0;
pub const TRACK_HEIGHT: f32 = 70.0;
pub const HEADER_WIDTH: f32 = 184.0;

#[derive(Debug, Clone)]
pub enum TimelineMsg {
    Seek(Tick),
    SetLoopRange { start: Tick, end: Tick },
    ClearLoop,
    SelectTrack(TrackId),
    ToggleMute(TrackId),
    ToggleSolo(TrackId),
    ToggleLock(TrackId),
    ToggleArm(TrackId),
    SelectClip(TrackId, ClipId),
    OpenClipMenu { track: TrackId, clip: ClipId, x: f32, y: f32 },
    DeleteClip(TrackId, ClipId),
    DragClipTo { track: TrackId, clip: ClipId, start: Tick },
    ResizeClipLeft { track: TrackId, clip: ClipId, target_tick: Tick },
    ResizeClipRight { track: TrackId, clip: ClipId, target_tick: Tick },
    SetClipFade { track: TrackId, clip: ClipId, fade_in: Tick, fade_out: Tick },
    SetClipGain { track: TrackId, clip: ClipId, gain_db: f32 },
    SlipAudioClip { track: TrackId, clip: ClipId, source_offset: u64 },
    EndClipDrag,
    CreateMidiClip { track: TrackId, start: Tick },
    ScrollX(f32),
    ScrollY(f32),
    ZoomDelta(f32),
    OverviewJump { center_beats: f32 },
    OverviewSeek(Tick),
}

/// Adobe Audition-style full-arrangement overview minimap showing all tracks,
/// regions, loop range, playhead, and the currently visible timeline viewport box.
#[derive(Default)]
pub struct OverviewState {
    dragging: bool,
}

pub struct TimelineOverviewCanvas<'a> {
    pub project: &'a Project,
    pub tempo_map: &'a TempoMap,
    pub sample_rate: u32,
    pub playhead_tick: Tick,
    pub scroll_x_beats: f32,
    pub visible_beats: f32,
    pub total_beats: f32,
}

impl<'a> TimelineOverviewCanvas<'a> {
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
}

impl<'a> canvas::Program<TimelineMsg> for TimelineOverviewCanvas<'a> {
    type State = OverviewState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<TimelineMsg>> {
        let total = self.total_beats.max(8.0);
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                let pos = cursor.position_in(bounds)?;
                let frac = (pos.x / bounds.width.max(1.0)).clamp(0.0, 1.0);
                let tick = Tick::from_beats_f64((frac * total) as f64);
                return Some(Action::publish(TimelineMsg::OverviewSeek(tick)).and_capture());
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let pos = cursor.position_in(bounds)?;
                state.dragging = true;
                let frac = (pos.x / bounds.width.max(1.0)).clamp(0.0, 1.0);
                return Some(Action::publish(TimelineMsg::OverviewJump { center_beats: frac * total }).and_capture());
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if state.dragging
                    && let Some(pos) = cursor.position_in(bounds)
                {
                    let frac = (pos.x / bounds.width.max(1.0)).clamp(0.0, 1.0);
                    return Some(Action::publish(TimelineMsg::OverviewJump { center_beats: frac * total }));
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if state.dragging {
                    state.dragging = false;
                    return Some(Action::capture());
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
        let w = bounds.width.max(1.0);
        let h = bounds.height.max(1.0);
        let total = self.total_beats.max(8.0);

        frame.fill(&rounded_rect(0.0, 0.0, w, h, 4.0), theme::bg_lcd());

        // Bar grid ticks across the whole song
        let num = self.project.time_sig.0.max(1) as f32;
        let den = self.project.time_sig.1.max(1) as f32;
        let bpb = (num * 4.0 / den).max(1.0);
        let bars = (total / bpb).ceil() as i32;
        for b in 0..=bars {
            let x = (b as f32 * bpb / total) * w;
            frame.stroke(
                &Path::line(Point::new(x, 0.0), Point::new(x, h)),
                Stroke::default()
                    .with_color(Color::from_rgba(1.0, 1.0, 1.0, 0.06))
                    .with_width(1.0),
            );
            if bars <= 32 || b % 4 == 0 {
                frame.fill_text(Text {
                    content: format!("{}", b + 1),
                    position: Point::new(x + 2.0, 1.0),
                    color: Color::from_rgba(0.65, 0.72, 0.78, 0.45),
                    size: 10.5.into(),
                    font: theme::FONT,
                    ..Text::default()
                });
            }
        }

        // Miniature track region lanes
        let n_tracks = self.project.tracks.len().max(1) as f32;
        let lane_h = ((h - 10.0) / n_tracks).max(2.0);
        for (idx, track) in self.project.tracks.iter().enumerate() {
            let y = 9.0 + idx as f32 * lane_h;
            let accent = theme::track_color(track.color_index);
            for clip in &track.clips {
                let s = clip.start().as_beats_f64() as f32;
                let len = self.clip_len_beats(clip);
                let cx = (s / total) * w;
                let cw = ((len / total) * w).max(2.0);
                frame.fill_rectangle(
                    Point::new(cx, y),
                    Size::new(cw, (lane_h - 0.8).max(1.6)),
                    Color { a: if track.strip.muted { 0.25 } else { 0.78 }, ..accent },
                );
            }
        }

        // Loop range highlight along top edge
        if self.project.loop_enabled {
            let ls = (self.project.loop_start.as_beats_f64() as f32 / total) * w;
            let le = (self.project.loop_end.as_beats_f64() as f32 / total) * w;
            if le > ls {
                frame.fill_rectangle(Point::new(ls, 0.0), Size::new(le - ls, 3.0), theme::accent_yellow());
            }
        }

        // Current viewport box (bright translucent frame like Adobe Audition)
        let (vx0, vw) = minimap_viewport_rect(self.scroll_x_beats, self.visible_beats, total, w);
        let vp_rect = rounded_rect(vx0 + 0.5, 1.0, (vw - 1.0).max(0.0), h - 2.0, 3.0);
        frame.fill(&vp_rect, Color::from_rgba(0.88, 0.94, 1.0, 0.12));
        frame.stroke(
            &vp_rect,
            Stroke::default().with_color(Color::from_rgba(0.88, 0.94, 1.0, 0.82)).with_width(1.4),
        );

        // Playhead line
        let ph_x = (self.playhead_tick.as_beats_f64() as f32 / total).clamp(0.0, 1.0) * w;
        frame.stroke(
            &Path::line(Point::new(ph_x, 0.0), Point::new(ph_x, h)),
            Stroke::default().with_color(theme::accent_red()).with_width(1.5),
        );

        frame.stroke(
            &rounded_rect(0.5, 0.5, w - 1.0, h - 1.0, 4.0),
            Stroke::default().with_color(theme::border_subtle()).with_width(1.0),
        );

        vec![frame.into_geometry()]
    }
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
enum LoopDrag {
    #[default]
    None,
    ResizeStart,
    ResizeEnd,
    Slide { offset_ticks: i64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClipHitZone {
    Body,
    GhostRepeat,
    LeftEdge,
    RightEdge,
    FadeInHandle,
    FadeOutHandle,
    GainLine,
}

#[derive(Default)]
enum ClipDragMode {
    #[default]
    None,
    Move { track: TrackId, clip: ClipId, grab_dx: f32 },
    ResizeLeft { track: TrackId, clip: ClipId },
    ResizeRight { track: TrackId, clip: ClipId },
    FadeIn { track: TrackId, clip: ClipId },
    FadeOut { track: TrackId, clip: ClipId },
    GainLine { track: TrackId, clip: ClipId },
    Slip { track: TrackId, clip: ClipId, grab_x: f32, start_offset: u64, source_len: u64, clip_w: f32, reversed: bool },
}

#[derive(Default)]
pub struct TimelineInteraction {
    clip_drag: ClipDragMode,
    /// Where the mouse went down, until it moved far enough to mean a drag.
    press_x: Option<f32>,
    scrubbing_ruler: bool,
    loop_drag: LoopDrag,
    last_empty_click: Option<(TrackId, std::time::Instant)>,
}

/// Non-destructive Adobe Premiere-style trim for a MIDI clip.
/// Notes remain untouched inside the clip; trimming the left edge slides `content_offset_ticks`
/// so dragging either corner back out restores hidden notes cleanly.
pub(crate) fn trim_midi_clip(
    start: Tick,
    length: Tick,
    content_offset: Tick,
    target_tick: Tick,
    is_left: bool,
) -> (Tick, Tick, Tick) {
    const MIN_LEN: i64 = 240; // 1/16 note
    if is_left {
        let min_delta = (-content_offset.0).max(-start.0);
        let max_delta = (length.0 - MIN_LEN).max(0);
        let delta = (target_tick.0 - start.0).clamp(min_delta, max_delta);
        (
            Tick(start.0 + delta),
            Tick(length.0 - delta),
            Tick(content_offset.0 + delta),
        )
    } else {
        let new_len = (target_tick.0 - start.0).max(MIN_LEN);
        (start, Tick(new_len), content_offset)
    }
}

/// Non-destructive trim/restore for an Audio clip clamped to its full source buffer `[0, total_frames]`.
/// Reversed clips play their source window back to front, so each timeline edge owns the opposite source end.
#[allow(clippy::too_many_arguments)]
pub(crate) fn trim_audio_clip(
    start: Tick,
    source_offset: u64,
    source_length: u64,
    total_frames: u64,
    target_tick: Tick,
    tempo_map: &TempoMap,
    sample_rate: u32,
    is_left: bool,
    reversed: bool,
) -> (Tick, u64, u64) {
    const MIN_FRAMES: u64 = 256;
    if total_frames <= MIN_FRAMES {
        return (start, source_offset, source_length);
    }
    let start_s = tempo_map.tick_to_samples(start, sample_rate);
    let target_s = tempo_map.tick_to_samples(Tick(target_tick.0.max(0)), sample_rate);
    if is_left {
        let hidden = if reversed {
            total_frames.saturating_sub(source_offset + source_length)
        } else {
            source_offset
        };
        let min_delta = -(hidden as i64).min(start_s as i64);
        let max_delta = (source_length.saturating_sub(MIN_FRAMES)) as i64;
        let delta = (target_s as i64 - start_s as i64).clamp(min_delta, max_delta);
        let new_start_s = (start_s as i64 + delta).max(0) as u64;
        let new_off = if reversed {
            source_offset
        } else {
            (source_offset as i64 + delta).max(0) as u64
        };
        let new_len = (source_length as i64 - delta).max(MIN_FRAMES as i64) as u64;
        let new_tick = tempo_map.samples_to_tick(new_start_s, sample_rate);
        (new_tick, new_off, new_len.min(total_frames.saturating_sub(new_off)))
    } else {
        let desired = target_s.saturating_sub(start_s);
        if reversed {
            let src_end = (source_offset + source_length).min(total_frames);
            let new_len = desired.clamp(MIN_FRAMES, src_end.max(MIN_FRAMES));
            return (start, src_end.saturating_sub(new_len), new_len);
        }
        let avail = total_frames.saturating_sub(source_offset).max(MIN_FRAMES);
        let new_len = desired.clamp(MIN_FRAMES, avail);
        (start, source_offset, new_len)
    }
}

/// Source offset for an Alt-drag slip so the audible content follows the cursor by `drag_frames`
/// (positive = rightward). The caller clamps the upper bound to the asset length.
pub(crate) fn slip_source_offset(start_offset: u64, drag_frames: i64, reversed: bool) -> u64 {
    let delta = if reversed { drag_frames } else { -drag_frames };
    (start_offset as i64 + delta).max(0) as u64
}

/// Snap a resized or slid loop range to bar boundaries, enforcing at least one full bar.
pub(crate) fn snap_loop_resize(
    cur_start: Tick,
    cur_end: Tick,
    target_tick: Tick,
    ticks_per_bar: i64,
    is_start: bool,
) -> (Tick, Tick) {
    let bar = ticks_per_bar.max(TICKS_PER_QUARTER);
    let snapped = ((target_tick.0 + bar / 2) / bar).max(0) * bar;
    if is_start {
        let max_s = (cur_end.0 - bar).max(0);
        (Tick(snapped.min(max_s)), cur_end)
    } else {
        let min_e = cur_start.0 + bar;
        (cur_start, Tick(snapped.max(min_e)))
    }
}

pub(crate) fn slide_loop_range(
    orig_len_ticks: i64,
    raw_start_ticks: i64,
    ticks_per_bar: i64,
) -> (Tick, Tick) {
    let bar = ticks_per_bar.max(TICKS_PER_QUARTER);
    let len = orig_len_ticks.max(bar);
    let start = ((raw_start_ticks.max(0) + bar / 2) / bar) * bar;
    (Tick(start), Tick(start + len))
}

/// Lightweight rolling waveform preview rendered on the uncached Timeline overlay layer
/// while live microphone recording is in progress (zero grid/region cache invalidation).
pub struct LiveRecordingPreview<'a> {
    pub track_id: TrackId,
    pub start_tick: Tick,
    pub end_tick: Tick,
    pub bins: &'a [f32],
}

pub struct TimelineCanvas<'a> {
    pub project: &'a Project,
    pub tempo_map: &'a TempoMap,
    pub sample_rate: u32,
    pub playhead_tick: Tick,
    pub recording: bool,
    pub selected_track: Option<TrackId>,
    pub armed_tracks: &'a [TrackId],
    pub selected_clip: Option<ClipId>,
    pub modifiers: iced::keyboard::Modifiers,
    pub scroll_x_beats: f32,
    pub scroll_y_px: f32,
    pub px_per_beat: f32,
    pub grid_cache: &'a Cache,
    pub clips_cache: &'a Cache,
    pub peaks: &'a HashMap<daw_core::AssetId, WaveformPeaks>,
    pub live_rec_preview: Option<LiveRecordingPreview<'a>>,
    pub tour_highlight_loop: bool,
}

/// Conservatively truncate `s` to stay strictly inside `max_px` for proportional UI canvas fonts.
pub(crate) fn truncate_canvas_text(s: &str, max_px: f32, font_px: f32) -> String {
    let avg_w = (font_px * 0.58).max(4.0);
    let max_chars = (max_px / avg_w).floor().max(0.0) as usize;
    if max_chars == 0 {
        return String::new();
    }
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else if max_chars <= 1 {
        "…".to_string()
    } else {
        let mut out: String = s.chars().take(max_chars - 1).collect();
        out.push('…');
        out
    }
}

/// Compute safe `(x, width)` for the minimap viewport frame without panicking when
/// `scroll_x_beats` exceeds `total_beats` (e.g. switching to a shorter song) or on narrow views.
fn minimap_viewport_rect(scroll_x_beats: f32, visible_beats: f32, total_beats: f32, w: f32) -> (f32, f32) {
    if !w.is_finite() || w <= 0.0 || !total_beats.is_finite() || total_beats <= 0.0 {
        return (0.0, 0.0);
    }
    let min_vw = 10.0_f32.min(w);
    let vis = if visible_beats.is_finite() { visible_beats.max(0.0) } else { 0.0 };
    let vw = ((vis / total_beats) * w).clamp(min_vw, w);
    let scr = if scroll_x_beats.is_finite() { scroll_x_beats } else { 0.0 };
    let max_x = (w - vw).max(0.0);
    let vx0 = ((scr / total_beats) * w).clamp(0.0, max_x);
    (vx0, vw)
}

fn fade_handle_xs(x: f32, w: f32, fi_t: f32, fo_t: f32, clip_len_ticks: f32) -> (f32, f32) {
    if !w.is_finite() || w <= 10.0 || !clip_len_ticks.is_finite() || clip_len_ticks <= 0.0 {
        let mid = x + w.max(0.0) * 0.5;
        return (mid, mid);
    }
    let lo = x + 5.0;
    let hi = (x + w - 5.0).max(lo);
    let mut fi_hx = (x + (fi_t / clip_len_ticks) * w).clamp(lo, hi);
    let mut fo_hx = (x + w - (fo_t / clip_len_ticks) * w).clamp(lo, hi);
    // Keep handles visually separated so neither ever hides underneath the other
    if fo_hx - fi_hx < 10.0 {
        let mid = 0.5 * (fi_hx + fo_hx);
        fi_hx = (mid - 5.0).max(lo);
        fo_hx = (mid + 5.0).min(hi);
    }
    (fi_hx, fo_hx)
}

fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Path {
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

fn rounded_top_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Path {
    let r = r.min(w * 0.5).min(h).max(0.0);
    Path::new(|b| {
        b.move_to(Point::new(x + r, y));
        b.line_to(Point::new(x + w - r, y));
        b.quadratic_curve_to(Point::new(x + w, y), Point::new(x + w, y + r));
        b.line_to(Point::new(x + w, y + h));
        b.line_to(Point::new(x, y + h));
        b.line_to(Point::new(x, y + r));
        b.quadratic_curve_to(Point::new(x, y), Point::new(x + r, y));
        b.close();
    })
}

fn track_icon_kind(track: &daw_core::Track) -> IconKind {
    match track.instrument.as_ref().map(|d| &d.kind) {
        Some(DeviceKind::BuiltinSynth(_)) => IconKind::SynthWave,
        Some(DeviceKind::DrumSampler { .. }) => IconKind::DrumPads,
        Some(DeviceKind::SoundFont { .. }) => IconKind::SoundFontKeys,
        Some(DeviceKind::Clap { .. }) => IconKind::ClapPlug,
        _ => IconKind::AudioWave,
    }
}

fn mute_btn_rect(y: f32) -> Rectangle {
    Rectangle::new(Point::new(42.0, y + 43.0), Size::new(20.0, 18.0))
}

fn solo_btn_rect(y: f32) -> Rectangle {
    Rectangle::new(Point::new(64.0, y + 43.0), Size::new(20.0, 18.0))
}

fn lock_btn_rect(y: f32) -> Rectangle {
    Rectangle::new(Point::new(86.0, y + 43.0), Size::new(20.0, 18.0))
}

fn arm_btn_rect(y: f32) -> Rectangle {
    Rectangle::new(Point::new(108.0, y + 43.0), Size::new(20.0, 18.0))
}

impl<'a> TimelineCanvas<'a> {
    /// Quarter-note beats per musical bar (e.g. 4/4 -> 4.0, 3/4 -> 3.0, 6/8 -> 3.0).
    fn qbeats_per_bar(&self) -> f32 {
        let num = self.project.time_sig.0.max(1) as f32;
        let den = self.project.time_sig.1.max(1) as f32;
        (num * 4.0 / den).max(1.0)
    }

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
        let snapped = (beats * 4.0).round() / 4.0;
        Tick::from_beats_f64(snapped as f64)
    }

    fn tick_to_x(&self, tick: Tick) -> f32 {
        HEADER_WIDTH + (tick.as_beats_f64() as f32 - self.scroll_x_beats) * self.px_per_beat
    }

    fn hit_clip(&self, pos: Point) -> Option<(TrackId, ClipId, Tick)> {
        self.hit_clip_zone(pos).map(|(tid, cid, start, _)| (tid, cid, start))
    }

    fn hit_clip_zone(&self, pos: Point) -> Option<(TrackId, ClipId, Tick, ClipHitZone)> {
        if pos.x < HEADER_WIDTH || pos.y < RULER_HEIGHT {
            return None;
        }
        let track_idx = ((pos.y - RULER_HEIGHT + self.scroll_y_px) / TRACK_HEIGHT) as usize;
        let track = self.project.tracks.get(track_idx)?;
        let y_top = RULER_HEIGHT + track_idx as f32 * TRACK_HEIGHT + 4.0 - self.scroll_y_px;
        for clip in track.clips.iter().rev() {
            let cx = self.tick_to_x(clip.start());
            let cw = (self.clip_len_beats(clip) * self.px_per_beat).max(8.0);
            if pos.x >= cx - 3.0 && pos.x <= cx + cw + 3.0 {
                // Fade handles sit just under the top title strip of wide clips
                if cw >= 36.0 {
                    let clip_len_ticks = (self.clip_len_beats(clip) * TICKS_PER_QUARTER as f32).max(1.0);
                    let mut fi_t = clip.fade_in_ticks().0.max(0) as f32;
                    let mut fo_t = clip.fade_out_ticks().0.max(0) as f32;
                    if fi_t + fo_t > clip_len_ticks {
                        let s = clip_len_ticks / (fi_t + fo_t);
                        fi_t *= s;
                        fo_t *= s;
                    }
                    let hy = y_top + 18.0;
                    let (fi_hx, fo_hx) = fade_handle_xs(cx, cw, fi_t, fo_t, clip_len_ticks);
                    let d_in = (pos.x - fi_hx).hypot(pos.y - hy);
                    let d_out = (pos.x - fo_hx).hypot(pos.y - hy);
                    if d_in.min(d_out) <= 12.0 {
                        let zone = if d_in <= d_out {
                            ClipHitZone::FadeInHandle
                        } else {
                            ClipHitZone::FadeOutHandle
                        };
                        return Some((track.id, clip.id(), clip.start(), zone));
                    }
                }
                let edge_tol = (cw * 0.25).clamp(4.0, 8.0);
                if pos.x <= cx + edge_tol {
                    return Some((track.id, clip.id(), clip.start(), ClipHitZone::LeftEdge));
                }
                if pos.x >= cx + cw - edge_tol {
                    return Some((track.id, clip.id(), clip.start(), ClipHitZone::RightEdge));
                }
                if matches!(clip, Clip::Audio { .. }) && cw >= 40.0 {
                    let g_top = y_top + 20.0;
                    let g_bot = y_top + (TRACK_HEIGHT - 8.0) - 4.0;
                    let gy = crate::waveform_view::gain_db_to_y(clip.gain_db(), g_top, g_bot);
                    if (pos.y - gy).abs() <= 5.0 {
                        return Some((track.id, clip.id(), clip.start(), ClipHitZone::GainLine));
                    }
                }
                if pos.x >= cx && pos.x <= cx + cw {
                    return Some((track.id, clip.id(), clip.start(), ClipHitZone::Body));
                }
            }
            // Also hit-test ghost loop repeats so clicking/right-clicking selects the parent clip
            // instead of accidentally creating a destructive new clip on top of the loop.
            if clip.loop_enabled() {
                let len_beats = self.clip_len_beats(clip);
                if len_beats > 0.01 {
                    let song_end = self.project.end_tick(self.tempo_map, self.sample_rate);
                    let src_len_ticks = Tick((len_beats * TICKS_PER_QUARTER as f32).round().max(1.0) as i64);
                    let stop_tick = daw_core::clip_loop_stop_tick(
                        track,
                        clip.id(),
                        clip.start(),
                        src_len_ticks,
                        song_end,
                    );
                    let gx_start = self.tick_to_x(Tick(clip.start().0 + src_len_ticks.0));
                    let gx_end = self.tick_to_x(stop_tick);
                    if pos.x >= gx_start && pos.x <= gx_end {
                        return Some((track.id, clip.id(), clip.start(), ClipHitZone::GhostRepeat));
                    }
                }
            }
        }
        None
    }

    fn max_scroll_y(&self, bounds: Rectangle) -> f32 {
        let total_h = self.project.tracks.len() as f32 * TRACK_HEIGHT;
        let view_h = (bounds.height - RULER_HEIGHT).max(1.0);
        (total_h - view_h + 12.0).max(0.0)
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
                if cursor.position_in(bounds).is_some() {
                    let (dx, dy) = match delta {
                        mouse::ScrollDelta::Lines { x, y } => (-*x * 2.0, -*y * 42.0),
                        mouse::ScrollDelta::Pixels { x, y } => (-*x / 48.0, -*y),
                    };
                    if self.modifiers.control() && dy.abs() > 0.01 {
                        let factor = if dy < 0.0 { 1.15 } else { 1.0 / 1.15 };
                        return Some(Action::publish(TimelineMsg::ZoomDelta(factor)).and_capture());
                    }
                    if dx.abs() > 0.01 {
                        let next = (self.scroll_x_beats + dx).max(0.0);
                        return Some(Action::publish(TimelineMsg::ScrollX(next)).and_capture());
                    }
                    if self.modifiers.shift() && dy.abs() > 0.01 {
                        let next = (self.scroll_x_beats + dy / 28.0).max(0.0);
                        return Some(Action::publish(TimelineMsg::ScrollX(next)).and_capture());
                    }
                    let max_y = self.max_scroll_y(bounds);
                    if max_y > 0.0 && dy.abs() > 0.01 {
                        let next_y = (self.scroll_y_px + dy).clamp(0.0, max_y);
                        return Some(Action::publish(TimelineMsg::ScrollY(next_y)).and_capture());
                    }
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                let pos = cursor.position_in(bounds)?;
                if pos.y <= 16.0
                    && self.project.loop_enabled
                    && self.project.loop_end.0 > self.project.loop_start.0
                {
                    let ls = self.tick_to_x(self.project.loop_start);
                    let le = self.tick_to_x(self.project.loop_end);
                    if pos.x >= ls.max(HEADER_WIDTH) - 4.0 && pos.x <= le + 4.0 {
                        return Some(Action::publish(TimelineMsg::ClearLoop).and_capture());
                    }
                }
                if let Some((tid, cid, _)) = self.hit_clip(pos) {
                    return Some(
                        Action::publish(TimelineMsg::OpenClipMenu {
                            track: tid,
                            clip: cid,
                            x: pos.x,
                            y: pos.y,
                        })
                        .and_capture(),
                    );
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let pos = cursor.position_in(bounds)?;
                if pos.y < RULER_HEIGHT && pos.x >= HEADER_WIDTH {
                    if pos.y <= 15.0
                        && self.project.loop_enabled
                        && self.project.loop_end.0 > self.project.loop_start.0
                    {
                        let ls = self.tick_to_x(self.project.loop_start);
                        let le = self.tick_to_x(self.project.loop_end);
                        let edge_tol = ((le - ls) * 0.25).clamp(4.0, 8.0);
                        if (pos.x - ls).abs() <= edge_tol && pos.x >= HEADER_WIDTH - 4.0 {
                            state.loop_drag = LoopDrag::ResizeStart;
                            return Some(Action::capture());
                        }
                        if (pos.x - le).abs() <= edge_tol {
                            state.loop_drag = LoopDrag::ResizeEnd;
                            return Some(Action::capture());
                        }
                        if pos.x > ls && pos.x < le {
                            let grab = self.x_to_tick(pos.x).0 - self.project.loop_start.0;
                            state.loop_drag = LoopDrag::Slide { offset_ticks: grab };
                            return Some(Action::capture());
                        }
                    }
                    state.scrubbing_ruler = true;
                    return Some(Action::publish(TimelineMsg::Seek(self.x_to_tick(pos.x))).and_capture());
                }
                if pos.y >= RULER_HEIGHT && pos.x < HEADER_WIDTH {
                    let idx = ((pos.y - RULER_HEIGHT + self.scroll_y_px) / TRACK_HEIGHT) as usize;
                    if let Some(t) = self.project.tracks.get(idx) {
                        let y = RULER_HEIGHT + idx as f32 * TRACK_HEIGHT - self.scroll_y_px;
                        let mr = mute_btn_rect(y);
                        if mr.y >= RULER_HEIGHT && mr.contains(pos) {
                            return Some(Action::publish(TimelineMsg::ToggleMute(t.id)).and_capture());
                        }
                        let sr = solo_btn_rect(y);
                        if sr.y >= RULER_HEIGHT && sr.contains(pos) {
                            return Some(Action::publish(TimelineMsg::ToggleSolo(t.id)).and_capture());
                        }
                        let lr = lock_btn_rect(y);
                        if lr.y >= RULER_HEIGHT && lr.contains(pos) {
                            return Some(Action::publish(TimelineMsg::ToggleLock(t.id)).and_capture());
                        }
                        let ar = arm_btn_rect(y);
                        if ar.y >= RULER_HEIGHT && ar.contains(pos) {
                            return Some(Action::publish(TimelineMsg::ToggleArm(t.id)).and_capture());
                        }
                        return Some(Action::publish(TimelineMsg::SelectTrack(t.id)).and_capture());
                    }
                }
                if let Some((tid, cid, start, zone)) = self.hit_clip_zone(pos) {
                    let is_locked = self.project.tracks.iter().any(|t| t.id == tid && t.locked);
                    if !is_locked {
                        state.clip_drag = match zone {
                            ClipHitZone::LeftEdge => ClipDragMode::ResizeLeft { track: tid, clip: cid },
                            ClipHitZone::RightEdge => ClipDragMode::ResizeRight { track: tid, clip: cid },
                            ClipHitZone::FadeInHandle => ClipDragMode::FadeIn { track: tid, clip: cid },
                            ClipHitZone::FadeOutHandle => ClipDragMode::FadeOut { track: tid, clip: cid },
                            ClipHitZone::GainLine => ClipDragMode::GainLine { track: tid, clip: cid },
                            ClipHitZone::GhostRepeat => ClipDragMode::None,
                            ClipHitZone::Body => {
                                if self.modifiers.alt()
                                    && let Some(Clip::Audio { source_offset, source_length, reversed, .. }) = self
                                        .project
                                        .tracks
                                        .iter()
                                        .find(|t| t.id == tid)
                                        .and_then(|t| t.clips.iter().find(|c| c.id() == cid))
                                {
                                    let cw = (self
                                        .project
                                        .tracks
                                        .iter()
                                        .find(|t| t.id == tid)
                                        .and_then(|t| t.clips.iter().find(|c| c.id() == cid))
                                        .map(|c| self.clip_len_beats(c))
                                        .unwrap_or(1.0)
                                        * self.px_per_beat)
                                        .max(8.0);
                                    ClipDragMode::Slip {
                                        track: tid,
                                        clip: cid,
                                        grab_x: pos.x,
                                        start_offset: *source_offset,
                                        source_len: *source_length,
                                        clip_w: cw,
                                        reversed: *reversed,
                                    }
                                } else {
                                    let cx = self.tick_to_x(start);
                                    ClipDragMode::Move {
                                        track: tid,
                                        clip: cid,
                                        grab_dx: pos.x - cx,
                                    }
                                }
                            }
                        };
                    }
                    state.last_empty_click = None;
                    state.press_x = Some(pos.x);
                    return Some(Action::publish(TimelineMsg::SelectClip(tid, cid)).and_capture());
                } else if pos.y >= RULER_HEIGHT && pos.x >= HEADER_WIDTH {
                    let idx = ((pos.y - RULER_HEIGHT + self.scroll_y_px) / TRACK_HEIGHT) as usize;
                    if let Some(t) = self.project.tracks.get(idx) {
                        // Double-click empty MIDI lane to create a 1-bar clip (prevents stray clicks
                        // and avoids creating silent MIDI clips on Audio-only or locked tracks).
                        let now = std::time::Instant::now();
                        let is_dbl = state
                            .last_empty_click
                            .is_some_and(|(lt, ts)| lt == t.id && now.duration_since(ts).as_millis() < 420);
                        if is_dbl && !t.locked && t.instrument.is_some() {
                            state.last_empty_click = None;
                            let start = self.x_to_tick(pos.x);
                            let ticks_per_bar = (self.qbeats_per_bar() * TICKS_PER_QUARTER as f32).round() as i64;
                            let snapped = Tick((start.0 / ticks_per_bar) * ticks_per_bar);
                            return Some(
                                Action::publish(TimelineMsg::CreateMidiClip {
                                    track: t.id,
                                    start: snapped,
                                })
                                .and_capture(),
                            );
                        }
                        state.last_empty_click = Some((t.id, now));
                        return Some(Action::publish(TimelineMsg::SelectTrack(t.id)).and_capture());
                    }
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let pos = cursor.position_from(bounds.position())?;
                if !matches!(state.loop_drag, LoopDrag::None) {
                    let bar_ticks = daw_core::ticks_per_bar(self.project.time_sig);
                    let t = self.x_to_tick(pos.x.max(HEADER_WIDTH));
                    let (ns, ne) = match state.loop_drag {
                        LoopDrag::ResizeStart => snap_loop_resize(
                            self.project.loop_start,
                            self.project.loop_end,
                            t,
                            bar_ticks,
                            true,
                        ),
                        LoopDrag::ResizeEnd => snap_loop_resize(
                            self.project.loop_start,
                            self.project.loop_end,
                            t,
                            bar_ticks,
                            false,
                        ),
                        LoopDrag::Slide { offset_ticks } => {
                            let len = self.project.loop_end.0 - self.project.loop_start.0;
                            slide_loop_range(len, t.0 - offset_ticks, bar_ticks)
                        }
                        LoopDrag::None => unreachable!(),
                    };
                    return Some(Action::publish(TimelineMsg::SetLoopRange { start: ns, end: ne }));
                }
                if state.scrubbing_ruler {
                    return Some(Action::publish(TimelineMsg::Seek(self.x_to_tick(pos.x.max(HEADER_WIDTH)))));
                }
                if state.press_x.is_some_and(|x| (pos.x - x).abs() < 4.0) && matches!(state.clip_drag, ClipDragMode::Move { .. }) {
                    return Some(Action::capture()); // a click, so far
                }
                state.press_x = None;
                match state.clip_drag {
                    ClipDragMode::None => {}
                    ClipDragMode::Move { track, clip, grab_dx } => {
                        let new_start = self.x_to_tick(pos.x - grab_dx);
                        return Some(Action::publish(TimelineMsg::DragClipTo {
                            track,
                            clip,
                            start: new_start,
                        }));
                    }
                    ClipDragMode::ResizeLeft { track, clip } => {
                        let target_tick = self.x_to_tick(pos.x.max(HEADER_WIDTH));
                        return Some(Action::publish(TimelineMsg::ResizeClipLeft {
                            track,
                            clip,
                            target_tick,
                        }));
                    }
                    ClipDragMode::ResizeRight { track, clip } => {
                        let target_tick = self.x_to_tick(pos.x.max(HEADER_WIDTH));
                        return Some(Action::publish(TimelineMsg::ResizeClipRight {
                            track,
                            clip,
                            target_tick,
                        }));
                    }
                    ClipDragMode::FadeIn { track, clip } => {
                        if let Some(c) = self
                            .project
                            .tracks
                            .iter()
                            .find(|t| t.id == track)
                            .and_then(|t| t.clips.iter().find(|c| c.id() == clip))
                        {
                            let len_ticks = (self.clip_len_beats(c) * TICKS_PER_QUARTER as f32).round() as i64;
                            let cx = self.tick_to_x(c.start());
                            let cw = (self.clip_len_beats(c) * self.px_per_beat).max(8.0);
                            let frac = ((pos.x - cx) / cw).clamp(0.0, 1.0);
                            let max_fi = (len_ticks - c.fade_out_ticks().0.max(0)).max(0);
                            let fi = Tick(((frac * len_ticks as f32).round() as i64).clamp(0, max_fi));
                            return Some(Action::publish(TimelineMsg::SetClipFade {
                                track,
                                clip,
                                fade_in: fi,
                                fade_out: c.fade_out_ticks(),
                            }));
                        }
                    }
                    ClipDragMode::FadeOut { track, clip } => {
                        if let Some(c) = self
                            .project
                            .tracks
                            .iter()
                            .find(|t| t.id == track)
                            .and_then(|t| t.clips.iter().find(|c| c.id() == clip))
                        {
                            let len_ticks = (self.clip_len_beats(c) * TICKS_PER_QUARTER as f32).round() as i64;
                            let cx = self.tick_to_x(c.start());
                            let cw = (self.clip_len_beats(c) * self.px_per_beat).max(8.0);
                            let frac = (((cx + cw) - pos.x) / cw).clamp(0.0, 1.0);
                            let max_fo = (len_ticks - c.fade_in_ticks().0.max(0)).max(0);
                            let fo = Tick(((frac * len_ticks as f32).round() as i64).clamp(0, max_fo));
                            return Some(Action::publish(TimelineMsg::SetClipFade {
                                track,
                                clip,
                                fade_in: c.fade_in_ticks(),
                                fade_out: fo,
                            }));
                        }
                    }
                    ClipDragMode::GainLine { track, clip } => {
                        if let Some(ti) = self.project.tracks.iter().position(|t| t.id == track) {
                            let y_top = RULER_HEIGHT + ti as f32 * TRACK_HEIGHT + 4.0 - self.scroll_y_px;
                            let g_top = y_top + 20.0;
                            let g_bot = y_top + (TRACK_HEIGHT - 8.0) - 4.0;
                            let db = crate::waveform_view::y_to_gain_db(pos.y, g_top, g_bot);
                            return Some(Action::publish(TimelineMsg::SetClipGain {
                                track,
                                clip,
                                gain_db: db,
                            }));
                        }
                    }
                    ClipDragMode::Slip { track, clip, grab_x, start_offset, source_len, clip_w, reversed } => {
                        let drag_frames = ((pos.x - grab_x) / clip_w.max(8.0) * source_len as f32).round() as i64;
                        let new_off = slip_source_offset(start_offset, drag_frames, reversed);
                        return Some(Action::publish(TimelineMsg::SlipAudioClip {
                            track,
                            clip,
                            source_offset: new_off,
                        }));
                    }
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if !matches!(state.loop_drag, LoopDrag::None) {
                    state.loop_drag = LoopDrag::None;
                    return Some(Action::publish(TimelineMsg::EndClipDrag).and_capture());
                }
                if state.scrubbing_ruler {
                    state.scrubbing_ruler = false;
                    return Some(Action::capture());
                }
                if !matches!(state.clip_drag, ClipDragMode::None) {
                    state.clip_drag = ClipDragMode::None;
                    return Some(Action::publish(TimelineMsg::EndClipDrag).and_capture());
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
        match state.loop_drag {
            LoopDrag::ResizeStart | LoopDrag::ResizeEnd => return mouse::Interaction::ResizingHorizontally,
            LoopDrag::Slide { .. } => return mouse::Interaction::Grabbing,
            LoopDrag::None => {}
        }
        match state.clip_drag {
            ClipDragMode::ResizeLeft { .. }
            | ClipDragMode::ResizeRight { .. }
            | ClipDragMode::FadeIn { .. }
            | ClipDragMode::FadeOut { .. }
            | ClipDragMode::Slip { .. } => return mouse::Interaction::ResizingHorizontally,
            ClipDragMode::GainLine { .. } => return mouse::Interaction::ResizingVertically,
            ClipDragMode::Move { .. } => return mouse::Interaction::Grabbing,
            ClipDragMode::None => {}
        }
        if let Some(pos) = cursor.position_in(bounds) {
            if pos.y <= 15.0
                && pos.x >= HEADER_WIDTH
                && self.project.loop_enabled
                && self.project.loop_end.0 > self.project.loop_start.0
            {
                let ls = self.tick_to_x(self.project.loop_start);
                let le = self.tick_to_x(self.project.loop_end);
                let edge_tol = ((le - ls) * 0.25).clamp(4.0, 8.0);
                if (pos.x - ls).abs() <= edge_tol || (pos.x - le).abs() <= edge_tol {
                    return mouse::Interaction::ResizingHorizontally;
                }
                if pos.x > ls && pos.x < le {
                    return mouse::Interaction::Grab;
                }
            }
            if let Some((_, _, _, zone)) = self.hit_clip_zone(pos) {
                return match zone {
                    ClipHitZone::LeftEdge | ClipHitZone::RightEdge => {
                        mouse::Interaction::ResizingHorizontally
                    }
                    ClipHitZone::FadeInHandle | ClipHitZone::FadeOutHandle => {
                        mouse::Interaction::ResizingHorizontally
                    }
                    ClipHitZone::GainLine => mouse::Interaction::ResizingVertically,
                    ClipHitZone::Body => {
                        if self.modifiers.alt() {
                            mouse::Interaction::ResizingHorizontally
                        } else {
                            mouse::Interaction::Grab
                        }
                    }
                    ClipHitZone::GhostRepeat => mouse::Interaction::Pointer,
                };
            }
        }
        mouse::Interaction::default()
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
        let bpb_q = self.qbeats_per_bar().round() as i32;

        // Layer 1: cached ruler, track headers, and lane grid
        let grid = self.grid_cache.draw(renderer, bounds.size(), |frame| {
            frame.fill_rectangle(Point::ORIGIN, bounds.size(), theme::bg_well());
            // Ruler background
            frame.fill_rectangle(
                Point::ORIGIN,
                Size::new(bounds.width, RULER_HEIGHT),
                theme::surface(0.145, 0.145, 0.157),
            );
            frame.stroke(
                &Path::line(Point::new(0.0, RULER_HEIGHT), Point::new(bounds.width, RULER_HEIGHT)),
                Stroke::default().with_color(theme::border_dark()).with_width(1.0),
            );

            // Track lane backgrounds & Logic Pro-style headers (vertically scrolled)
            for (idx, track) in self.project.tracks.iter().enumerate() {
                let y = RULER_HEIGHT + idx as f32 * TRACK_HEIGHT - self.scroll_y_px;
                if y + TRACK_HEIGHT <= RULER_HEIGHT {
                    continue;
                }
                if y > bounds.height {
                    break;
                }
                let is_sel = self.selected_track == Some(track.id);
                let accent = theme::track_color(track.color_index);

                let lane_bg = if is_sel {
                    theme::surface(0.125, 0.128, 0.140)
                } else if idx % 2 == 0 {
                    theme::surface(0.104, 0.104, 0.112)
                } else {
                    theme::surface(0.092, 0.092, 0.100)
                };
                frame.fill_rectangle(
                    Point::new(HEADER_WIDTH, y),
                    Size::new((bounds.width - HEADER_WIDTH).max(0.0), TRACK_HEIGHT),
                    lane_bg,
                );

                // Track header surface
                let hdr_bg = if is_sel {
                    theme::surface(0.228, 0.228, 0.250)
                } else {
                    theme::surface(0.168, 0.168, 0.184)
                };
                frame.fill_rectangle(Point::new(0.0, y), Size::new(HEADER_WIDTH, TRACK_HEIGHT), hdr_bg);

                // Left Logic color bar
                frame.fill_rectangle(Point::new(0.0, y + 1.0), Size::new(5.0, TRACK_HEIGHT - 2.0), accent);

                // Instrument icon badge
                let badge = rounded_rect(12.0, y + 12.0, 24.0, 24.0, 5.0);
                frame.fill(&badge, Color { a: 0.24, ..accent });
                frame.stroke(&badge, Stroke::default().with_color(Color { a: 0.65, ..accent }).with_width(1.0));
                draw_icon(frame, track_icon_kind(track), Point::new(16.0, y + 16.0), 16.0, accent);

                // Track title & subtitle (separate widths so subtitle isn't truncated for row-1 loop icon)
                let has_looped_clip = track.clips.iter().any(|c| c.loop_enabled());
                let title_max = (HEADER_WIDTH - if has_looped_clip { 68.0 } else { 52.0 }).max(20.0);
                let subtitle_max = (HEADER_WIDTH - 52.0).max(20.0);
                if y + 10.0 >= RULER_HEIGHT {
                    frame.fill_text(Text {
                        content: truncate_canvas_text(&track.name, title_max, 11.5),
                        position: Point::new(42.0, y + 10.0),
                        color: if is_sel { Color::WHITE } else { theme::text_primary() },
                        size: 13.0.into(),
                        font: theme::FONT,
                        ..Text::default()
                    });
                    if has_looped_clip {
                        draw_icon(
                            frame,
                            IconKind::Cycle,
                            Point::new(HEADER_WIDTH - 22.0, y + 11.0),
                            13.0,
                            theme::lcd_teal(),
                        );
                    }
                }
                if y + 26.0 >= RULER_HEIGHT {
                    let inst_lbl = track
                        .instrument
                        .as_ref()
                        .map(|d| d.display_name())
                        .unwrap_or_else(|| "Audio".into());
                    frame.fill_text(Text {
                        content: truncate_canvas_text(&inst_lbl, subtitle_max, 9.5),
                        position: Point::new(42.0, y + 26.0),
                        color: theme::text_muted(),
                        size: 11.0.into(),
                        font: theme::FONT,
                        ..Text::default()
                    });
                }

                // Inline Logic Pro M (blue) and S (yellow) buttons
                let mr = mute_btn_rect(y);
                if mr.y >= RULER_HEIGHT {
                    let mp = rounded_rect(mr.x, mr.y, mr.width, mr.height, 3.0);
                    frame.fill(
                        &mp,
                        if track.strip.muted { theme::accent_blue() } else { theme::surface(0.135, 0.135, 0.148) },
                    );
                    frame.stroke(
                        &mp,
                        Stroke::default()
                            .with_color(if track.strip.muted { Color::from_rgb(0.45, 0.72, 1.0) } else { theme::border_subtle() })
                            .with_width(1.0),
                    );
                    frame.fill_text(Text {
                        content: "M".into(),
                        position: Point::new(mr.x + 5.5, mr.y + 3.0),
                        color: if track.strip.muted { Color::WHITE } else { theme::text_secondary() },
                        size: 11.5.into(),
                        font: theme::FONT,
                        ..Text::default()
                    });
                }

                let sr = solo_btn_rect(y);
                if sr.y >= RULER_HEIGHT {
                    let sp = rounded_rect(sr.x, sr.y, sr.width, sr.height, 3.0);
                    frame.fill(
                        &sp,
                        if track.solo { theme::accent_yellow() } else { theme::surface(0.135, 0.135, 0.148) },
                    );
                    frame.stroke(
                        &sp,
                        Stroke::default()
                            .with_color(if track.solo { Color::from_rgb(1.0, 0.90, 0.50) } else { theme::border_subtle() })
                            .with_width(1.0),
                    );
                    frame.fill_text(Text {
                        content: "S".into(),
                        position: Point::new(sr.x + 6.5, sr.y + 3.0),
                        color: if track.solo { Color::from_rgb(0.10, 0.08, 0.02) } else { theme::text_secondary() },
                        size: 11.5.into(),
                        font: theme::FONT,
                        ..Text::default()
                    });
                }

                // Track Lock button (prevents accidental editing or deletion)
                let lr = lock_btn_rect(y);
                if lr.y >= RULER_HEIGHT {
                    let lp = rounded_rect(lr.x, lr.y, lr.width, lr.height, 3.0);
                    frame.fill(
                        &lp,
                        if track.locked {
                            theme::accent_amber()
                        } else {
                            theme::surface(0.135, 0.135, 0.148)
                        },
                    );
                    frame.stroke(
                        &lp,
                        Stroke::default()
                            .with_color(if track.locked {
                                Color::from_rgb(1.0, 0.80, 0.45)
                            } else {
                                theme::border_subtle()
                            })
                            .with_width(1.0),
                    );
                    draw_icon(
                        frame,
                        if track.locked { IconKind::Lock } else { IconKind::Unlock },
                        Point::new(lr.x + 4.0, lr.y + 3.0),
                        12.0,
                        if track.locked {
                            Color::from_rgb(0.10, 0.07, 0.02)
                        } else {
                            theme::text_muted()
                        },
                    );
                }

                // Record dot: this track gets the keys or the microphone
                let ar = arm_btn_rect(y);
                if ar.y >= RULER_HEIGHT {
                    let armed = self.armed_tracks.contains(&track.id);
                    let ap = rounded_rect(ar.x, ar.y, ar.width, ar.height, 3.0);
                    frame.fill(&ap, if armed { theme::accent_red() } else { theme::surface(0.135, 0.135, 0.148) });
                    frame.stroke(
                        &ap,
                        Stroke::default()
                            .with_color(if armed { Color::from_rgb(1.0, 0.62, 0.60) } else { theme::border_subtle() })
                            .with_width(1.0),
                    );
                    frame.fill(
                        &Path::circle(ar.center(), 4.0),
                        if armed { Color::WHITE } else { Color { a: 0.75, ..theme::accent_red() } },
                    );
                }

                // Subtle gain badge on right side of track header
                if y + 46.0 >= RULER_HEIGHT {
                    let gain_lbl = if track.strip.gain_db <= -59.0 {
                        "-inf".into()
                    } else {
                        format!("{:+.1}dB", track.strip.gain_db)
                    };
                    frame.fill_text(Text {
                        content: gain_lbl,
                        position: Point::new(HEADER_WIDTH - 48.0, y + 46.0),
                        color: theme::text_muted(),
                        size: 11.0.into(),
                        font: theme::FONT,
                        ..Text::default()
                    });
                }

                // Bottom separator
                frame.stroke(
                    &Path::line(Point::new(0.0, y + TRACK_HEIGHT), Point::new(bounds.width, y + TRACK_HEIGHT)),
                    Stroke::default().with_color(theme::border_dark()).with_width(1.0),
                );
                // Top subtle bevel on selected header
                if is_sel {
                    frame.stroke(
                        &Path::line(Point::new(5.0, y + 0.5), Point::new(HEADER_WIDTH, y + 0.5)),
                        Stroke::default().with_color(Color::from_rgba(1.0, 1.0, 1.0, 0.10)).with_width(1.0),
                    );
                }
            }

            // Vertical bar & beat gridlines respecting time signature
            let first = vis_start.floor() as i32;
            let last = vis_end.ceil() as i32;
            // Repaint ruler strip cleanly so scrolled track headers never bleed over bar numbers
            frame.fill_rectangle(
                Point::ORIGIN,
                Size::new(bounds.width, RULER_HEIGHT),
                theme::surface(0.145, 0.145, 0.157),
            );
            frame.stroke(
                &Path::line(Point::new(0.0, RULER_HEIGHT), Point::new(bounds.width, RULER_HEIGHT)),
                Stroke::default().with_color(theme::border_dark()).with_width(1.0),
            );
            for b in first..=last {
                if b < 0 {
                    continue;
                }
                let x = HEADER_WIDTH + (b as f32 - vis_start) * self.px_per_beat;
                let is_bar = b % bpb_q == 0;
                let color = if is_bar {
                    theme::surface(0.245, 0.245, 0.268)
                } else {
                    theme::surface(0.155, 0.155, 0.170)
                };
                frame.stroke(
                    &Path::line(Point::new(x, RULER_HEIGHT), Point::new(x, bounds.height)),
                    Stroke::default().with_color(color).with_width(1.0),
                );
                if is_bar {
                    let bar_num = b / bpb_q + 1;
                    frame.fill_text(Text {
                        content: format!("{bar_num}"),
                        position: Point::new(x + 5.0, 13.0),
                        color: theme::text_secondary(),
                        size: 12.5.into(),
                        font: theme::FONT,
                        ..Text::default()
                    });
                    frame.stroke(
                        &Path::line(Point::new(x, 12.0), Point::new(x, RULER_HEIGHT)),
                        Stroke::default().with_color(theme::border_light()).with_width(1.0),
                    );
                } else {
                    frame.stroke(
                        &Path::line(Point::new(x, RULER_HEIGHT - 6.0), Point::new(x, RULER_HEIGHT)),
                        Stroke::default().with_color(theme::border_subtle()).with_width(1.0),
                    );
                }
            }

            // Header / ruler corner block
            frame.fill_rectangle(Point::ORIGIN, Size::new(HEADER_WIDTH, RULER_HEIGHT), theme::surface(0.173, 0.173, 0.188));
            frame.stroke(
                &Path::line(Point::new(HEADER_WIDTH, 0.0), Point::new(HEADER_WIDTH, bounds.height)),
                Stroke::default().with_color(theme::border_dark()).with_width(1.5),
            );
            frame.stroke(
                &Path::line(Point::new(0.0, RULER_HEIGHT), Point::new(HEADER_WIDTH, RULER_HEIGHT)),
                Stroke::default().with_color(theme::border_dark()).with_width(1.0),
            );
            frame.fill_text(Text {
                content: "Tracks".into(),
                position: Point::new(12.0, 9.0),
                color: theme::text_muted(),
                size: 11.5.into(),
                font: theme::FONT,
                ..Text::default()
            });
            frame.fill_text(Text {
                content: format!("{}/{}", self.project.time_sig.0, self.project.time_sig.1),
                position: Point::new(HEADER_WIDTH - 34.0, 9.0),
                color: theme::lcd_teal(),
                size: 11.5.into(),
                font: theme::FONT,
                ..Text::default()
            });
        });

        // Layer 2: cached rounded regions
        let clips = self.clips_cache.draw(renderer, bounds.size(), |frame| {
            for (idx, track) in self.project.tracks.iter().enumerate() {
                let y = RULER_HEIGHT + idx as f32 * TRACK_HEIGHT + 4.0 - self.scroll_y_px;
                let h = TRACK_HEIGHT - 8.0;
                if y + h <= RULER_HEIGHT {
                    continue;
                }
                if y > bounds.height {
                    break;
                }
                let base_color = theme::track_color(track.color_index);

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
                    // Labelled so a clip scrolled out of view still draws its visible loop repeats below.
                    'body: {
                    if s_beats + len_beats < vis_start || s_beats > vis_end {
                        break 'body;
                    }
                    let x = HEADER_WIDTH + (s_beats - vis_start) * self.px_per_beat;
                    let w = (len_beats * self.px_per_beat).max(8.0);
                    let clipped_x = x.max(HEADER_WIDTH);
                    let clipped_w = (x + w - clipped_x).max(0.0);
                    if clipped_w <= 0.0 {
                        break 'body;
                    }
                    let selected = self.selected_clip == Some(clip.id());

                    // Rounded Logic Pro region body
                    let body = rounded_rect(clipped_x, y, clipped_w, h, 4.0);
                    frame.fill(&body, Color { a: if track.strip.muted { 0.14 } else { 0.28 }, ..base_color });

                    // Saturated region title bar
                    let title_bar = rounded_top_rect(clipped_x, y, clipped_w, 16.0, 4.0);
                    frame.fill(
                        &title_bar,
                        Color {
                            a: if track.strip.muted { 0.35 } else if selected { 0.94 } else { 0.72 },
                            ..base_color
                        },
                    );
                    if y + 2.0 >= RULER_HEIGHT && clipped_w >= 24.0 {
                        let raw_name = if clip.name().is_empty() {
                            match clip {
                                Clip::Midi { .. } => "MIDI Region",
                                Clip::Audio { .. } => "Audio Region",
                            }
                        } else {
                            clip.name()
                        };
                        let label_owned = if clip.is_reversed() {
                            format!("[R] {raw_name}")
                        } else {
                            raw_name.to_string()
                        };
                        frame.fill_text(Text {
                            content: truncate_canvas_text(&label_owned, clipped_w - 12.0, 10.0),
                            position: Point::new(clipped_x + 6.0, y + 2.0),
                            color: if track.strip.muted {
                                theme::text_muted()
                            } else {
                                theme::contrast_fg_for(base_color)
                            },
                            size: 11.5.into(),
                            font: theme::FONT,
                            ..Text::default()
                        });
                    }

                    // Region preview (MIDI bars clipped to non-destructive trim window, or stereo waveform)
                    match clip {
                        Clip::Midi {
                            notes,
                            length,
                            content_offset_ticks,
                            ..
                        } => {
                            let clip_len = length.0.max(1) as f32;
                            let win_lo = content_offset_ticks.0.max(0);
                            let win_hi = win_lo + length.0.max(0);
                            let mut lo = 127u8;
                            let mut hi = 0u8;
                            for n in notes {
                                lo = lo.min(n.pitch);
                                hi = hi.max(n.pitch);
                            }
                            let lo_f = lo.saturating_sub(2) as f32;
                            let span_f = ((hi.saturating_add(2)) as f32 - lo_f).max(16.0);
                            for n in notes {
                                let n_lo = n.start.0;
                                let n_hi = n.start.0 + n.length.0.max(1);
                                if n_hi <= win_lo || n_lo >= win_hi {
                                    continue;
                                }
                                let vis_lo = (n_lo.max(win_lo) - win_lo) as f32;
                                let vis_hi = (n_hi.min(win_hi) - win_lo) as f32;
                                let nx = x + (vis_lo / clip_len) * w;
                                let nw = (((vis_hi - vis_lo) / clip_len) * w).max(2.0);
                                if nx + nw < HEADER_WIDTH || nx > bounds.width {
                                    continue;
                                }
                                let norm = ((n.pitch as f32 - lo_f) / span_f).clamp(0.0, 1.0);
                                let ny = y + 20.0 + (1.0 - norm) * (h - 26.0);
                                frame.fill_rectangle(
                                    Point::new(nx.max(HEADER_WIDTH), ny),
                                    Size::new(nw.min(bounds.width - nx.max(HEADER_WIDTH)), 2.8),
                                    if n.muted || track.strip.muted {
                                        Color::from_rgba(0.6, 0.6, 0.6, 0.35)
                                    } else {
                                        Color::from_rgba(0.95, 0.96, 0.98, 0.85)
                                    },
                                );
                            }
                        }
                        Clip::Audio {
                            asset,
                            source_offset,
                            source_length,
                            gain_db,
                            reversed,
                            ..
                        } => {
                            if let Some(pk) = self.peaks.get(asset)
                                && !pk.buckets.is_empty()
                            {
                                let mid_y = y + 16.0 + (h - 16.0) * 0.5;
                                let amp_h = (h - 20.0) * 0.46;
                                let gain_lin = daw_core::db_to_linear(*gain_db).clamp(0.0, 2.5);
                                let cols = clipped_w as usize;
                                for c in (0..cols).step_by(2) {
                                    let px = clipped_x + c as f32;
                                    let frac = ((px - x) / w).clamp(0.0, 1.0);
                                    let eff_frac = if *reversed { 1.0 - frac } else { frac };
                                    let frame_idx = *source_offset as f32 + eff_frac * (*source_length as f32);
                                    let bi = (frame_idx as usize / pk.samples_per_bucket.max(1))
                                        .min(pk.buckets.len() - 1);
                                    let (mn, mx) = pk.buckets[bi];
                                    let y1 = (mid_y - mx * gain_lin * amp_h).clamp(y + 16.0, y + h);
                                    let y2 = (mid_y - mn * gain_lin * amp_h).clamp(y + 16.0, y + h);
                                    frame.stroke(
                                        &Path::line(Point::new(px, y1), Point::new(px, y2.max(y1 + 1.0))),
                                        Stroke::default()
                                            .with_color(Color::from_rgba(0.92, 0.94, 0.98, 0.78))
                                            .with_width(1.3),
                                    );
                                }
                            }
                            if w >= 40.0 {
                                let g_top = y + 20.0;
                                let g_bot = y + h - 4.0;
                                let gy = crate::waveform_view::gain_db_to_y(*gain_db, g_top, g_bot);
                                let lx0 = (x + 2.0).max(HEADER_WIDTH);
                                let lx1 = (x + w - 2.0).max(lx0);
                                if lx1 > lx0 {
                                    let alpha = if selected || *gain_db != 0.0 { 0.85 } else { 0.35 };
                                    frame.stroke(
                                        &Path::line(Point::new(lx0, gy), Point::new(lx1, gy)),
                                        Stroke::default()
                                            .with_color(Color { a: alpha, ..theme::accent_yellow() })
                                            .with_width(if selected { 1.6 } else { 1.1 }),
                                    );
                                }
                            }
                        }
                    }

                    // Semi-transparent fade-in / fade-out curve wedges + draggable corner handles
                    let clip_len_ticks = (len_beats * TICKS_PER_QUARTER as f32).max(1.0);
                    let mut fi_t = clip.fade_in_ticks().0.max(0) as f32;
                    let mut fo_t = clip.fade_out_ticks().0.max(0) as f32;
                    if fi_t + fo_t > clip_len_ticks {
                        let s = clip_len_ticks / (fi_t + fo_t);
                        fi_t *= s;
                        fo_t *= s;
                    }
                    let f_top = y + 16.0;
                    let f_bot = y + h;
                    let f_h = (f_bot - f_top).max(1.0);
                    let in_curve = clip.fade_in_curve();
                    let out_curve = clip.fade_out_curve();
                    if fi_t > 0.0 && w > 6.0 {
                        let fi_w = (fi_t / clip_len_ticks) * w;
                        let steps = 20usize;
                        let mut pts = Vec::with_capacity(steps + 1);
                        for s in 0..=steps {
                            let frac = s as f32 / steps as f32;
                            let px = (x + frac * fi_w).max(HEADER_WIDTH);
                            let g = daw_engine::clip_fade_gain(
                                frac * fi_t,
                                clip_len_ticks,
                                fi_t,
                                0.0,
                                in_curve,
                                out_curve,
                            );
                            let py = f_bot - g * f_h;
                            pts.push(Point::new(px, py));
                        }
                        let wedge = Path::new(|b| {
                            b.move_to(Point::new(x.max(HEADER_WIDTH), f_top));
                            b.line_to(Point::new((x + fi_w).max(HEADER_WIDTH), f_top));
                            for p in pts.iter().rev() {
                                b.line_to(*p);
                            }
                            b.close();
                        });
                        frame.fill(&wedge, Color::from_rgba(0.03, 0.04, 0.06, 0.42));
                        let line = Path::new(|b| {
                            if let Some(first) = pts.first() {
                                b.move_to(*first);
                                for p in &pts[1..] {
                                    b.line_to(*p);
                                }
                            }
                        });
                        frame.stroke(
                            &line,
                            Stroke::default()
                                .with_color(Color::from_rgba(0.96, 0.98, 1.0, 0.85))
                                .with_width(1.6),
                        );
                    }
                    if fo_t > 0.0 && w > 6.0 {
                        let fo_w = (fo_t / clip_len_ticks) * w;
                        let x_start = x + w - fo_w;
                        let steps = 20usize;
                        let mut pts = Vec::with_capacity(steps + 1);
                        for s in 0..=steps {
                            let frac = s as f32 / steps as f32;
                            let px = (x_start + frac * fo_w).max(HEADER_WIDTH);
                            let pos_t = clip_len_ticks - fo_t + frac * fo_t;
                            let g = daw_engine::clip_fade_gain(
                                pos_t,
                                clip_len_ticks,
                                0.0,
                                fo_t,
                                in_curve,
                                out_curve,
                            );
                            let py = f_bot - g * f_h;
                            pts.push(Point::new(px, py));
                        }
                        let wedge = Path::new(|b| {
                            b.move_to(Point::new(x_start.max(HEADER_WIDTH), f_top));
                            b.line_to(Point::new((x + w).max(HEADER_WIDTH), f_top));
                            for p in pts.iter().rev() {
                                b.line_to(*p);
                            }
                            b.close();
                        });
                        frame.fill(&wedge, Color::from_rgba(0.03, 0.04, 0.06, 0.42));
                        let line = Path::new(|b| {
                            if let Some(first) = pts.first() {
                                b.move_to(*first);
                                for p in &pts[1..] {
                                    b.line_to(*p);
                                }
                            }
                        });
                        frame.stroke(
                            &line,
                            Stroke::default()
                                .with_color(Color::from_rgba(0.96, 0.98, 1.0, 0.85))
                                .with_width(1.6),
                        );
                    }
                    if w >= 36.0 {
                        let (fi_hx, fo_hx) = fade_handle_xs(x, w, fi_t, fo_t, clip_len_ticks);
                        let handle_alpha = if selected { 0.95 } else { 0.55 };
                        if fi_hx >= HEADER_WIDTH {
                            frame.fill(
                                &Path::circle(Point::new(fi_hx, y + 18.0), 3.6),
                                Color::from_rgba(
                                    0.98,
                                    0.98,
                                    1.0,
                                    if fi_t > 0.0 { 0.98 } else { handle_alpha },
                                ),
                            );
                        }
                        if fo_hx >= HEADER_WIDTH {
                            frame.fill(
                                &Path::circle(Point::new(fo_hx, y + 18.0), 3.6),
                                Color::from_rgba(
                                    0.98,
                                    0.98,
                                    1.0,
                                    if fo_t > 0.0 { 0.98 } else { handle_alpha },
                                ),
                            );
                        }
                    }

                    // Subtle side edge trim indicators on selected clips
                    if selected && clipped_w >= 20.0 {
                        let grip = Color::from_rgba(1.0, 1.0, 1.0, 0.72);
                        frame.fill_rectangle(Point::new(clipped_x + 1.5, y + h * 0.35), Size::new(2.0, h * 0.3), grip);
                        frame.fill_rectangle(Point::new(clipped_x + clipped_w - 3.5, y + h * 0.35), Size::new(2.0, h * 0.3), grip);
                    }

                    frame.stroke(
                        &body,
                        Stroke::default()
                            .with_color(if self.tour_highlight_loop && selected {
                                theme::lcd_teal()
                            } else if selected {
                                Color::WHITE
                            } else {
                                Color { a: 0.75, ..base_color }
                            })
                            .with_width(if self.tour_highlight_loop && selected {
                                2.8
                            } else if selected {
                                1.8
                            } else {
                                1.0
                            }),
                    );

                    }

                    // Logic/GarageBand-style ghost loop repeats forward to next clip or song end
                    if clip.loop_enabled() && len_beats > 0.01 {
                        let song_end = self.project.end_tick(self.tempo_map, self.sample_rate);
                        let src_len_ticks = Tick((len_beats * TICKS_PER_QUARTER as f32).round().max(1.0) as i64);
                        let stop_tick = daw_core::clip_loop_stop_tick(
                            track,
                            clip.id(),
                            clip.start(),
                            src_len_ticks,
                            song_end,
                        );
                        let mut rep_tick = clip.start().0 + src_len_ticks.0;
                        while rep_tick < stop_tick.0 {
                            let rep_len_ticks = (stop_tick.0 - rep_tick).min(src_len_ticks.0);
                            let rs = Tick(rep_tick).as_beats_f64() as f32;
                            let rl = Tick(rep_len_ticks).as_beats_f64() as f32;
                            if rs <= vis_end && rs + rl >= vis_start {
                                let gx = HEADER_WIDTH + (rs - vis_start) * self.px_per_beat;
                                let gw = (rl * self.px_per_beat).max(2.0);
                                let cx_g = gx.max(HEADER_WIDTH);
                                let cw_g = (gx + gw - cx_g).max(0.0);
                                if cw_g > 0.5 {
                                    let gbody = rounded_rect(cx_g, y, cw_g, h, 3.0);
                                    frame.fill(
                                        &gbody,
                                        Color {
                                            a: if track.strip.muted { 0.07 } else { 0.14 },
                                            ..base_color
                                        },
                                    );
                                    let gtop = rounded_top_rect(cx_g, y, cw_g, 14.0, 3.0);
                                    frame.fill(
                                        &gtop,
                                        Color {
                                            a: if track.strip.muted { 0.18 } else { 0.34 },
                                            ..base_color
                                        },
                                    );
                                    // Subtle vertical seam notch + loop glyph
                                    if gx >= HEADER_WIDTH {
                                        frame.stroke(
                                            &Path::line(Point::new(gx, y), Point::new(gx, y + h)),
                                            Stroke::default()
                                                .with_color(Color { a: 0.48, ..base_color })
                                                .with_width(1.0),
                                        );
                                    }
                                    if cw_g >= 18.0 && y + 2.0 >= RULER_HEIGHT {
                                        draw_icon(
                                            frame,
                                            IconKind::Cycle,
                                            Point::new(cx_g + 4.0, y + 2.0),
                                            10.0,
                                            Color::from_rgba(0.92, 0.96, 0.98, 0.72),
                                        );
                                    }
                                    frame.stroke(
                                        &gbody,
                                        Stroke::default()
                                            .with_color(Color { a: 0.38, ..base_color })
                                            .with_width(0.8),
                                    );
                                }
                            }
                            rep_tick += src_len_ticks.0;
                        }
                    }
                }

                // Mark audio clip overlaps in amber
                for (os, oe) in overlapping {
                    if oe < vis_start || os > vis_end {
                        continue;
                    }
                    let ox = (HEADER_WIDTH + (os - vis_start) * self.px_per_beat).max(HEADER_WIDTH);
                    let ow = ((oe - os) * self.px_per_beat).max(4.0);
                    frame.fill_rectangle(
                        Point::new(ox, y),
                        Size::new(ow, h),
                        Color::from_rgba(0.92, 0.60, 0.19, 0.25),
                    );
                    frame.stroke(
                        &Path::line(Point::new(ox, y), Point::new(ox, y + h)),
                        Stroke::default().with_color(theme::accent_amber()).with_width(2.0),
                    );
                }
            }
        });

        // Layer 3: uncached yellow Logic Pro Cycle Bar + white Playhead pentagon
        let mut dyn_frame = Frame::new(renderer, bounds.size());
        // Mask any partially scrolled region/header pixels above RULER_HEIGHT cleanly
        dyn_frame.fill_rectangle(
            Point::ORIGIN,
            Size::new(bounds.width, RULER_HEIGHT),
            theme::surface(0.145, 0.145, 0.157),
        );
        dyn_frame.fill_rectangle(Point::ORIGIN, Size::new(HEADER_WIDTH, RULER_HEIGHT), theme::surface(0.173, 0.173, 0.188));
        dyn_frame.stroke(
            &Path::line(Point::new(0.0, RULER_HEIGHT), Point::new(bounds.width, RULER_HEIGHT)),
            Stroke::default().with_color(theme::border_dark()).with_width(1.0),
        );
        dyn_frame.stroke(
            &Path::line(Point::new(HEADER_WIDTH, 0.0), Point::new(HEADER_WIDTH, RULER_HEIGHT)),
            Stroke::default().with_color(theme::border_dark()).with_width(1.5),
        );
        dyn_frame.fill_text(Text {
            content: "Tracks".into(),
            position: Point::new(12.0, 9.0),
            color: theme::text_muted(),
            size: 11.5.into(),
            font: theme::FONT,
            ..Text::default()
        });
        dyn_frame.fill_text(Text {
            content: format!("{}/{}", self.project.time_sig.0, self.project.time_sig.1),
            position: Point::new(HEADER_WIDTH - 34.0, 9.0),
            color: theme::lcd_teal(),
            size: 11.5.into(),
            font: theme::FONT,
            ..Text::default()
        });
        let first_r = vis_start.floor() as i32;
        let last_r = vis_end.ceil() as i32;
        for b in first_r..=last_r {
            if b < 0 { continue; }
            let x = HEADER_WIDTH + (b as f32 - vis_start) * self.px_per_beat;
            if b % bpb_q == 0 {
                dyn_frame.fill_text(Text {
                    content: format!("{}", b / bpb_q + 1),
                    position: Point::new(x + 5.0, 13.0),
                    color: theme::text_secondary(),
                    size: 12.5.into(),
                    font: theme::FONT,
                    ..Text::default()
                });
                dyn_frame.stroke(
                    &Path::line(Point::new(x, 12.0), Point::new(x, RULER_HEIGHT)),
                    Stroke::default().with_color(theme::border_light()).with_width(1.0),
                );
            } else {
                dyn_frame.stroke(
                    &Path::line(Point::new(x, RULER_HEIGHT - 6.0), Point::new(x, RULER_HEIGHT)),
                    Stroke::default().with_color(theme::border_subtle()).with_width(1.0),
                );
            }
        }
        if self.project.loop_enabled && self.project.loop_end.0 > self.project.loop_start.0 {
            let ls = self.tick_to_x(self.project.loop_start).max(HEADER_WIDTH);
            let le = self.tick_to_x(self.project.loop_end).min(bounds.width);
            if le > ls {
                let cycle_bar = rounded_rect(ls, 1.0, le - ls, 12.0, 3.0);
                dyn_frame.fill(&cycle_bar, theme::accent_yellow());
                // Crisp resize edge handles (drag edges to resize, drag body to move, right-click to free)
                if le - ls >= 16.0 {
                    let cap_col = Color::from_rgba(0.14, 0.10, 0.02, 0.55);
                    dyn_frame.fill_rectangle(Point::new(ls + 3.0, 3.5), Size::new(1.5, 7.0), cap_col);
                    dyn_frame.fill_rectangle(Point::new(le - 4.5, 3.5), Size::new(1.5, 7.0), cap_col);
                }
                dyn_frame.fill_rectangle(
                    Point::new(ls, RULER_HEIGHT),
                    Size::new(le - ls, (bounds.height - RULER_HEIGHT).max(0.0)),
                    Color::from_rgba(0.90, 0.72, 0.16, 0.045),
                );
            }
        }
        if let Some(prev) = &self.live_rec_preview
            && let Some(t_idx) = self.project.tracks.iter().position(|t| t.id == prev.track_id)
        {
            let rx = self.tick_to_x(prev.start_tick).max(HEADER_WIDTH);
            let rx_end = self.tick_to_x(prev.end_tick).max(rx + 6.0).min(bounds.width);
            let ry = RULER_HEIGHT + t_idx as f32 * TRACK_HEIGHT - self.scroll_y_px + 4.0;
            let rh = TRACK_HEIGHT - 8.0;
            if rx_end > HEADER_WIDTH && ry + rh > RULER_HEIGHT && ry < bounds.height {
                let rw = (rx_end - rx).max(4.0);
                let box_path = rounded_rect(rx, ry, rw, rh, 4.0);
                dyn_frame.fill(&box_path, Color::from_rgba(0.88, 0.24, 0.27, 0.22));
                dyn_frame.stroke(
                    &box_path,
                    Stroke::default().with_color(theme::accent_red()).with_width(1.2),
                );
                let n = prev.bins.len();
                if n > 0 {
                    let mid_y = ry + rh * 0.5 + 6.0;
                    let amp = (rh * 0.34).max(6.0);
                    let step = rw / n.max(1) as f32;
                    for (i, &pk) in prev.bins.iter().enumerate() {
                        let bx = rx + i as f32 * step;
                        let bh = (pk.clamp(0.02, 1.0) * amp).max(1.5);
                        dyn_frame.fill_rectangle(
                            Point::new(bx, mid_y - bh),
                            Size::new((step * 0.8).max(1.2), bh * 2.0),
                            Color::from_rgba(1.0, 0.62, 0.62, 0.82),
                        );
                    }
                }
                if rw > 48.0 {
                    dyn_frame.fill_text(Text {
                        content: truncate_canvas_text("REC · LIVE", rw - 10.0, 9.5),
                        position: Point::new(rx + 6.0, ry + 3.0),
                        color: Color::WHITE,
                        size: 11.0.into(),
                        font: theme::FONT,
                        ..Text::default()
                    });
                }
            }
        }
        let ph_x = self.tick_to_x(self.playhead_tick);
        if ph_x >= HEADER_WIDTH && ph_x <= bounds.width {
            let ph_col = if self.recording { theme::accent_red() } else { Color::from_rgb(0.92, 0.94, 0.96) };
            dyn_frame.stroke(
                &Path::line(Point::new(ph_x, 12.0), Point::new(ph_x, bounds.height)),
                Stroke::default().with_color(ph_col).with_width(1.6),
            );
            let head = Path::new(|b| {
                b.move_to(Point::new(ph_x - 6.0, 1.0));
                b.line_to(Point::new(ph_x + 6.0, 1.0));
                b.line_to(Point::new(ph_x + 6.0, 9.0));
                b.line_to(Point::new(ph_x, 15.0));
                b.line_to(Point::new(ph_x - 6.0, 9.0));
                b.close();
            });
            dyn_frame.fill(&head, ph_col);
            dyn_frame.stroke(
                &head,
                Stroke::default()
                    .with_color(theme::border_dark())
                    .with_width(0.8)
                    .with_line_join(LineJoin::Round),
            );
        }

        // Crisp vertical scrollbar indicator when tracks overflow the visible Timeline box
        let total_h = self.project.tracks.len() as f32 * TRACK_HEIGHT;
        let view_h = (bounds.height - RULER_HEIGHT).max(1.0);
        if total_h > view_h {
            let max_y = (total_h - view_h + 12.0).max(1.0);
            let frac_vis = (view_h / (total_h + 12.0)).clamp(0.12, 1.0);
            let thumb_h = (view_h * frac_vis).max(26.0);
            let thumb_y = RULER_HEIGHT + (self.scroll_y_px / max_y).clamp(0.0, 1.0) * (view_h - thumb_h);
            dyn_frame.fill_rectangle(
                Point::new(bounds.width - 8.0, RULER_HEIGHT),
                Size::new(8.0, view_h),
                Color::from_rgba(0.0, 0.0, 0.0, 0.24),
            );
            dyn_frame.fill(
                &rounded_rect(bounds.width - 6.0, thumb_y + 2.0, 4.5, (thumb_h - 4.0).max(12.0), 2.5),
                Color::from_rgba(0.75, 0.78, 0.85, 0.45),
            );
        }

        vec![grid, clips, dyn_frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loop_resize_snaps_to_bars_and_enforces_min_one_bar() {
        let bar = 3840; // 4/4
        assert_eq!(snap_loop_resize(Tick(0), Tick(4 * bar), Tick(bar + 200), bar, true), (Tick(bar), Tick(4 * bar)));
        assert_eq!(snap_loop_resize(Tick(0), Tick(2 * bar), Tick(5 * bar), bar, true), (Tick(bar), Tick(2 * bar)));
        assert_eq!(snap_loop_resize(Tick(bar), Tick(4 * bar), Tick(0), bar, false), (Tick(bar), Tick(2 * bar)));
        assert_eq!(snap_loop_resize(Tick(bar), Tick(4 * bar), Tick(6 * bar - 100), bar, false), (Tick(bar), Tick(6 * bar)));
    }

    #[test]
    fn loop_slide_preserves_length_and_clamps_to_zero() {
        let bar = 3840;
        assert_eq!(slide_loop_range(2 * bar, -1000, bar), (Tick(0), Tick(2 * bar)));
        assert_eq!(slide_loop_range(2 * bar, bar + 1900, bar), (Tick(bar), Tick(3 * bar)));
        assert_eq!(slide_loop_range(2 * bar, bar + 2100, bar), (Tick(2 * bar), Tick(4 * bar)));
    }

    #[test]
    fn non_destructive_trim_midi_and_audio_restore_cleanly() {
        // Trim MIDI left edge inward by 960, then drag back out to 0 -> full original length restored!
        let (s1, l1, o1) = trim_midi_clip(Tick(1920), Tick(3840), Tick(0), Tick(2880), true);
        assert_eq!((s1, l1, o1), (Tick(2880), Tick(2880), Tick(960)));
        // Dragging past original start stops cleanly at content_offset=0 (never negative!)
        let (s2, l2, o2) = trim_midi_clip(s1, l1, o1, Tick(0), true);
        assert_eq!((s2, l2, o2), (Tick(1920), Tick(3840), Tick(0)));
        // Right trim shrinks, then extends freely
        let (_, l3, _) = trim_midi_clip(s2, l2, o2, Tick(3840), false);
        assert_eq!(l3, Tick(1920));
        let (_, l4, _) = trim_midi_clip(s2, l3, o2, Tick(7680), false);
        assert_eq!(l4, Tick(5760));

        // Audio clip trims & restores clamped to [0, total_frames]
        let tm = TempoMap::from_events(&[daw_core::TempoEvent::new(Tick::ZERO, 120.0)]);
        let (as1, ao1, al1) = trim_audio_clip(Tick(1920), 0, 96_000, 96_000, Tick(2880), &tm, 48_000, true, false);
        assert_eq!(as1, Tick(2880));
        assert_eq!(ao1, 24_000);
        assert_eq!(al1, 72_000);
        let (as2, ao2, al2) = trim_audio_clip(as1, ao1, al1, 96_000, Tick(0), &tm, 48_000, true, false);
        assert_eq!((as2, ao2, al2), (Tick(1920), 0, 96_000));
        let (_, _, al3) = trim_audio_clip(as2, ao2, al2, 96_000, Tick(19200), &tm, 48_000, false, false);
        assert_eq!(al3, 96_000);
    }

    #[test]
    fn reversed_audio_trim_and_slip_keep_audible_content_in_place() {
        let tm = TempoMap::from_events(&[daw_core::TempoEvent::new(Tick::ZERO, 120.0)]);
        // A reversed clip plays frame `off + len - 1` first, so the left edge owns the END of the source window.
        let (s1, o1, l1) = trim_audio_clip(Tick(1920), 0, 96_000, 96_000, Tick(2880), &tm, 48_000, true, true);
        assert_eq!((s1, o1, l1), (Tick(2880), 0, 72_000));
        // Dragging back out restores the full clip and stops at the end of the asset.
        assert_eq!(
            trim_audio_clip(s1, o1, l1, 96_000, Tick(0), &tm, 48_000, true, true),
            (Tick(1920), 0, 96_000)
        );
        // The right edge owns the START of the source window, and restores the same way.
        let (s2, o2, l2) = trim_audio_clip(Tick(1920), 0, 96_000, 96_000, Tick(4800), &tm, 48_000, false, true);
        assert_eq!((s2, o2, l2), (Tick(1920), 24_000, 72_000));
        assert_eq!(
            trim_audio_clip(s2, o2, l2, 96_000, Tick(19_200), &tm, 48_000, false, true),
            (Tick(1920), 0, 96_000)
        );
        // Slip: content follows the cursor in both directions of playback.
        assert_eq!(slip_source_offset(10_000, 4_000, false), 6_000);
        assert_eq!(slip_source_offset(10_000, 4_000, true), 14_000);
        assert_eq!(slip_source_offset(1_000, -4_000, true), 0);
    }

    #[test]
    fn fade_handles_never_collapse_onto_each_other() {
        let (li, lo) = fade_handle_xs(100.0, 200.0, 0.0, 0.0, 7680.0);
        assert!(lo - li >= 100.0);
        let (mi, mo) = fade_handle_xs(100.0, 200.0, 3840.0, 3840.0, 7680.0);
        assert!(mo - mi >= 10.0, "expected separated fade handles when touching, got {mi} and {mo}");
        assert!(mi >= 105.0 && mo <= 295.0);
        // Very narrow clips must never panic on clamp(min > max).
        let (ni, no) = fade_handle_xs(50.0, 6.0, 100.0, 100.0, 1000.0);
        assert_eq!(ni, no);
        let (zi, zo) = fade_handle_xs(50.0, 0.0, 0.0, 0.0, 1000.0);
        assert_eq!(zi, zo);
    }

    #[test]
    fn minimap_viewport_rect_never_panics_past_end_or_narrow() {
        // Switching from a long playing song to shorter Robot Intro (32 beats):
        let (x, w) = minimap_viewport_rect(42.0, 16.0, 32.0, 800.0);
        assert!(x >= 0.0 && w >= 10.0 && x + w <= 800.001, "got x={x} w={w}");
        // Scroll well beyond total with small viewport:
        let (x2, w2) = minimap_viewport_rect(999.0, 0.1, 32.0, 500.0);
        assert!(x2 >= 0.0 && w2 >= 10.0 && x2 + w2 <= 500.001, "got x={x2} w={w2}");
        // Tiny / zero / NaN widths:
        let (x3, w3) = minimap_viewport_rect(10.0, 4.0, 32.0, 6.0);
        assert_eq!((x3, w3), (0.0, 6.0));
        assert_eq!(minimap_viewport_rect(10.0, 4.0, 0.0, 800.0), (0.0, 0.0));
        let (x4, w4) = minimap_viewport_rect(f32::NAN, f32::NAN, 32.0, 400.0);
        assert!(x4.is_finite() && w4.is_finite() && x4 + w4 <= 400.001);
    }

    #[test]
    fn truncate_canvas_text_bounds_long_labels_cleanly() {
        let short = truncate_canvas_text("Bass", 130.0, 11.5);
        assert_eq!(short, "Bass");
        let long = truncate_canvas_text("Chords (D Maj · Melancholy)", 130.0, 11.5);
        assert!(long.ends_with('…'));
        assert!(long.chars().count() < "Chords (D Maj · Melancholy)".chars().count());
        assert_eq!(truncate_canvas_text("Region", 0.0, 10.0), "");
    }
}
