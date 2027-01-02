//! Immutable arrangement snapshot compiled on the main/worker thread from `daw_core::Project`.
//! Swapping a snapshot on the audio thread never resets live DSP state.

use daw_core::{Device, AssetId, AutomationCurve, AutomationLane, ChannelStrip, Clip, ClipId, DeviceId, DeviceKind,
    DrumPad, NoteId, ParamId, Project, SynthParams, TempoMap, Tick, TrackId, db_to_linear,
};
use std::collections::HashMap;
use std::sync::Arc;

/// Shape a normalized fade progress `t` in `[0.0, 1.0]` using the chosen `AutomationCurve`.
#[inline]
pub fn shape_fade_curve(t: f32, curve: AutomationCurve) -> f32 {
    let c = t.clamp(0.0, 1.0);
    match curve {
        AutomationCurve::Step => if c >= 0.5 { 1.0 } else { 0.0 },
        AutomationCurve::Linear => c,
        AutomationCurve::EaseIn => c * c,
        AutomationCurve::EaseOut => 1.0 - (1.0 - c) * (1.0 - c),
    }
}

/// Evaluate combined clip fade-in / fade-out gain in `[0.0, 1.0]` at position `pos` within `len`.
/// Both timeline visualization and audio/MIDI playback share this exact curve math.
#[inline]
pub fn clip_fade_gain(
    pos: f32,
    len: f32,
    fade_in: f32,
    fade_out: f32,
    fade_in_curve: AutomationCurve,
    fade_out_curve: AutomationCurve,
) -> f32 {
    if len <= 0.0 {
        return 1.0;
    }
    let mut fi = fade_in.clamp(0.0, len);
    let mut fo = fade_out.clamp(0.0, len);
    if fi + fo > len {
        let s = len / (fi + fo);
        fi *= s;
        fo *= s;
    }
    let p = pos.clamp(0.0, len);
    let g_in = if fi > 0.0 && p < fi {
        shape_fade_curve(p / fi, fade_in_curve)
    } else {
        1.0
    };
    let g_out = if fo > 0.0 && p > len - fo {
        shape_fade_curve((len - p) / fo, fade_out_curve)
    } else {
        1.0
    };
    g_in * g_out
}

/// Stereo audio buffer pre-resampled to the engine's sample rate.
#[derive(Clone)]
pub struct AudioBuffer {
    pub left: Arc<[f32]>,
    pub right: Arc<[f32]>,
}

impl AudioBuffer {
    pub fn from_vecs(left: Vec<f32>, right: Vec<f32>) -> Self {
        Self {
            left: Arc::from(left),
            right: Arc::from(right),
        }
    }

    pub fn from_mono(mono: Vec<f32>) -> Self {
        let arc: Arc<[f32]> = Arc::from(mono);
        Self {
            left: arc.clone(),
            right: arc,
        }
    }

