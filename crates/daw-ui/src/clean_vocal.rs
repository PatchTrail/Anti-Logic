//! "Clean Vocal": removes background noise from a recording with DeepFilterNet. Runs on the
//! processor and needs no download. The result is an ordinary audio file inside the project; the
//! original recording stays in the project too, so Before/After is a switch.

use crate::ai_task::{CANCELLED, TaskDone, TaskState, TaskTarget};
use crate::*;
use daw_core::CleanVersion;
use df::tract::{DfParams, DfTract, RuntimeParams};
use ndarray::Array2;

const MODEL_RATE: u32 = 48_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CleanStrength {
    Light,
    Normal,
    Strong,
}

impl CleanStrength {
    pub(crate) const ALL: [Self; 3] = [Self::Light, Self::Normal, Self::Strong];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Normal => "Normal",
            Self::Strong => "Strong",
        }
    }

    pub(crate) fn db(self) -> u8 {
        match self {
            Self::Light => 15,
            Self::Normal => 35,
            Self::Strong => 100,
        }
    }

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.label().eq_ignore_ascii_case(name))
    }
}

/// Remove noise. The result has the same length and timing as the input.
pub(crate) fn remove_noise(
    left: &[f32],
    right: &[f32],
    sample_rate: u32,
    strength_db: u8,
    state: &TaskState,
) -> Result<(Vec<f32>, Vec<f32>), String> {
    let frames = left.len().min(right.len());
    let (left, right) = (&left[..frames], &right[..frames]);
    let channels = if left == right { 1 } else { 2 };
    let (in_l, in_r) = audio_files::resample_stereo(left, right, sample_rate, MODEL_RATE)?;

    let err = |e: &dyn std::fmt::Display| format!("noise removal failed: {e}");
    let params = RuntimeParams::default_with_ch(channels)
        .with_atten_lim(f32::from(strength_db))
        .with_post_filter(0.02);
    let mut model = DfTract::new(DfParams::default(), &params).map_err(|e| err(&e))?;
    let hop = model.hop_size;
    let delay = model.fft_size - hop + model.lookahead * hop;

    let total = in_l.len() + delay;
    let mut out = [Vec::with_capacity(total + hop), Vec::with_capacity(total + hop)];
    let mut noisy = Array2::<f32>::zeros((channels, hop));
    let mut clean = Array2::<f32>::zeros((channels, hop));
    for (n, pos) in (0..total).step_by(hop).enumerate() {
        if n % 64 == 0 {
            if state.is_cancelled() {
                return Err(CANCELLED.into());
            }
            state.set(0.95 * pos as f32 / total as f32, "Removing noise");
        }
        for (ch, src) in [&in_l, &in_r].into_iter().take(channels).enumerate() {
            for i in 0..hop {
                let x = src.get(pos + i).copied().unwrap_or(0.0);
                noisy[[ch, i]] = if x.is_finite() { x } else { 0.0 };
            }
        }
        model.process(noisy.view(), clean.view_mut()).map_err(|e| err(&e))?;
        for (ch, dst) in out.iter_mut().take(channels).enumerate() {
            dst.extend(clean.row(ch).iter().map(|x| if x.is_finite() { *x } else { 0.0 }));
        }
    }
    let [mut out_l, mut out_r] = out;
    if channels == 1 {
        out_r.clone_from(&out_l);
    }
    for o in [&mut out_l, &mut out_r] {
        o.drain(..delay);
        o.truncate(in_l.len());
    }
    let (mut out_l, mut out_r) = audio_files::resample_stereo(&out_l, &out_r, MODEL_RATE, sample_rate)?;
    out_l.resize(frames, 0.0);
    out_r.resize(frames, 0.0);
    Ok((out_l, out_r))
}

impl TaktApp {
    fn clip_asset(&self, tid: TrackId, cid: ClipId) -> Option<(&Clip, AssetId)> {
        let track = self.project.tracks.iter().find(|t| t.id == tid)?;
        let clip = track.clips.iter().find(|c| c.id() == cid)?;
        match clip {
            Clip::Audio { asset, .. } => Some((clip, *asset)),
            Clip::Midi { .. } => None,
        }
    }

