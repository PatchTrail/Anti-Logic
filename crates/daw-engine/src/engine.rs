//! Device-free real-time audio engine used identically by live playback, offline bounce, and tests.
//!
//! Real-time rules upheld inside `process_block`:
//! - No heap allocation or freeing (retired objects are returned on the `retired_tx` queue).
//! - No mutexes/locks, no file I/O, no logging.
//! - Handles any callback block size by processing in chunks `<= MAX_CHUNK_FRAMES`.

use crate::dsp_drums::DrumSampler;
use crate::dsp_fx::BuiltinEffectDsp;
use crate::dsp_synth::SubtractiveSynth;
use crate::messages::{
    EngineCommand, ExternalAudioProcessor, LiveMidiMsg, LiveProcessorPayload, RetiredItem,
    TelemetryMsg, TrackMeters, TransportCmd,
};
use crate::smoothing::SmoothedParam;
use crate::snapshot::{ArrangementSnapshot, InstrumentConfig, ScheduledEventKind};
use daw_core::{
    AutomationMode, ClipId, DeviceId, DeviceKind, EffectParams, NoteId, ParamId,
    SoundFontParamId, Tick, TrackId, db_to_linear, pan_gains,
};
use rtrb::{Consumer, Producer};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub const MAX_CHUNK_FRAMES: usize = 256;
pub const MAX_LIVE_SLOTS: usize = 128;
const MAX_TRACK_SLOTS: usize = 64;
const MAX_ACTIVE_NOTES: usize = 128;
const MAX_RETIRED_RETRY: usize = 32;
const MAX_PDC_FRAMES: usize = 16_384;
const AUDIO_OVERLAP_FADE_MS: f32 = 4.0;
const MONITOR_RING_CAP: usize = 8192; // power of two (~170 ms @ 48 kHz mono)
const MONITOR_RING_MASK: usize = MONITOR_RING_CAP - 1;
const NO_MONITOR_TRACK: u64 = u64::MAX;

/// Fixed-size lock-free SPSC ring for headphone-safe live microphone monitoring.
/// Safe across unlimited mic arm/disarm/device-switch cycles with zero mutexes and
/// zero allocation on either audio thread.
pub struct MonitorRing {
    buf: Box<[std::sync::atomic::AtomicU32]>,
    write: std::sync::atomic::AtomicUsize,
    read: std::sync::atomic::AtomicUsize,
    enabled: AtomicBool,
    gain_bits: std::sync::atomic::AtomicU32,
    target_track: std::sync::atomic::AtomicU64,
    /// Rate the audio thread reads at (0 = unknown, samples are passed through unchanged).
    sample_rate: std::sync::atomic::AtomicU32,
}

impl Default for MonitorRing {
    fn default() -> Self {
        Self::new()
    }
}

/// Final output clamp that also turns NaN/Inf into silence (`f32::clamp` lets NaN through).
#[inline]
fn safety_clamp(x: f32) -> f32 {
    if x.is_finite() { x.clamp(-1.5, 1.5) } else { 0.0 }
}

/// Keep a misbehaving plugin's NaN/Inf from latching inside the effects after it.
#[inline]
fn silence_non_finite(l: &mut [f32], r: &mut [f32]) {
    for x in l.iter_mut().chain(r.iter_mut()) {
        if !x.is_finite() {
            *x = 0.0;
        }
    }
}

impl MonitorRing {
    pub fn new() -> Self {
        let mut v = Vec::with_capacity(MONITOR_RING_CAP);
        for _ in 0..MONITOR_RING_CAP {
            v.push(std::sync::atomic::AtomicU32::new(0.0f32.to_bits()));
        }
        Self {
            buf: v.into_boxed_slice(),
            write: std::sync::atomic::AtomicUsize::new(0),
            read: std::sync::atomic::AtomicUsize::new(0),
            enabled: AtomicBool::new(false),
            gain_bits: std::sync::atomic::AtomicU32::new(1.0f32.to_bits()),
            target_track: std::sync::atomic::AtomicU64::new(NO_MONITOR_TRACK),
            sample_rate: std::sync::atomic::AtomicU32::new(0),
        }
    }

    pub fn set_sample_rate(&self, sample_rate: u32) {
        self.sample_rate.store(sample_rate, Ordering::Relaxed);
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate.load(Ordering::Relaxed)
    }

    pub fn set_target_track(&self, track: Option<TrackId>) {
        self.target_track
            .store(track.map_or(NO_MONITOR_TRACK, |t| t.0), Ordering::Relaxed);
    }

    pub fn target_track(&self) -> Option<TrackId> {
        let raw = self.target_track.load(Ordering::Relaxed);
        (raw != NO_MONITOR_TRACK).then_some(TrackId(raw))
    }

    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Ordering::Relaxed);
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    pub fn set_gain_linear(&self, gain: f32) {
        self.gain_bits
            .store(gain.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
    }

    pub fn gain_linear(&self) -> f32 {
        f32::from_bits(self.gain_bits.load(Ordering::Relaxed)).clamp(0.0, 2.0)
    }

    #[inline]
    pub fn push(&self, sample: f32) {
        let w = self.write.load(Ordering::Relaxed);
        let r = self.read.load(Ordering::Acquire);
        if w.wrapping_sub(r) >= MONITOR_RING_CAP {
            return;
        }
        self.buf[w & MONITOR_RING_MASK].store(sample.to_bits(), Ordering::Relaxed);
        self.write.store(w.wrapping_add(1), Ordering::Release);
    }

    #[inline]
    pub fn pop(&self) -> Option<f32> {
        let r = self.read.load(Ordering::Relaxed);
        let w = self.write.load(Ordering::Acquire);
        if r == w {
            return None;
        }
        let s = f32::from_bits(self.buf[r & MONITOR_RING_MASK].load(Ordering::Relaxed));
        self.read.store(r.wrapping_add(1), Ordering::Release);
        Some(s)
    }

    #[inline]
    pub fn len(&self) -> usize {
        let w = self.write.load(Ordering::Acquire);
        let r = self.read.load(Ordering::Relaxed);
        w.wrapping_sub(r)
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[inline]
    pub fn drain_discard(&self) {
        let w = self.write.load(Ordering::Acquire);
        self.read.store(w, Ordering::Release);
    }
}

#[derive(Clone, Copy)]
struct ActiveNote {
    in_use: bool,
    track_id: TrackId,
    device_id: DeviceId,
    clip_id: ClipId,
    note_id: NoteId,
    pitch: u8,
}

impl Default for ActiveNote {
    fn default() -> Self {
        Self {
            in_use: false,
            track_id: TrackId(0),
            device_id: DeviceId(0),
            clip_id: ClipId(0),
            note_id: NoteId(0),
            pitch: 0,
        }
    }
}

/// Select a preset on channel 0. Banks from 128 up are drum kits, which a MIDI bank select
/// (0-127) cannot name: the channel has to be switched to a drum channel instead.
pub fn select_soundfont_preset(synth: &mut rustysynth::Synthesizer, bank: u16, program: u8) {
    synth.set_percussion_channel(0, bank >= 128);
    synth.process_midi_message(0, 0xB0, 0, (bank & 0x7F) as i32);
    synth.process_midi_message(0, 0xC0, program as i32, 0);
}

struct SoundFontLive {
    synth: Box<rustysynth::Synthesizer>,
    bank: u16,
    program: u8,
    volume: u8,
    pan: u8,
    expression: u8,
    reverb_send: u8,
    chorus_send: u8,
    gain_smooth: SmoothedParam,
}

enum DeviceDsp {
    Synth(Box<SubtractiveSynth>),
    Drums(Box<DrumSampler>),
    SoundFont(SoundFontLive),
    Effect(Box<BuiltinEffectDsp>),
    External(Box<dyn ExternalAudioProcessor>),
}

struct LiveDeviceSlot {
    device_id: Option<DeviceId>,
    /// A thread is rendering with it.
    busy: AtomicBool,
    /// Switched off, and its old sound forgotten.
    resting: bool,
    dsp: Option<DeviceDsp>,
}

impl LiveDeviceSlot {
    /// Called instead of processing while the device is switched off.
    fn rest(&mut self) {
        if !std::mem::replace(&mut self.resting, true)
            && let Some(DeviceDsp::Effect(e)) = &mut self.dsp
        {
            e.reset(); // or it would go on with its old echoes when it is switched on again
        }
    }

    fn empty() -> Self {
        Self {
            device_id: None,
            busy: AtomicBool::new(false),
            resting: false,
            dsp: None,
        }
    }
}

struct TrackRuntime {
    track_id: Option<TrackId>,
    gain_smooth: SmoothedParam,
    pan_smooth: SmoothedParam,
    live_gain_override: Option<f32>,
    live_pan_override: Option<f32>,
    send_smooth: [SmoothedParam; 2],
    pdc_l: Vec<f32>,
    pdc_r: Vec<f32>,
    pdc_write: usize,
    /// Samples of uninterrupted sound in the delay line.
    pdc_filled: usize,
}

impl TrackRuntime {
    fn new(sample_rate: f32) -> Self {
        Self {
            track_id: None,
            gain_smooth: SmoothedParam::new(1.0, 12.0, sample_rate),
            pan_smooth: SmoothedParam::new(0.0, 12.0, sample_rate),
            live_gain_override: None,
            live_pan_override: None,
            send_smooth: [0.0; 2].map(|v| SmoothedParam::new(v, 12.0, sample_rate)),
            pdc_l: vec![0.0; MAX_PDC_FRAMES],
            pdc_r: vec![0.0; MAX_PDC_FRAMES],
            pdc_write: 0,
            pdc_filled: 0,
        }
    }

    fn reset_pdc(&mut self) {
        self.pdc_filled = 0; // what is stored is not played any more
    }
}

/// The devices of all tracks, for several threads that each work on other devices.
#[derive(Clone, Copy)]
struct SharedSlots {
    first: *mut LiveDeviceSlot,
    len: usize,
}

// SAFETY: devices are only reached through `take`, which hands each one to one thread at a time.
unsafe impl Send for SharedSlots {}
unsafe impl Sync for SharedSlots {}

struct TakenSlot(*mut LiveDeviceSlot);

impl SharedSlots {
    /// `None` if there is no such device, or another thread has it.
    fn take(&self, id: DeviceId) -> Option<TakenSlot> {
        for i in 0..self.len {
            // SAFETY: in bounds. Ids do not change while tracks are rendered, and only the thread
            // that set `busy` touches `dsp`.
            unsafe {
                let slot = self.first.add(i);
                if (*slot).device_id == Some(id) {
                    return (!(*slot).busy.swap(true, Ordering::Acquire)).then_some(TakenSlot(slot));
                }
            }
        }
        None
    }
}

impl TakenSlot {
    fn dsp(&mut self) -> Option<&mut DeviceDsp> {
        // SAFETY: see `SharedSlots::take`.
        unsafe {
            (*self.0).resting = false;
            (*self.0).dsp.as_mut()
        }
    }

    fn rest(&mut self) {
        // SAFETY: see `SharedSlots::take`.
        unsafe { (*self.0).rest() }
    }
}

impl Drop for TakenSlot {
    fn drop(&mut self) {
        // SAFETY: see `SharedSlots::take`.
        unsafe { (*self.0).busy.store(false, Ordering::Release) }
    }
}

/// Sound of one track before its volume, and room to work.
struct TrackBuf {
    l: [f32; MAX_CHUNK_FRAMES],
    r: [f32; MAX_CHUNK_FRAMES],
    sf_l: [f32; MAX_CHUNK_FRAMES],
    sf_r: [f32; MAX_CHUNK_FRAMES],
    joint: ClipJoint,
}

impl TrackBuf {
    const EMPTY: Self = Self {
        l: [0.0; MAX_CHUNK_FRAMES],
        r: [0.0; MAX_CHUNK_FRAMES],
        sf_l: [0.0; MAX_CHUNK_FRAMES],
        sf_r: [0.0; MAX_CHUNK_FRAMES],
        joint: ClipJoint { track: None, next_pos: 0, sounding: false, last: [0.0; 2], gap: [0.0; 2] },
    };
}

/// Smooths the step that audio clips make when the song stops, jumps or the track is muted, which
/// would be heard as a click.
struct ClipJoint {
    track: Option<TrackId>,
    next_pos: u64,
    sounding: bool,
    last: [f32; 2],
    /// What is left of the step.
    gap: [f32; 2],
}

impl ClipJoint {
    /// `clips` is the sound of the clips at the first and the last frame of this chunk.
    fn smooth(&mut self, pos: u64, sounding: bool, clips: [[f32; 2]; 2], l: &mut [f32], r: &mut [f32], rate: f32) {
        let [first, last] = clips;
        if self.sounding && !(sounding && pos == self.next_pos) {
            for c in 0..2 {
                self.gap[c] += self.last[c] - first[c];
            }
        }
        (self.sounding, self.last, self.next_pos) = (sounding, last, pos + l.len() as u64);
        if self.gap == [0.0; 2] {
            return;
        }
        let decay = (-1.0 / (0.002 * rate)).exp();
        for (ch, gap) in [l, r].into_iter().zip(&mut self.gap) {
            for x in ch {
                *x += *gap;
                *gap *= decay;
            }
            if gap.abs() < 1e-5 {
                *gap = 0.0;
            }
        }
    }
}

struct SharedBufs(*mut TrackBuf);
// SAFETY: each job uses the buffer with its own number only.
unsafe impl Sync for SharedBufs {}

impl SharedBufs {
    /// # Safety
    /// `i` must be in bounds and used by one thread at a time.
    #[allow(clippy::mut_from_ref)]
    unsafe fn get(&self, i: usize) -> &mut TrackBuf {
        unsafe { &mut *self.0.add(i) }
    }
}

/// What is needed to render the tracks of one chunk. Tracks do not depend on each other.
struct ChunkRenderer<'a> {
    snap: &'a ArrangementSnapshot,
    slots: SharedSlots,
    frames: usize,
    pos: u64,
    is_playing: bool,
    tempo_bpm: f64,
    /// Song position in quarter notes.
    beat: f64,
    time_sig: (u16, u16),
    sample_rate: f32,
    overlap_fade: f32,
    monitor_ring: Option<&'a MonitorRing>,
    monitor_track: Option<TrackId>,
}