    pub fn len(&self) -> usize {
        self.left.len().min(self.right.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduledEventKind {
    NoteOn { pitch: u8, velocity: u8 },
    NoteOff { pitch: u8 },
    PitchBend { value: i16 },
}

#[derive(Debug, Clone, Copy)]
pub struct ScheduledEvent {
    pub sample: u64,
    pub tick: Tick,
    pub clip_id: ClipId,
    pub note_id: Option<NoteId>,
    pub kind: ScheduledEventKind,
}

#[derive(Clone)]
pub struct ScheduledAudioClip {
    pub clip_id: ClipId,
    pub start_sample: u64,
    pub end_sample: u64,
    /// Original clip origin (used to convert clip-local sample offset to clip-local ticks across loops).
    pub orig_start_sample: u64,
    pub orig_start_tick: Tick,
    /// If a later audio clip starts before this clip finishes, this marks the takeover sample
    /// where the earlier clip performs a rapid smooth fade-out while leaving stored length intact.
    pub overlap_fade_start: Option<u64>,
    pub fade_in_samples: f32,
    pub fade_out_samples: f32,
    pub fade_in_curve: AutomationCurve,
    pub fade_out_curve: AutomationCurve,
    /// Static pre-FX clip gain offset in dB (`0.0` = no-op).
    pub gain_db: f32,
    /// Optional clip-local `ClipGain` lane (ticks relative to clip start, additive dB pre-FX).
    pub clip_gain_lane: Option<AutomationLane>,
    /// Optional clip-local `ClipPan` lane (ticks relative to clip start, additive pan pre-FX).
    pub clip_pan_lane: Option<AutomationLane>,
    /// Non-destructively play samples backwards inside `[source_offset_frames, source_offset_frames + len)`.
    pub reversed: bool,
    pub source_offset_frames: usize,
    pub buffer: AudioBuffer,
}

#[derive(Clone)]
pub enum InstrumentConfig {
    Synth(SynthParams),
    DrumSampler { pads: Vec<DrumPad>, pads_b: Vec<DrumPad> },
    SoundFont {
        volume: u8,
        pan: u8,
        expression: u8,
        reverb_send: u8,
        chorus_send: u8,
        gain_db: f32,
        bank: u16,
        program: u8,
    },
    Clap,
}

#[derive(Clone)]
pub struct DeviceConfig {
    pub id: DeviceId,
    pub bypassed: bool,
    pub kind: DeviceKind,
}

#[derive(Clone)]
pub struct TrackSnapshot {
    pub id: TrackId,
    pub audible: bool, // false when muted or silenced by another track's solo
    pub gain_db: f32,
    pub pan: f32,
    /// Volume of the track's group, on top of fader and automation.
    pub group_gain: f32,
    pub sends: [f32; 2],
    pub instrument: Option<(DeviceId, bool, InstrumentConfig)>, // (id, bypassed, cfg)
    pub effects: Vec<DeviceConfig>,
    pub events: Vec<ScheduledEvent>,
    pub audio_clips: Vec<ScheduledAudioClip>,
    pub automation: Vec<AutomationLane>,
    /// Delay compensation samples added to align this track with the highest-latency track.
    pub pdc_delay_samples: usize,
    /// Delay of this track's own devices.
    pub latency_samples: usize,
}

#[derive(Clone)]
pub struct ArrangementSnapshot {
    pub sample_rate: u32,
    pub tempo_map: TempoMap,
    pub time_sig_num: u8,
    pub time_sig_den: u8,
    pub loop_enabled: bool,
    pub loop_start_sample: u64,
    pub loop_end_sample: u64,
    pub tracks: Vec<TrackSnapshot>,
    pub master: ChannelStrip,
    pub shared_fx: Vec<Device>,
    pub max_latency_samples: usize,
    /// Delay of the master effects.
    pub master_latency_samples: usize,
}

impl ArrangementSnapshot {
    /// Compile a `Project` into an immutable snapshot ready for lock-free handoff to the engine.
    pub fn compile(
        project: &Project,
        sample_rate: u32,
        audio_assets: &HashMap<AssetId, AudioBuffer>,
        device_latencies: &HashMap<DeviceId, u32>,
    ) -> Self {
        let tempo_map = project.build_tempo_map();
        let song_end_tick = project.end_tick(&tempo_map, sample_rate);
        let any_solo = project.any_solo();

        let loop_start_sample = tempo_map.tick_to_samples(project.loop_start, sample_rate);
        let loop_end_raw = tempo_map.tick_to_samples(project.loop_end, sample_rate);
        let loop_end_sample = if loop_end_raw > loop_start_sample {
            loop_end_raw
        } else {
            loop_start_sample + sample_rate as u64 * 2
        };

        let fx_latency = |fx: &Device| match &fx.kind {
            _ if fx.bypassed => 0,
            DeviceKind::BuiltinEffect(daw_core::EffectParams::PitchCorrect { .. }) => crate::dsp_pitch::PITCH_CORRECT_LATENCY,
            DeviceKind::BuiltinEffect(daw_core::EffectParams::VocalTune { .. }) => {
                crate::vocal_tune::vocal_tune_latency(sample_rate as f32)
            }
            _ => device_latencies.get(&fx.id).copied().unwrap_or(0) as usize,
        };
        let mut track_latencies = Vec::with_capacity(project.tracks.len());
        let mut tracks = Vec::with_capacity(project.tracks.len());

        for track in &project.tracks {
            // A frozen track plays its recording: its devices rest and only fader and pan stay live.
            let frozen = project
                .frozen_tracks
                .iter()
                .find(|f| f.active && f.track == track.id)
                .and_then(|f| audio_assets.get(&f.asset));
            let resting;
            let track = if frozen.is_some() {
                let mut t = track.clone();
                t.clips.clear();
                t.automation.retain(|l| matches!(l.target, ParamId::TrackGain(_) | ParamId::TrackPan(_)));
                for dev in t.instrument.iter_mut().chain(&mut t.strip.effects) {
                    dev.bypassed = true;
                }
                resting = t;
                &resting
            } else {
                track
            };
            let group = track.strip.group.and_then(|id| project.groups.iter().find(|g| g.id == id));
            let audible = !track.strip.muted && (!any_solo || track.solo) && !group.is_some_and(|g| g.muted);
            let mut latency: usize = 0;

            let instrument = track.instrument.as_ref().map(|dev| {
                if !dev.bypassed {
                    latency += device_latencies.get(&dev.id).copied().unwrap_or(0) as usize;
                }
                let cfg = match &dev.kind {
                    DeviceKind::BuiltinSynth(p) => InstrumentConfig::Synth(*p),
                    DeviceKind::DrumSampler { pads, pads_b, .. } => {
                        InstrumentConfig::DrumSampler { pads: pads.clone(), pads_b: pads_b.clone() }
                    }
                    DeviceKind::SoundFont {
                        volume,
                        pan,
                        expression,
                        reverb_send,
                        chorus_send,
                        gain_db,
                        bank,
                        program,
                        ..
                    } => InstrumentConfig::SoundFont {
                        volume: *volume,
                        pan: *pan,
                        expression: *expression,
                        reverb_send: *reverb_send,
                        chorus_send: *chorus_send,
                        gain_db: *gain_db,
                        bank: *bank,
                        program: *program,
                    },
                    DeviceKind::Clap { .. } => InstrumentConfig::Clap,
                    DeviceKind::BuiltinEffect(_) => InstrumentConfig::Clap,
                };
                (dev.id, dev.bypassed, cfg)
            });

            let effects: Vec<DeviceConfig> = track
                .strip
                .effects
                .iter()
                .map(|fx| {
                    latency += fx_latency(fx);
                    DeviceConfig {
                        id: fx.id,
                        bypassed: fx.bypassed,
                        kind: fx.kind.clone(),
                    }
                })
                .collect();

            track_latencies.push(latency);

            let mut events = Vec::new();
            let mut audio_clips = Vec::new();

            for clip in &track.clips {
                match clip {
                    Clip::Midi {
                        id,
                        start,
                        length,
                        content_offset_ticks,
                        fade_in_ticks,
                        fade_out_ticks,
                        fade_in_curve,
                        fade_out_curve,
                        notes,
                        pitch_bend,
                        loop_enabled,
                        gain_db,
                        automation,
                        ..
                    } => {
                        let win_start = content_offset_ticks.0.max(0);
                        let clip_len = length.0.max(0);
                        let fi_f = fade_in_ticks.0.max(0) as f32;
                        let fo_f = fade_out_ticks.0.max(0) as f32;
                        let has_fade = fi_f > 0.0 || fo_f > 0.0;
                        let clip_gain_lane = automation
                            .iter()
                            .find(|l| matches!(l.target, ParamId::ClipGain(_)));
                        let has_clip_gain = *gain_db != 0.0 || clip_gain_lane.is_some();
                        let stop_tick = if *loop_enabled && clip_len > 0 {
                            daw_core::clip_loop_stop_tick(track, *id, *start, *length, song_end_tick)
                        } else {
                            Tick(start.0 + clip_len)
                        };
                        // Treat looped regions as one continuous span (matching Logic Pro):
                        // fade-in applies only at the start of pass 0, fade-out only at the final stop.
                        let total_span_f = (stop_tick.0 - start.0).max(clip_len).max(1) as f32;
                        const MAX_REPEATS_PER_CLIP: usize = 4096;
                        let mut rep_start = start.0;
                        let mut rep_idx = 0usize;
                        while (rep_start < stop_tick.0 || (rep_start == start.0 && clip_len == 0))
                            && rep_idx < MAX_REPEATS_PER_CLIP
                        {
                            let rep_len = (stop_tick.0 - rep_start).min(clip_len);
                            let win_end = win_start + rep_len;
                            for n in notes {
                                if n.muted {
                                    continue;
                                }
                                let n_lo = n.start.0;
                                let n_hi = n.start.0 + n.length.0.max(1);
                                // Non-destructive trim: skip notes completely outside [win_start, win_end)
                                if n_hi <= win_start || n_lo >= win_end {
                                    continue;
                                }
                                let vis_lo = n_lo.max(win_start);
                                let vis_hi = n_hi.min(win_end);
                                let rel_start = vis_lo - win_start;
                                let abs_start = Tick(rep_start + rel_start);
                                let abs_end = Tick(rep_start + (vis_hi - win_start));
                                let vel = if has_fade || has_clip_gain {
                                    let mut g = if has_fade {
                                        let region_pos = (rep_start - start.0) as f32
                                            + rel_start as f32
                                            + ((vis_hi - vis_lo).min(480) as f32) * 0.5;
                                        clip_fade_gain(
                                            region_pos,
                                            total_span_f,
                                            fi_f,
                                            fo_f,
                                            *fade_in_curve,
                                            *fade_out_curve,
                                        )
                                    } else {
                                        1.0
                                    };
                                    if has_clip_gain {
                                        let auto_db = clip_gain_lane
                                            .and_then(|l| l.evaluate(Tick(rel_start)))
                                            .unwrap_or(0.0);
                                        g *= db_to_linear(*gain_db + auto_db);
                                    }
                                    (n.velocity as f32 * g).round().clamp(1.0, 127.0) as u8
                                } else {
                                    n.velocity.clamp(1, 127)
                                };
                                let s_on = tempo_map.tick_to_samples(abs_start, sample_rate);
                                let s_off = tempo_map
                                    .tick_to_samples(abs_end, sample_rate)
                                    .max(s_on.saturating_add(1));
                                events.push(ScheduledEvent {
                                    sample: s_on,
                                    tick: abs_start,
                                    clip_id: *id,
                                    note_id: Some(n.id),
                                    kind: ScheduledEventKind::NoteOn {
                                        pitch: n.pitch.min(127),
                                        velocity: vel,
                                    },
                                });
                                events.push(ScheduledEvent {
                                    sample: s_off,
                                    tick: abs_end,
                                    clip_id: *id,
                                    note_id: Some(n.id),
                                    kind: ScheduledEventKind::NoteOff {
                                        pitch: n.pitch.min(127),
                                    },
                                });
                            }
                            for &(rel_tick, val) in pitch_bend {
                                if rel_tick.0 >= win_start && rel_tick.0 < win_end {
                                    let abs_tick = Tick(rep_start + (rel_tick.0 - win_start));
                                    events.push(ScheduledEvent {
                                        sample: tempo_map.tick_to_samples(abs_tick, sample_rate),
                                        tick: abs_tick,
                                        clip_id: *id,
                                        note_id: None,
                                        kind: ScheduledEventKind::PitchBend { value: val },
                                    });
                                }
                            }
                            if !*loop_enabled || clip_len <= 0 {
                                break;
                            }
                            rep_start += clip_len;
                            rep_idx += 1;
                        }
                    }
                    Clip::Audio {
                        id,
                        start,
                        asset,
                        source_offset,
                        source_length,
                        fade_in_ticks,
                        fade_out_ticks,
                        fade_in_curve,
                        fade_out_curve,
                        loop_enabled,
                        gain_db,
                        automation,
                        reversed,
                        ..
                    } => {
                        let Some(buf) = audio_assets.get(asset) else {
                            continue;
                        };
                        let offset = (*source_offset as usize).min(buf.len());
                        let avail = buf.len().saturating_sub(offset);
                        let len = (*source_length as usize).min(avail);
                        if len == 0 {
                            continue;
                        }
                        let start_sample = tempo_map.tick_to_samples(*start, sample_rate);
                        let end_sample = start_sample + len as u64;
                        let end_tick = tempo_map.samples_to_tick(end_sample, sample_rate);
                        let clip_len_ticks = (end_tick.0 - start.0).max(1);
                        let stop_tick = if *loop_enabled {
                            daw_core::clip_loop_stop_tick(
                                track,
                                *id,
                                *start,
                                Tick(clip_len_ticks),
                                song_end_tick,
                            )
                        } else {
                            end_tick
                        };
                        let stop_sample = if *loop_enabled {
                            if stop_tick == end_tick {
                                end_sample
                            } else {
                                tempo_map.tick_to_samples(stop_tick, sample_rate)
                            }
                        } else {
                            end_sample
                        };
                        let fade_in_samples = if fade_in_ticks.0 > 0 {
                            tempo_map
                                .tick_to_samples(Tick(start.0 + fade_in_ticks.0), sample_rate)
                                .saturating_sub(start_sample) as f32
                        } else {
                            0.0
                        };
                        let fade_out_samples = if fade_out_ticks.0 > 0 {
                            end_sample.saturating_sub(
                                tempo_map.tick_to_samples(
                                    Tick((end_tick.0 - fade_out_ticks.0).max(start.0)),
                                    sample_rate,
                                ),
                            ) as f32
                        } else {
                            0.0
                        };
                        let clip_gain_lane = automation
                            .iter()
                            .find(|l| matches!(l.target, ParamId::ClipGain(_)) && !l.points.is_empty())
                            .cloned();
                        let clip_pan_lane = automation
                            .iter()
                            .find(|l| matches!(l.target, ParamId::ClipPan(_)) && !l.points.is_empty())
                            .cloned();
                        // Step unstretched audio clip repeats strictly in samples (matching Ableton Warp-Off /
                        // REAPER Timebase: Time) so tempo changes never insert gaps or chop repeats.
                        // Apply fade-in only on the first pass and fade-out only at the final stop.
                        const MAX_AUDIO_REPEATS: usize = 4096;
                        let mut rep_start_sample = start_sample;
                        let mut rep_idx = 0usize;
                        while rep_start_sample < stop_sample && rep_idx < MAX_AUDIO_REPEATS {
                            let max_rep_len = if *loop_enabled {
                                stop_sample.saturating_sub(rep_start_sample) as usize
                            } else {
                                len
                            };
                            let rep_len = len.min(max_rep_len);
                            if rep_len == 0 {
                                break;
                            }
                            let rep_end_sample = rep_start_sample + rep_len as u64;
                            let is_first = rep_idx == 0;
                            let is_last = !*loop_enabled || rep_end_sample >= stop_sample;
                            audio_clips.push(ScheduledAudioClip {
                                clip_id: *id,
                                start_sample: rep_start_sample,
                                end_sample: rep_end_sample,
                                orig_start_sample: start_sample,
                                orig_start_tick: *start,
                                overlap_fade_start: None,
                                fade_in_samples: if is_first { fade_in_samples } else { 0.0 },
                                fade_out_samples: if is_last { fade_out_samples } else { 0.0 },
                                fade_in_curve: *fade_in_curve,
                                fade_out_curve: *fade_out_curve,
                                gain_db: if gain_db.is_finite() { *gain_db } else { 0.0 },
                                clip_gain_lane: clip_gain_lane.clone(),
                                clip_pan_lane: clip_pan_lane.clone(),
                                reversed: *reversed,
                                // Reversed passes start from the window's end, so a truncated
                                // final pass drops frames from the front of the window.
                                source_offset_frames: if *reversed { offset + (len - rep_len) } else { offset },
                                buffer: buf.clone(),
                            });
                            if !*loop_enabled {
                                break;
                            }
                            rep_start_sample = rep_end_sample;
                            rep_idx += 1;
                        }
                    }
                }
            }

            if let Some(buf) = frozen {
                audio_clips.push(ScheduledAudioClip {
                    clip_id: ClipId(0),
                    start_sample: 0,
                    end_sample: buf.len() as u64,
                    orig_start_sample: 0,
                    orig_start_tick: Tick::ZERO,
                    overlap_fade_start: None,
                    fade_in_samples: 0.0,
                    fade_out_samples: 0.0,
                    fade_in_curve: AutomationCurve::Linear,
                    fade_out_curve: AutomationCurve::Linear,
                    gain_db: daw_core::FROZEN_HEADROOM_DB,
                    clip_gain_lane: None,
                    clip_pan_lane: None,
                    reversed: false,
                    source_offset_frames: 0,
                    buffer: buf.clone(),
                });
            }

            // Sort NoteOff before NoteOn at identical sample offsets so re-triggers don't eat NoteOn.
            events.sort_by_key(|e| {
                let order = match e.kind {
                    ScheduledEventKind::NoteOff { .. } => 0u8,
                    ScheduledEventKind::PitchBend { .. } => 1u8,
                    ScheduledEventKind::NoteOn { .. } => 2u8,
                };
                (e.sample, order)
            });

            // Sort audio clips and compute overlap takeover fade points.
            audio_clips.sort_by_key(|c| c.start_sample);
            for i in 0..audio_clips.len().saturating_sub(1) {
                let next_start = audio_clips[i + 1].start_sample;
                // Two clips that fade out and in over the whole overlap blend: a crossfade.
                // A tick is up to about 60 samples long.
                let overlap = audio_clips[i].end_sample.saturating_sub(next_start) as f32 - 64.0;
                let blend = audio_clips[i].fade_out_samples.min(audio_clips[i + 1].fade_in_samples);
                if overlap > 0.0 && blend >= overlap {
                    continue;
                }
                if audio_clips[i].end_sample > next_start {
                    audio_clips[i].overlap_fade_start = Some(next_start);
                }
            }

            tracks.push(TrackSnapshot {
                id: track.id,
                audible,
                gain_db: track.strip.gain_db,
                pan: track.strip.pan,
                group_gain: group.map_or(1.0, |g| 10.0_f32.powf(g.gain_db.clamp(-96.0, 12.0) / 20.0)),
                sends: track.strip.sends.map(|s| if s.is_finite() { s.clamp(0.0, 1.0) } else { 0.0 }),
                instrument,
                effects,
                events,
                audio_clips,
                automation: track.automation.clone(),
                pdc_delay_samples: 0,
                latency_samples: 0,
            });
        }

        let max_latency = track_latencies.iter().copied().max().unwrap_or(0);
        for (t, &lat) in tracks.iter_mut().zip(track_latencies.iter()) {
            t.pdc_delay_samples = max_latency.saturating_sub(lat);
            t.latency_samples = lat;
        }

        Self {
            sample_rate,
            tempo_map,
            time_sig_num: project.time_sig.0.max(1),
            time_sig_den: project.time_sig.1.max(1),
            loop_enabled: project.loop_enabled,
            loop_start_sample,
            loop_end_sample,
            tracks,
            master: project.master.clone(),
            shared_fx: project.shared_fx.clone(),
            max_latency_samples: max_latency,
            master_latency_samples: project.master.effects.iter().map(fx_latency).sum(),
        }
    }

    /// Delay of everything that is heard, compared to the playhead.
    pub fn song_latency(&self) -> usize {
        self.max_latency_samples + self.master_latency_samples
    }

    /// Whether this note sounds at sample `at`: its next event from there on is its end.
    pub fn note_sounds(&self, track_id: TrackId, clip_id: ClipId, note_id: NoteId, pitch: u8, at: u64) -> bool {
        let Some(track) = self.tracks.iter().find(|t| t.id == track_id && t.audible) else {
            return false;
        };
        let from = track.events.partition_point(|e| e.sample < at);
        let next = track.events[from..].iter().find(|e| e.clip_id == clip_id && e.note_id == Some(note_id));
        next.is_some_and(|e| e.kind == ScheduledEventKind::NoteOff { pitch })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::MidiNote;

    #[test]
    fn clip_fade_gain_shapes_in_and_out_curves_independently() {
        assert!((clip_fade_gain(0.0, 100.0, 20.0, 20.0, AutomationCurve::Linear, AutomationCurve::Linear) - 0.0).abs() < 1e-6);
        assert!((clip_fade_gain(10.0, 100.0, 20.0, 20.0, AutomationCurve::Linear, AutomationCurve::Linear) - 0.5).abs() < 1e-6);
        assert!((clip_fade_gain(50.0, 100.0, 20.0, 20.0, AutomationCurve::Linear, AutomationCurve::Linear) - 1.0).abs() < 1e-6);
        assert!((clip_fade_gain(90.0, 100.0, 20.0, 20.0, AutomationCurve::Linear, AutomationCurve::Linear) - 0.5).abs() < 1e-6);
        // Independent curves: EaseIn on Fade In (0.25 at midpoint) does NOT affect EaseOut on Fade Out (0.75 at midpoint)!
        assert!((clip_fade_gain(10.0, 100.0, 20.0, 20.0, AutomationCurve::EaseIn, AutomationCurve::EaseOut) - 0.25).abs() < 1e-6);
        assert!((clip_fade_gain(90.0, 100.0, 20.0, 20.0, AutomationCurve::EaseIn, AutomationCurve::EaseOut) - 0.75).abs() < 1e-6);
        assert!((clip_fade_gain(9.0, 100.0, 20.0, 0.0, AutomationCurve::Step, AutomationCurve::Linear) - 0.0).abs() < 1e-6);
        assert!((clip_fade_gain(11.0, 100.0, 20.0, 0.0, AutomationCurve::Step, AutomationCurve::Linear) - 1.0).abs() < 1e-6);
        // Overlapping fade-in + fade-out rescale proportionally instead of collapsing
        let mid = clip_fade_gain(50.0, 100.0, 80.0, 80.0, AutomationCurve::Linear, AutomationCurve::Linear);
        assert!((mid - 1.0).abs() < 1e-5, "expected midpoint gain 1.0, got {mid}");
    }

    #[test]
    fn non_destructive_midi_trim_hides_then_restores_notes_and_fades_velocity() {
        let mut p = Project::new_starter();
        let n1 = MidiNote { id: NoteId(10), pitch: 60, start: Tick(0), length: Tick(480), velocity: 100, muted: false };
        let n2 = MidiNote { id: NoteId(11), pitch: 64, start: Tick(960), length: Tick(480), velocity: 100, muted: false };
        p.tracks[0].clips = vec![Clip::Midi {
            id: ClipId(20),
            name: "TrimTest".into(),
            start: Tick(1920),
            length: Tick(1920),
            content_offset_ticks: Tick(960), // left-trimmed past n1
            fade_in_ticks: Tick(960),
            fade_out_ticks: Tick(0),
            fade_in_curve: AutomationCurve::Linear,
            fade_out_curve: AutomationCurve::Linear,
            notes: vec![n1, n2],
            pitch_bend: Vec::new(),
            loop_enabled: false,
            gain_db: 0.0,
            automation: Vec::new(),
        }];
        let snap = ArrangementSnapshot::compile(&p, 48_000, &HashMap::new(), &HashMap::new());
        let note_ons: Vec<_> = snap.tracks[0]
            .events
            .iter()
            .filter_map(|e| match e.kind {
                ScheduledEventKind::NoteOn { pitch, velocity } => Some((e.tick, pitch, velocity)),
                _ => None,
            })
            .collect();
        assert_eq!(note_ons.len(), 1, "n1 should be hidden while left-trimmed");
        assert_eq!(note_ons[0].0, Tick(1920));
        assert_eq!(note_ons[0].1, 64);
        assert!(note_ons[0].2 < 50, "fade-in should soften velocity, got {}", note_ons[0].2);

        // Extend left edge back out to content_offset_ticks = 0 -> n1 returns intact!
        if let Clip::Midi { start, length, content_offset_ticks, fade_in_ticks, .. } = &mut p.tracks[0].clips[0] {
            *start = Tick(960);
            *length = Tick(2880);
            *content_offset_ticks = Tick(0);
            *fade_in_ticks = Tick(0);
        }
        let snap2 = ArrangementSnapshot::compile(&p, 48_000, &HashMap::new(), &HashMap::new());
        let note_ons2: Vec<_> = snap2.tracks[0]
            .events
            .iter()
            .filter_map(|e| match e.kind {
                ScheduledEventKind::NoteOn { pitch, velocity } => Some((e.tick, pitch, velocity)),
                _ => None,
            })
            .collect();
        assert_eq!(note_ons2, vec![(Tick(960), 60, 100), (Tick(1920), 64, 100)]);
    }

    #[test]
    fn looped_midi_clip_repeats_until_next_clip_without_locking_song() {
        let mut p = Project::new_starter();
        p.loop_enabled = false;
        p.loop_start = Tick::ZERO;
        p.loop_end = Tick::from_bars(4, 4);
        let beat_note = |id, start| MidiNote {
            id: NoteId(id),
            pitch: 60,
            start: Tick(start),
            length: Tick(480),
            velocity: 100,
            muted: false,
        };
        // 1-bar clip at bar 0, looped until next clip at bar 2.5 (10 beats = 9600 ticks)
        p.tracks[0].clips = vec![
            Clip::Midi {
                id: ClipId(1),
                name: "Loop".into(),
                start: Tick::ZERO,
                length: Tick::from_bars(1, 4), // 3840
                content_offset_ticks: Tick::ZERO,
                fade_in_ticks: Tick::ZERO,
                fade_out_ticks: Tick::ZERO,
                fade_in_curve: AutomationCurve::Linear,
                fade_out_curve: AutomationCurve::Linear,
                notes: vec![beat_note(10, 0), beat_note(11, 2400)], // tick 0 and beat 2.5
                pitch_bend: Vec::new(),
                loop_enabled: true,
                gain_db: 0.0,
                automation: Vec::new(),
            },
            Clip::Midi {
                id: ClipId(2),
                name: "Break".into(),
                start: Tick(9600), // bar 2.5
                length: Tick::from_bars(2, 4),
                content_offset_ticks: Tick::ZERO,
                fade_in_ticks: Tick::ZERO,
                fade_out_ticks: Tick::ZERO,
                fade_in_curve: AutomationCurve::Linear,
                fade_out_curve: AutomationCurve::Linear,
                notes: vec![beat_note(20, 0)],
                pitch_bend: Vec::new(),
                loop_enabled: false,
                gain_db: 0.0,
                automation: Vec::new(),
            },
        ];
        let snap = ArrangementSnapshot::compile(&p, 48_000, &HashMap::new(), &HashMap::new());
        let ons: Vec<i64> = snap.tracks[0]
            .events
            .iter()
            .filter_map(|e| match e.kind {
                ScheduledEventKind::NoteOn { .. } => Some(e.tick.0),
                _ => None,
            })
            .collect();
        // Rep 0: 0, 2400; Rep 1: 3840, 6240; Rep 2 (trimmed to 1920): 7680 (skips 10080 >= 9600); Break: 9600
        assert_eq!(ons, vec![0, 2400, 3840, 6240, 7680, 9600]);
    }

    #[test]
    fn looped_audio_gapless_under_tempo_change_and_fades_span_full_loop() {
        use daw_core::{AssetId, TempoEvent, Track};
        let mut p = Project::new_starter();
        p.tracks.clear();
        p.loop_enabled = false;
        p.tempo_map = vec![
            TempoEvent::new(Tick::ZERO, 120.0),
            TempoEvent::new(Tick::from_bars(1, 4), 60.0),
        ];
        let aid = AssetId(10);
        let mut assets = HashMap::new();
        assets.insert(aid, AudioBuffer { left: vec![0.5; 50_000].into(), right: vec![0.5; 50_000].into() });
        p.tracks.push(Track {
            id: TrackId(1),
            name: "Audio".into(),
            strip: Default::default(),
            solo: false,
            instrument: None,
            clips: vec![
                Clip::Audio {
                    id: ClipId(1),
                    name: "Loop".into(),
                    start: Tick::ZERO,
                    asset: aid,
                    source_offset: 0,
                    source_length: 50_000,
                    fade_in_ticks: Tick::from_beats(1),
                    fade_out_ticks: Tick::from_beats(1),
                    fade_in_curve: AutomationCurve::Linear,
                    fade_out_curve: AutomationCurve::Linear,
                    loop_enabled: true,
                    gain_db: 0.0,
                    automation: Vec::new(),
                    reversed: false,
                },
                Clip::Audio {
                    id: ClipId(2),
                    name: "Stop".into(),
                    start: Tick::from_bars(8, 4),
                    asset: aid,
                    source_offset: 0,
                    source_length: 50_000,
                    fade_in_ticks: Tick::ZERO,
                    fade_out_ticks: Tick::ZERO,
                    fade_in_curve: AutomationCurve::Linear,
                    fade_out_curve: AutomationCurve::Linear,
                    loop_enabled: false,
                    gain_db: 0.0,
                    automation: Vec::new(),
                    reversed: false,
                },
            ],
            automation: Vec::new(),
            color_index: 0,
            locked: false,
        });
        let snap = ArrangementSnapshot::compile(&p, 48_000, &assets, &HashMap::new());
        let ac: Vec<_> = snap.tracks[0].audio_clips.iter().filter(|c| c.clip_id == ClipId(1)).collect();
        assert!(ac.len() >= 3);
        for w in ac.windows(2) {
            assert_eq!(w[1].start_sample, w[0].end_sample, "looped audio seam must stay gapless in samples");
        }
        assert!(ac[0].fade_in_samples > 0.0 && ac[0].fade_out_samples == 0.0);
        assert!(ac[1].fade_in_samples == 0.0 && ac[1].fade_out_samples == 0.0);
        assert!(ac.last().unwrap().fade_out_samples > 0.0);
    }

    #[test]
    fn looped_midi_fade_spans_full_region_pitch_bend_no_leak_and_repeats_capped() {
        use daw_core::Track;
        let mut p = Project::new_starter();
        p.tracks.clear();
        p.loop_enabled = false;
        p.tracks.push(Track {
            id: TrackId(1),
            name: "Lead".into(),
            strip: Default::default(),
            solo: false,
            instrument: Some(daw_core::Device {
                id: DeviceId(1),
                bypassed: false,
                kind: DeviceKind::BuiltinSynth(SynthParams::default()),
            }),
            clips: vec![
                Clip::Midi {
                    id: ClipId(1),
                    name: "FadeLoop".into(),
                    start: Tick::ZERO,
                    length: Tick::from_bars(1, 4),
                    content_offset_ticks: Tick::ZERO,
                    fade_in_ticks: Tick::from_beats(2),
                    fade_out_ticks: Tick::from_beats(2),
                    fade_in_curve: AutomationCurve::Linear,
                    fade_out_curve: AutomationCurve::Linear,
                    notes: vec![MidiNote { id: NoteId(1), pitch: 60, start: Tick::ZERO, length: Tick(480), velocity: 120, muted: false }],
                    pitch_bend: vec![(Tick(3840), 8000)],
                    loop_enabled: true,
                    gain_db: 0.0,
                    automation: Vec::new(),
                },
                Clip::Midi {
                    id: ClipId(2),
                    name: "Stop".into(),
                    start: Tick::from_bars(2, 4),
                    length: Tick::from_bars(1, 4),
                    content_offset_ticks: Tick::ZERO,
                    fade_in_ticks: Tick::ZERO,
                    fade_out_ticks: Tick::ZERO,
                    fade_in_curve: AutomationCurve::Linear,
                    fade_out_curve: AutomationCurve::Linear,
                    notes: Vec::new(),
                    pitch_bend: Vec::new(),
                    loop_enabled: false,
                    gain_db: 0.0,
                    automation: Vec::new(),
                },
            ],
            automation: Vec::new(),
            color_index: 0,
            locked: false,
        });
        let snap = ArrangementSnapshot::compile(&p, 48_000, &HashMap::new(), &HashMap::new());
        let vels: Vec<u8> = snap.tracks[0].events.iter().filter_map(|e| match e.kind {
            ScheduledEventKind::NoteOn { velocity, .. } => Some(velocity),
            _ => None,
        }).collect();
        assert_eq!(vels.len(), 2);
        assert!(vels[0] < 40, "pass 0 fades in from start");
        assert_eq!(vels[1], 120, "repeat 2 must not pump down inside the looped region");
        assert!(snap.tracks[0].events.iter().all(|e| !matches!(e.kind, ScheduledEventKind::PitchBend { .. })));

        // 1-tick looped clip cap
        if let Clip::Midi { length, notes, .. } = &mut p.tracks[0].clips[0] {
            *length = Tick(1);
            notes[0].length = Tick(1);
        }
        p.tracks[0].clips[1].set_start(Tick::from_bars(8, 4));
        let capped = ArrangementSnapshot::compile(&p, 48_000, &HashMap::new(), &HashMap::new());
        assert!(capped.tracks[0].events.len() <= 4096 * 2, "repeat cap must bound 1-tick loop expansion");
    }

    #[test]
    fn midi_clip_gain_and_automation_scale_velocity_additively() {
        use daw_core::{AutomationMode, AutomationPoint};
        let mut p = Project::new_starter();
        let cid = ClipId(77);
        p.tracks[0].clips = vec![Clip::Midi {
            id: cid,
            name: "Dyn".into(),
            start: Tick::ZERO,
            length: Tick(3840),
            content_offset_ticks: Tick::ZERO,
            fade_in_ticks: Tick::ZERO,
            fade_out_ticks: Tick::ZERO,
            fade_in_curve: AutomationCurve::Linear,
            fade_out_curve: AutomationCurve::Linear,
            notes: vec![
                MidiNote { id: NoteId(1), pitch: 60, start: Tick(0), length: Tick(480), velocity: 100, muted: false },
                MidiNote { id: NoteId(2), pitch: 64, start: Tick(1920), length: Tick(480), velocity: 100, muted: false },
            ],
            pitch_bend: Vec::new(),
            loop_enabled: false,
            gain_db: -6.0206, // ~0.5x linear
            automation: vec![AutomationLane {
                target: ParamId::ClipGain(cid),
                points: vec![
                    AutomationPoint { tick: Tick(0), value: 0.0, curve: AutomationCurve::Step },
                    AutomationPoint { tick: Tick(1920), value: -6.0206, curve: AutomationCurve::Step },
                ],
                mode: AutomationMode::Relative,
            }],
        }];
        let snap = ArrangementSnapshot::compile(&p, 48_000, &HashMap::new(), &HashMap::new());
        let vels: Vec<u8> = snap.tracks[0]
            .events
            .iter()
            .filter_map(|e| match e.kind {
                ScheduledEventKind::NoteOn { velocity, .. } => Some(velocity),
                _ => None,
            })
            .collect();
        assert_eq!(vels, vec![50, 25], "expected -6 dB -> ~50 and -12 dB -> ~25");
    }
}