    /// `(version, is the cleaned one playing)` for a clip that has been cleaned.
    pub(crate) fn clip_clean_version(&self, tid: TrackId, cid: ClipId) -> Option<(CleanVersion, bool)> {
        let (_, asset) = self.clip_asset(tid, cid)?;
        let versions = &self.project.clean_versions;
        if let Some(v) = versions.iter().find(|v| v.cleaned == asset) {
            return Some((*v, true));
        }
        versions.iter().rev().find(|v| v.original == asset).map(|v| (*v, false))
    }

    /// Every clip on the track cut from the same recording switches together.
    fn swap_track_asset(&mut self, tid: TrackId, from: AssetId, to: AssetId) {
        if let Some(track) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
            for clip in &mut track.clips {
                if let Clip::Audio { asset, .. } = clip
                    && *asset == from
                {
                    *asset = to;
                }
            }
        }
    }

    pub(crate) fn toggle_clean_version(&mut self, tid: TrackId, cid: ClipId) -> Result<(), String> {
        let (v, cleaned) = self.clip_clean_version(tid, cid).ok_or("This clip has not been cleaned yet")?;
        if self.is_track_locked(tid) {
            return Err("Track is locked — unlock it first".into());
        }
        let (from, to) = if cleaned { (v.cleaned, v.original) } else { (v.original, v.cleaned) };
        let before = self.project.clone();
        self.swap_track_asset(tid, from, to);
        self.commit_edit(if cleaned { "Use Original Recording" } else { "Use Cleaned Recording" }, before);
        self.invalidate_timeline();
        Ok(())
    }

    pub(crate) fn clean_clip(&mut self, tid: TrackId, cid: ClipId, strength: CleanStrength) -> Result<(), String> {
        self.clip_menu = None;
        if self.is_track_locked(tid) {
            return Err("Track is locked — unlock it first".into());
        }
        let (clip, current) = self.clip_asset(tid, cid).ok_or("Select an audio clip first")?;
        let title = format!("Cleaning {}", clip.name());
        // Always start from the recording itself, never from an already cleaned version.
        let original = self
            .project
            .clean_versions
            .iter()
            .find(|v| v.cleaned == current)
            .map_or(current, |v| v.original);
        let ready = self
            .project
            .clean_versions
            .iter()
            .find(|v| v.original == original && v.strength_db == strength.db())
            .copied();
        if let Some(v) = ready {
            if v.cleaned != current {
                let before = self.project.clone();
                self.swap_track_asset(tid, current, v.cleaned);
                self.commit_edit("Clean Vocal", before);
                self.invalidate_timeline();
            }
            return Ok(());
        }
        let audio = self.audio_assets.get(&original).cloned().ok_or("The clip's audio file is missing")?;
        if self.project_folder.is_none() {
            self.project_folder = Some(project_io::create_session_dir(&self.project.name)?);
        }
        let session_dir = self.project_folder.clone().ok_or("Project has no working folder")?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let rel_path = format!("{}/clean_a{}_{stamp}/clean.wav", project_io::NEURAL_CACHE_DIR, original.0);
        let full = session_dir.join(&rel_path);
        let sr = self.sample_rate;
        let db = strength.db();
        // What is left around a voice split from a song is mostly the voice itself: full strength
        // chops the singing, so those recordings are cleaned far more gently.
        let separated = self.project.assets.iter().any(|a| {
            a.id == original
                && matches!(&a.location, AssetLocation::Project { path }
                    if path.starts_with(&format!("{}/stems_", project_io::NEURAL_CACHE_DIR)))
        });
        let limit_db = if separated { db / 5 } else { db };
        let target = TaskTarget::Clean {
            track: tid,
            playing: current,
            version: CleanVersion { original, cleaned: original, strength_db: db },
            session_dir,
            rel_path,
        };
        self.start_ai_task(title, target, move |state| {
            let (l, r) = remove_noise(&audio.left, &audio.right, sr, limit_db, state)?;
            state.set(0.96, "Saving");
            audio_files::write_stereo_wav_f32(&full, &l, &r, sr)?;
            audio_files::decode_audio_file(&full, sr).map(TaskDone::Cleaned)
        })
    }

    pub(crate) fn finish_clean(
        &mut self,
        track: TrackId,
        playing: AssetId,
        mut version: CleanVersion,
        rel_path: String,
        audio: audio_files::DecodedAudio,
    ) {
        let before = self.project.clone();
        version.cleaned = self.ids.asset();
        self.project.assets.push(Asset {
            id: version.cleaned,
            location: AssetLocation::Project { path: rel_path },
            kind: AssetKind::Audio { sample_rate: self.sample_rate, frames: audio.buffer.len() as u64 },
        });
        self.audio_assets.insert(version.cleaned, audio.buffer);
        self.peaks.insert(version.cleaned, audio.peaks);
        self.project.clean_versions.push(version);
        self.swap_track_asset(track, playing, version.cleaned);
        self.commit_edit("Clean Vocal", before);
        self.invalidate_timeline();
        self.notice = "Noise removed. Use Before / After to compare.".into();
    }

    /// Warmth out, clarity in, even loudness: ordinary effects that can be changed or removed.
    pub(crate) fn add_vocal_polish(&mut self, tid: TrackId) -> Result<(), String> {
        if self.is_track_locked(tid) {
            return Err("Track is locked — unlock it to add effects".into());
        }
        if !self.project.tracks.iter().any(|t| t.id == tid) {
            return Err("Track not found".into());
        }
        let before = self.project.clone();
        let chain = [
            EffectParams::Filter { mode: 1, cutoff_hz: 80.0, resonance: 0.707, mix: 1.0 },
            EffectParams::Eq { low_gain_db: -1.5, mid_gain_db: -2.0, mid_freq_hz: 350.0, high_gain_db: 2.5 },
            EffectParams::Compressor {
                threshold_db: -18.0,
                ratio: 3.0,
                attack_ms: 12.0,
                release_ms: 120.0,
                makeup_db: 4.0,
            },
        ];
        for params in chain {
            let id = self.ids.device();
            if let Some(a) = &mut self.audio {
                let dsp = BuiltinEffectDsp::from_params(params, self.sample_rate as f32);
                a.install_processor(id, LiveProcessorPayload::Effect(Box::new(dsp)));
            }
            if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
                t.strip.effects.push(Device { id, bypassed: false, kind: DeviceKind::BuiltinEffect(params) });
            }
        }
        self.commit_edit("Vocal Polish", before);
        self.notice = "Added Filter, EQ and Compressor to the track".into();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_goes_down_and_length_and_strength_hold() {
        let n = 48_000 * 2 + 77;
        let mut s = 1u32;
        let noise: Vec<f32> = (0..n)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                (s as f32 / u32::MAX as f32 - 0.5) * 0.05
            })
            .collect();
        let power = |x: &[f32]| 10.0 * (x[n / 2..n - 4_000].iter().map(|v| v * v).sum::<f32>() + 1e-12).log10();
        let state = TaskState::default();
        let run = |sr, db| remove_noise(&noise, &noise, sr, db, &state).unwrap().0;
        let light = run(48_000, CleanStrength::Light.db());
        let strong = run(44_100, CleanStrength::Strong.db());
        assert_eq!((light.len(), strong.len()), (n, n));
        let drop = power(&noise) - power(&light);
        assert!((10.0..=17.0).contains(&drop), "light removed {drop} dB");
        assert!(power(&noise) - power(&strong) > 25.0);
        state.cancel();
        assert_eq!(remove_noise(&noise, &noise, 48_000, 15, &state).unwrap_err(), CANCELLED);
    }
}