impl ChunkRenderer<'_> {
    /// Instrument, audio clips and insert effects of one track.
    fn render(&self, track: &crate::TrackSnapshot, buf: &mut TrackBuf) {
        buf.l[..self.frames].fill(0.0);
        buf.r[..self.frames].fill(0.0);

        // 3. Render track instrument (even when stopped so live keyboard plays!).
        if let Some((inst_id, false, _)) = &track.instrument
            && let Some(mut slot) = self.slots.take(*inst_id)
            && let Some(dsp) = slot.dsp()
        {
            match dsp {
                DeviceDsp::Synth(s) => {
                    s.process(&mut buf.l[..self.frames], &mut buf.r[..self.frames]);
                }
                DeviceDsp::Drums(d) => {
                    d.process(&mut buf.l[..self.frames], &mut buf.r[..self.frames]);
                }
                DeviceDsp::SoundFont(sf) => {
                    sf.synth.render(&mut buf.sf_l[..self.frames], &mut buf.sf_r[..self.frames]);
                    for i in 0..self.frames {
                        let g = sf.gain_smooth.next();
                        buf.l[i] += buf.sf_l[i] * g;
                        buf.r[i] += buf.sf_r[i] * g;
                    }
                }
                DeviceDsp::External(ext) => {
                    ext.set_time_signature(self.time_sig.0, self.time_sig.1);
                    ext.set_beat(self.beat);
                    ext.process(
                        &mut buf.l[..self.frames],
                        &mut buf.r[..self.frames],
                        self.is_playing,
                        self.pos,
                        self.tempo_bpm,
                    );
                    silence_non_finite(&mut buf.l[..self.frames], &mut buf.r[..self.frames]);
                }
                DeviceDsp::Effect(_) => {}
            }
        }

        // 4. Render audio clips when playing.
        let end = self.frames - 1;
        let edges = |buf: &TrackBuf| [[buf.l[0], buf.r[0]], [buf.l[end], buf.r[end]]];
        let before = edges(buf);
        let clips_play = self.is_playing && track.audible;
        if buf.joint.track != Some(track.id) {
            buf.joint = ClipJoint { track: Some(track.id), ..TrackBuf::EMPTY.joint };
        }
        if clips_play {
            let block_end = self.pos + self.frames as u64;
            let fade_len = self.overlap_fade;
            for clip in &track.audio_clips {
                if clip.start_sample >= block_end {
                    break;
                }
                if clip.end_sample <= self.pos {
                    continue;
                }
                let buf_len = clip.buffer.len();
                let clip_len_f = clip.end_sample.saturating_sub(clip.start_sample) as f32;
                let has_fade = clip.fade_in_samples > 0.0 || clip.fade_out_samples > 0.0;
                let has_clip_gain = clip.gain_db != 0.0 || clip.clip_gain_lane.is_some();
                let has_clip_pan = clip.clip_pan_lane.is_some();
                let (cg_start, cg_step, cpl_start, cpl_step, cpr_start, cpr_step, start_i) =
                    if has_clip_gain || has_clip_pan {
                        let s0 = self.pos.max(clip.start_sample);
                        let s1 = block_end.min(clip.end_sample);
                        let start_i = s0.saturating_sub(self.pos) as f32;
                        let span_f = s1.saturating_sub(s0).max(1) as f32;
                        let t0 = Tick(
                            (self.snap
                                .tempo_map
                                .samples_to_tick(
                                    clip.orig_start_sample + (s0 - clip.start_sample),
                                    self.snap.sample_rate,
                                )
                                .0
                                - clip.orig_start_tick.0)
                                .max(0),
                        );
                        let t1 = Tick(
                            (self.snap
                                .tempo_map
                                .samples_to_tick(
                                    clip.orig_start_sample + (s1 - clip.start_sample),
                                    self.snap.sample_rate,
                                )
                                .0
                                - clip.orig_start_tick.0)
                                .max(0),
                        );
                        let (g0, g1) = if has_clip_gain {
                            let a0 = clip
                                .clip_gain_lane
                                .as_ref()
                                .and_then(|l| l.evaluate(t0))
                                .unwrap_or(0.0);
                            let a1 = clip
                                .clip_gain_lane
                                .as_ref()
                                .and_then(|l| l.evaluate(t1))
                                .unwrap_or(0.0);
                            (db_to_linear(clip.gain_db + a0), db_to_linear(clip.gain_db + a1))
                        } else {
                            (1.0, 1.0)
                        };
                        let ((pl0, pr0), (pl1, pr1)) = if let Some(plane) = &clip.clip_pan_lane {
                            let p0 = plane.evaluate(t0).unwrap_or(0.0).clamp(-1.0, 1.0);
                            let p1 = plane.evaluate(t1).unwrap_or(0.0).clamp(-1.0, 1.0);
                            let (l0, r0) = pan_gains(p0);
                            let (l1, r1) = pan_gains(p1);
                            (
                                (l0 * std::f32::consts::SQRT_2, r0 * std::f32::consts::SQRT_2),
                                (l1 * std::f32::consts::SQRT_2, r1 * std::f32::consts::SQRT_2),
                            )
                        } else {
                            ((1.0, 1.0), (1.0, 1.0))
                        };
                        (
                            g0,
                            (g1 - g0) / span_f,
                            pl0,
                            (pl1 - pl0) / span_f,
                            pr0,
                            (pr1 - pr0) / span_f,
                            start_i,
                        )
                    } else {
                        (1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0)
                    };
                let clip_len_samples = clip.end_sample.saturating_sub(clip.start_sample) as usize;
                for i in 0..self.frames {
                    let abs_s = self.pos + i as u64;
                    if abs_s < clip.start_sample || abs_s >= clip.end_sample {
                        continue;
                    }
                    let local_s = (abs_s - clip.start_sample) as usize;
                    let read_off = if clip.reversed {
                        clip_len_samples.saturating_sub(1 + local_s)
                    } else {
                        local_s
                    };
                    let src_idx = clip.source_offset_frames + read_off;
                    if src_idx >= buf_len {
                        if clip.reversed {
                            continue;
                        }
                        break;
                    }
                    let mut env = if has_fade {
                        crate::snapshot::clip_fade_gain(
                            (abs_s - clip.start_sample) as f32,
                            clip_len_f,
                            clip.fade_in_samples,
                            clip.fade_out_samples,
                            clip.fade_in_curve,
                            clip.fade_out_curve,
                        )
                    } else {
                        1.0f32
                    };
                    if let Some(fade_start) = clip.overlap_fade_start
                        && abs_s >= fade_start
                    {
                        let d = (abs_s - fade_start) as f32;
                        if d >= fade_len {
                            break;
                        }
                        env *= 1.0 - (d / fade_len);
                    }
                    if has_clip_gain || has_clip_pan {
                        let fi = (i as f32 - start_i).max(0.0);
                        let cg = cg_start + cg_step * fi;
                        let cl = cpl_start + cpl_step * fi;
                        let cr = cpr_start + cpr_step * fi;
                        buf.l[i] += clip.buffer.left[src_idx] * env * cg * cl;
                        buf.r[i] += clip.buffer.right[src_idx] * env * cg * cr;
                    } else {
                        buf.l[i] += clip.buffer.left[src_idx] * env;
                        buf.r[i] += clip.buffer.right[src_idx] * env;
                    }
                }
            }
        }

        // 4b. Route live headphone-safe mic monitor through the armed track's FX chain.
        if self.monitor_track == Some(track.id)
            && let Some(mring) = self.monitor_ring
        {
            while mring.len() > 2048 {
                let _ = mring.pop();
            }
            let mon_gain = mring.gain_linear();
            for i in 0..self.frames {
                if let Some(s) = mring.pop() {
                    let ms = (s * mon_gain).clamp(-1.0, 1.0);
                    buf.l[i] += ms;
                    buf.r[i] += ms;
                } else {
                    break;
                }
            }
        }

        let after = edges(buf);
        let clips = [0, 1].map(|at| [0, 1].map(|c| after[at][c] - before[at][c]));
        let (l, r) = (&mut buf.l[..self.frames], &mut buf.r[..self.frames]);
        buf.joint.smooth(self.pos, clips_play, clips, l, r, self.sample_rate);

        // 5. Run insert effects chain.
        for fx in &track.effects {
            if fx.bypassed {
                if let Some(mut slot) = self.slots.take(fx.id) {
                    slot.rest();
                }
                continue;
            }
            if let Some(mut slot) = self.slots.take(fx.id)
                && let Some(dsp) = slot.dsp()
            {
                match dsp {
                    DeviceDsp::Effect(e) => e.process(
                        &mut buf.l[..self.frames],
                        &mut buf.r[..self.frames],
                        self.sample_rate,
                    ),
                    DeviceDsp::External(ext) => {
                        ext.set_time_signature(self.time_sig.0, self.time_sig.1);
                        ext.set_beat(self.beat);
                        ext.process(
                            &mut buf.l[..self.frames],
                            &mut buf.r[..self.frames],
                            self.is_playing,
                            self.pos,
                            self.tempo_bpm,
                        );
                        silence_non_finite(&mut buf.l[..self.frames], &mut buf.r[..self.frames]);
                    }
                    _ => {}
                }
            }
        }
    }
}

pub struct AudioEngine {
    sample_rate: u32,
    sample_rate_f: f32,
    snapshot: Option<Arc<ArrangementSnapshot>>,
    is_playing: bool,
    playhead: u64,
    all_notes_off_flag: Arc<AtomicBool>,

    // Preallocated fixed live DSP slots (never resized in process_block)
    device_slots: Vec<LiveDeviceSlot>,
    track_rt: Vec<TrackRuntime>,
    active_notes: [ActiveNote; MAX_ACTIVE_NOTES],
    active_notes_overflowed: bool,
    retired_retry: Vec<Option<RetiredItem>>,

    // Master smoothing
    master_gain: SmoothedParam,
    master_pan: SmoothedParam,

    // Sample-accurate zero-alloc metronome click
    metronome_enabled: bool,
    metronome_phase: f32,
    metronome_env: f32,
    metronome_freq: f32,
    /// The first chunk after starting: volumes begin where the automation says.
    starting: bool,

    // Preallocated scratch buffers (zero alloc in process_block)
    track_bufs: Vec<TrackBuf>,
    team: Option<crate::Team>,
    mix_buf_l: [f32; MAX_CHUNK_FRAMES],
    /// What the tracks send to each shared effect.
    send_bufs: [[[f32; MAX_CHUNK_FRAMES]; 2]; 2],
    track_meters: Arc<TrackMeters>,
    mix_buf_r: [f32; MAX_CHUNK_FRAMES],

    // Live meter state
    pub last_master_peak_l: f32,
    pub last_master_peak_r: f32,
    pub last_xruns: u64,
    pub last_cpu_load: f32,
    overlap_fade_samples: f32,

    // Lock-free channels (optional so offline bounce/tests can drive engine directly)
    cmd_rx: Option<Consumer<EngineCommand>>,
    telemetry_tx: Option<Producer<TelemetryMsg>>,
    retired_tx: Option<Producer<RetiredItem>>,
    // Headphone-safe live microphone monitor ring (reusable across unlimited arm/disarm cycles)
    monitor_ring: Option<Arc<MonitorRing>>,
    midi_inbox: Option<Arc<crate::MidiInbox>>,
    loudness: crate::LoudnessMeter,
    /// The track each key of a MIDI device was pressed for: it also gets the end of the note.
    midi_held: [Option<TrackId>; 128],
}

impl AudioEngine {
    pub fn new(
        sample_rate: u32,
        all_notes_off_flag: Arc<AtomicBool>,
        cmd_rx: Option<Consumer<EngineCommand>>,
        telemetry_tx: Option<Producer<TelemetryMsg>>,
        retired_tx: Option<Producer<RetiredItem>>,
    ) -> Self {
        let sr = sample_rate.max(8_000);
        let sr_f = sr as f32;
        let mut device_slots = Vec::with_capacity(MAX_LIVE_SLOTS);
        for _ in 0..MAX_LIVE_SLOTS {
            device_slots.push(LiveDeviceSlot::empty());
        }
        let mut track_rt = Vec::with_capacity(MAX_TRACK_SLOTS);
        for _ in 0..MAX_TRACK_SLOTS {
            track_rt.push(TrackRuntime::new(sr_f));
        }
        let mut retired_retry = Vec::with_capacity(MAX_RETIRED_RETRY);
        for _ in 0..MAX_RETIRED_RETRY {
            retired_retry.push(None);
        }

        Self {
            sample_rate: sr,
            sample_rate_f: sr_f,
            snapshot: None,
            is_playing: false,
            playhead: 0,
            all_notes_off_flag,
            device_slots,
            track_rt,
            active_notes: [ActiveNote::default(); MAX_ACTIVE_NOTES],
            active_notes_overflowed: false,
            retired_retry,
            master_gain: SmoothedParam::new(1.0, 12.0, sr_f),
            master_pan: SmoothedParam::new(0.0, 12.0, sr_f),
            metronome_enabled: false,
            metronome_phase: 0.0,
            metronome_env: 0.0,
            metronome_freq: 1000.0,
            starting: false,
            track_bufs: (0..MAX_TRACK_SLOTS).map(|_| TrackBuf::EMPTY).collect(),
            team: None,
            mix_buf_l: [0.0; MAX_CHUNK_FRAMES],
            send_bufs: [[[0.0; MAX_CHUNK_FRAMES]; 2]; 2],
            track_meters: Arc::new(TrackMeters::new(MAX_TRACK_SLOTS)),
            mix_buf_r: [0.0; MAX_CHUNK_FRAMES],
            last_master_peak_l: 0.0,
            last_master_peak_r: 0.0,
            last_xruns: 0,
            last_cpu_load: 0.0,
            overlap_fade_samples: (AUDIO_OVERLAP_FADE_MS * 0.001 * sr_f).max(16.0),
            cmd_rx,
            telemetry_tx,
            retired_tx,
            monitor_ring: None,
            midi_inbox: None,
            loudness: crate::LoudnessMeter::new(sample_rate),
            midi_held: [None; 128],
        }
    }

    pub fn track_meters(&self) -> Arc<TrackMeters> {
        self.track_meters.clone()
    }

    /// Attach a lock-free reusable monitor ring before moving the engine onto the audio thread.
    /// Threads that help with heavy songs.
    pub fn set_team(&mut self, team: crate::Team) {
        self.team = Some(team);
    }

    pub fn set_midi_inbox(&mut self, inbox: Arc<crate::MidiInbox>) {
        self.midi_inbox = Some(inbox);
    }

    fn play_midi_devices(&mut self) {
        let Some(inbox) = self.midi_inbox.take() else {
            return;
        };
        while let Some(msg) = inbox.pop() {
            let track = match msg {
                LiveMidiMsg::NoteOn { pitch, .. } => {
                    let track = inbox.track();
                    self.midi_held[usize::from(pitch & 127)] = track;
                    track
                }
                LiveMidiMsg::NoteOff { pitch } => self.midi_held[usize::from(pitch & 127)].take(),
                _ => inbox.track(),
            };
            if let Some(track) = track {
                self.send_live_midi_to_track(track, msg);
            }
        }
        if inbox.take_lost() {
            self.panic_all_notes();
        }
        self.midi_inbox = Some(inbox);
    }

    pub fn set_monitor_ring(&mut self, ring: Arc<MonitorRing>) {
        self.monitor_ring = Some(ring);
    }

    /// Preallocate built-in synth/drum/effect DSP slots off the audio thread for a snapshot.
    /// Call before sending a snapshot in offline/test mode, or call `prepare_for_snapshot_off_rt`.
    pub fn prepare_devices_for_snapshot(&mut self, snap: &ArrangementSnapshot) {
        for t in &snap.tracks {
            self.ensure_track_rt(t.id, t.gain_db, t.pan, t.group_gain);
            if let Some((dev_id, _, cfg)) = &t.instrument {
                self.ensure_instrument_slot(*dev_id, cfg);
            }
            for fx in &t.effects {
                if let DeviceKind::BuiltinEffect(params) = fx.kind {
                    self.ensure_effect_slot(fx.id, params);
                }
            }
        }
        for fx in snap.master.effects.iter().chain(&snap.shared_fx) {
            if let DeviceKind::BuiltinEffect(params) = fx.kind {
                self.ensure_effect_slot(fx.id, params);
            }
        }
    }

