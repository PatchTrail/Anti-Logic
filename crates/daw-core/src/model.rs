use crate::ids::{AssetId, ClipId, DeviceId, IdGen, NoteId, TrackId};
use crate::params::*;
use crate::time::{TICKS_PER_QUARTER, TempoEvent, TempoMap, Tick};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const PROJECT_FORMAT_VERSION: u32 = 1;
pub const DRUM_PAD_COUNT: usize = 16;
pub const DRUM_TOTAL_PADS: usize = 32;
pub const DRUM_BASE_NOTE: u8 = 36;
pub const DRUM_BANK_B_BASE_NOTE: u8 = 52;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub format_version: u32,
    #[serde(default = "default_project_name")]
    pub name: String,
    pub tempo_map: Vec<TempoEvent>,
    pub time_sig: (u8, u8),
    #[serde(default)]
    pub loop_enabled: bool,
    #[serde(default)]
    pub loop_start: Tick,
    #[serde(default = "default_loop_end")]
    pub loop_end: Tick,
    pub assets: Vec<Asset>,
    pub tracks: Vec<Track>,
    pub master: ChannelStrip,
    /// Recordings that exist both as recorded and with the noise removed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clean_versions: Vec<CleanVersion>,
    /// Recordings that were also made slower, faster, higher or lower.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stretch_versions: Vec<StretchVersion>,
    /// Several recordings of the same part, to pick the best moments from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub take_sets: Vec<TakeSet>,
    /// Tracks recorded to audio, to save processing or for people without the plugins.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frozen_tracks: Vec<FrozenTrack>,
    /// The finished song, for people without the plugins on the master.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mix_recording: Option<MixRecording>,
    /// Track groups with a common volume and mute.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<TrackGroup>,
    /// Effects every track can send to, in the order of `ChannelStrip::sends`: reverb, delay.
    /// Empty until a track uses one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shared_fx: Vec<Device>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackGroup {
    pub id: u32,
    pub name: String,
    pub gain_db: f32,
    #[serde(default)]
    pub muted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MixRecording {
    /// Recorded `FROZEN_HEADROOM_DB` quieter than the song, from its start.
    pub asset: AssetId,
    /// `Project::song_fingerprint` at the time of recording.
    pub fingerprint: u64,
}

fn fingerprint(value: &impl Serialize) -> u64 {
    let bytes = serde_json::to_vec(value).unwrap_or_default();
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3))
}

fn forget_plugin_settings<'a>(devices: impl Iterator<Item = &'a mut Device>) {
    for dev in devices {
        if let DeviceKind::Clap { state, param_values, .. } = &mut dev.kind {
            state.clear();
            param_values.clear();
        }
    }
}

