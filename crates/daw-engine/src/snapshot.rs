//! Immutable arrangement snapshot compiled on the main/worker thread from `daw_core::Project`.
//! Swapping a snapshot on the audio thread never resets live DSP state.

use daw_core::{
    AssetId, AutomationLane, ChannelStrip, Clip, ClipId, DeviceId, DeviceKind, DrumPad,
    NoteId, Project, SynthParams, TempoMap, Tick, TrackId,
};
use std::collections::HashMap;
use std::sync::Arc;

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
    /// If a later audio clip starts before this clip finishes, this marks the takeover sample
    /// where the earlier clip performs a rapid smooth fade-out while leaving stored length intact.
    pub overlap_fade_start: Option<u64>,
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
    pub instrument: Option<(DeviceId, bool, InstrumentConfig)>, // (id, bypassed, cfg)
    pub effects: Vec<DeviceConfig>,
    pub events: Vec<ScheduledEvent>,
    pub audio_clips: Vec<ScheduledAudioClip>,
    pub automation: Vec<AutomationLane>,
    /// Delay compensation samples added to align this track with the highest-latency track.
    pub pdc_delay_samples: usize,
}

#[derive(Clone)]
pub struct ArrangementSnapshot {
    pub sample_rate: u32,
    pub tempo_map: TempoMap,
    pub time_sig_num: u8,
    pub loop_enabled: bool,
    pub loop_start_sample: u64,
    pub loop_end_sample: u64,
    pub tracks: Vec<TrackSnapshot>,
    pub master: ChannelStrip,
    pub max_latency_samples: usize,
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
        let any_solo = project.any_solo();

        let loop_start_sample = tempo_map.tick_to_samples(project.loop_start, sample_rate);
        let loop_end_raw = tempo_map.tick_to_samples(project.loop_end, sample_rate);
        let loop_end_sample = if loop_end_raw > loop_start_sample {
            loop_end_raw
        } else {
            loop_start_sample + sample_rate as u64 * 2
        };

        let mut track_latencies = Vec::with_capacity(project.tracks.len());
        let mut tracks = Vec::with_capacity(project.tracks.len());

        for track in &project.tracks {
            let audible = !track.strip.muted && (!any_solo || track.solo);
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
                    if !fx.bypassed {
                        latency += device_latencies.get(&fx.id).copied().unwrap_or(0) as usize;
                    }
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
                        notes,
                        pitch_bend,
                        ..
                    } => {
                        let clip_end = *start + *length;
                        for n in notes {
                            if n.muted {
                                continue;
                            }
                            let n_start = *start + n.start;
                            if n_start >= clip_end {
                                continue;
                            }
                            let n_end = Tick((n_start.0 + n.length.0.max(1)).min(clip_end.0));
                            let s_on = tempo_map.tick_to_samples(n_start, sample_rate);
                            let s_off = tempo_map
                                .tick_to_samples(n_end, sample_rate)
                                .max(s_on.saturating_add(1));
                            events.push(ScheduledEvent {
                                sample: s_on,
                                tick: n_start,
                                clip_id: *id,
                                note_id: Some(n.id),
                                kind: ScheduledEventKind::NoteOn {
                                    pitch: n.pitch.min(127),
                                    velocity: n.velocity.clamp(1, 127),
                                },
                            });
                            events.push(ScheduledEvent {
                                sample: s_off,
                                tick: n_end,
                                clip_id: *id,
                                note_id: Some(n.id),
                                kind: ScheduledEventKind::NoteOff {
                                    pitch: n.pitch.min(127),
                                },
                            });
                        }
                        for &(rel_tick, val) in pitch_bend {
                            let abs_tick = *start + rel_tick;
                            if abs_tick >= *start && abs_tick <= clip_end {
                                events.push(ScheduledEvent {
                                    sample: tempo_map.tick_to_samples(abs_tick, sample_rate),
                                    tick: abs_tick,
                                    clip_id: *id,
                                    note_id: None,
                                    kind: ScheduledEventKind::PitchBend { value: val },
                                });
                            }
                        }
                    }
                    Clip::Audio {
                        id,
                        start,
                        asset,
                        source_offset,
                        source_length,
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
                        audio_clips.push(ScheduledAudioClip {
                            clip_id: *id,
                            start_sample,
                            end_sample: start_sample + len as u64,
                            overlap_fade_start: None,
                            source_offset_frames: offset,
                            buffer: buf.clone(),
                        });
                    }
                }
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
                if audio_clips[i].end_sample > next_start {
                    audio_clips[i].overlap_fade_start = Some(next_start);
                }
            }

            tracks.push(TrackSnapshot {
                id: track.id,
                audible,
                gain_db: track.strip.gain_db,
                pan: track.strip.pan,
                instrument,
                effects,
                events,
                audio_clips,
                automation: track.automation.clone(),
                pdc_delay_samples: 0,
            });
        }

        let max_latency = track_latencies.iter().copied().max().unwrap_or(0);
        for (t, &lat) in tracks.iter_mut().zip(track_latencies.iter()) {
            t.pdc_delay_samples = max_latency.saturating_sub(lat);
        }

        Self {
            sample_rate,
            tempo_map,
            time_sig_num: project.time_sig.0.max(1),
            loop_enabled: project.loop_enabled,
            loop_start_sample,
            loop_end_sample,
            tracks,
            master: project.master.clone(),
            max_latency_samples: max_latency,
        }
    }

    pub fn note_exists(&self, track_id: TrackId, clip_id: ClipId, note_id: NoteId) -> bool {
        let Some(track) = self.tracks.iter().find(|t| t.id == track_id) else {
            return false;
        };
        if !track.audible {
            return false;
        }
        track.events.iter().any(|e| {
            e.clip_id == clip_id
                && e.note_id == Some(note_id)
                && matches!(e.kind, ScheduledEventKind::NoteOn { .. })
        })
    }
}