    /// Preallocate empty built-in DSP slots so `install_snapshot` on the audio thread never allocates.
    pub fn preallocate_builtin_slot(&mut self, device_id: DeviceId, kind: &DeviceKind) {
        match kind {
            DeviceKind::BuiltinSynth(p) => {
                self.ensure_instrument_slot(device_id, &InstrumentConfig::Synth(*p));
            }
            DeviceKind::DrumSampler { pads, pads_b, .. } => {
                self.ensure_instrument_slot(
                    device_id,
                    &InstrumentConfig::DrumSampler { pads: pads.clone(), pads_b: pads_b.clone() },
                );
            }
            DeviceKind::BuiltinEffect(p) => {
                self.ensure_effect_slot(device_id, *p);
            }
            DeviceKind::SoundFont { .. } | DeviceKind::Clap { .. } => {}
        }
    }

    pub fn set_snapshot_direct(&mut self, snap: Arc<ArrangementSnapshot>) {
        self.prepare_devices_for_snapshot(&snap);
        let (gain, pan) = (if snap.master.muted { 0.0 } else { db_to_linear(snap.master.gain_db) }, snap.master.pan);
        let first = self.snapshot.is_none();
        self.install_snapshot_rt(snap);
        if first {
            // Start at the song's own level instead of gliding there from full volume.
            self.master_gain.snap(gain);
            self.master_pan.snap(pan);
        }
    }

    /// Take all plugins out, to hand them back to the thread that made them.
    pub fn take_plugins(&mut self) -> Vec<Box<dyn ExternalAudioProcessor>> {
        let is_plugin = |s: &&mut LiveDeviceSlot| matches!(s.dsp, Some(DeviceDsp::External(_)));
        let slots = self.device_slots.iter_mut().filter(is_plugin);
        slots.filter_map(|s| if let Some(DeviceDsp::External(p)) = s.dsp.take() { Some(p) } else { None }).collect()
    }

    pub fn install_processor_direct(&mut self, device_id: DeviceId, payload: LiveProcessorPayload) {
        self.apply_processor_payload(device_id, payload);
    }

    pub fn set_playing(&mut self, playing: bool) {
        if !playing && self.is_playing {
            self.release_all_scheduled_notes();
        }
        self.starting |= playing && !self.is_playing;
        self.is_playing = playing;
    }

    pub fn is_playing(&self) -> bool {
        self.is_playing
    }

    fn reset_transport_state(&mut self) {
        self.release_all_scheduled_notes();
        for slot in &mut self.device_slots {
            if let Some(dsp) = &mut slot.dsp {
                match dsp {
                    DeviceDsp::Synth(s) => s.set_pitch_bend(0),
                    DeviceDsp::SoundFont(sf) => {
                        sf.synth.process_midi_message(0, 0xE0, 0, 64);
                    }
                    DeviceDsp::External(ext) => ext.pitch_bend(0),
                    _ => {}
                }
            }
        }
    }

    pub fn seek(&mut self, sample: u64) {
        if self.playhead != sample {
            self.metronome_env = 0.0;
            self.reset_transport_state();
            self.playhead = sample;
        }
    }