/// Recordings are made this much quieter than the track, so that loud tracks are not clipped.
pub const FROZEN_HEADROOM_DB: f32 = 24.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrozenTrack {
    pub track: TrackId,
    /// Instrument, clips and insert effects as audio from the song's start, before fader and pan.
    pub asset: AssetId,
    /// `Project::track_fingerprint` at the time of recording.
    pub fingerprint: u64,
    /// Play the recording although the plugins are there.
    #[serde(default)]
    pub active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanVersion {
    pub original: AssetId,
    pub cleaned: AssetId,
    /// Most noise reduction allowed, in dB.
    pub strength_db: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TakeSet {
    pub takes: Vec<Take>,
}

/// `from..from + frames` of a recording, played `at` frames after the start of its set.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Take {
    pub asset: AssetId,
    pub from: u64,
    pub frames: u64,
    pub at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StretchVersion {
    pub original: AssetId,
    pub stretched: AssetId,
    /// 2.0 = twice as fast.
    pub speed: f64,
    #[serde(default)]
    pub semitones: f32,
}

fn default_project_name() -> String {
    "Untitled".into()
}

fn default_loop_end() -> Tick {
    Tick::from_bars(4, 4)
}

impl Default for Project {
    fn default() -> Self {
        Self::new_starter()
    }
}

impl Project {
    /// Create a clean starter project with one ready-to-play built-in synth track.
    pub fn new_starter() -> Self {
        let mut ids = IdGen::default();
        let synth_id = ids.device();
        let track_id = ids.track();
        let clip_id = ids.clip();

        // Dreamy 4-bar Dmaj7 -> Bm7 -> Gmaj7 -> Aadd9 voicing with gentle singing top melody
        let mut starter_notes = Vec::new();
        let bars: [([u8; 3], [(u8, i64, i64, u8); 4]); 4] = [
            // Bar 1: Dmaj7 (F#3, A3, C#4) + melody F#4 -> A4 -> E4 -> F#4
            ([54, 57, 61], [(66, 0, 900, 86), (69, 960, 880, 92), (64, 1920, 880, 80), (66, 2880, 900, 84)]),
            // Bar 2: Bm7 (D3, F#3, A3) + melody D4 -> F#4 -> B4 -> A4
            ([50, 54, 57], [(62, 0, 900, 82), (66, 960, 880, 88), (71, 1920, 900, 94), (69, 2880, 900, 82)]),
            // Bar 3: Gmaj7 (D3, F#3, B3) + melody G4 -> F#4 -> E4 -> D4
            ([50, 54, 59], [(67, 0, 900, 86), (66, 960, 880, 82), (64, 1920, 880, 78), (62, 2880, 900, 76)]),
            // Bar 4: Aadd9 (E3, A3, B3) + melody E4 -> F#4 -> E4 (warm resolving sigh)
            ([52, 57, 59], [(64, 0, 900, 80), (66, 960, 900, 84), (64, 1920, 1780, 78), (61, 2880, 880, 68)]),
        ];
        for (bi, (pad, mel)) in bars.iter().enumerate() {
            let base = bi as i64 * 3840;
            for &p in pad {
                starter_notes.push(MidiNote {
                    id: ids.note(),
                    pitch: p,
                    start: Tick(base),
                    length: Tick(3720),
                    velocity: 62,
                    muted: false,
                });
            }
            for &(p, off, len, vel) in mel {
                starter_notes.push(MidiNote {
                    id: ids.note(),
                    pitch: p,
                    start: Tick(base + off),
                    length: Tick(len),
                    velocity: vel,
                    muted: false,
                });
            }
        }
        let starter_synth = SynthParams {
            waveform: 2, // warm triangle
            detune_cents: 9.0,
            filter_cutoff_hz: 1_950.0,
            filter_resonance: 0.12,
            filter_env_amount: 0.32,
            amp_attack_ms: 42.0,
            amp_decay_ms: 260.0,
            amp_sustain: 0.72,
            amp_release_ms: 320.0,
            gain_db: -4.0,
        };

        Self {
            format_version: PROJECT_FORMAT_VERSION,
            name: "Untitled".into(),
            tempo_map: vec![TempoEvent::new(Tick::ZERO, 120.0)],
            time_sig: (4, 4),
            loop_enabled: true,
            loop_start: Tick::ZERO,
            loop_end: Tick::from_bars(4, 4),
            assets: Vec::new(),
            tracks: vec![Track {
                id: track_id,
                name: "Synth Lead".into(),
                strip: ChannelStrip::default(),
                solo: false,
                instrument: Some(Device {
                    id: synth_id,
                    bypassed: false,
                    kind: DeviceKind::BuiltinSynth(starter_synth),
                }),
                clips: vec![Clip::Midi {
                    id: clip_id,
                    name: "Daydream".into(),
                    start: Tick::ZERO,
                    length: Tick::from_bars(4, 4),
                    content_offset_ticks: Tick::ZERO,
                    fade_in_ticks: Tick::ZERO,
                    fade_out_ticks: Tick::ZERO,
                    fade_in_curve: AutomationCurve::Linear,
                    fade_out_curve: AutomationCurve::Linear,
                    notes: starter_notes,
                    pitch_bend: Vec::new(),
                    loop_enabled: false,
                    gain_db: 0.0,
                    automation: Vec::new(),
                }],
                automation: Vec::new(),
                color_index: 0,
                locked: false,
            }],
            master: ChannelStrip::default(),
            clean_versions: Vec::new(),
            stretch_versions: Vec::new(),
            take_sets: Vec::new(),
            frozen_tracks: Vec::new(),
            mix_recording: None,
            groups: Vec::new(),
            shared_fx: Vec::new(),
        }
    }

    pub fn build_tempo_map(&self) -> TempoMap {
        TempoMap::from_events(&self.tempo_map)
    }

    /// Re-seed an ID generator strictly above every ID present in the project.
    pub fn next_id_gen(&self) -> IdGen {
        let mut g = IdGen::default();
        for a in &self.assets {
            g.ensure_above(a.id.0);
        }
        for t in &self.tracks {
            g.ensure_above(t.id.0);
            if let Some(d) = &t.instrument {
                g.ensure_above(d.id.0);
            }
            for fx in &t.strip.effects {
                g.ensure_above(fx.id.0);
            }
            for c in &t.clips {
                match c {
                    Clip::Midi { id, notes, .. } => {
                        g.ensure_above(id.0);
                        for n in notes {
                            g.ensure_above(n.id.0);
                        }
                    }
                    Clip::Audio { id, .. } => g.ensure_above(id.0),
                }
            }
        }
        for fx in self.master.effects.iter().chain(&self.shared_fx) {
            g.ensure_above(fx.id.0);
        }
        g
    }

    /// Validate structural and numeric invariants (rejects NaN/INF, bad paths, negative lengths,
    /// unsorted automation, duplicate IDs, and out-of-range drum pad indexes).
    pub fn validate(&self) -> Result<(), String> {
        if self.format_version > PROJECT_FORMAT_VERSION {
            return Err(format!(
                "Unsupported project format version {} (max supported: {})",
                self.format_version, PROJECT_FORMAT_VERSION
            ));
        }
        if self.time_sig.0 == 0 || self.time_sig.1 == 0 {
            return Err("Time signature numerator and denominator must be non-zero".into());
        }
        if self.tempo_map.is_empty() {
            return Err("Tempo map must contain at least one tempo event".into());
        }
        for ev in &self.tempo_map {
            if !ev.bpm.is_finite() || ev.bpm <= 0.0 {
                return Err(format!("Invalid tempo BPM {}", ev.bpm));
            }
        }
        if !self.master.gain_db.is_finite()
            || !self.master.pan.is_finite()
            || !(-1.0..=1.0).contains(&self.master.pan)
        {
            return Err("Master gain/pan out of valid range".into());
        }
        for asset in &self.assets {
            if let AssetLocation::Bundled { key } = &asset.location
                && !is_safe_bundled_key(key)
            {
                return Err(format!("Unsafe bundled asset key rejected: '{key}'"));
            }
        }
        let mut seen_tracks = HashSet::new();
        let mut seen_devices = HashSet::new();
        for track in &self.tracks {
            if !seen_tracks.insert(track.id) {
                return Err(format!("Duplicate track ID {}", track.id));
            }
            if !track.strip.gain_db.is_finite()
                || !track.strip.pan.is_finite()
                || !(-1.0..=1.0).contains(&track.strip.pan)
            {
                return Err(format!("Track '{}' has invalid gain/pan", track.name));
            }
            for c in &track.clips {
                match c {
                    Clip::Midi {
                        name,
                        length,
                        fade_in_ticks,
                        fade_out_ticks,
                        gain_db,
                        automation,
                        ..
                    } => {
                        if length.0 < 0 || fade_in_ticks.0 < 0 || fade_out_ticks.0 < 0 {
                            return Err(format!("MIDI clip '{name}' has negative length or fade"));
                        }
                        if !gain_db.is_finite() {
                            return Err(format!("MIDI clip '{name}' has non-finite gain_db"));
                        }
                        validate_automation_lanes(&format!("MIDI clip '{name}'"), automation)?;
                    }
                    Clip::Audio {
                        name,
                        fade_in_ticks,
                        fade_out_ticks,
                        gain_db,
                        automation,
                        ..
                    } => {
                        if fade_in_ticks.0 < 0 || fade_out_ticks.0 < 0 {
                            return Err(format!("Audio clip '{name}' has negative fade"));
                        }
                        if !gain_db.is_finite() {
                            return Err(format!("Audio clip '{name}' has non-finite gain_db"));
                        }
                        validate_automation_lanes(&format!("Audio clip '{name}'"), automation)?;
                    }
                }
            }
            validate_automation_lanes(&format!("Track '{}'", track.name), &track.automation)?;
            if let Some(inst) = &track.instrument {
                if !seen_devices.insert(inst.id) {
                    return Err(format!("Duplicate device ID {}", inst.id));
                }
                validate_device(inst)?;
            }
            for fx in &track.strip.effects {
                if !seen_devices.insert(fx.id) {
                    return Err(format!("Duplicate device ID {}", fx.id));
                }
                validate_device(fx)?;
            }
        }
        for fx in self.master.effects.iter().chain(&self.shared_fx) {
            if !seen_devices.insert(fx.id) {
                return Err(format!("Duplicate device ID {}", fx.id));
            }
            validate_device(fx)?;
        }
        Ok(())
    }

    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }

    pub fn from_json(json: &str) -> Result<Self, String> {
        let proj: Project = serde_json::from_str(json).map_err(|e| format!("JSON parse error: {e}"))?;
        proj.validate()?;
        Ok(proj)
    }

    /// Total project duration in ticks (at least 4 bars or end of latest clip / loop).
    /// Every device in the project, read-only (see `devices_mut`).
    pub fn devices(&self) -> impl Iterator<Item = &Device> {
        self.tracks
            .iter()
            .flat_map(|t| t.instrument.iter().chain(t.strip.effects.iter()))
            .chain(self.master.effects.iter())
            .chain(self.shared_fx.iter())
    }

    /// Every device in the project: instruments, track inserts and master inserts.
    pub fn devices_mut(&mut self) -> impl Iterator<Item = &mut Device> {
        self.tracks
            .iter_mut()
            .flat_map(|t| t.instrument.iter_mut().chain(t.strip.effects.iter_mut()))
            .chain(self.master.effects.iter_mut())
            .chain(self.shared_fx.iter_mut())
    }

    /// Convert an audio asset and every clip using it to `new_sr` frames, after its samples were
    /// resampled to `new_frames` on load. No-op when the asset is already stored at that rate.
    pub fn conform_audio_asset(&mut self, asset_id: AssetId, new_sr: u32, new_frames: u64) {
        let Some(asset) = self.assets.iter_mut().find(|a| a.id == asset_id) else {
            return;
        };
        let AssetKind::Audio { sample_rate, frames } = &mut asset.kind else {
            return;
        };
        if *sample_rate == new_sr || *sample_rate == 0 || new_sr == 0 {
            return;
        }
        let ratio = new_sr as f64 / *sample_rate as f64;
        *sample_rate = new_sr;
        *frames = new_frames;
        for clip in self.tracks.iter_mut().flat_map(|t| t.clips.iter_mut()) {
            if let Clip::Audio { asset, source_offset, source_length, .. } = clip
                && *asset == asset_id
            {
                *source_offset = ((*source_offset as f64 * ratio).round() as u64).min(new_frames);
                *source_length = ((*source_length as f64 * ratio).round() as u64).max(1);
            }
        }
        for take in self.take_sets.iter_mut().flat_map(|s| &mut s.takes).filter(|t| t.asset == asset_id) {
            take.from = ((take.from as f64 * ratio).round() as u64).min(new_frames);
            take.frames = ((take.frames as f64 * ratio).round() as u64).max(1);
            take.at = (take.at as f64 * ratio).round() as i64;
        }
    }

    /// Changes whenever the sound of a track before its fader may have changed. Settings made in a
    /// plugin's own window are not part of it: plugins may store the same settings differently each time.
    pub fn track_fingerprint(&self, track: TrackId, end: Tick) -> u64 {
        let Some(mut t) = self.tracks.iter().find(|t| t.id == track).cloned() else {
            return 0;
        };
        t.name.clear();
        t.solo = false;
        t.locked = false;
        t.color_index = 0;
        t.strip.gain_db = 0.0;
        t.strip.pan = 0.0;
        t.strip.muted = false;
        t.strip.sends = [0.0; 2];
        t.strip.group = None;
        t.automation.retain(|l| !matches!(l.target, ParamId::TrackGain(_) | ParamId::TrackPan(_)));
        forget_plugin_settings(t.instrument.iter_mut().chain(&mut t.strip.effects));
        fingerprint(&(&t, &self.tempo_map, self.time_sig, end))
    }

    /// Like `track_fingerprint`, for the finished song including the mixer.
    pub fn song_fingerprint(&self) -> u64 {
        let mut p = self.clone();
        forget_plugin_settings(p.master.effects.iter_mut());
        for t in &mut p.tracks {
            t.name.clear();
            t.locked = false;
            t.color_index = 0;
            forget_plugin_settings(t.instrument.iter_mut().chain(&mut t.strip.effects));
        }
        fingerprint(&(&p.tracks, &p.master, &p.groups, &p.shared_fx, &p.tempo_map, p.time_sig))
    }

    /// Where an export ends. The cycle region only counts when a clip repeats itself up to its end.
    pub fn song_end_tick(&self, tempo_map: &TempoMap, sample_rate: u32) -> Tick {
        let mut p = std::borrow::Cow::Borrowed(self);
        if self.loop_enabled && !self.tracks.iter().flat_map(|t| &t.clips).any(Clip::loop_enabled) {
            p.to_mut().loop_enabled = false;
        }
        p.end_tick(tempo_map, sample_rate)
    }

    pub fn end_tick(&self, tempo_map: &TempoMap, sample_rate: u32) -> Tick {
        let mut max_tick = Tick(crate::time::ticks_per_bar(self.time_sig) * 4);
        if self.loop_enabled && self.loop_end > max_tick {
            max_tick = self.loop_end;
        }
        for t in &self.tracks {
            for c in &t.clips {
                let end = match c {
                    Clip::Midi { start, length, .. } => *start + Tick(length.0.max(0)),
                    Clip::Audio {
                        start,
                        asset,
                        source_offset,
                        source_length,
                        ..
                    } => {
                        let start_s = tempo_map.tick_to_samples(*start, sample_rate);
                        let (asset_sr, max_frames) = self
                            .assets
                            .iter()
                            .find(|a| a.id == *asset)
                            .and_then(|a| match a.kind {
                                AssetKind::Audio { sample_rate, frames } => {
                                    Some((sample_rate, frames.saturating_sub(*source_offset)))
                                }
                                _ => None,
                            })
                            .unwrap_or((sample_rate, *source_length));
                        let clamped_len = (*source_length).min(max_frames);
                        let dur_s = (clamped_len as f64 * sample_rate as f64
                            / asset_sr.max(1) as f64)
                            .round() as u64;
                        tempo_map.samples_to_tick(start_s + dur_s, sample_rate)
                    }
                };
                if end > max_tick {
                    max_tick = end;
                }
            }
        }
        Tick(max_tick.0.max(TICKS_PER_QUARTER))
    }

    pub fn any_solo(&self) -> bool {
        self.tracks.iter().any(|t| t.solo)
    }
}

fn validate_automation_lanes(owner: &str, lanes: &[AutomationLane]) -> Result<(), String> {
    for lane in lanes {
        for pt in &lane.points {
            if !pt.value.is_finite() {
                return Err(format!("{owner} has non-finite automation point"));
            }
        }
        if lane.points.windows(2).any(|w| w[0].tick > w[1].tick) {
            return Err(format!("{owner} has unsorted automation lane"));
        }
    }
    Ok(())
}

fn validate_device(device: &Device) -> Result<(), String> {
    if let DeviceKind::DrumSampler { pads, pads_b, .. } = &device.kind {
        for (bank_lbl, bank_pads) in [("A", pads), ("B", pads_b)] {
            let mut seen = HashSet::new();
            for pad in bank_pads {
                if pad.index as usize >= DRUM_PAD_COUNT {
                    return Err(format!(
                        "Drum sampler {} bank {bank_lbl} has out-of-range pad index {} (must be 0..=15)",
                        device.id, pad.index
                    ));
                }
                if !seen.insert(pad.index) {
                    return Err(format!(
                        "Drum sampler {} bank {bank_lbl} has duplicate pad index {}",
                        device.id, pad.index
                    ));
                }
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Asset {
    pub id: AssetId,
    pub location: AssetLocation,
    pub kind: AssetKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AssetLocation {
    /// Referenced by a stable key, never copied into the project folder.
    Bundled { key: String },
    /// Relative path inside the project folder (e.g. `assets/loop.wav`).
    Project { path: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AssetKind {
    Audio { sample_rate: u32, frames: u64 },
    SoundFont,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: TrackId,
    pub name: String,
    pub strip: ChannelStrip,
    pub solo: bool,
    pub instrument: Option<Device>,
    pub clips: Vec<Clip>,
    pub automation: Vec<AutomationLane>,
    #[serde(default)]
    pub color_index: u8,
    #[serde(default)]
    pub locked: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChannelStrip {
    pub gain_db: f32,
    pub pan: f32, // -1.0..=1.0
    pub muted: bool,
    pub effects: Vec<Device>,
    /// How much of the track, 0..=1, goes to the shared reverb and delay (after the fader).
    #[serde(default, skip_serializing_if = "no_sends")]
    pub sends: [f32; 2],
    /// `TrackGroup::id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<u32>,
}

fn no_sends(sends: &[f32; 2]) -> bool {
    *sends == [0.0; 2]
}

impl Default for ChannelStrip {
    fn default() -> Self {
        Self {
            gain_db: 0.0,
            pan: 0.0,
            muted: false,
            effects: Vec::new(),
            sends: [0.0; 2],
            group: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub id: DeviceId,
    pub bypassed: bool,
    pub kind: DeviceKind,
}

/// External plugin ABI format stored on plugin devices so project files stay backwards-compatible.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum PluginFormat {
    #[default]
    Clap,
    Vst3,
    Lv2,
}

impl PluginFormat {
    pub fn label(self) -> &'static str {
        match self {
            Self::Clap => "CLAP",
            Self::Vst3 => "VST3",
            Self::Lv2 => "LV2",
        }
    }
}

impl Device {
    pub fn display_name(&self) -> String {
        match &self.kind {
            DeviceKind::BuiltinSynth(_) => "Subtractive Synth".into(),
            DeviceKind::DrumSampler { .. } => "Drum Sampler".into(),
            DeviceKind::SoundFont { .. } => "SoundFont Player".into(),
            DeviceKind::BuiltinEffect(fx) => fx.kind_name().into(),
            DeviceKind::Clap { plugin_name, format, .. } => {
                if plugin_name.is_empty() {
                    format!("{} Plugin", format.label())
                } else {
                    plugin_name.clone()
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DeviceKind {
    BuiltinSynth(SynthParams),
    DrumSampler {
        #[serde(default)]
        kit_id: String,
        pads: Vec<DrumPad>,
        #[serde(default)]
        kit_b_id: String,
        #[serde(default)]
        pads_b: Vec<DrumPad>,
    },
    SoundFont {
        asset: AssetId,
        bank: u16,
        program: u8,
        #[serde(default = "default_cc_100")]
        volume: u8,
        #[serde(default = "default_cc_64")]
        pan: u8,
        #[serde(default = "default_cc_127")]
        expression: u8,
        #[serde(default = "default_cc_40")]
        reverb_send: u8,
        #[serde(default = "default_cc_10")]
        chorus_send: u8,
        #[serde(default = "default_sf_gain_db")]
        gain_db: f32,
    },
    BuiltinEffect(EffectParams),
    Clap {
        plugin_id: String,
        #[serde(default)]
        format: PluginFormat,
        #[serde(default)]
        plugin_name: String,
        #[serde(default)]
        state: Vec<u8>,
        #[serde(default)]
        param_values: Vec<(u32, f64)>,
    },
}

fn default_cc_100() -> u8 {
    100
}
fn default_cc_64() -> u8 {
    64
}
fn default_cc_127() -> u8 {
    127
}
fn default_cc_40() -> u8 {
    40
}
fn default_cc_10() -> u8 {
    10
}
fn default_sf_gain_db() -> f32 {
    -6.0
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SynthParams {
    pub waveform: u8, // 0=Saw, 1=Square, 2=Triangle, 3=Sine
    pub detune_cents: f32,
    pub filter_cutoff_hz: f32,
    pub filter_resonance: f32,
    pub filter_env_amount: f32,
    pub amp_attack_ms: f32,
    pub amp_decay_ms: f32,
    pub amp_sustain: f32,
    pub amp_release_ms: f32,
    pub gain_db: f32,
}

impl Default for SynthParams {
    fn default() -> Self {
        Self {
            waveform: 0,
            detune_cents: 6.0,
            filter_cutoff_hz: 2_800.0,
            filter_resonance: 0.18,
            filter_env_amount: 1_800.0,
            amp_attack_ms: 8.0,
            amp_decay_ms: 180.0,
            amp_sustain: 0.72,
            amp_release_ms: 240.0,
            gain_db: -8.0,
        }
    }
}

impl SynthParams {
    pub fn get(&self, id: u32) -> Option<f32> {
        match id {
            x if x == SynthParamId::Waveform as u32 => Some(self.waveform as f32),
            x if x == SynthParamId::Detune as u32 => Some(self.detune_cents),
            x if x == SynthParamId::FilterCutoffHz as u32 => Some(self.filter_cutoff_hz),
            x if x == SynthParamId::FilterResonance as u32 => Some(self.filter_resonance),
            x if x == SynthParamId::FilterEnvAmount as u32 => Some(self.filter_env_amount),
            x if x == SynthParamId::AmpAttackMs as u32 => Some(self.amp_attack_ms),
            x if x == SynthParamId::AmpDecayMs as u32 => Some(self.amp_decay_ms),
            x if x == SynthParamId::AmpSustain as u32 => Some(self.amp_sustain),
            x if x == SynthParamId::AmpReleaseMs as u32 => Some(self.amp_release_ms),
            x if x == SynthParamId::GainDb as u32 => Some(self.gain_db),
            _ => None,
        }
    }

    pub fn set(&mut self, id: u32, raw_value: f32) -> bool {
        let Some(desc) = find_descriptor(SYNTH_PARAMS, id) else {
            return false;
        };
        let v = desc.clamp(raw_value);
        match id {
            x if x == SynthParamId::Waveform as u32 => self.waveform = v.round() as u8,
            x if x == SynthParamId::Detune as u32 => self.detune_cents = v,
            x if x == SynthParamId::FilterCutoffHz as u32 => self.filter_cutoff_hz = v,
            x if x == SynthParamId::FilterResonance as u32 => self.filter_resonance = v,
            x if x == SynthParamId::FilterEnvAmount as u32 => self.filter_env_amount = v,
            x if x == SynthParamId::AmpAttackMs as u32 => self.amp_attack_ms = v,
            x if x == SynthParamId::AmpDecayMs as u32 => self.amp_decay_ms = v,
            x if x == SynthParamId::AmpSustain as u32 => self.amp_sustain = v,
            x if x == SynthParamId::AmpReleaseMs as u32 => self.amp_release_ms = v,
            x if x == SynthParamId::GainDb as u32 => self.gain_db = v,
            _ => return false,
        }
        true
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DrumPad {
    pub index: u8, // 0..=15, MIDI notes 36..=51
    #[serde(default)]
    pub name: String,
    pub asset: Option<AssetId>,
    pub gain_db: f32,
    pub pan: f32,
    pub tune_semitones: f32,
    pub muted: bool,
    pub choke_group: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum EffectParams {
    Filter {
        mode: u8, // 0=LP, 1=HP, 2=BP
        cutoff_hz: f32,
        resonance: f32,
        mix: f32,
    },
    Eq {
        low_gain_db: f32,
        mid_gain_db: f32,
        mid_freq_hz: f32,
        high_gain_db: f32,
    },
    Compressor {
        threshold_db: f32,
        ratio: f32,
        attack_ms: f32,
        release_ms: f32,
        makeup_db: f32,
    },
    Delay {
        time_ms: f32,
        feedback: f32,
        mix: f32,
    },
    Reverb {
        room_size: f32,
        damping: f32,
        mix: f32,
    },
    Drive {
        amount: f32,
        tone_hz: f32,
        mix: f32,
        output_db: f32,
    },
    PitchCorrect {
        key: u8,       // 0=C .. 11=B
        scale: u8,     // 0=Chromatic, 1=Major, 2=Minor, 3=PentMaj, 4=PentMin
        retune_ms: f32,
        mix: f32,
    },
    /// Pitch correction that keeps the character of the voice. Same keys and scales as `PitchCorrect`.
    VocalTune {
        key: u8,
        scale: u8,
        /// 0 = natural (vibrato stays), 1 = robot.
        robot: f32,
        amount: f32,
    },
}

impl EffectParams {
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Filter { .. } => "Filter",
            Self::Eq { .. } => "3-Band EQ",
            Self::Compressor { .. } => "Compressor",
            Self::Delay { .. } => "Delay",
            Self::Reverb { .. } => "Reverb",
            Self::Drive { .. } => "Drive",
            Self::PitchCorrect { .. } => "Pitch Correct",
            Self::VocalTune { .. } => "Vocal Tune",
        }
    }

    pub fn default_filter() -> Self {
        Self::Filter { mode: 0, cutoff_hz: 1_800.0, resonance: 0.707, mix: 1.0 }
    }
    pub fn default_eq() -> Self {
        Self::Eq { low_gain_db: 0.0, mid_gain_db: 0.0, mid_freq_hz: 1_000.0, high_gain_db: 0.0 }
    }
    pub fn default_compressor() -> Self {
        Self::Compressor { threshold_db: -14.0, ratio: 4.0, attack_ms: 10.0, release_ms: 120.0, makeup_db: 2.0 }
    }
    pub fn default_delay() -> Self {
        Self::Delay { time_ms: 375.0, feedback: 0.35, mix: 0.28 }
    }
    pub fn default_reverb() -> Self {
        Self::Reverb { room_size: 0.62, damping: 0.45, mix: 0.25 }
    }
    pub fn default_drive() -> Self {
        Self::Drive { amount: 0.35, tone_hz: 6_500.0, mix: 0.75, output_db: 0.0 }
    }
    pub fn default_vocal_tune() -> Self {
        Self::VocalTune { key: 0, scale: 0, robot: 0.2, amount: 1.0 }
    }
    pub fn default_pitch_correct() -> Self {
        Self::PitchCorrect { key: 0, scale: 0, retune_ms: 18.0, mix: 1.0 }
    }

    pub fn descriptors(&self) -> &'static [ParamDescriptor] {
        match self {
            Self::Filter { .. } => FILTER_PARAMS,
            Self::Eq { .. } => EQ_PARAMS,
            Self::Compressor { .. } => COMPRESSOR_PARAMS,
            Self::Delay { .. } => DELAY_PARAMS,
            Self::Reverb { .. } => REVERB_PARAMS,
            Self::Drive { .. } => DRIVE_PARAMS,
            Self::PitchCorrect { .. } => PITCH_CORRECT_PARAMS,
            Self::VocalTune { .. } => VOCAL_TUNE_PARAMS,
        }
    }

    pub fn get(&self, id: u32) -> Option<f32> {
        match *self {
            Self::Filter { mode, cutoff_hz, resonance, mix } => match id {
                x if x == FilterParamId::Mode as u32 => Some(mode as f32),
                x if x == FilterParamId::CutoffHz as u32 => Some(cutoff_hz),
                x if x == FilterParamId::Resonance as u32 => Some(resonance),
                x if x == FilterParamId::Mix as u32 => Some(mix),
                _ => None,
            },
            Self::Eq { low_gain_db, mid_gain_db, mid_freq_hz, high_gain_db } => match id {
                x if x == EqParamId::LowGainDb as u32 => Some(low_gain_db),
                x if x == EqParamId::MidGainDb as u32 => Some(mid_gain_db),
                x if x == EqParamId::MidFreqHz as u32 => Some(mid_freq_hz),
                x if x == EqParamId::HighGainDb as u32 => Some(high_gain_db),
                _ => None,
            },
            Self::Compressor { threshold_db, ratio, attack_ms, release_ms, makeup_db } => match id {
                x if x == CompressorParamId::ThresholdDb as u32 => Some(threshold_db),
                x if x == CompressorParamId::Ratio as u32 => Some(ratio),
                x if x == CompressorParamId::AttackMs as u32 => Some(attack_ms),
                x if x == CompressorParamId::ReleaseMs as u32 => Some(release_ms),
                x if x == CompressorParamId::MakeupDb as u32 => Some(makeup_db),
                _ => None,
            },
            Self::Delay { time_ms, feedback, mix } => match id {
                x if x == DelayParamId::TimeMs as u32 => Some(time_ms),
                x if x == DelayParamId::Feedback as u32 => Some(feedback),
                x if x == DelayParamId::Mix as u32 => Some(mix),
                _ => None,
            },
            Self::Reverb { room_size, damping, mix } => match id {
                x if x == ReverbParamId::RoomSize as u32 => Some(room_size),
                x if x == ReverbParamId::Damping as u32 => Some(damping),
                x if x == ReverbParamId::Mix as u32 => Some(mix),
                _ => None,
            },
            Self::Drive { amount, tone_hz, mix, output_db } => match id {
                x if x == DriveParamId::Amount as u32 => Some(amount),
                x if x == DriveParamId::ToneHz as u32 => Some(tone_hz),
                x if x == DriveParamId::Mix as u32 => Some(mix),
                x if x == DriveParamId::OutputDb as u32 => Some(output_db),
                _ => None,
            },
            Self::PitchCorrect { key, scale, retune_ms, mix } => match id {
                x if x == PitchCorrectParamId::Key as u32 => Some(key as f32),
                x if x == PitchCorrectParamId::Scale as u32 => Some(scale as f32),
                x if x == PitchCorrectParamId::RetuneMs as u32 => Some(retune_ms),
                x if x == PitchCorrectParamId::Mix as u32 => Some(mix),
                _ => None,
            },
            Self::VocalTune { key, scale, robot, amount } => match id {
                x if x == VocalTuneParamId::Key as u32 => Some(key as f32),
                x if x == VocalTuneParamId::Scale as u32 => Some(scale as f32),
                x if x == VocalTuneParamId::Robot as u32 => Some(robot),
                x if x == VocalTuneParamId::Amount as u32 => Some(amount),
                _ => None,
            },
        }
    }

    pub fn set(&mut self, id: u32, raw_value: f32) -> bool {
        let Some(desc) = find_descriptor(self.descriptors(), id) else {
            return false;
        };
        let v = desc.clamp(raw_value);
        match self {
            Self::Filter { mode, cutoff_hz, resonance, mix } => match id {
                x if x == FilterParamId::Mode as u32 => *mode = v.round() as u8,
                x if x == FilterParamId::CutoffHz as u32 => *cutoff_hz = v,
                x if x == FilterParamId::Resonance as u32 => *resonance = v,
                x if x == FilterParamId::Mix as u32 => *mix = v,
                _ => return false,
            },
            Self::Eq { low_gain_db, mid_gain_db, mid_freq_hz, high_gain_db } => match id {
                x if x == EqParamId::LowGainDb as u32 => *low_gain_db = v,
                x if x == EqParamId::MidGainDb as u32 => *mid_gain_db = v,
                x if x == EqParamId::MidFreqHz as u32 => *mid_freq_hz = v,
                x if x == EqParamId::HighGainDb as u32 => *high_gain_db = v,
                _ => return false,
            },
            Self::Compressor { threshold_db, ratio, attack_ms, release_ms, makeup_db } => match id {
                x if x == CompressorParamId::ThresholdDb as u32 => *threshold_db = v,
                x if x == CompressorParamId::Ratio as u32 => *ratio = v,
                x if x == CompressorParamId::AttackMs as u32 => *attack_ms = v,
                x if x == CompressorParamId::ReleaseMs as u32 => *release_ms = v,
                x if x == CompressorParamId::MakeupDb as u32 => *makeup_db = v,
                _ => return false,
            },
            Self::Delay { time_ms, feedback, mix } => match id {
                x if x == DelayParamId::TimeMs as u32 => *time_ms = v,
                x if x == DelayParamId::Feedback as u32 => *feedback = v,
                x if x == DelayParamId::Mix as u32 => *mix = v,
                _ => return false,
            },
            Self::Reverb { room_size, damping, mix } => match id {
                x if x == ReverbParamId::RoomSize as u32 => *room_size = v,
                x if x == ReverbParamId::Damping as u32 => *damping = v,
                x if x == ReverbParamId::Mix as u32 => *mix = v,
                _ => return false,
            },
            Self::Drive { amount, tone_hz, mix, output_db } => match id {
                x if x == DriveParamId::Amount as u32 => *amount = v,
                x if x == DriveParamId::ToneHz as u32 => *tone_hz = v,
                x if x == DriveParamId::Mix as u32 => *mix = v,
                x if x == DriveParamId::OutputDb as u32 => *output_db = v,
                _ => return false,
            },
            Self::PitchCorrect { key, scale, retune_ms, mix } => match id {
                x if x == PitchCorrectParamId::Key as u32 => *key = v.round().clamp(0.0, 11.0) as u8,
                x if x == PitchCorrectParamId::Scale as u32 => *scale = v.round().clamp(0.0, 4.0) as u8,
                x if x == PitchCorrectParamId::RetuneMs as u32 => *retune_ms = v,
                x if x == PitchCorrectParamId::Mix as u32 => *mix = v,
                _ => return false,
            },
            Self::VocalTune { key, scale, robot, amount } => match id {
                x if x == VocalTuneParamId::Key as u32 => *key = v.round().clamp(0.0, 11.0) as u8,
                x if x == VocalTuneParamId::Scale as u32 => *scale = v.round().clamp(0.0, 4.0) as u8,
                x if x == VocalTuneParamId::Robot as u32 => *robot = v.clamp(0.0, 1.0),
                x if x == VocalTuneParamId::Amount as u32 => *amount = v.clamp(0.0, 1.0),
                _ => return false,
            },
        }
        true
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ParamId {
    TrackGain(TrackId),
    TrackPan(TrackId),
    ClipGain(ClipId),
    ClipPan(ClipId),
    Device { device: DeviceId, param: u32 },
    DrumPad { device: DeviceId, pad: u8, param: u32 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Clip {
    Midi {
        id: ClipId,
        #[serde(default)]
        name: String,
        start: Tick,
        length: Tick,
        /// Non-destructive left-trim offset inside the clip's internal note timeline.
        #[serde(default)]
        content_offset_ticks: Tick,
        #[serde(default)]
        fade_in_ticks: Tick,
        #[serde(default)]
        fade_out_ticks: Tick,
        #[serde(default)]
        fade_in_curve: AutomationCurve,
        #[serde(default)]
        fade_out_curve: AutomationCurve,
        notes: Vec<MidiNote>,
        #[serde(default)]
        pitch_bend: Vec<(Tick, i16)>, // -8192..=8191, relative to untrimmed clip origin
        /// Repeat this clip forward until the next clip on the same track or song end.
        #[serde(default)]
        loop_enabled: bool,
        /// Static clip gain offset in dB (pre-FX on audio; scales note velocity on MIDI).
        #[serde(default)]
        gain_db: f32,
        /// Clip-local automation lanes (ticks relative to the clip's origin).
        #[serde(default)]
        automation: Vec<AutomationLane>,
    },
    Audio {
        id: ClipId,
        #[serde(default)]
        name: String,
        start: Tick,
        asset: AssetId,
        source_offset: u64, // source frames
        source_length: u64, // source frames
        #[serde(default)]
        fade_in_ticks: Tick,
        #[serde(default)]
        fade_out_ticks: Tick,
        #[serde(default)]
        fade_in_curve: AutomationCurve,
        #[serde(default)]
        fade_out_curve: AutomationCurve,
        /// Repeat this clip forward until the next clip on the same track or song end.
        #[serde(default)]
        loop_enabled: bool,
        /// Static clip gain offset in dB (applied pre-FX).
        #[serde(default)]
        gain_db: f32,
        /// Clip-local automation lanes (ticks relative to the clip's start).
        #[serde(default)]
        automation: Vec<AutomationLane>,
        /// Non-destructively play this audio clip backwards.
        #[serde(default)]
        reversed: bool,
    },
}

impl Clip {
    pub fn id(&self) -> ClipId {
        match self {
            Self::Midi { id, .. } | Self::Audio { id, .. } => *id,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Midi { name, .. } | Self::Audio { name, .. } => name,
        }
    }

    pub fn start(&self) -> Tick {
        match self {
            Self::Midi { start, .. } | Self::Audio { start, .. } => *start,
        }
    }

    pub fn set_start(&mut self, new_start: Tick) {
        let clamped = Tick(new_start.0.max(0));
        match self {
            Self::Midi { start, .. } | Self::Audio { start, .. } => *start = clamped,
        }
    }

    pub fn fade_in_ticks(&self) -> Tick {
        match self {
            Self::Midi { fade_in_ticks, .. } | Self::Audio { fade_in_ticks, .. } => *fade_in_ticks,
        }
    }

    pub fn fade_out_ticks(&self) -> Tick {
        match self {
            Self::Midi { fade_out_ticks, .. } | Self::Audio { fade_out_ticks, .. } => *fade_out_ticks,
        }
    }

    pub fn fade_in_curve(&self) -> AutomationCurve {
        match self {
            Self::Midi { fade_in_curve, .. } | Self::Audio { fade_in_curve, .. } => *fade_in_curve,
        }
    }

    pub fn fade_out_curve(&self) -> AutomationCurve {
        match self {
            Self::Midi { fade_out_curve, .. } | Self::Audio { fade_out_curve, .. } => *fade_out_curve,
        }
    }

    pub fn set_fades(&mut self, fade_in: Tick, fade_out: Tick, max_len_ticks: Tick) {
        let max_l = max_len_ticks.0.max(0);
        let mut fi = fade_in.0.clamp(0, max_l);
        let mut fo = fade_out.0.clamp(0, max_l);
        if fi + fo > max_l && max_l > 0 {
            let scale = max_l as f64 / (fi + fo) as f64;
            fi = (fi as f64 * scale).round() as i64;
            fo = max_l - fi;
        }
        match self {
            Self::Midi {
                fade_in_ticks,
                fade_out_ticks,
                ..
            }
            | Self::Audio {
                fade_in_ticks,
                fade_out_ticks,
                ..
            } => {
                *fade_in_ticks = Tick(fi);
                *fade_out_ticks = Tick(fo);
            }
        }
    }

    pub fn set_fade_in_curve(&mut self, curve: AutomationCurve) {
        match self {
            Self::Midi { fade_in_curve, .. } | Self::Audio { fade_in_curve, .. } => {
                *fade_in_curve = curve;
            }
        }
    }

    pub fn set_fade_out_curve(&mut self, curve: AutomationCurve) {
        match self {
            Self::Midi { fade_out_curve, .. } | Self::Audio { fade_out_curve, .. } => {
                *fade_out_curve = curve;
            }
        }
    }

    pub fn loop_enabled(&self) -> bool {
        match self {
            Self::Midi { loop_enabled, .. } | Self::Audio { loop_enabled, .. } => *loop_enabled,
        }
    }

    pub fn set_loop_enabled(&mut self, enabled: bool) {
        match self {
            Self::Midi { loop_enabled, .. } | Self::Audio { loop_enabled, .. } => {
                *loop_enabled = enabled;
            }
        }
    }

    pub fn gain_db(&self) -> f32 {
        match self {
            Self::Midi { gain_db, .. } | Self::Audio { gain_db, .. } => *gain_db,
        }
    }

    pub fn set_gain_db(&mut self, db: f32) {
        let clamped = if db.is_finite() { db.clamp(-48.0, 12.0) } else { 0.0 };
        match self {
            Self::Midi { gain_db, .. } | Self::Audio { gain_db, .. } => *gain_db = clamped,
        }
    }

    pub fn automation(&self) -> &[AutomationLane] {
        match self {
            Self::Midi { automation, .. } | Self::Audio { automation, .. } => automation,
        }
    }

    pub fn automation_mut(&mut self) -> &mut Vec<AutomationLane> {
        match self {
            Self::Midi { automation, .. } | Self::Audio { automation, .. } => automation,
        }
    }

    /// Shift every clip-local automation point by `delta` ticks (used when the clip's left edge moves).
    /// Points that land before the clip start keep negative ticks: they still shape the curve at the
    /// edge, and extending the clip again brings them back.
    pub fn shift_automation(&mut self, delta: i64) {
        if delta == 0 {
            return;
        }
        for pt in self.automation_mut().iter_mut().flat_map(|l| l.points.iter_mut()) {
            pt.tick = Tick(pt.tick.0.saturating_add(delta));
        }
    }

    pub fn is_reversed(&self) -> bool {
        match self {
            Self::Audio { reversed, .. } => *reversed,
            Self::Midi { .. } => false,
        }
    }

    pub fn set_reversed(&mut self, rev: bool) {
        if let Self::Audio { reversed, .. } = self {
            *reversed = rev;
        }
    }
}

/// Clone clip-local automation lanes while retargeting `ClipGain`/`ClipPan` IDs to `new_clip`.
pub fn remap_clip_automation(lanes: &[AutomationLane], new_clip: ClipId) -> Vec<AutomationLane> {
    lanes
        .iter()
        .map(|lane| AutomationLane {
            target: match &lane.target {
                ParamId::ClipGain(_) => ParamId::ClipGain(new_clip),
                ParamId::ClipPan(_) => ParamId::ClipPan(new_clip),
                other => other.clone(),
            },
            points: lane.points.clone(),
            mode: lane.mode,
        })
        .collect()
}

/// Reject absolute paths, drive prefixes, backslashes, NUL bytes, or `..` traversal
/// components inside a bundled asset key (including after `kit:` prefix).
pub fn is_safe_bundled_key(key: &str) -> bool {
    use std::path::{Component, Path};
    let rel = key.strip_prefix("kit:").unwrap_or(key);
    if rel.is_empty() || rel.contains('\\') || rel.contains('\0') {
        return false;
    }
    let p = Path::new(rel);
    if p.is_absolute() {
        return false;
    }
    p.components().all(|c| {
        !matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_))
    })
}

/// Compute the tick where a looped clip stops repeating, handling overlapping, same-tick,
/// and interior clips deterministically:
/// - If another clip shares `clip_start` or starts earlier and overlaps `clip_start`, stop
///   after one pass (`clip_end`) rather than looping over it across the whole song.
/// - If another clip starts strictly inside `(clip_start, clip_end)`, stop at `other.start()`.
/// - Otherwise stop at the earliest later clip start, or `song_end`.
pub fn clip_loop_stop_tick(
    track: &Track,
    clip_id: ClipId,
    clip_start: Tick,
    clip_len: Tick,
    song_end: Tick,
) -> Tick {
    let clip_end = Tick(clip_start.0 + clip_len.0.max(0));
    let mut stop = song_end.max(clip_end);
    for other in &track.clips {
        if other.id() == clip_id {
            continue;
        }
        let o_start = other.start();
        if o_start == clip_start {
            return clip_end;
        }
        if o_start < clip_start {
            let o_end = match other {
                Clip::Midi { start, length, .. } => Tick(start.0 + length.0.max(0)),
                Clip::Audio { start, source_length, .. } => {
                    // Without tempo map here, treat any non-empty earlier audio clip starting before
                    // `clip_start` conservatively if its end wasn't strictly checked by callers.
                    if *source_length > 0 { Tick(start.0.saturating_add(1)) } else { *start }
                }
            };
            if o_end > clip_start && matches!(other, Clip::Midi { .. }) {
                return clip_end;
            }
            continue;
        }
        if o_start > clip_start && o_start < stop {
            stop = o_start;
        }
    }
    stop.max(clip_start)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MidiNote {
    pub id: NoteId,
    pub pitch: u8,
    pub start: Tick, // relative to clip
    pub length: Tick,
    pub velocity: u8, // 1..=127
    #[serde(default)]
    pub muted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum AutomationCurve {
    Step,
    #[default]
    Linear,
    EaseIn,
    EaseOut,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AutomationPoint {
    pub tick: Tick,
    pub value: f32,
    #[serde(default)]
    pub curve: AutomationCurve,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum AutomationMode {
    /// Legacy default: lane values replace the track fader value exactly.
    #[default]
    Absolute,
    /// Additive mode: lane values offset the track fader (`fader + lane`).
    Relative,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutomationLane {
    pub target: ParamId,
    pub points: Vec<AutomationPoint>,
    #[serde(default)]
    pub mode: AutomationMode,
}

impl AutomationLane {
    /// Evaluate the automation curve at `tick`. Returns `None` if the lane has no points.
    /// Zero-alloc and safe even if `points` happens to be unsorted.
    pub fn evaluate(&self, tick: Tick) -> Option<f32> {
        let pts = &self.points;
        if pts.is_empty() {
            return None;
        }
        let sorted = pts.windows(2).all(|w| w[0].tick <= w[1].tick);
        let (a, b) = if sorted {
            if tick <= pts[0].tick {
                return Some(pts[0].value);
            }
            let last = pts.last().unwrap();
            if tick >= last.tick {
                return Some(last.value);
            }
            let idx = pts.partition_point(|p| p.tick <= tick);
            (pts[idx - 1], pts[idx])
        } else {
            let mut left: Option<AutomationPoint> = None;
            let mut right: Option<AutomationPoint> = None;
            for &p in pts {
                if p.tick <= tick && left.is_none_or(|l| p.tick >= l.tick) {
                    left = Some(p);
                }
                if p.tick >= tick && right.is_none_or(|r| p.tick < r.tick) {
                    right = Some(p);
                }
            }
            match (left, right) {
                (Some(l), Some(r)) if l.tick != r.tick => (l, r),
                (Some(l), _) => return Some(l.value),
                (None, Some(r)) => return Some(r.value),
                (None, None) => return None,
            }
        };
        let span = (b.tick.0 - a.tick.0).max(1) as f32;
        let t = ((tick.0 - a.tick.0) as f32 / span).clamp(0.0, 1.0);
        let shaped = match a.curve {
            AutomationCurve::Step => 0.0,
            AutomationCurve::Linear => t,
            AutomationCurve::EaseIn => t * t,
            AutomationCurve::EaseOut => 1.0 - (1.0 - t) * (1.0 - t),
        };
        Some(a.value + (b.value - a.value) * shaped)
    }

    pub fn sort_points(&mut self) {
        self.points.sort_by_key(|p| p.tick);
    }
}

/// Linear gain from dB, returning 0.0 below -60 dB.
#[inline]
pub fn db_to_linear(db: f32) -> f32 {
    if db <= -60.0 {
        0.0
    } else {
        10.0f32.powf(db * 0.05)
    }
}

/// Equal-power stereo pan gains `(left, right)` for `pan` in `-1.0..=1.0`.
#[inline]
pub fn pan_gains(pan: f32) -> (f32, f32) {
    let p = pan.clamp(-1.0, 1.0);
    let theta = (p + 1.0) * std::f32::consts::FRAC_PI_4;
    (theta.cos(), theta.sin())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conform_audio_asset_rescales_clips_once() {
        let mut p = Project::new_starter();
        let aid = AssetId(777);
        p.assets.push(Asset {
            id: aid,
            location: AssetLocation::Project { path: "assets/a.wav".into() },
            kind: AssetKind::Audio { sample_rate: 48_000, frames: 48_000 },
        });
        p.tracks[0].clips = vec![Clip::Audio {
            id: ClipId(778), name: "a".into(), start: Tick::ZERO, asset: aid,
            source_offset: 12_000, source_length: 24_000,
            fade_in_ticks: Tick::ZERO, fade_out_ticks: Tick::ZERO,
            fade_in_curve: AutomationCurve::Linear, fade_out_curve: AutomationCurve::Linear,
            loop_enabled: false, gain_db: 0.0, automation: Vec::new(), reversed: false,
        }];
        let window = |p: &Project| match &p.tracks[0].clips[0] {
            Clip::Audio { source_offset, source_length, .. } => (*source_offset, *source_length),
            _ => unreachable!(),
        };
        p.conform_audio_asset(aid, 48_000, 48_000);
        assert_eq!(window(&p), (12_000, 24_000)); // same rate: untouched
        for _ in 0..2 {
            p.conform_audio_asset(aid, 96_000, 96_000); // second call is a no-op
            assert_eq!(window(&p), (24_000, 48_000));
        }
    }

    #[test]
    fn reject_duplicate_and_oob_drum_pads() {
        let mut p = Project::new_starter();
        p.tracks[0].instrument = Some(Device {
            id: DeviceId(99),
            bypassed: false,
            kind: DeviceKind::DrumSampler {
                kit_id: "acoustic".into(),
                pads: vec![
                    DrumPad { index: 16, name: "Bad".into(), asset: None, gain_db: 0.0, pan: 0.0, tune_semitones: 0.0, muted: false, choke_group: None },
                ],
                kit_b_id: String::new(),
                pads_b: Vec::new(),
            },
        });
        assert!(p.validate().is_err());

        p.tracks[0].instrument = Some(Device {
            id: DeviceId(99),
            bypassed: false,
            kind: DeviceKind::DrumSampler {
                kit_id: "acoustic".into(),
                pads: vec![
                    DrumPad { index: 3, name: "A".into(), asset: None, gain_db: 0.0, pan: 0.0, tune_semitones: 0.0, muted: false, choke_group: None },
                    DrumPad { index: 3, name: "B".into(), asset: None, gain_db: 0.0, pan: 0.0, tune_semitones: 0.0, muted: false, choke_group: None },
                ],
                kit_b_id: String::new(),
                pads_b: Vec::new(),
            },
        });
        assert!(p.validate().is_err());
    }

    #[test]
    fn automation_curves_interpolate_correctly() {
        let lane = AutomationLane {
            target: ParamId::TrackGain(TrackId(1)),
            points: vec![
                AutomationPoint { tick: Tick(0), value: 0.0, curve: AutomationCurve::Linear },
                AutomationPoint { tick: Tick(100), value: 10.0, curve: AutomationCurve::Step },
                AutomationPoint { tick: Tick(200), value: 20.0, curve: AutomationCurve::Linear },
            ],
            mode: AutomationMode::Absolute,
        };
        assert_eq!(lane.evaluate(Tick(50)), Some(5.0));
        assert_eq!(lane.evaluate(Tick(150)), Some(10.0));
        assert_eq!(lane.evaluate(Tick(250)), Some(20.0));
    }

    #[test]
    fn legacy_json_without_clip_automation_or_mode_deserializes_with_neutral_defaults() {
        let mut p = Project::new_starter();
        let tid = p.tracks[0].id;
        p.tracks[0].automation.push(AutomationLane {
            target: ParamId::TrackGain(tid),
            points: vec![AutomationPoint {
                tick: Tick::ZERO,
                value: -6.0,
                curve: AutomationCurve::Linear,
            }],
            mode: AutomationMode::Absolute,
        });
        let mut val: serde_json::Value = serde_json::to_value(&p).unwrap();
        // Strip new fields to emulate a v1 project written before rc.11.
        if let Some(clip_obj) = val["tracks"][0]["clips"][0]
            .as_object_mut()
            .and_then(|m| m.get_mut("Midi"))
            .and_then(|m| m.as_object_mut())
        {
            clip_obj.remove("gain_db");
            clip_obj.remove("automation");
        }
        if let Some(lane_obj) = val["tracks"][0]["automation"][0].as_object_mut() {
            lane_obj.remove("mode");
        }
        let legacy_json = serde_json::to_string(&val).unwrap();
        let loaded = Project::from_json(&legacy_json).expect("legacy JSON must load cleanly");
        assert_eq!(loaded.tracks[0].clips[0].gain_db(), 0.0);
        assert!(loaded.tracks[0].clips[0].automation().is_empty());
        assert_eq!(loaded.tracks[0].automation[0].mode, AutomationMode::Absolute);
    }

    #[test]
    fn project_roundtrips_json() {
        let p = Project::new_starter();
        let json = p.to_json().unwrap();
        let restored = Project::from_json(&json).unwrap();
        assert_eq!(restored.tracks.len(), 1);
        assert_eq!(restored.tracks[0].clips.len(), 1);
    }

    #[test]
    fn end_tick_handles_non_quarter_time_sigs_and_clamps_audio() {
        let mut p = Project::new_starter();
        p.tracks.clear();
        p.loop_enabled = false;
        p.time_sig = (6, 8);
        let tm = p.build_tempo_map();
        assert_eq!(p.end_tick(&tm, 48_000).0, 11_520);
        p.time_sig = (3, 2);
        assert_eq!(p.end_tick(&tm, 48_000).0, 23_040);

        p.time_sig = (4, 4);
        let aid = AssetId(7);
        p.assets.push(Asset {
            id: aid,
            location: AssetLocation::Project { path: "short.wav".into() },
            kind: AssetKind::Audio { sample_rate: 48_000, frames: 48_000 },
        });
        p.tracks.push(Track {
            id: TrackId(7),
            name: "Audio".into(),
            strip: Default::default(),
            solo: false,
            instrument: None,
            clips: vec![Clip::Audio {
                id: ClipId(7),
                name: "Overlong".into(),
                start: Tick::ZERO,
                asset: aid,
                source_offset: 24_000,
                source_length: 480_000,
                fade_in_ticks: Tick::ZERO,
                fade_out_ticks: Tick::ZERO,
                fade_in_curve: AutomationCurve::Linear,
                fade_out_curve: AutomationCurve::Linear,
                loop_enabled: false,
                gain_db: 0.0,
                automation: Vec::new(),
                reversed: false,
            }],
            automation: Vec::new(),
            color_index: 0,
            locked: false,
        });
        assert_eq!(p.end_tick(&tm, 48_000).0, 15_360);
    }

    #[test]
    fn shift_automation_keeps_curve_aligned_through_left_trim_and_restore() {
        let pt = |t: i64, v: f32| AutomationPoint { tick: Tick(t), value: v, curve: AutomationCurve::Linear };
        let mut clip = Clip::Midi {
            id: ClipId(1),
            name: "c".into(),
            start: Tick(1920),
            length: Tick(3840),
            content_offset_ticks: Tick::ZERO,
            fade_in_ticks: Tick::ZERO,
            fade_out_ticks: Tick::ZERO,
            fade_in_curve: AutomationCurve::Linear,
            fade_out_curve: AutomationCurve::Linear,
            notes: Vec::new(),
            pitch_bend: Vec::new(),
            loop_enabled: false,
            gain_db: 0.0,
            automation: vec![AutomationLane {
                target: ParamId::ClipGain(ClipId(1)),
                points: vec![pt(0, -12.0), pt(1920, 0.0)],
                mode: AutomationMode::Relative,
            }],
        };
        let original = clip.automation().to_vec();
        // Left edge moves right by 960: the value heard at each song position must not change.
        clip.shift_automation(-960);
        for local in [960, 1440, 1920, 3000] {
            assert_eq!(clip.automation()[0].evaluate(Tick(local - 960)), original[0].evaluate(Tick(local)));
        }
        assert_eq!(clip.automation()[0].points[0].tick, Tick(-960));
        assert!(validate_automation_lanes("c", clip.automation()).is_ok());
        clip.shift_automation(960);
        assert_eq!(clip.automation()[0].points[0].tick, Tick::ZERO);
        assert_eq!(clip.automation()[0].points[1].tick, Tick(1920));
    }

    #[test]
    fn clip_loop_stop_tick_handles_same_tick_interior_and_earlier_overlap() {
        let make = |id: u64, start: i64, len: i64, looped: bool| Clip::Midi {
            id: ClipId(id),
            name: format!("c{id}"),
            start: Tick(start),
            length: Tick(len),
            content_offset_ticks: Tick::ZERO,
            fade_in_ticks: Tick::ZERO,
            fade_out_ticks: Tick::ZERO,
            fade_in_curve: AutomationCurve::Linear,
            fade_out_curve: AutomationCurve::Linear,
            notes: Vec::new(),
            pitch_bend: Vec::new(),
            loop_enabled: looped,
            gain_db: 0.0,
            automation: Vec::new(),
        };
        let t_same = Track {
            id: TrackId(1),
            name: "T".into(),
            strip: Default::default(),
            solo: false,
            instrument: None,
            clips: vec![make(1, 0, 3840, true), make(2, 0, 7680, false)],
            automation: Vec::new(),
            color_index: 0,
            locked: false,
        };
        assert_eq!(clip_loop_stop_tick(&t_same, ClipId(1), Tick(0), Tick(3840), Tick(30_720)), Tick(3840));
        let t_int = Track { clips: vec![make(1, 0, 3840, true), make(2, 1920, 960, false)], ..t_same.clone() };
        assert_eq!(clip_loop_stop_tick(&t_int, ClipId(1), Tick(0), Tick(3840), Tick(30_720)), Tick(1920));
        let t_ear = Track { clips: vec![make(1, 0, 7680, false), make(2, 1920, 1920, true)], ..t_same };
        assert_eq!(clip_loop_stop_tick(&t_ear, ClipId(2), Tick(1920), Tick(1920), Tick(30_720)), Tick(3840));
    }

    #[test]
    fn validate_rejects_nan_negative_empty_tempo_unsorted_and_traversal() {
        let mut p = Project::new_starter();
        p.tracks[0].strip.gain_db = f32::NAN;
        assert!(p.validate().is_err());

        let mut p = Project::new_starter();
        p.tracks[0].strip.pan = 2.0;
        assert!(p.validate().is_err());

        let mut p = Project::new_starter();
        p.tempo_map.clear();
        assert!(p.validate().is_err());

        let mut p = Project::new_starter();
        if let Clip::Midi { length, .. } = &mut p.tracks[0].clips[0] {
            *length = Tick(-10);
        }
        assert!(p.validate().is_err());

        let mut p = Project::new_starter();
        p.assets.push(Asset {
            id: AssetId(99),
            location: AssetLocation::Bundled { key: "kit:../../../etc/hostname".into() },
            kind: AssetKind::Audio { sample_rate: 48_000, frames: 10 },
        });
        assert!(p.validate().is_err());

        let mut p = Project::new_starter();
        let tid = p.tracks[0].id;
        p.tracks[0].automation.push(AutomationLane {
            target: ParamId::TrackGain(tid),
            points: vec![
                AutomationPoint { tick: Tick(3840), value: 0.0, curve: AutomationCurve::Linear },
                AutomationPoint { tick: Tick(0), value: -12.0, curve: AutomationCurve::Linear },
            ],
            mode: AutomationMode::Absolute,
        });
        assert!(p.validate().is_err());
        assert_eq!(p.tracks[0].automation[0].evaluate(Tick(1920)), Some(-6.0));
    }
}