    pub fn playhead_samples(&self) -> u64 {
        self.playhead
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn flush_retired(&mut self) {
        let Some(tx) = &mut self.retired_tx else {
            // Offline mode: safe to clear on calling thread.
            for slot in &mut self.retired_retry {
                *slot = None;
            }
            return;
        };
        for slot in &mut self.retired_retry {
            if slot.is_some() && !tx.is_full() {
                let item = slot.take().unwrap();
                if let Err(rtrb::PushError::Full(back)) = tx.push(item) {
                    *slot = Some(back);
                    break;
                }
            }
        }
    }

    fn retire(&mut self, item: RetiredItem) {
        if let Some(tx) = &mut self.retired_tx {
            match tx.push(item) {
                Ok(()) => (),
                Err(rtrb::PushError::Full(back)) => {
                    for slot in &mut self.retired_retry {
                        if slot.is_none() {
                            *slot = Some(back);
                            return;
                        }
                    }
                    // Queue + retry ring completely saturated: keep `back` from freeing in place
                    // only impossible if we literally overflow 32 items; drop is absolute last resort.
                    drop(back);
                }
            }
        }
    }

    fn drain_commands(&mut self) {
        // Take cmd_rx temporarily to avoid overlapping mutable borrows.
        let Some(mut rx) = self.cmd_rx.take() else {
            if self.all_notes_off_flag.swap(false, Ordering::AcqRel) {
                self.panic_all_notes();
            }
            return;
        };
        while let Ok(cmd) = rx.pop() {
            match cmd {
                EngineCommand::SetSnapshot(snap) => {
                    self.install_snapshot_rt(snap);
                }
                EngineCommand::InstallProcessor { device, payload } => {
                    self.apply_processor_payload(device, payload);
                }
                EngineCommand::Transport(t) => match t {
                    TransportCmd::Play => {
                        if !self.is_playing {
                            self.loudness.reset();
                            self.starting = true;
                        }
                        self.is_playing = true;
                    }
                    TransportCmd::Stop => {
                        self.is_playing = false;
                        self.metronome_env = 0.0;
                        self.reset_transport_state();
                    }
                    TransportCmd::Seek(pos) => self.seek(pos),
                    TransportCmd::SetLoop { .. } => {}
                    TransportCmd::SetMetronome(on) => {
                        self.metronome_enabled = on;
                        if !on {
                            self.metronome_env = 0.0;
                        }
                    }
                },
                EngineCommand::LiveMidi { track, msg } => {
                    self.send_live_midi_to_track(track, msg);
                }
                EngineCommand::SetParam { target, value } => {
                    self.apply_param_rt(target, value);
                }
                EngineCommand::AllNotesOff => {
                    self.panic_all_notes();
                }
            }
        }
        self.cmd_rx = Some(rx);
        // Set when a NoteOff did not fit in the queue: handle it after the queued NoteOns it belongs to.
        if self.all_notes_off_flag.swap(false, Ordering::AcqRel) {
            self.panic_all_notes();
        }
    }

    fn install_snapshot_rt(&mut self, new_snap: Arc<ArrangementSnapshot>) {
        // Release what should not sound here any more: deleted, moved or shortened notes, silenced tracks.
        for i in 0..MAX_ACTIVE_NOTES {
            if !self.active_notes[i].in_use {
                continue;
            }
            let n = self.active_notes[i];
            if !new_snap.note_sounds(n.track_id, n.clip_id, n.note_id, n.pitch, self.playhead) {
                self.dispatch_note_off_to_device(n.device_id, n.pitch);
                self.active_notes[i].in_use = false;
            }
        }

        // Update existing smooth targets WITHOUT resetting DSP state (voices, delays, reverb tails stay intact!).
        for t in &new_snap.tracks {
            if let Some(rt) = self.track_rt.iter_mut().find(|r| r.track_id == Some(t.id)) {
                rt.live_gain_override = None;
                rt.live_pan_override = None;
            }
            self.update_track_rt_targets(t.id, t.gain_db, t.pan, t.group_gain);
            if let Some((dev_id, _, cfg)) = &t.instrument
                && let Some(slot) = self.find_device_slot_mut(*dev_id)
                && let Some(dsp) = &mut slot.dsp
            {
                match (dsp, cfg) {
                    (DeviceDsp::Synth(s), InstrumentConfig::Synth(p)) => s.apply_params(*p),
                    (DeviceDsp::Drums(d), InstrumentConfig::DrumSampler { pads, pads_b }) => {
                        d.apply_pad_configs_bank(0, pads);
                        d.apply_pad_configs_bank(1, pads_b);
                    }
                    (
                        DeviceDsp::SoundFont(sf),
                        InstrumentConfig::SoundFont {
                            volume,
                            pan,
                            expression,
                            reverb_send,
                            chorus_send,
                            gain_db,
                            bank,
                            program,
                        },
                    ) => {
                        if sf.bank != *bank || sf.program != *program {
                            sf.bank = *bank;
                            sf.program = *program;
                            select_soundfont_preset(&mut sf.synth, *bank, *program);
                        }
                        if sf.volume != *volume {
                            sf.volume = *volume;
                            sf.synth.process_midi_message(0, 0xB0, 7, *volume as i32);
                        }
                        if sf.pan != *pan {
                            sf.pan = *pan;
                            sf.synth.process_midi_message(0, 0xB0, 10, *pan as i32);
                        }
                        if sf.expression != *expression {
                            sf.expression = *expression;
                            sf.synth.process_midi_message(0, 0xB0, 11, *expression as i32);
                        }
                        if sf.reverb_send != *reverb_send {
                            sf.reverb_send = *reverb_send;
                            sf.synth.process_midi_message(0, 0xB0, 91, *reverb_send as i32);
                        }
                        if sf.chorus_send != *chorus_send {
                            sf.chorus_send = *chorus_send;
                            sf.synth.process_midi_message(0, 0xB0, 93, *chorus_send as i32);
                        }
                        sf.gain_smooth.set_target(db_to_linear(*gain_db));
                    }
                    _ => {}
                }
            }
            for fx in &t.effects {
                if let DeviceKind::BuiltinEffect(params) = fx.kind
                    && let Some(slot) = self.find_device_slot_mut(fx.id)
                    && let Some(DeviceDsp::Effect(e)) = &mut slot.dsp
                    && e.matches_params(params)
                {
                    e.apply_params(params);
                }
            }
        }
        for fx in new_snap.master.effects.iter().chain(&new_snap.shared_fx) {
            if let DeviceKind::BuiltinEffect(params) = fx.kind
                && let Some(slot) = self.find_device_slot_mut(fx.id)
                && let Some(DeviceDsp::Effect(e)) = &mut slot.dsp
                && e.matches_params(params)
            {
                e.apply_params(params);
            }
        }

        self.master_gain.set_target(if new_snap.master.muted {
            0.0
        } else {
            db_to_linear(new_snap.master.gain_db)
        });
        self.master_pan.set_target(new_snap.master.pan);

        let old = self.snapshot.replace(new_snap);
        if let Some(old_snap) = old {
            self.retire(RetiredItem::Snapshot(old_snap));
        }

        // Reclaim runtime track slots and DSP device slots no longer referenced by the active snapshot.
        for rt in &mut self.track_rt {
            if let Some(tid) = rt.track_id
                && !self
                    .snapshot
                    .as_ref()
                    .is_some_and(|s| s.tracks.iter().any(|t| t.id == tid))
            {
                rt.track_id = None;
                rt.reset_pdc();
            }
        }
        for i in 0..self.device_slots.len() {
            let Some(did) = self.device_slots[i].device_id else {
                continue;
            };
            let still_used = self.snapshot.as_ref().is_some_and(|s| {
                s.tracks.iter().any(|t| {
                    t.instrument.as_ref().is_some_and(|(id, _, _)| *id == did)
                        || t.effects.iter().any(|fx| fx.id == did)
                }) || s.master.effects.iter().chain(&s.shared_fx).any(|fx| fx.id == did)
            });
            if !still_used {
                self.device_slots[i].device_id = None;
                if let Some(prev) = self.device_slots[i].dsp.take()
                    && let Some(r) = Self::dsp_to_retired(prev)
                {
                    self.retire(r);
                }
            }
        }
    }

    fn apply_processor_payload(&mut self, device_id: DeviceId, payload: LiveProcessorPayload) {
        let dsp = match payload {
            LiveProcessorPayload::Synth(s) => DeviceDsp::Synth(s),
            LiveProcessorPayload::Drums(d) => DeviceDsp::Drums(d),
            LiveProcessorPayload::Effect(e) => DeviceDsp::Effect(e),
            LiveProcessorPayload::External(ext) => DeviceDsp::External(ext),
            LiveProcessorPayload::SoundFont(mut synth) => {
                // Initialize default CCs gently
                synth.process_midi_message(0, 0xB0, 7, 100);
                synth.process_midi_message(0, 0xB0, 10, 64);
                synth.process_midi_message(0, 0xB0, 11, 127);
                synth.process_midi_message(0, 0xB0, 91, 40);
                synth.process_midi_message(0, 0xB0, 93, 10);
                DeviceDsp::SoundFont(SoundFontLive {
                    synth,
                    bank: 0,
                    program: 0,
                    volume: 100,
                    pan: 64,
                    expression: 127,
                    reverb_send: 40,
                    chorus_send: 10,
                    gain_smooth: SmoothedParam::new(db_to_linear(-6.0), 15.0, self.sample_rate_f),
                })
            }
            LiveProcessorPayload::DrumPad { pad_index, buffer } => {
                // The buffer that is not (or no longer) in use is freed by the UI thread, never here.
                let unused = if let Some(slot) = self.find_device_slot_mut(device_id)
                    && let Some(DeviceDsp::Drums(drums)) = &mut slot.dsp
                {
                    drums.swap_pad_buffer(pad_index, buffer)
                } else {
                    buffer
                };
                if let Some(buf) = unused {
                    self.retire(RetiredItem::PadBuffer(buf));
                }
                return;
            }
        };
        // Replaced processor, or the new one itself when every slot is taken: freed by the UI thread.
        let unused = match self.alloc_device_slot_mut(device_id) {
            Some(slot) => slot.dsp.replace(dsp),
            None => Some(dsp),
        };
        if let Some(r) = unused.and_then(Self::dsp_to_retired) {
            self.retire(r);
        }
    }

    fn dsp_to_retired(dsp: DeviceDsp) -> Option<RetiredItem> {
        match dsp {
            DeviceDsp::Synth(s) => Some(RetiredItem::Synth(s)),
            DeviceDsp::Drums(d) => Some(RetiredItem::Drums(d)),
            DeviceDsp::Effect(e) => Some(RetiredItem::Effect(e)),
            DeviceDsp::SoundFont(sf) => Some(RetiredItem::SoundFont(sf.synth)),
            DeviceDsp::External(ext) => Some(RetiredItem::External(ext)),
        }
    }

    fn find_device_slot_mut(&mut self, id: DeviceId) -> Option<&mut LiveDeviceSlot> {
        self.device_slots.iter_mut().find(|s| s.device_id == Some(id))
    }

    fn alloc_device_slot_mut(&mut self, id: DeviceId) -> Option<&mut LiveDeviceSlot> {
        if let Some(pos) = self.device_slots.iter().position(|s| s.device_id == Some(id)) {
            return Some(&mut self.device_slots[pos]);
        }
        if let Some(pos) = self.device_slots.iter().position(|s| s.device_id.is_none()) {
            self.device_slots[pos].device_id = Some(id);
            return Some(&mut self.device_slots[pos]);
        }
        None
    }

    fn ensure_track_rt(&mut self, track_id: TrackId, gain_db: f32, pan: f32, group_gain: f32) {
        if let Some(rt) = self.track_rt.iter_mut().find(|r| r.track_id == Some(track_id)) {
            rt.gain_smooth.set_target(db_to_linear(gain_db) * group_gain);
            rt.pan_smooth.set_target(pan);
            return;
        }
        if let Some(rt) = self.track_rt.iter_mut().find(|r| r.track_id.is_none()) {
            rt.track_id = Some(track_id);
            rt.gain_smooth.snap(db_to_linear(gain_db) * group_gain);
            rt.pan_smooth.snap(pan);
            rt.reset_pdc();
        }
    }

    fn update_track_rt_targets(&mut self, track_id: TrackId, gain_db: f32, pan: f32, group_gain: f32) {
        if let Some(rt) = self.track_rt.iter_mut().find(|r| r.track_id == Some(track_id)) {
            rt.gain_smooth.set_target(db_to_linear(gain_db) * group_gain);
            rt.pan_smooth.set_target(pan);
        } else if let Some(rt) = self.track_rt.iter_mut().find(|r| r.track_id.is_none()) {
            rt.track_id = Some(track_id);
            rt.gain_smooth.snap(db_to_linear(gain_db) * group_gain);
            rt.pan_smooth.snap(pan);
            rt.reset_pdc();
        }
    }

    fn ensure_instrument_slot(&mut self, device_id: DeviceId, cfg: &InstrumentConfig) {
        let sr_f = self.sample_rate_f;
        let Some(slot) = self.alloc_device_slot_mut(device_id) else {
            return;
        };
        match (&mut slot.dsp, cfg) {
            (Some(DeviceDsp::Synth(s)), InstrumentConfig::Synth(p)) => s.apply_params(*p),
            (None, InstrumentConfig::Synth(p)) => {
                slot.dsp = Some(DeviceDsp::Synth(Box::new(SubtractiveSynth::new(sr_f, *p))));
            }
            (Some(DeviceDsp::Drums(d)), InstrumentConfig::DrumSampler { pads, pads_b }) => {
                d.apply_pad_configs_bank(0, pads);
                d.apply_pad_configs_bank(1, pads_b);
            }
            (None, InstrumentConfig::DrumSampler { pads, pads_b }) => {
                let mut d = DrumSampler::new(sr_f);
                d.apply_pad_configs_bank(0, pads);
                d.apply_pad_configs_bank(1, pads_b);
                slot.dsp = Some(DeviceDsp::Drums(Box::new(d)));
            }
            _ => {}
        }
    }

    fn ensure_effect_slot(&mut self, device_id: DeviceId, params: EffectParams) {
        let sr_f = self.sample_rate_f;
        let Some(slot) = self.alloc_device_slot_mut(device_id) else {
            return;
        };
        match &mut slot.dsp {
            Some(DeviceDsp::Effect(e)) if e.matches_params(params) => e.apply_params(params),
            None => {
                slot.dsp = Some(DeviceDsp::Effect(Box::new(BuiltinEffectDsp::from_params(
                    params, sr_f,
                ))))
            }
            _ => {}
        }
    }

    fn apply_param_rt(&mut self, target: ParamId, value: f32) {
        if !value.is_finite() {
            return; // NaN passes through every `.clamp()` and would latch inside the DSP state
        }
        match target {
            ParamId::TrackGain(tid) => {
                if let Some(rt) = self.track_rt.iter_mut().find(|r| r.track_id == Some(tid)) {
                    let lin = db_to_linear(value);
                    rt.live_gain_override = Some(lin);
                    rt.gain_smooth.set_target(lin);
                }
            }
            ParamId::TrackPan(tid) => {
                if let Some(rt) = self.track_rt.iter_mut().find(|r| r.track_id == Some(tid)) {
                    let clamped = value.clamp(-1.0, 1.0);
                    rt.live_pan_override = Some(clamped);
                    rt.pan_smooth.set_target(clamped);
                }
            }
            ParamId::Device { device, param } => {
                if let Some(slot) = self.find_device_slot_mut(device)
                    && let Some(dsp) = &mut slot.dsp
                {
                    match dsp {
                        DeviceDsp::Synth(s) => s.set_param(param, value),
                        DeviceDsp::Effect(e) => e.set_param(param, value),
                        DeviceDsp::SoundFont(sf) => match param {
                            x if x == SoundFontParamId::Volume as u32 => {
                                let v = value.round().clamp(0.0, 127.0) as u8;
                                sf.volume = v;
                                sf.synth.process_midi_message(0, 0xB0, 7, v as i32);
                            }
                            x if x == SoundFontParamId::Pan as u32 => {
                                let v = value.round().clamp(0.0, 127.0) as u8;
                                sf.pan = v;
                                sf.synth.process_midi_message(0, 0xB0, 10, v as i32);
                            }
                            x if x == SoundFontParamId::Expression as u32 => {
                                let v = value.round().clamp(0.0, 127.0) as u8;
                                sf.expression = v;
                                sf.synth.process_midi_message(0, 0xB0, 11, v as i32);
                            }
                            x if x == SoundFontParamId::ReverbSend as u32 => {
                                let v = value.round().clamp(0.0, 127.0) as u8;
                                sf.reverb_send = v;
                                sf.synth.process_midi_message(0, 0xB0, 91, v as i32);
                            }
                            x if x == SoundFontParamId::ChorusSend as u32 => {
                                let v = value.round().clamp(0.0, 127.0) as u8;
                                sf.chorus_send = v;
                                sf.synth.process_midi_message(0, 0xB0, 93, v as i32);
                            }
                            x if x == SoundFontParamId::GainDb as u32 => {
                                sf.gain_smooth.set_target(db_to_linear(value.clamp(-24.0, 12.0)));
                            }
                            _ => {}
                        },
                        DeviceDsp::External(ext) => ext.set_param(param, value as f64),
                        DeviceDsp::Drums(_) => {}
                    }
                }
            }
            ParamId::DrumPad { device, pad, param } => {
                if let Some(slot) = self.find_device_slot_mut(device)
                    && let Some(DeviceDsp::Drums(d)) = &mut slot.dsp
                {
                    d.set_pad_param(pad, param, value);
                }
            }
            // Evaluated per clip during snapshot compilation (MIDI) and audio clip rendering (step 4).
            ParamId::ClipGain(_) | ParamId::ClipPan(_) => {}
        }
    }

    fn send_live_midi_to_track(&mut self, track_id: TrackId, msg: LiveMidiMsg) {
        let dev_id = self
            .snapshot
            .as_ref()
            .and_then(|s| s.tracks.iter().find(|t| t.id == track_id))
            .and_then(|t| t.instrument.as_ref())
            .map(|(id, bypassed, _)| (*id, *bypassed));
        let Some((id, false)) = dev_id else {
            return;
        };
        let Some(slot) = self.find_device_slot_mut(id) else {
            return;
        };
        let Some(dsp) = &mut slot.dsp else {
            return;
        };
        match (dsp, msg) {
            (DeviceDsp::Synth(s), LiveMidiMsg::NoteOn { pitch, velocity }) => s.note_on(pitch, velocity),
            (DeviceDsp::Synth(s), LiveMidiMsg::NoteOff { pitch }) => s.note_off(pitch),
            (DeviceDsp::Synth(s), LiveMidiMsg::PitchBend { value }) => s.set_pitch_bend(value),
            (DeviceDsp::Drums(d), LiveMidiMsg::NoteOn { pitch, velocity }) => d.note_on(pitch, velocity),
            (DeviceDsp::SoundFont(sf), LiveMidiMsg::NoteOn { pitch, velocity }) => {
                sf.synth.process_midi_message(0, 0x90, pitch as i32, velocity as i32);
            }
            (DeviceDsp::SoundFont(sf), LiveMidiMsg::NoteOff { pitch }) => {
                sf.synth.process_midi_message(0, 0x80, pitch as i32, 0);
            }
            (DeviceDsp::SoundFont(sf), LiveMidiMsg::PitchBend { value }) => {
                let raw = (value as i32 + 8192).clamp(0, 16383);
                sf.synth.process_midi_message(0, 0xE0, raw & 0x7F, (raw >> 7) & 0x7F);
            }
            (DeviceDsp::SoundFont(sf), LiveMidiMsg::ControlChange { cc, value }) => {
                sf.synth.process_midi_message(0, 0xB0, cc as i32, value as i32);
            }
            (DeviceDsp::External(ext), LiveMidiMsg::NoteOn { pitch, velocity }) => ext.note_on(pitch, velocity),
            (DeviceDsp::External(ext), LiveMidiMsg::NoteOff { pitch }) => ext.note_off(pitch),
            (DeviceDsp::External(ext), LiveMidiMsg::PitchBend { value }) => ext.pitch_bend(value),
            (DeviceDsp::External(ext), LiveMidiMsg::ControlChange { cc, value }) => ext.control_change(cc, value),
            _ => {}
        }
    }

    fn dispatch_note_on_to_device(
        &mut self,
        track_id: TrackId,
        device_id: DeviceId,
        clip_id: ClipId,
        note_id: Option<NoteId>,
        pitch: u8,
        velocity: u8,
    ) {
        let mut is_drum = false;
        if let Some(slot) = self.find_device_slot_mut(device_id)
            && let Some(dsp) = &mut slot.dsp
        {
            match dsp {
                DeviceDsp::Synth(s) => s.note_on(pitch, velocity),
                DeviceDsp::Drums(d) => {
                    is_drum = true;
                    d.note_on(pitch, velocity);
                }
                DeviceDsp::SoundFont(sf) => {
                    sf.synth.process_midi_message(0, 0x90, pitch as i32, velocity as i32);
                }
                DeviceDsp::External(ext) => ext.note_on(pitch, velocity),
                DeviceDsp::Effect(_) => {}
            }
        }
        if !is_drum
            && let Some(nid) = note_id
        {
            if let Some(free) = self.active_notes.iter_mut().find(|a| !a.in_use) {
                *free = ActiveNote {
                    in_use: true,
                    track_id,
                    device_id,
                    clip_id,
                    note_id: nid,
                    pitch,
                };
            } else {
                self.active_notes_overflowed = true;
            }
        }
    }

    fn dispatch_note_off_to_device(&mut self, device_id: DeviceId, pitch: u8) {
        if let Some(slot) = self.find_device_slot_mut(device_id)
            && let Some(dsp) = &mut slot.dsp
        {
            match dsp {
                DeviceDsp::Synth(s) => s.note_off(pitch),
                DeviceDsp::SoundFont(sf) => {
                    sf.synth.process_midi_message(0, 0x80, pitch as i32, 0);
                }
                DeviceDsp::External(ext) => ext.note_off(pitch),
                DeviceDsp::Drums(_) | DeviceDsp::Effect(_) => {}
            }
        }
    }

    fn dispatch_pitch_bend_to_device(&mut self, device_id: DeviceId, value: i16) {
        if let Some(slot) = self.find_device_slot_mut(device_id)
            && let Some(dsp) = &mut slot.dsp
        {
            match dsp {
                DeviceDsp::Synth(s) => s.set_pitch_bend(value),
                DeviceDsp::SoundFont(sf) => {
                    let raw = (value as i32 + 8192).clamp(0, 16383);
                    sf.synth.process_midi_message(0, 0xE0, raw & 0x7F, (raw >> 7) & 0x7F);
                }
                DeviceDsp::External(ext) => ext.pitch_bend(value),
                _ => {}
            }
        }
    }

    fn release_all_scheduled_notes(&mut self) {
        if self.active_notes_overflowed {
            self.panic_all_notes();
            self.active_notes_overflowed = false;
            return;
        }
        for i in 0..MAX_ACTIVE_NOTES {
            if self.active_notes[i].in_use {
                let n = self.active_notes[i];
                self.dispatch_note_off_to_device(n.device_id, n.pitch);
                self.active_notes[i].in_use = false;
            }
        }
    }

    pub fn panic_all_notes(&mut self) {
        for n in &mut self.active_notes {
            n.in_use = false;
        }
        for slot in &mut self.device_slots {
            if let Some(dsp) = &mut slot.dsp {
                match dsp {
                    DeviceDsp::Synth(s) => s.all_notes_off(),
                    DeviceDsp::Drums(d) => d.all_notes_off(),
                    DeviceDsp::SoundFont(sf) => {
                        sf.synth.process_midi_message(0, 0xB0, 123, 0);
                        sf.synth.process_midi_message(0, 0xB0, 64, 0);
                    }
                    DeviceDsp::External(ext) => ext.all_notes_off(),
                    DeviceDsp::Effect(_) => {}
                }
            }
        }
    }

    /// Process an arbitrary-size interleaved stereo output buffer in real-time-safe chunks.
    pub fn process_interleaved(&mut self, output: &mut [f32], channels: usize) {
        let ch = channels.max(1);
        let total_frames = output.len() / ch;
        self.process_block_internal(total_frames, |offset, left, right| {
            for (i, (&l, &r)) in left.iter().zip(right.iter()).enumerate() {
                let base = (offset + i) * ch;
                if ch == 1 {
                    output[base] = (l + r) * 0.5;
                } else {
                    output[base] = l;
                    output[base + 1] = r;
                    for c in 2..ch {
                        output[base + c] = 0.0;
                    }
                }
            }
        });
    }

    /// Process an arbitrary-size planar stereo output buffer (used by offline bounce and tests).
    pub fn process_planar(&mut self, left_out: &mut [f32], right_out: &mut [f32]) {
        let total_frames = left_out.len().min(right_out.len());
        self.process_block_internal(total_frames, |offset, left, right| {
            let n = left.len();
            left_out[offset..offset + n].copy_from_slice(left);
            right_out[offset..offset + n].copy_from_slice(right);
        });
    }

    fn process_block_internal<F>(&mut self, total_frames: usize, mut write_out: F)
    where
        F: FnMut(usize, &[f32], &[f32]),
    {
        let _fast = crate::smoothing::NoDenormals::new();
        self.flush_retired();
        self.drain_commands();
        self.play_midi_devices();
        if let Some(team) = &mut self.team {
            team.begin(self.last_cpu_load);
        }

        let mut offset = 0usize;
        let mut peak_l = 0.0f32;
        let mut peak_r = 0.0f32;

        while offset < total_frames {
            let mut frames = (total_frames - offset).min(MAX_CHUNK_FRAMES);

            // Pre-chunk wrap if playhead started strictly past loop end.
            if self.is_playing
                && let Some(snap) = &self.snapshot
                && snap.loop_enabled
                && snap.loop_end_sample > snap.loop_start_sample
                && self.playhead >= snap.loop_end_sample
            {
                let start = snap.loop_start_sample;
                self.reset_transport_state();
                self.playhead = start;
            }

            // Split chunk at loop boundary AND exact next scheduled event boundary.
            if self.is_playing
                && let Some(snap) = &self.snapshot
            {
                if snap.loop_enabled
                    && snap.loop_end_sample > snap.loop_start_sample
                    && self.playhead < snap.loop_end_sample
                {
                    let to_loop = snap.loop_end_sample - self.playhead;
                    if to_loop > 0 && (to_loop as usize) < frames {
                        frames = to_loop as usize;
                    }
                }
                let block_end = self.playhead + frames as u64;
                for track in &snap.tracks {
                    let start_idx = track.events.partition_point(|e| e.sample <= self.playhead);
                    if let Some(ev) = track.events.get(start_idx)
                        && ev.sample > self.playhead
                        && ev.sample < block_end
                    {
                        let delta = (ev.sample - self.playhead) as usize;
                        if delta > 0 && delta < frames {
                            frames = delta;
                        }
                    }
                }
            }

            let cur_pos = self.playhead;
            self.mix_buf_l[..frames].fill(0.0);
            self.mix_buf_r[..frames].fill(0.0);
            for ch in self.send_bufs.iter_mut().flatten() {
                ch[..frames].fill(0.0);
            }

            // Clone Arc cheaply? Avoid atomic refcount bounce only minimally — Arc::clone is wait-free!
            // Even better: borrow via temporary Option::take to eliminate even Arc refcount ops!
            let snap_opt = self.snapshot.take();
            let mut monitor_consumed_on_track = false;
            if let Some(ref snap) = snap_opt {
                let tick_now = snap.tempo_map.samples_to_tick(cur_pos, snap.sample_rate);
                let tempo_bpm = snap.tempo_map.bpm_at_tick(tick_now);
                let beat = snap.tempo_map.samples_to_tick_f64(cur_pos as f64, self.sample_rate)
                    / daw_core::TICKS_PER_QUARTER as f64;
                let sig_num = snap.time_sig_num.max(1) as u16;
                let sig_den = snap.time_sig_den.max(1) as u16;
                let mon_target_tid = self
                    .monitor_ring
                    .as_ref()
                    .filter(|mr| mr.is_enabled())
                    .and_then(|mr| mr.target_track());

                monitor_consumed_on_track =
                    mon_target_tid.is_some_and(|id| self.monitor_ring.is_some() && snap.tracks.iter().any(|t| t.id == id));
                for group in snap.tracks.chunks(MAX_TRACK_SLOTS) {
                    let mut automated = [(None::<f32>, None::<f32>); MAX_TRACK_SLOTS];
                    for (track, auto) in group.iter().zip(&mut automated) {
                        // 1. Trigger scheduled MIDI events falling at exact `cur_pos` (chunk start).
                        let is_playing = self.is_playing;
                        if is_playing && track.audible
                            && let Some((inst_id, false, _)) = &track.instrument
                        {
                            let idx = track.events.partition_point(|e| e.sample < cur_pos);
                            for ev in &track.events[idx..] {
                                if ev.sample > cur_pos {
                                    break;
                                }
                                match ev.kind {
                                    ScheduledEventKind::NoteOn { pitch, velocity } => {
                                        self.dispatch_note_on_to_device(
                                            track.id,
                                            *inst_id,
                                            ev.clip_id,
                                            ev.note_id,
                                            pitch,
                                            velocity,
                                        );
                                    }
                                    ScheduledEventKind::NoteOff { pitch } => {
                                        self.dispatch_note_off_to_device(*inst_id, pitch);
                                        if let Some(nid) = ev.note_id {
                                            for a in &mut self.active_notes {
                                                if a.in_use
                                                    && a.track_id == track.id
                                                    && a.clip_id == ev.clip_id
                                                    && a.note_id == nid
                                                {
                                                    a.in_use = false;
                                                }
                                            }
                                        }
                                    }
                                    ScheduledEventKind::PitchBend { value } => {
                                        self.dispatch_pitch_bend_to_device(*inst_id, value);
                                    }
                                }
                            }
                        }

                        // 2. Apply automation at chunk tick (smoothed seamlessly by SmoothedParam).
                        // Capture TrackGain/TrackPan so step 6 applies automated values instead of overwriting them.
                        let mut auto_gain_db: Option<f32> = None;
                        let mut auto_pan: Option<f32> = None;
                        if is_playing {
                            let off = |id| {
                                matches!(&track.instrument, Some((i, true, _)) if *i == id)
                                    || track.effects.iter().any(|fx| fx.id == id && fx.bypassed)
                            };
                            // Fader and pan come after the effects, so they follow the sound that left them.
                            let tick_fader = match track.latency_samples as u64 {
                                0 => tick_now,
                                late => snap.tempo_map.samples_to_tick(cur_pos.saturating_sub(late), snap.sample_rate),
                            };
                            for lane in &track.automation {
                                let at = match lane.target {
                                    ParamId::TrackGain(_) | ParamId::TrackPan(_) => tick_fader,
                                    _ => tick_now,
                                };
                                if let Some(val) = lane.evaluate(at) {
                                    match lane.target {
                                        // A plugin that is switched off would only collect these.
                                        ParamId::Device { device, .. } if off(device) => {}
                                        ParamId::TrackGain(tid) if tid == track.id => {
                                            auto_gain_db = Some(match lane.mode {
                                                AutomationMode::Absolute => val,
                                                AutomationMode::Relative => track.gain_db + val,
                                            });
                                        }
                                        ParamId::TrackPan(tid) if tid == track.id => {
                                            auto_pan = Some(
                                                match lane.mode {
                                                    AutomationMode::Absolute => val,
                                                    AutomationMode::Relative => track.pan + val,
                                                }
                                                .clamp(-1.0, 1.0),
                                            );
                                        }
                                        _ => self.apply_param_rt(lane.target.clone(), val),
                                    }
                                }
                            }
                        }

                        *auto = (auto_gain_db, auto_pan);
                    }

                    // 3 to 5. Render the tracks, side by side if there are helpers.
                    let renderer = ChunkRenderer {
                        snap,
                        slots: SharedSlots { first: self.device_slots.as_mut_ptr(), len: self.device_slots.len() },
                        frames,
                        pos: cur_pos,
                        is_playing: self.is_playing,
                        tempo_bpm,
                        beat,
                        time_sig: (sig_num, sig_den),
                        sample_rate: self.sample_rate_f,
                        overlap_fade: self.overlap_fade_samples,
                        monitor_ring: self.monitor_ring.as_deref(),
                        monitor_track: mon_target_tid,
                    };
                    let bufs = SharedBufs(self.track_bufs.as_mut_ptr());
                    // SAFETY: a group has at most as many tracks as there are buffers, and every job has its own number.
                    let job = |i: usize| renderer.render(&group[i], unsafe { bufs.get(i) });
                    match &mut self.team {
                        Some(team) => team.run(group.len(), &job),
                        None => (0..group.len()).for_each(job),
                    }

                    // Mixed in the order of the tracks, so the sum is the same however they were rendered.
                    for ((track, buf), (auto_gain_db, auto_pan)) in group.iter().zip(&self.track_bufs).zip(automated) {
                        // 6. Apply channel gain/pan smoothing (respecting automation), mute/solo, and PDC delay compensation.
                        let pdc = track.pdc_delay_samples.min(MAX_PDC_FRAMES - 1);
                        let audible = track.audible;
                        let target_gain = if audible {
                            db_to_linear(auto_gain_db.unwrap_or(track.gain_db))
                        } else {
                            0.0
                        };
                        let target_pan = auto_pan.unwrap_or(track.pan);
                        if let Some((slot, rt)) =
                            self.track_rt.iter_mut().enumerate().find(|(_, r)| r.track_id == Some(track.id))
                        {
                            let g_tgt = if !audible {
                                0.0
                            } else if let Some(ag) = auto_gain_db {
                                db_to_linear(ag)
                            } else {
                                rt.live_gain_override.unwrap_or(target_gain)
                            };
                            let p_tgt = if let Some(ap) = auto_pan {
                                ap
                            } else {
                                rt.live_pan_override.unwrap_or(target_pan)
                            };
                            rt.gain_smooth.set_target(g_tgt * track.group_gain);
                            rt.pan_smooth.set_target(p_tgt);
                            if self.starting && auto_gain_db.is_some() {
                                rt.gain_smooth.snap(g_tgt * track.group_gain);
                            }
                            if self.starting && auto_pan.is_some() {
                                rt.pan_smooth.snap(p_tgt);
                            }
                            for (s, amount) in rt.send_smooth.iter_mut().zip(track.sends) {
                                s.set_target(amount);
                                if self.starting {
                                    s.snap(amount);
                                }
                            }
                            if pdc == 0 {
                                rt.pdc_filled = 0;
                            }
                            let mut tp_l = 0.0f32;
                            let mut tp_r = 0.0f32;
                            for i in 0..frames {
                                let g = rt.gain_smooth.next();
                                let (pl, pr) = pan_gains(rt.pan_smooth.next());
                                let mut sl = buf.l[i] * g * pl * std::f32::consts::SQRT_2;
                                let mut sr = buf.r[i] * g * pr * std::f32::consts::SQRT_2;
                                if pdc > 0 {
                                    let w = rt.pdc_write;
                                    let r_idx = (w + MAX_PDC_FRAMES - pdc) % MAX_PDC_FRAMES;
                                    let (dl, dr) = if rt.pdc_filled >= pdc {
                                        (rt.pdc_l[r_idx], rt.pdc_r[r_idx])
                                    } else {
                                        (0.0, 0.0)
                                    };
                                    rt.pdc_filled = (rt.pdc_filled + 1).min(MAX_PDC_FRAMES);
                                    rt.pdc_l[w] = sl;
                                    rt.pdc_r[w] = sr;
                                    rt.pdc_write = (w + 1) % MAX_PDC_FRAMES;
                                    sl = dl;
                                    sr = dr;
                                }
                                tp_l = tp_l.max(sl.abs());
                                tp_r = tp_r.max(sr.abs());
                                self.mix_buf_l[i] += sl;
                                self.mix_buf_r[i] += sr;
                                for (buf, s) in self.send_bufs.iter_mut().zip(&mut rt.send_smooth) {
                                    let amount = s.next();
                                    buf[0][i] += sl * amount;
                                    buf[1][i] += sr * amount;
                                }
                            }
                            self.track_meters.note(slot, track.id, tp_l.max(tp_r));
                        }
                    }
                }

                // 6b. Shared effects add their wet sound to the mix.
                for (fx, [bl, br]) in snap.shared_fx.iter().zip(&mut self.send_bufs) {
                    let Some(slot) = self.device_slots.iter_mut().find(|s| s.device_id == Some(fx.id)) else {
                        continue;
                    };
                    if fx.bypassed {
                        slot.rest();
                        continue;
                    }
                    slot.resting = false;
                    if let Some(DeviceDsp::Effect(e)) = &mut slot.dsp {
                        e.process(&mut bl[..frames], &mut br[..frames], self.sample_rate_f);
                        for i in 0..frames {
                            self.mix_buf_l[i] += bl[i];
                            self.mix_buf_r[i] += br[i];
                        }
                    }
                }

                // 7. Master insert effects.
                let is_playing = self.is_playing;
                let sr_f = self.sample_rate_f;
                for fx in &snap.master.effects {
                    let Some(slot) = self.device_slots.iter_mut().find(|s| s.device_id == Some(fx.id)) else {
                        continue;
                    };
                    if fx.bypassed {
                        slot.rest();
                        continue;
                    }
                    slot.resting = false;
                    if let Some(dsp) = &mut slot.dsp {
                        match dsp {
                            DeviceDsp::Effect(e) => e.process(
                                &mut self.mix_buf_l[..frames],
                                &mut self.mix_buf_r[..frames],
                                sr_f,
                            ),
                            DeviceDsp::External(ext) => {
                                ext.set_time_signature(sig_num, sig_den);
                                ext.set_beat(beat);
                                ext.process(
                                    &mut self.mix_buf_l[..frames],
                                    &mut self.mix_buf_r[..frames],
                                    is_playing,
                                    cur_pos,
                                    tempo_bpm,
                                );
                                silence_non_finite(&mut self.mix_buf_l[..frames], &mut self.mix_buf_r[..frames]);
                            }
                            _ => {}
                        }
                    }
                }
            }
            self.snapshot = snap_opt;
            self.starting = false;

            // 7b. Optional zero-allocation metronome click (downbeat accented).
            if self.metronome_enabled && self.is_playing {
                let (mut click, mut accent) = (None, false);
                if let Some(snap) = &self.snapshot {
                    // In time with what is heard: delay compensation makes the song come out late.
                    let pos = cur_pos as i64 - snap.song_latency() as i64;
                    // One click per beat of the time signature (eighths in 6/8 and 7/8).
                    let beat_ticks = (daw_core::TICKS_PER_QUARTER * 4 / (snap.time_sig_den as i64).max(1)).max(1);
                    let tick = snap.tempo_map.samples_to_tick(pos.max(0) as u64, self.sample_rate).0;
                    let beat = tick.div_euclid(beat_ticks);
                    click = (beat..=beat + 1).find_map(|b| {
                        let at = snap.tempo_map.tick_to_samples(Tick(b * beat_ticks), self.sample_rate) as i64 - pos;
                        (0..frames as i64).contains(&at).then_some((at as usize, b))
                    });
                    accent = click.is_some_and(|(_, b)| b.rem_euclid((snap.time_sig_num as i64).max(1)) == 0);
                }
                let decay = (-1.0 / (0.018 * self.sample_rate_f)).exp();
                for i in 0..frames {
                    if click.is_some_and(|(at, _)| at == i) {
                        self.metronome_freq = if accent { 1480.0 } else { 990.0 };
                        self.metronome_env = 0.24;
                        self.metronome_phase = 0.0;
                    }
                    let inc = std::f32::consts::TAU * self.metronome_freq / self.sample_rate_f;
                    if self.metronome_env > 1e-4 {
                        let c = self.metronome_phase.sin() * self.metronome_env;
                        self.mix_buf_l[i] += c;
                        self.mix_buf_r[i] += c;
                        self.metronome_phase = (self.metronome_phase + inc) % std::f32::consts::TAU;
                        self.metronome_env *= decay;
                    }
                }
            }

            // 7b. Lock-free headphone-safe live microphone monitor fallback (when no target track matched).
            if let Some(mring) = &self.monitor_ring {
                if mring.is_enabled() {
                    if !monitor_consumed_on_track {
                        // Keep monitor queue latency bounded under clock drift between input and output devices.
                        while mring.len() > 2048 {
                            let _ = mring.pop();
                        }
                        let mon_gain = mring.gain_linear();
                        for i in 0..frames {
                            if let Some(s) = mring.pop() {
                                let ms = (s * mon_gain).clamp(-1.0, 1.0);
                                self.mix_buf_l[i] += ms;
                                self.mix_buf_r[i] += ms;
                            } else {
                                break;
                            }
                        }
                    }
                } else {
                    mring.drain_discard();
                }
            }

            // 8. Master gain, pan, soft safety clamp, and peak metering.
            for i in 0..frames {
                let mg = self.master_gain.next();
                let (mpl, mpr) = pan_gains(self.master_pan.next());
                let l = safety_clamp(self.mix_buf_l[i] * mg * mpl * std::f32::consts::SQRT_2);
                let r = safety_clamp(self.mix_buf_r[i] * mg * mpr * std::f32::consts::SQRT_2);
                self.mix_buf_l[i] = l;
                self.mix_buf_r[i] = r;
                peak_l = peak_l.max(l.abs());
                peak_r = peak_r.max(r.abs());
            }

            // The click is not part of the song. Exports measure for themselves.
            if self.is_playing && !self.metronome_enabled && self.telemetry_tx.is_some() {
                self.loudness.process(&self.mix_buf_l[..frames], &self.mix_buf_r[..frames]);
            }

            write_out(offset, &self.mix_buf_l[..frames], &self.mix_buf_r[..frames]);

            // Advance playhead & handle loop wrap cleanly.
            if self.is_playing {
                self.playhead += frames as u64;
                let wrap_to = self.snapshot.as_ref().and_then(|snap| {
                    if snap.loop_enabled
                        && snap.loop_end_sample > snap.loop_start_sample
                        && self.playhead >= snap.loop_end_sample
                    {
                        Some(snap.loop_start_sample)
                    } else {
                        None
                    }
                });
                if let Some(start) = wrap_to {
                    self.reset_transport_state();
                    self.playhead = start;
                }
            }

            offset += frames;
        }

        if let Some(team) = &mut self.team {
            team.end();
        }
        self.last_master_peak_l = peak_l;
        self.last_master_peak_r = peak_r;

        if let Some(tx) = &mut self.telemetry_tx {
            let _ = tx.push(TelemetryMsg {
                playhead_samples: self.playhead,
                is_playing: self.is_playing,
                master_peak_l: peak_l,
                master_peak_r: peak_r,
                lufs: self.loudness.integrated(),
                lufs_now: self.loudness.momentary(),
                true_peak: self.loudness.true_peak(),
                helpers: self.team.as_ref().map_or(0, crate::Team::helping),
                cpu_load: self.last_cpu_load,
                xruns: self.last_xruns,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::{Clip, MidiNote, Project, TempoEvent, Tick};
    use std::collections::HashMap;

    #[test]
    fn groups_scale_and_mute_and_sends_reach_the_shared_effect() {
        let mut p = Project::new_starter();
        p.tracks.truncate(1);
        if let Clip::Midi { notes, .. } = &mut p.tracks[0].clips[0] {
            notes.clear();
            notes.push(MidiNote { id: daw_core::NoteId(900), pitch: 60, start: Tick(0), length: Tick(480), velocity: 100, muted: false });
        }
        let render = |p: &Project| {
            let snap = Arc::new(ArrangementSnapshot::compile(p, 48_000, &HashMap::new(), &HashMap::new()));
            let mut e = AudioEngine::new(48_000, Arc::new(AtomicBool::new(false)), None, None, None);
            e.set_snapshot_direct(snap);
            e.set_playing(true);
            let mut out = vec![0.0; 96_000];
            for block in out.chunks_mut(512) {
                e.process_interleaved(block, 2);
            }
            let meter = e.track_meters().take(p.tracks[0].id);
            (out, meter)
        };
        let peak = |v: &[f32]| v.iter().fold(0.0_f32, |m, x| m.max(x.abs()));
        let (plain, meter) = render(&p);
        assert!((meter - peak(&plain)).abs() < 0.02, "meter {meter} vs {}", peak(&plain));

        p.master.gain_db = -20.0;
        let (quiet, _) = render(&p);
        assert!(plain.iter().zip(&quiet).all(|(a, b)| (a * 0.1 - b).abs() < 1e-5), "master starts too loud");
        p.master.gain_db = 0.0;

        p.groups.push(daw_core::TrackGroup { id: 1, name: "Band".into(), gain_db: -20.0, muted: false });
        p.tracks[0].strip.group = Some(1);
        let (grouped, _) = render(&p);
        assert!(plain.iter().zip(&grouped).all(|(a, b)| (a * 0.1 - b).abs() < 1e-5));
        p.groups[0].muted = true;
        assert_eq!(peak(&render(&p).0), 0.0);
        p.groups.clear(); // a deleted group changes nothing

        p.shared_fx = [
            daw_core::EffectParams::Reverb { room_size: 0.8, damping: 0.3, mix: 1.0 },
            daw_core::EffectParams::Delay { time_ms: 200.0, feedback: 0.3, mix: 1.0 },
        ]
        .into_iter()
        .zip([910, 911])
        .map(|(fx, id)| daw_core::Device { id: DeviceId(id), bypassed: false, kind: DeviceKind::BuiltinEffect(fx) })
        .collect();
        assert_eq!(render(&p).0, plain, "nothing is sent yet");
        for i in 0..2 {
            p.tracks[0].strip.sends = [0.0; 2];
            p.tracks[0].strip.sends[i] = 0.5;
            let (wet, _) = render(&p);
            let diff: Vec<f32> = wet.iter().zip(&plain).map(|(a, b)| a - b).collect();
            assert!(peak(&diff) > 1e-3, "send {i} is silent");
        }
    }

    #[test]
    fn multi_block_size_renders_match_exactly() {
        let project = Project::new_starter();
        let snap = Arc::new(ArrangementSnapshot::compile(
            &project,
            48_000,
            &HashMap::new(),
            &HashMap::new(),
        ));
        let total = 48_000usize; // 1 full second

        let render_with = |block_size: usize| -> (Vec<f32>, Vec<f32>) {
            let mut eng = AudioEngine::new(48_000, Arc::new(AtomicBool::new(false)), None, None, None);
            eng.set_snapshot_direct(snap.clone());
            eng.set_playing(true);
            let mut l = vec![0.0f32; total];
            let mut r = vec![0.0f32; total];
            let mut pos = 0;
            while pos < total {
                let end = (pos + block_size).min(total);
                eng.process_planar(&mut l[pos..end], &mut r[pos..end]);
                pos = end;
            }
            (l, r)
        };

        let (ref_l, ref_r) = render_with(128);
        assert!(ref_l.iter().any(|&x| x.abs() > 0.01), "synth must produce audio");

        for bs in [32, 64, 173, 256, 512, 1024] {
            let (l, r) = render_with(bs);
            let max_diff = ref_l
                .iter()
                .zip(l.iter())
                .chain(ref_r.iter().zip(r.iter()))
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(
                max_diff < 1e-5,
                "block size {bs} diverged from 128: max_diff={max_diff}"
            );
        }
    }

    #[test]
    fn loop_boundary_releases_held_notes_and_wraps() {
        let mut p = Project::new_starter();
        p.loop_enabled = true;
        p.loop_start = Tick::ZERO;
        p.loop_end = Tick::from_beats(1); // 24,000 samples at 120 BPM, 48kHz
        p.tempo_map = vec![TempoEvent::new(Tick::ZERO, 120.0)];
        if let Clip::Midi { notes, length, .. } = &mut p.tracks[0].clips[0] {
            *length = Tick::from_beats(4);
            *notes = vec![MidiNote {
                id: NoteId(1),
                pitch: 60,
                start: Tick::ZERO,
                length: Tick::from_beats(3), // extends past loop boundary
                velocity: 100,
                muted: false,
            }];
        }
        let snap = Arc::new(ArrangementSnapshot::compile(&p, 48_000, &HashMap::new(), &HashMap::new()));
        let mut eng = AudioEngine::new(48_000, Arc::new(AtomicBool::new(false)), None, None, None);
        eng.set_snapshot_direct(snap);
        eng.set_playing(true);

        let mut l = vec![0.0f32; 26_000];
        let mut r = vec![0.0f32; 26_000];
        eng.process_planar(&mut l, &mut r);
        assert_eq!(eng.playhead_samples(), 2_000, "playhead must wrap cleanly at loop end");
    }

    #[test]
    fn helpers_do_not_change_the_sound() {
        let mut project = Project::new_starter();
        // Enough tracks to keep everyone busy, with effects that remember the past.
        let mut ids = project.next_id_gen();
        for n in 0..3 {
            let mut more = project.tracks[..3.min(project.tracks.len())].to_vec();
            for t in &mut more {
                t.id = ids.track();
                t.strip.gain_db = -3.0 * n as f32;
                if let Some(d) = &mut t.instrument {
                    d.id = ids.device();
                }
                t.strip.effects = vec![daw_core::Device {
                    id: ids.device(),
                    kind: DeviceKind::BuiltinEffect(daw_core::EffectParams::default_reverb()),
                    bypassed: false,
                }];
            }
            project.tracks.append(&mut more);
        }
        let snap = Arc::new(ArrangementSnapshot::compile(&project, 48_000, &HashMap::new(), &HashMap::new()));
        let render = |helpers: usize| {
            let mut eng = AudioEngine::new(48_000, Arc::new(AtomicBool::new(false)), None, None, None);
            if helpers > 0 {
                eng.set_team(crate::Team::new(helpers, true, || true));
            }
            eng.set_snapshot_direct(snap.clone());
            eng.set_playing(true);
            let (mut l, mut r) = (vec![0.0f32; 96_000], vec![0.0f32; 96_000]);
            for (a, b) in l.chunks_mut(200).zip(r.chunks_mut(200)) {
                eng.process_planar(a, b);
            }
            l.iter().chain(&r).map(|x| x.to_bits()).collect::<Vec<_>>()
        };
        let alone = render(0);
        assert!(alone.iter().any(|x| f32::from_bits(*x).abs() > 0.01));
        for _ in 0..3 {
            assert!(render(4) == alone, "helpers changed the sound");
        }
    }

    #[test]
    fn midi_device_notes_end_on_the_track_they_started_on() {
        let mut project = Project::new_starter();
        project.tracks.iter_mut().for_each(|t| t.clips.clear());
        let synth = |t: &daw_core::Track| matches!(t.instrument.as_ref().map(|d| &d.kind), Some(DeviceKind::BuiltinSynth(_)));
        let track = project.tracks.iter().find(|t| synth(t)).unwrap().id;
        let snap = ArrangementSnapshot::compile(&project, 48_000, &HashMap::new(), &HashMap::new());
        let mut eng = AudioEngine::new(48_000, Arc::new(AtomicBool::new(false)), None, None, None);
        eng.set_snapshot_direct(Arc::new(snap));
        let inbox = Arc::new(crate::MidiInbox::default());
        eng.set_midi_inbox(inbox.clone());
        let mut peak = |blocks: usize| {
            let mut loudest = 0.0f32;
            for _ in 0..blocks {
                let (mut l, mut r) = ([0.0f32; 128], [0.0f32; 128]);
                eng.process_planar(&mut l, &mut r);
                loudest = l.iter().fold(0.0, |m, x| m.max(x.abs()));
            }
            loudest
        };
        inbox.push(LiveMidiMsg::NoteOn { pitch: 60, velocity: 110 });
        assert!(peak(40) < 1e-4, "no track is selected yet");
        inbox.set_track(Some(track));
        inbox.push(LiveMidiMsg::NoteOn { pitch: 60, velocity: 110 });
        assert!(peak(40) > 0.005);
        inbox.set_track(None); // another track was selected while the key is held
        inbox.push(LiveMidiMsg::NoteOff { pitch: 60 });
        assert!(peak(3_000) < 1e-3, "the note hangs");
    }

    #[test]
    fn monitor_ring_mixes_when_enabled_and_drains_silently_when_disabled() {
        let ring = Arc::new(MonitorRing::new());
        ring.set_gain_linear(0.5);
        let mut eng = AudioEngine::new(48_000, Arc::new(AtomicBool::new(false)), None, None, None);
        eng.set_monitor_ring(ring.clone());

        for _ in 0..128 {
            ring.push(0.4);
        }
        let mut l = vec![0.0f32; 128];
        let mut r = vec![0.0f32; 128];
        eng.process_planar(&mut l, &mut r);
        assert!(l.iter().all(|&s| s.abs() < 1e-6), "monitor OFF must stay silent");
        assert!(ring.is_empty(), "monitor OFF must drain stale samples");

        ring.set_enabled(true);
        for _ in 0..128 {
            ring.push(0.4);
        }
        eng.process_planar(&mut l, &mut r);
        let peak = l.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
        assert!(peak > 0.15, "monitor ON must pass live signal through (got {peak})");
    }

    #[test]
    fn monitor_ring_routes_through_armed_track_fx_chain() {
        let mut proj = Project::new_starter();
        let tid = proj.tracks[0].id;
        let fx_id = DeviceId(888);
        proj.tracks[0].instrument = None;
        proj.tracks[0].clips.clear();
        proj.tracks[0].strip.gain_db = 0.0;
        let fx_params = EffectParams::Drive {
            amount: 0.0,
            tone_hz: 18_000.0,
            mix: 1.0,
            output_db: 6.0,
        };
        proj.tracks[0].strip.effects.push(daw_core::Device {
            id: fx_id,
            bypassed: false,
            kind: DeviceKind::BuiltinEffect(fx_params),
        });
        let snap = Arc::new(ArrangementSnapshot::compile(&proj, 48_000, &HashMap::new(), &HashMap::new()));

        // First measure dry fallback (`target_track = None`).
        let dry_ring = Arc::new(MonitorRing::new());
        dry_ring.set_gain_linear(0.5);
        dry_ring.set_target_track(None);
        dry_ring.set_enabled(true);
        let mut dry_eng = AudioEngine::new(48_000, Arc::new(AtomicBool::new(false)), None, None, None);
        dry_eng.set_monitor_ring(dry_ring.clone());
        dry_eng.set_snapshot_direct(snap.clone());
        for _ in 0..128 {
            dry_ring.push(0.2);
        }
        let mut dl = vec![0.0f32; 128];
        let mut dr = vec![0.0f32; 128];
        dry_eng.process_planar(&mut dl, &mut dr);
        let dry_peak = dl.iter().map(|s| s.abs()).fold(0.0f32, f32::max);

        // Now route through the armed track's +6 dB Drive FX chain.
        let fx_ring = Arc::new(MonitorRing::new());
        fx_ring.set_gain_linear(0.5);
        fx_ring.set_target_track(Some(tid));
        fx_ring.set_enabled(true);
        let mut fx_eng = AudioEngine::new(48_000, Arc::new(AtomicBool::new(false)), None, None, None);
        fx_eng.set_monitor_ring(fx_ring.clone());
        fx_eng.set_snapshot_direct(snap);
        fx_eng.install_processor_direct(
            fx_id,
            LiveProcessorPayload::Effect(Box::new(BuiltinEffectDsp::from_params(fx_params, 48_000.0))),
        );
        for _ in 0..128 {
            fx_ring.push(0.2);
        }
        let mut fl = vec![0.0f32; 128];
        let mut fr = vec![0.0f32; 128];
        fx_eng.process_planar(&mut fl, &mut fr);
        let fx_peak = fl.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
        assert!(
            fx_peak > dry_peak * 1.4,
            "expected FX-routed monitor peak ({fx_peak}) > 1.4 * dry ({dry_peak})"
        );
        assert!(fx_ring.is_empty());
    }

    #[test]
    fn snapshot_delete_note_releases_active_note() {
        let p = Project::new_starter();
        let snap1 = Arc::new(ArrangementSnapshot::compile(&p, 48_000, &HashMap::new(), &HashMap::new()));
        let mut p2 = p.clone();
        if let Clip::Midi { notes, .. } = &mut p2.tracks[0].clips[0] {
            notes.clear();
        }
        let snap2 = Arc::new(ArrangementSnapshot::compile(&p2, 48_000, &HashMap::new(), &HashMap::new()));
        let mut eng = AudioEngine::new(48_000, Arc::new(AtomicBool::new(false)), None, None, None);
        eng.set_snapshot_direct(snap1);
        eng.set_playing(true);

        let mut l = vec![0.0f32; 512];
        let mut r = vec![0.0f32; 512];
        eng.process_planar(&mut l, &mut r);
        assert!(eng.active_notes.iter().any(|a| a.in_use));

        eng.set_snapshot_direct(snap2);
        assert!(
            eng.active_notes.iter().all(|a| !a.in_use),
            "deleting sounding note must release it immediately"
        );
    }

    #[cfg(feature = "rt-check")]
    #[test]
    fn process_block_performs_zero_allocations() {
        use assert_no_alloc::assert_no_alloc;
        let p = Project::new_starter();
        let snap = Arc::new(ArrangementSnapshot::compile(&p, 48_000, &HashMap::new(), &HashMap::new()));
        let mut eng = AudioEngine::new(48_000, Arc::new(AtomicBool::new(false)), None, None, None);
        eng.set_snapshot_direct(snap);
        eng.set_playing(true);
        let mut l = [0.0f32; 256];
        let mut r = [0.0f32; 256];
        assert_no_alloc(|| {
            for _ in 0..400 {
                eng.process_planar(&mut l, &mut r);
            }
        });
    }

    #[test]
    fn automation_gain_and_pan_override_track_fader() {
        use daw_core::{AutomationCurve, AutomationLane, AutomationPoint};
        let mut base = Project::new_starter();
        let tid = base.tracks[0].id;
        base.tracks[0].strip.gain_db = 0.0;
        base.tracks[0].strip.pan = 0.0;

        let render_rms = |p: &Project| -> (f32, f32) {
            let snap = Arc::new(ArrangementSnapshot::compile(p, 48_000, &HashMap::new(), &HashMap::new()));
            let mut eng = AudioEngine::new(48_000, Arc::new(AtomicBool::new(false)), None, None, None);
            eng.set_snapshot_direct(snap);
            eng.set_playing(true);
            let mut l = vec![0.0f32; 12_000];
            let mut r = vec![0.0f32; 12_000];
            eng.process_planar(&mut l, &mut r);
            let tail_l = &l[4_000..];
            let tail_r = &r[4_000..];
            let rms_l = (tail_l.iter().map(|x| x * x).sum::<f32>() / tail_l.len() as f32).sqrt();
            let rms_r = (tail_r.iter().map(|x| x * x).sum::<f32>() / tail_r.len() as f32).sqrt();
            (rms_l, rms_r)
        };

        let (base_l, base_r) = render_rms(&base);
        assert!(base_l > 0.02 && base_r > 0.02, "baseline must be audible: {base_l}, {base_r}");

        let mut muted_auto = base.clone();
        muted_auto.tracks[0].automation.push(AutomationLane {
            target: ParamId::TrackGain(tid),
            points: vec![
                AutomationPoint { tick: Tick::ZERO, value: -90.0, curve: AutomationCurve::Step },
                AutomationPoint { tick: Tick(3840), value: -90.0, curve: AutomationCurve::Step },
            ],
            mode: AutomationMode::Absolute,
        });
        let (ml, mr) = render_rms(&muted_auto);
        assert!(
            ml < 0.005 && mr < 0.005,
            "TrackGain automation at -90 dB must silence track (got L={ml:.4} R={mr:.4}, base L={base_l:.4})"
        );

        let mut pan_right = base.clone();
        pan_right.tracks[0].automation.push(AutomationLane {
            target: ParamId::TrackPan(tid),
            points: vec![
                AutomationPoint { tick: Tick::ZERO, value: 1.0, curve: AutomationCurve::Step },
                AutomationPoint { tick: Tick(3840), value: 1.0, curve: AutomationCurve::Step },
            ],
            mode: AutomationMode::Absolute,
        });
        let (pl, pr) = render_rms(&pan_right);
        assert!(
            pr > pl * 5.0,
            "TrackPan automation at +1.0 must pan hard right (got L={pl:.4} R={pr:.4})"
        );

        // Relative mode adds onto the track fader instead of replacing it.
        let mut rel_quiet = base.clone();
        rel_quiet.tracks[0].strip.gain_db = -12.0;
        rel_quiet.tracks[0].automation.push(AutomationLane {
            target: ParamId::TrackGain(tid),
            points: vec![AutomationPoint { tick: Tick::ZERO, value: -6.0, curve: AutomationCurve::Step }],
            mode: AutomationMode::Relative,
        });
        let mut abs_equiv = base.clone();
        abs_equiv.tracks[0].strip.gain_db = -18.0;
        let (rl, rr) = render_rms(&rel_quiet);
        let (al, ar) = render_rms(&abs_equiv);
        assert!(
            (rl - al).abs() < 0.003 && (rr - ar).abs() < 0.003,
            "Relative -6 dB on -12 dB fader must match -18 dB absolute (got {rl:.4}/{rr:.4} vs {al:.4}/{ar:.4})"
        );
    }

    #[test]
    fn audio_clip_gain_and_automation_layer_pre_fx_with_track_gain() {
        use crate::snapshot::AudioBuffer;
        use daw_core::{Asset, AssetId, AssetKind, AssetLocation, AutomationCurve, AutomationLane, AutomationPoint, Track};
        use std::collections::HashMap;

        let sr = 48_000u32;
        let aid = AssetId(42);
        let cid = ClipId(42);
        let tid = TrackId(42);
        let mut assets = HashMap::new();
        assets.insert(aid, AudioBuffer::from_mono(vec![0.25f32; 24_000]));

        let make_proj = |clip_gain_db: f32, clip_auto: Vec<AutomationLane>, track_gain_db: f32| {
            let mut p = Project::new_starter();
            p.tracks.clear();
            p.assets.push(Asset {
                id: aid,
                location: AssetLocation::Project { path: "dc.wav".into() },
                kind: AssetKind::Audio { sample_rate: sr, frames: 24_000 },
            });
            p.tracks.push(Track {
                id: tid,
                name: "Audio".into(),
                strip: daw_core::ChannelStrip { gain_db: track_gain_db, ..Default::default() },
                solo: false,
                instrument: None,
                clips: vec![Clip::Audio {
                    id: cid,
                    name: "DC".into(),
                    start: Tick::ZERO,
                    asset: aid,
                    source_offset: 0,
                    source_length: 24_000,
                    fade_in_ticks: Tick::ZERO,
                    fade_out_ticks: Tick::ZERO,
                    fade_in_curve: AutomationCurve::Linear,
                    fade_out_curve: AutomationCurve::Linear,
                    loop_enabled: false,
                    gain_db: clip_gain_db,
                    automation: clip_auto,
                    reversed: false,
                }],
                automation: Vec::new(),
                color_index: 0,
                locked: false,
            });
            p
        };

        let render_mean = |p: &Project| {
            let mut eng = AudioEngine::new(sr, Arc::new(AtomicBool::new(false)), None, None, None);
            let snap = Arc::new(ArrangementSnapshot::compile(p, sr, &assets, &HashMap::new()));
            eng.set_snapshot_direct(snap);
            eng.set_playing(true);
            let mut l = vec![0.0f32; 8_000];
            let mut r = vec![0.0f32; 8_000];
            eng.process_planar(&mut l, &mut r);
            let ml = l[4_000..].iter().sum::<f32>() / 4_000.0;
            let mr = r[4_000..].iter().sum::<f32>() / 4_000.0;
            (ml, mr)
        };

        let (base_l, base_r) = render_mean(&make_proj(0.0, Vec::new(), 0.0));
        let (comb_l, comb_r) = render_mean(&make_proj(
            -6.0,
            vec![
                AutomationLane {
                    target: ParamId::ClipGain(cid),
                    points: vec![AutomationPoint { tick: Tick::ZERO, value: -6.0, curve: AutomationCurve::Step }],
                    mode: AutomationMode::Relative,
                },
                AutomationLane {
                    target: ParamId::ClipPan(cid),
                    points: vec![AutomationPoint { tick: Tick::ZERO, value: 1.0, curve: AutomationCurve::Step }],
                    mode: AutomationMode::Relative,
                },
            ],
            -6.0,
        ));
        // Total gain: -6 (clip static) + -6 (clip lane) + -6 (track fader) = -18 dB, panned hard right
        assert!(comb_l.abs() < 0.002, "hard-right clip pan must silence L (got {comb_l:.5})");
        let expected_r = base_r * db_to_linear(-18.0) * std::f32::consts::SQRT_2;
        assert!(
            (comb_r - expected_r).abs() < 0.01,
            "expected additive -18 dB hard-right {expected_r:.4}, got {comb_r:.4} (base {base_l:.4}/{base_r:.4})"
        );

        // Reversed playback reads samples strictly from end to start.
        let ramp: Vec<f32> = (0..1024).map(|i| i as f32 / 1024.0).collect();
        let mut r_assets = HashMap::new();
        r_assets.insert(aid, AudioBuffer::from_mono(ramp));
        let mut rev_proj = make_proj(0.0, Vec::new(), 0.0);
        if let Clip::Audio { source_length, reversed, .. } = &mut rev_proj.tracks[0].clips[0] {
            *source_length = 1024;
            *reversed = true;
        }
        let mut eng = AudioEngine::new(sr, Arc::new(AtomicBool::new(false)), None, None, None);
        let rsnap = Arc::new(ArrangementSnapshot::compile(&rev_proj, sr, &r_assets, &HashMap::new()));
        eng.set_snapshot_direct(rsnap);
        eng.set_playing(true);
        let mut rl = vec![0.0f32; 1024];
        let mut rr = vec![0.0f32; 1024];
        eng.process_planar(&mut rl, &mut rr);
        assert!(rl[16] > rl[900], "reversed clip must read high ramp end before start (got {} vs {})", rl[16], rl[900]);

        // A looped reversed clip cut short on its last pass must restart from the same source end every pass.
        if let Clip::Audio { loop_enabled, .. } = &mut rev_proj.tracks[0].clips[0] {
            *loop_enabled = true;
        }
        let mut stopper = rev_proj.tracks[0].clips[0].clone();
        if let Clip::Audio { id, start, loop_enabled, .. } = &mut stopper {
            *id = ClipId(43);
            *start = Tick(60); // sample 1500 at 120 BPM: cuts pass 2 to 476 of 1024 frames
            *loop_enabled = false;
        }
        rev_proj.tracks[0].clips.push(stopper);
        let snap = ArrangementSnapshot::compile(&rev_proj, sr, &r_assets, &HashMap::new());
        let passes: Vec<_> = snap.tracks[0].audio_clips.iter().filter(|c| c.clip_id == cid).collect();
        assert_eq!(passes.len(), 2);
        assert_eq!(passes[1].end_sample, 1500);
        let mut eng = AudioEngine::new(sr, Arc::new(AtomicBool::new(false)), None, None, None);
        eng.set_snapshot_direct(Arc::new(snap));
        eng.set_playing(true);
        let (mut ll, mut lr) = (vec![0.0f32; 1500], vec![0.0f32; 1500]);
        eng.process_planar(&mut ll, &mut lr);
        assert!(
            (ll[1024 + 400] - ll[400]).abs() < 0.01,
            "truncated reversed pass must match pass 1 (got {} vs {})", ll[1024 + 400], ll[400]
        );
    }

    #[test]
    fn removed_track_and_device_slots_are_reclaimed() {
        let mut eng = AudioEngine::new(48_000, Arc::new(AtomicBool::new(false)), None, None, None);
        let base = Project::new_starter();
        let mut l = vec![0.0f32; 4_096];
        let mut r = vec![0.0f32; 4_096];

        // Replace track & device 70 times sequentially (exceeds both MAX_TRACK_SLOTS=32 and MAX_LIVE_SLOTS=64)
        for i in 1..=70u64 {
            let mut p = base.clone();
            p.tracks[0].id = TrackId(100 + i);
            if let Some(inst) = &mut p.tracks[0].instrument {
                inst.id = DeviceId(500 + i);
            }
            let snap = Arc::new(ArrangementSnapshot::compile(&p, 48_000, &HashMap::new(), &HashMap::new()));
            eng.set_snapshot_direct(snap);
            eng.seek(0);
            eng.set_playing(true);
            l.fill(0.0);
            r.fill(0.0);
            eng.process_planar(&mut l, &mut r);
            if i == 33 || i == 70 {
                let peak = l.iter().chain(r.iter()).fold(0.0f32, |m, x| m.max(x.abs()));
                assert!(peak > 0.01, "iteration {i} went silent because track/device slots leaked (peak={peak})");
            }
        }
    }

    #[test]
    fn engine_matches_timing_and_pitch_at_44100_and_96000() {
        use daw_core::SynthParams;
        for sr in [44_100u32, 48_000u32, 96_000u32] {
            let mut p = Project::new_starter();
            p.tempo_map = vec![TempoEvent::new(Tick::ZERO, 120.0)]; // 1 beat = 0.5s
            p.tracks[0].instrument = Some(daw_core::Device {
                id: DeviceId(1),
                bypassed: false,
                kind: DeviceKind::BuiltinSynth(SynthParams {
                    waveform: 3, // pure sine
                    detune_cents: 0.0,
                    filter_cutoff_hz: 16_000.0,
                    ..SynthParams::default()
                }),
            });
            if let Clip::Midi { notes, length, .. } = &mut p.tracks[0].clips[0] {
                *length = Tick::from_beats(2);
                *notes = vec![MidiNote {
                    id: NoteId(1),
                    pitch: 69, // A4 = 440 Hz
                    start: Tick::ZERO,
                    length: Tick::from_beats(2),
                    velocity: 110,
                    muted: false,
                }];
            }
            let snap = Arc::new(ArrangementSnapshot::compile(&p, sr, &HashMap::new(), &HashMap::new()));
            let mut eng = AudioEngine::new(sr, Arc::new(AtomicBool::new(false)), None, None, None);
            eng.set_snapshot_direct(snap);
            eng.set_playing(true);
            let mut l = vec![0.0f32; sr as usize];
            let mut r = vec![0.0f32; sr as usize];
            eng.process_planar(&mut l, &mut r);

            // Count rising zero-crossings over a steady 0.25s slice to estimate fundamental Hz
            let s0 = sr as usize / 8;
            let s1 = s0 + sr as usize / 4;
            let mut zc = 0usize;
            for i in (s0 + 1)..s1 {
                if l[i - 1] <= 0.0 && l[i] > 0.0 {
                    zc += 1;
                }
            }
            let est_hz = zc as f32 / 0.25;
            assert!(
                (est_hz - 440.0).abs() < 15.0,
                "at {sr} Hz expected ~440 Hz, got {est_hz:.1} Hz"
            );
        }
    }

    #[test]
    fn undo_after_track_delete_stays_audible_when_processor_rebuilt() {
        let (mut cmd_tx, cmd_rx) = rtrb::RingBuffer::new(32);
        let (retired_tx, mut retired_rx) = rtrb::RingBuffer::new(32);
        let p = Project::new_starter();
        let dev_id = p.tracks[0].instrument.as_ref().unwrap().id;
        let DeviceKind::BuiltinSynth(params) = p.tracks[0].instrument.as_ref().unwrap().kind else {
            panic!();
        };
        let snap_full = Arc::new(ArrangementSnapshot::compile(&p, 48_000, &HashMap::new(), &HashMap::new()));
        let mut p_empty = p.clone();
        p_empty.tracks.clear();
        let snap_empty = Arc::new(ArrangementSnapshot::compile(&p_empty, 48_000, &HashMap::new(), &HashMap::new()));

        let mut eng = AudioEngine::new(
            48_000,
            Arc::new(AtomicBool::new(false)),
            Some(cmd_rx),
            None,
            Some(retired_tx),
        );
        // 1. Delete track -> frees device slot on engine
        cmd_tx.push(EngineCommand::InstallProcessor {
            device: dev_id,
            payload: LiveProcessorPayload::Synth(Box::new(SubtractiveSynth::new(48_000.0, params))),
        }).unwrap();
        cmd_tx.push(EngineCommand::SetSnapshot(snap_full.clone())).unwrap();
        cmd_tx.push(EngineCommand::SetSnapshot(snap_empty)).unwrap();
        let mut l = vec![0.0f32; 4_096];
        let mut r = vec![0.0f32; 4_096];
        eng.process_planar(&mut l, &mut r);
        while retired_rx.pop().is_ok() {}

        // 2. Undo sending ONLY snapshot leaves the track silent (proves why UI must rebuild missing processors!)
        cmd_tx.push(EngineCommand::SetSnapshot(snap_full.clone())).unwrap();
        eng.seek(0);
        eng.set_playing(true);
        l.fill(0.0);
        r.fill(0.0);
        eng.process_planar(&mut l, &mut r);
        let peak_without_rehydrate = l.iter().chain(r.iter()).fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(peak_without_rehydrate < 1e-4, "without rehydrate, restored track is silent (got {peak_without_rehydrate})");

        // 3. Reinstalling the missing processor before SetSnapshot restores audio cleanly!
        cmd_tx.push(EngineCommand::InstallProcessor {
            device: dev_id,
            payload: LiveProcessorPayload::Synth(Box::new(SubtractiveSynth::new(48_000.0, params))),
        }).unwrap();
        cmd_tx.push(EngineCommand::SetSnapshot(snap_full)).unwrap();
        eng.seek(0);
        l.fill(0.0);
        r.fill(0.0);
        eng.process_planar(&mut l, &mut r);
        let peak_with_rehydrate = l.iter().chain(r.iter()).fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(peak_with_rehydrate > 0.01, "expected restored track to be audible after rebuild (got {peak_with_rehydrate})");
    }

    #[test]
    fn chunk_splitter_fires_close_events_within_256_samples() {
        use daw_core::SynthParams;
        // 48 kHz @ 120 BPM with 960 TPQ = exactly 25 samples per tick, so Tick(4) == sample 100.
        let mut p = Project::new_starter();
        p.tempo_map = vec![TempoEvent::new(Tick::ZERO, 120.0)];
        p.tracks[0].instrument = Some(daw_core::Device {
            id: DeviceId(1),
            bypassed: false,
            kind: DeviceKind::BuiltinSynth(SynthParams::default()),
        });
        if let Clip::Midi { notes, length, .. } = &mut p.tracks[0].clips[0] {
            *length = Tick::from_beats(2);
            *notes = vec![
                MidiNote {
                    id: NoteId(1),
                    pitch: 60,
                    start: Tick::ZERO,
                    length: Tick(2), // ends at sample 50
                    velocity: 100,
                    muted: false,
                },
                MidiNote {
                    id: NoteId(2),
                    pitch: 64,
                    start: Tick(4), // starts at sample 100 (within MAX_CHUNK_FRAMES=256)
                    length: Tick::from_beats(1),
                    velocity: 100,
                    muted: false,
                },
            ];
        }
        let snap = Arc::new(ArrangementSnapshot::compile(&p, 48_000, &HashMap::new(), &HashMap::new()));
        assert_eq!(snap.tracks[0].events.iter().find(|e| e.note_id == Some(NoteId(2))).unwrap().sample, 100);

        let mut eng = AudioEngine::new(48_000, Arc::new(AtomicBool::new(false)), None, None, None);
        eng.set_snapshot_direct(snap);
        eng.set_playing(true);
        let mut l = vec![0.0f32; 256];
        let mut r = vec![0.0f32; 256];
        eng.process_planar(&mut l, &mut r);

        let active_ids: Vec<NoteId> = eng
            .active_notes
            .iter()
            .filter(|a| a.in_use)
            .map(|a| a.note_id)
            .collect();
        assert!(
            active_ids.contains(&NoteId(2)),
            "expected second note 100 samples after first to fire, active={active_ids:?}"
        );
        assert!(
            !active_ids.contains(&NoteId(1)),
            "expected first note's NoteOff at sample 50 to fire, active={active_ids:?}"
        );
    }

    #[test]
    fn drum_oneshots_do_not_overflow_active_notes_tracker() {
        use daw_core::{AutomationCurve, SynthParams, Track};
        let mut p = Project::new_starter();
        p.tracks.clear();
        p.loop_enabled = false;
        p.tempo_map = vec![TempoEvent::new(Tick::ZERO, 120.0)];
        let drum_notes: Vec<MidiNote> = (0..130)
            .map(|i| MidiNote {
                id: NoteId(100 + i),
                pitch: 36 + (i % 16) as u8,
                start: Tick::ZERO,
                length: Tick(3840),
                velocity: 100,
                muted: false,
            })
            .collect();
        p.tracks.push(Track {
            id: TrackId(1),
            name: "Drums".into(),
            strip: Default::default(),
            solo: false,
            instrument: Some(daw_core::Device {
                id: DeviceId(1),
                bypassed: false,
                kind: DeviceKind::DrumSampler {
                    kit_id: "electronic".into(),
                    pads: Vec::new(),
                    kit_b_id: "acoustic".into(),
                    pads_b: Vec::new(),
                },
            }),
            clips: vec![Clip::Midi {
                id: ClipId(1),
                name: "D".into(),
                start: Tick::ZERO,
                length: Tick(7680),
                content_offset_ticks: Tick::ZERO,
                fade_in_ticks: Tick::ZERO,
                fade_out_ticks: Tick::ZERO,
                fade_in_curve: AutomationCurve::Linear,
                fade_out_curve: AutomationCurve::Linear,
                notes: drum_notes,
                pitch_bend: Vec::new(),
                loop_enabled: false,
                gain_db: 0.0,
                automation: Vec::new(),
            }],
            automation: Vec::new(),
            color_index: 0,
            locked: false,
        });
        p.tracks.push(Track {
            id: TrackId(2),
            name: "Synth".into(),
            strip: Default::default(),
            solo: false,
            instrument: Some(daw_core::Device {
                id: DeviceId(2),
                bypassed: false,
                kind: DeviceKind::BuiltinSynth(SynthParams::default()),
            }),
            clips: vec![Clip::Midi {
                id: ClipId(2),
                name: "S".into(),
                start: Tick(100),
                length: Tick(7680),
                content_offset_ticks: Tick::ZERO,
                fade_in_ticks: Tick::ZERO,
                fade_out_ticks: Tick::ZERO,
                fade_in_curve: AutomationCurve::Linear,
                fade_out_curve: AutomationCurve::Linear,
                notes: vec![MidiNote {
                    id: NoteId(999),
                    pitch: 69,
                    start: Tick::ZERO,
                    length: Tick(7000),
                    velocity: 110,
                    muted: false,
                }],
                pitch_bend: Vec::new(),
                loop_enabled: false,
                gain_db: 0.0,
                automation: Vec::new(),
            }],
            automation: Vec::new(),
            color_index: 1,
            locked: false,
        });
        let snap = Arc::new(ArrangementSnapshot::compile(&p, 48_000, &HashMap::new(), &HashMap::new()));
        let mut eng = AudioEngine::new(48_000, Arc::new(AtomicBool::new(false)), None, None, None);
        eng.install_processor_direct(DeviceId(1), LiveProcessorPayload::Drums(Box::new(DrumSampler::new(48_000.0))));
        eng.install_processor_direct(DeviceId(2), LiveProcessorPayload::Synth(Box::new(SubtractiveSynth::new(48_000.0, SynthParams::default()))));
        eng.set_snapshot_direct(snap);
        eng.set_playing(true);
        let mut l = vec![0.0f32; 4096];
        let mut r = vec![0.0f32; 4096];
        eng.process_planar(&mut l, &mut r);
        assert!(eng.active_notes.iter().filter(|a| a.in_use).count() == 1);
        eng.set_playing(false);
        let mut after_l = vec![0.0f32; 24_000];
        let mut after_r = vec![0.0f32; 24_000];
        eng.process_planar(&mut after_l, &mut after_r);
        let tail_peak = after_l[16_000..].iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(tail_peak < 1e-3, "expected synth silenced after Stop, got {tail_peak}");
    }

    #[test]
    fn delayed_sound_survives_a_seek_loop_wraps_pre_chunk_and_supports_35_tracks() {
        use daw_core::{AutomationCurve, EffectParams, SynthParams, Track};
        // PDC reset on seek
        let mut p = Project::new_starter();
        p.tracks[0].strip.effects.clear();
        p.tracks[0].instrument = Some(daw_core::Device {
            id: DeviceId(1),
            bypassed: false,
            kind: DeviceKind::BuiltinSynth(SynthParams::default()),
        });
        let mut t2 = p.tracks[0].clone();
        t2.id = TrackId(2);
        t2.instrument = None;
        t2.clips.clear();
        t2.strip.effects.push(daw_core::Device {
            id: DeviceId(99),
            bypassed: false,
            kind: DeviceKind::BuiltinEffect(EffectParams::Filter { cutoff_hz: 12000.0, resonance: 0.7, mode: 0, mix: 0.0 }),
        });
        p.tracks.push(t2);
        let mut lat = HashMap::new();
        lat.insert(DeviceId(99), 8_000u32);
        let snap = Arc::new(ArrangementSnapshot::compile(&p, 48_000, &HashMap::new(), &lat));
        let mut eng = AudioEngine::new(48_000, Arc::new(AtomicBool::new(false)), None, None, None);
        eng.set_snapshot_direct(snap);
        eng.set_playing(true);
        let mut l = vec![0.0f32; 12_000];
        let mut r = vec![0.0f32; 12_000];
        eng.process_planar(&mut l, &mut r);
        // What was played may still come out, then there is silence.
        eng.seek(48_000 * 100);
        let mut peak = |eng: &mut AudioEngine, n: usize| {
            eng.process_planar(&mut l[..n], &mut r[..n]);
            l[..n].iter().fold(0.0f32, |m, x| m.max(x.abs()))
        };
        peak(&mut eng, 12_000);
        peak(&mut eng, 12_000);
        assert!(peak(&mut eng, 12_000) < 1e-3);

        // Pre-chunk wrap when playhead starts past loop_end
        let mut pl = Project::new_starter();
        pl.tempo_map = vec![TempoEvent::new(Tick::ZERO, 120.0)];
        pl.loop_enabled = true;
        pl.loop_start = Tick::ZERO;
        pl.loop_end = Tick::from_beats(1);
        if let Clip::Midi { notes, length, .. } = &mut pl.tracks[0].clips[0] {
            *length = Tick::from_beats(4);
            *notes = vec![MidiNote {
                id: NoteId(1),
                pitch: 69,
                start: Tick(1200),
                length: Tick(960),
                velocity: 127,
                muted: false,
            }];
        }
        let snap_l = Arc::new(ArrangementSnapshot::compile(&pl, 48_000, &HashMap::new(), &HashMap::new()));
        let mut eng_l = AudioEngine::new(48_000, Arc::new(AtomicBool::new(false)), None, None, None);
        eng_l.set_snapshot_direct(snap_l);
        eng_l.seek(30_000);
        eng_l.set_playing(true);
        let mut bl = vec![0.0f32; 256];
        let mut br = vec![0.0f32; 256];
        eng_l.process_planar(&mut bl, &mut br);
        assert!(bl.iter().fold(0.0f32, |m, x| m.max(x.abs())) < 1e-3);

        // Track #35 audible (cap raised from 32 -> 64)
        let mut p35 = Project::new_starter();
        p35.tracks.clear();
        p35.loop_enabled = false;
        for i in 0..35u64 {
            p35.tracks.push(Track {
                id: TrackId(i + 1),
                name: format!("T{i}"),
                strip: daw_core::ChannelStrip { muted: i != 34, ..Default::default() },
                solo: false,
                instrument: Some(daw_core::Device {
                    id: DeviceId(i + 1),
                    bypassed: false,
                    kind: DeviceKind::BuiltinSynth(SynthParams::default()),
                }),
                clips: vec![Clip::Midi {
                    id: ClipId(i + 1),
                    name: "C".into(),
                    start: Tick::ZERO,
                    length: Tick(3840),
                    content_offset_ticks: Tick::ZERO,
                    fade_in_ticks: Tick::ZERO,
                    fade_out_ticks: Tick::ZERO,
                    fade_in_curve: AutomationCurve::Linear,
                    fade_out_curve: AutomationCurve::Linear,
                    notes: vec![MidiNote { id: NoteId(i + 1), pitch: 60, start: Tick::ZERO, length: Tick(2000), velocity: 120, muted: false }],
                    pitch_bend: Vec::new(),
                    loop_enabled: false,
                    gain_db: 0.0,
                    automation: Vec::new(),
                }],
                automation: Vec::new(),
                color_index: 0,
                locked: false,
            });
        }
        let s35 = Arc::new(ArrangementSnapshot::compile(&p35, 48_000, &HashMap::new(), &HashMap::new()));
        let mut e35 = AudioEngine::new(48_000, Arc::new(AtomicBool::new(false)), None, None, None);
        e35.set_snapshot_direct(s35);
        e35.set_playing(true);
        let mut l35 = vec![0.0f32; 4096];
        let mut r35 = vec![0.0f32; 4096];
        e35.process_planar(&mut l35, &mut r35);
        assert!(l35.iter().fold(0.0f32, |m, x| m.max(x.abs())) > 0.01);
    }

    #[test]
    fn set_param_track_gain_persists_without_snapshot() {
        let (mut cmd_tx, cmd_rx) = rtrb::RingBuffer::new(16);
        let p = Project::new_starter();
        let tid = p.tracks[0].id;
        let snap = Arc::new(ArrangementSnapshot::compile(&p, 48_000, &HashMap::new(), &HashMap::new()));
        let mut eng = AudioEngine::new(48_000, Arc::new(AtomicBool::new(false)), Some(cmd_rx), None, None);
        eng.set_snapshot_direct(snap);
        eng.set_playing(true);
        cmd_tx.push(EngineCommand::SetParam { target: ParamId::TrackGain(tid), value: -80.0 }).unwrap();
        let mut l = vec![0.0f32; 4096];
        let mut r = vec![0.0f32; 4096];
        eng.process_planar(&mut l, &mut r);
        assert!(l[3000..].iter().fold(0.0f32, |m, x| m.max(x.abs())) < 0.01);
    }
}
