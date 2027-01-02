//! Track freeze: play a track from a recording of itself. Saves processing on heavy tracks, and lets
//! people without the plugins hear a shared song as it was made.

use crate::ai_task::{TaskDone, TaskTarget};
use crate::*;
use daw_core::{FROZEN_HEADROOM_DB, FrozenTrack, ParamId};

/// Room for reverb and delay to ring out after the last note.
const TAIL_SECS: f32 = 4.0;
const FROZEN_DIR: &str = "frozen";

pub(crate) struct FrozenRender {
    track: TrackId,
    fingerprint: u64,
    rel_path: String,
    audio: audio_files::DecodedAudio,
}

pub(crate) enum AfterFreeze {
    /// Play this track from its recording.
    Activate,
    /// Save a copy that contains the recordings; the open project stays as it is.
    SaveCopy(PathBuf),
}

fn is_plugin(d: &Device) -> bool {
    !d.bypassed && matches!(d.kind, DeviceKind::Clap { .. })
}

fn plugins(track: &Track) -> impl Iterator<Item = &Device> {
    track.instrument.iter().chain(&track.strip.effects).filter(|d| is_plugin(d))
}

/// Switch tracks with a missing plugin to their recording. Returns how many.
pub(crate) fn use_recordings_where_needed(
    project: &mut Project,
    assets: &HashMap<AssetId, AudioBuffer>,
    is_missing: impl Fn(&str, DeviceId) -> bool,
) -> usize {
    if project.frozen_tracks.is_empty() && project.mix_recording.is_none() {
        return 0;
    }
    let missing = |d: &Device| is_plugin(d) && matches!(&d.kind, DeviceKind::Clap { plugin_id, .. } if is_missing(plugin_id, d.id));
    if project.master.effects.iter().any(missing) {
        let tracks = project.tracks.len();
        if let Some(mix) = project.mix_recording
            && assets.contains_key(&mix.asset)
            && project.song_fingerprint() == mix.fingerprint
            && tracks > 0
        {
            // The first track plays the finished song; everything else rests.
            project.master = daw_core::ChannelStrip::default();
            for t in &mut project.tracks {
                t.solo = false;
                t.strip.muted = true;
            }
            let carrier = &mut project.tracks[0];
            let effects = std::mem::take(&mut carrier.strip.effects);
            carrier.strip = daw_core::ChannelStrip { effects, ..Default::default() };
            carrier.automation.clear();
            project.frozen_tracks =
                vec![FrozenTrack { track: carrier.id, asset: mix.asset, fingerprint: 0, active: true }];
            return tracks;
        }
        // The song was changed since: play the tracks without the missing master effects.
        for d in project.master.effects.iter_mut().filter(|d| missing(d)) {
            d.bypassed = true;
        }
    }
    let mut switched = 0;
    for f in &mut project.frozen_tracks {
        if f.active || !assets.contains_key(&f.asset) {
            continue;
        }
        let needed = project
            .tracks
            .iter()
            .find(|t| t.id == f.track)
            .is_some_and(|t| plugins(t).any(missing));
        if needed {
            f.active = true;
            switched += 1;
        }
    }
    switched
}

/// The project reduced to one track's sound before its fader and the master effects.
fn isolate(project: &Project, track: TrackId) -> Project {
    let mut p = project.clone();
    p.frozen_tracks.clear();
    p.mix_recording = None;
    p.groups.clear();
    p.shared_fx.clear();
    p.master.effects.clear();
    p.master.gain_db = 0.0;
    p.master.pan = 0.0;
    p.master.muted = false;
    for t in &mut p.tracks {
        t.solo = false;
        t.strip.muted = t.id != track;
        if t.id == track {
            t.strip.gain_db = -FROZEN_HEADROOM_DB;
            t.strip.pan = 0.0;
            t.strip.sends = [0.0; 2];
            t.automation.retain(|l| !matches!(l.target, ParamId::TrackGain(_) | ParamId::TrackPan(_)));
        }
    }
    p
}

/// Write everything a copy needs into `pack`. Audio becomes FLAC, which makes the file far smaller.
fn pack_assets(
    copy: &mut Project,
    buffers: &HashMap<AssetId, AudioBuffer>,
    sr: u32,
    session_dir: &std::path::Path,
    pack: &std::path::Path,
    state: &ai_task::TaskState,
) -> Result<(), String> {
    std::fs::create_dir_all(pack.join("assets")).map_err(|e| format!("Could not create a folder: {e}"))?;
    for a in &mut copy.assets {
        if state.is_cancelled() {
            return Err(audio_files::EXPORT_CANCELLED.into());
        }
        let AssetLocation::Project { path } = &mut a.location else { continue };
        if let (AssetKind::Audio { sample_rate, frames }, Some(buf)) = (&mut a.kind, buffers.get(&a.id))
            && *sample_rate == sr
            && let Some(flac) = encode_flac(buf, sr)
        {
            *path = format!("assets/{}.flac", a.id.0);
            *frames = buf.len() as u64;
            std::fs::write(pack.join(&*path), flac).map_err(|e| format!("Could not write audio: {e}"))?;
            continue;
        }
        let (from, to) = (session_dir.join(&*path), pack.join(&*path));
        if from.is_file() {
            if let Some(dir) = to.parent() {
                std::fs::create_dir_all(dir).map_err(|e| format!("Could not create a folder: {e}"))?;
            }
            std::fs::copy(&from, &to).map_err(|e| format!("Could not copy {path}: {e}"))?;
        }
    }
    Ok(())
}

/// 16 bits when that is exact, otherwise 20 bits (noise at -120 dB). None if FLAC does not fit: audio
/// above full scale, or too short for decoders to recognise the file.
fn encode_flac(buf: &AudioBuffer, sr: u32) -> Option<Vec<u8>> {
    use flacenc::{component::BitRepr, error::Verify};
    let both = || buf.left.iter().chain(buf.right.iter());
    if buf.len() < 4_096 || both().any(|x| !(-1.0..=0.999_98).contains(x)) {
        return None;
    }
    let exact_16 = both().all(|x| (x * 32_768.0).fract() == 0.0);
    let bits = if exact_16 { 16 } else { 20 };
    let scale = (1_i32 << (bits - 1)) as f32;
    let samples: Vec<i32> = buf
        .left
        .iter()
        .zip(buf.right.iter())
        .flat_map(|(l, r)| [l, r].map(|x| (x * scale).round() as i32))
        .collect();
    let config = flacenc::config::Encoder::default().into_verified().ok()?;
    let source = flacenc::source::MemSource::from_samples(&samples, 2, bits, sr as usize);
    let stream = flacenc::encode_with_fixed_block_size(&config, source, config.block_size).ok()?;
    let mut sink = flacenc::bitsink::ByteSink::new();
    stream.write(&mut sink).ok()?;
    let mut flac = sink.into_inner();
    // The smallest block size must not count the last block, or decoders refuse short last blocks.
    flac.copy_within(10..12, 8);
    Some(flac)
}

impl TaktApp {
    /// End of a track's recording. Only tracks with a repeating clip depend on the cycle region.
    pub(crate) fn song_end(&self, tid: TrackId, sample_rate: u32) -> Tick {
        let p = &self.project;
        let repeats = p.tracks.iter().any(|t| t.id == tid && t.clips.iter().any(Clip::loop_enabled));
        let tempo = p.build_tempo_map();
        if repeats {
            return p.song_end_tick(&tempo, sample_rate);
        }
        let mut p = p.clone();
        p.loop_enabled = false;
        p.end_tick(&tempo, sample_rate)
    }

    pub(crate) fn is_track_frozen(&self, tid: TrackId) -> bool {
        self.project.frozen_tracks.iter().any(|f| f.active && f.track == tid)
    }

    /// Edited tracks go back to live playback, so that an edit is always heard.
    pub(crate) fn unfreeze_edited_tracks(&mut self) {
        if !self.project.frozen_tracks.iter().any(|f| f.active) {
            return;
        }
        let project = &self.project;
        let stale: Vec<TrackId> = project
            .frozen_tracks
            .iter()
            .filter(|f| f.active && project.track_fingerprint(f.track, self.song_end(f.track, self.sample_rate)) != f.fingerprint)
            .map(|f| f.track)
            .collect();
        for f in self.project.frozen_tracks.iter_mut().filter(|f| stale.contains(&f.track)) {
            f.active = false;
        }
        if !stale.is_empty() {
            self.notice = "The track was edited, so it is no longer frozen.".into();
        }
    }

    /// Forget a track's recording, so that it no longer takes space in the saved file.
    fn drop_recording(&mut self, tid: TrackId) {
        let p = &mut self.project;
        for f in p.frozen_tracks.extract_if(.., |f| f.track == tid) {
            p.assets.retain(|a| a.id != f.asset);
        }
    }

    pub(crate) fn unfreeze_track(&mut self, tid: TrackId) {
        if self.is_track_frozen(tid) {
            let before = self.project.clone();
            self.drop_recording(tid);
            self.commit_edit("Unfreeze Track", before);
        }
    }

    pub(crate) fn toggle_freeze(&mut self, tid: TrackId) -> Result<(), String> {
        if self.is_track_frozen(tid) {
            self.unfreeze_track(tid);
            return Ok(());
        }
        let track = self.project.tracks.iter().find(|t| t.id == tid).ok_or("Track not found")?;
        if track.clips.is_empty() {
            return Err("This track has nothing to freeze yet".into());
        }
        let title = format!("Freezing {}", track.name);
        self.record_tracks(title, vec![tid], AfterFreeze::Activate)
    }

    /// Save a copy in which every track with plugins also has a recording.
    pub(crate) fn save_sharing_copy(&mut self, path: PathBuf) -> Result<(), String> {
        let path = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("alo")) {
            path
        } else {
            path.with_extension("alo")
        };
        if self.project_file.as_ref() == Some(&path) {
            return Err("Choose another name, so that your own project file stays as it is.".into());
        }
        let tracks: Vec<TrackId> = self
            .project
            .tracks
            .iter()
            .filter(|t| !t.clips.is_empty() && plugins(t).next().is_some())
            .filter(|t| !self.is_track_frozen(t.id)) // has a current recording
            .map(|t| t.id)
            .collect();
        self.record_tracks("Preparing a copy to share".into(), tracks, AfterFreeze::SaveCopy(path))
    }

    fn record_tracks(&mut self, title: String, tracks: Vec<TrackId>, then: AfterFreeze) -> Result<(), String> {
        self.prepare_for_saving()?;
        self.ensure_plugins_for_bounce();
        if self.project_folder.is_none() {
            self.project_folder = Some(project_io::create_session_dir(&self.project.name)?);
        }
        let session_dir = self.project_folder.clone().ok_or("Project has no working folder")?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let rel_dir = format!("{FROZEN_DIR}/{stamp}");
        let job_dir = session_dir.join(&rel_dir);
        let ends: Vec<Tick> = tracks.iter().map(|t| self.song_end(*t, self.sample_rate)).collect();
        let project = self.project.clone();
        let assets = self.audio_assets.clone();
        let sfs = self.soundfonts.clone();
        let lats = self.device_latencies.clone();
        let scanned = self.scanned_plugins.clone();
        let sr = self.sample_rate;
        let target = TaskTarget::Freeze { session_dir: session_dir.clone(), job_dir: job_dir.clone() };
        let plugins = self.render_plugins.sender();
        self.start_ai_task(title, target, move |state| {
            let _ = state.render.plugins.set(plugins);
            std::fs::create_dir_all(&job_dir).map_err(|e| format!("Could not create a folder: {e}"))?;
            let sharing = matches!(then, AfterFreeze::SaveCopy(_));
            let with_mix = sharing && project.master.effects.iter().any(is_plugin);
            let files = tracks.len() + usize::from(with_mix);
            let record = |i: usize, p: &Project, name: &str| {
                let full = job_dir.join(name);
                state.render.start_file(i, files);
                audio_files::bounce_project_to_wav(
                    p, &assets, &sfs, &lats, &scanned, &full, sr, TAIL_SECS, &state.render,
                )?;
                audio_files::decode_audio_file(&full, sr)
            };
            let mut done = Vec::with_capacity(tracks.len());
            for (i, tid) in tracks.iter().enumerate() {
                if let Some(t) = project.tracks.iter().find(|t| t.id == *tid) {
                    state.say(&t.name);
                }
                let name = format!("track-{}.wav", tid.0);
                done.push(FrozenRender {
                    track: *tid,
                    fingerprint: project.track_fingerprint(*tid, ends[i]),
                    audio: record(i, &isolate(&project, *tid), &name)?,
                    rel_path: format!("{rel_dir}/{name}"),
                });
            }
            let AfterFreeze::SaveCopy(path) = then else {
                return Ok(TaskDone::Frozen(done));
            };

            let mut copy = project.clone();
            let mut buffers = assets.clone();
            let mut ids = copy.next_id_gen();
            let mut add = |copy: &mut Project, audio: audio_files::DecodedAudio| {
                let id = ids.asset();
                copy.assets.push(Asset {
                    id,
                    location: AssetLocation::Project { path: String::new() }, // set below
                    kind: AssetKind::Audio { sample_rate: sr, frames: audio.buffer.len() as u64 },
                });
                buffers.insert(id, audio.buffer);
                id
            };
            if with_mix {
                state.say("The finished mix");
                let mut quiet = project.clone();
                quiet.master.gain_db -= FROZEN_HEADROOM_DB;
                let asset = add(&mut copy, record(tracks.len(), &quiet, "mix.wav")?);
                copy.mix_recording = Some(daw_core::MixRecording { asset, fingerprint: project.song_fingerprint() });
            }
            for r in done {
                let asset = add(&mut copy, r.audio);
                copy.frozen_tracks.retain(|f| f.track != r.track);
                copy.frozen_tracks.push(FrozenTrack { track: r.track, asset, fingerprint: r.fingerprint, active: false });
            }
            state.say("Saving");
            let pack = job_dir.join("pack");
            pack_assets(&mut copy, &buffers, sr, &session_dir, &pack, state)?;
            let saved = project_io::save_alo_file(&path, &copy, Some(&pack))?;
            let mb = std::fs::metadata(&saved).map_or(0, |m| m.len().div_ceil(1_000_000));
            Ok(TaskDone::Saved(format!(
                "Saved {} ({mb} MB). It plays for everyone, even without your plugins.",
                saved.file_name().unwrap_or_default().to_string_lossy()
            )))
        })
    }

    pub(crate) fn finish_freeze(&mut self, renders: Vec<FrozenRender>) {
        let before = self.project.clone();
        for r in renders {
            let asset = self.ids.asset();
            self.project.assets.push(Asset {
                id: asset,
                location: AssetLocation::Project { path: r.rel_path },
                kind: AssetKind::Audio { sample_rate: self.sample_rate, frames: r.audio.buffer.len() as u64 },
            });
            self.drop_recording(r.track);
            self.project.frozen_tracks.push(FrozenTrack {
                track: r.track,
                asset,
                fingerprint: r.fingerprint,
                active: true,
            });
            self.audio_assets.insert(asset, r.audio.buffer);
        }
        self.notice = "Track frozen. Press Freeze again to edit it.".into();
        self.commit_edit("Freeze Track", before);
    }

    /// Recordings used in place of plugins this computer does not have.
    pub(crate) fn recordings_in_use_for_missing_plugins(&self) -> usize {
        let mut p = self.project.clone();
        use_recordings_where_needed(&mut p, &self.audio_assets, |_, dev| !self.clap_instances.contains_key(&dev))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frozen track must sound exactly like the live one, at any fader and pan setting, and even
    /// when it is louder than full scale.
    #[test]
    fn frozen_track_matches_live_playback_and_covers_missing_plugins() {
        let dir = tempfile::tempdir().unwrap();
        let (none, sfs, lats) = (HashMap::new(), HashMap::new(), HashMap::new());
        let quiet = audio_files::ExportProgress::default();
        let bounce = |p: &Project, assets: &HashMap<AssetId, AudioBuffer>, name: &str| {
            let out = dir.path().join(name);
            audio_files::bounce_project_to_wav(p, assets, &sfs, &lats, &[], &out, 48_000, 1.0, &quiet)?;
            Ok::<_, String>(audio_files::decode_audio_file(&out, 48_000)?.buffer)
        };
        let mut p = Project::new_starter();
        let tid = p.tracks[0].id;
        p.tracks[0].strip.effects.push(Device {
            id: DeviceId(900),
            bypassed: false,
            kind: DeviceKind::BuiltinEffect(EffectParams::Compressor {
                threshold_db: 0.0, ratio: 1.0, attack_ms: 10.0, release_ms: 100.0, makeup_db: 18.0,
            }),
        });
        if let Some(Clip::Midi { notes, .. }) = p.tracks[0].clips.first_mut()
            && notes.is_empty()
        {
            notes.push(daw_core::MidiNote {
                id: daw_core::NoteId(901), pitch: 60, start: Tick(0), length: Tick(960), velocity: 120, muted: false,
            });
        }
        let recording = bounce(&isolate(&p, tid), &none, "rec.wav").unwrap();
        assert!(recording.left.iter().any(|x| x.abs() > 1e-3), "silent test track");
        p.tracks[0].strip.gain_db = -20.0;
        p.tracks[0].strip.pan = 0.4;
        let live = bounce(&p, &none, "live.wav").unwrap();

        let asset = AssetId(950);
        let mut frozen = p.clone();
        frozen.frozen_tracks.push(FrozenTrack { track: tid, asset, fingerprint: 0, active: true });
        let assets = HashMap::from([(asset, recording)]);
        let same = |a: &AudioBuffer, b: &AudioBuffer| {
            a.len() == b.len()
                && a.left.iter().zip(b.left.iter()).all(|(x, y)| (x - y).abs() < 1e-4)
                && a.right.iter().zip(b.right.iter()).all(|(x, y)| (x - y).abs() < 1e-4)
        };
        assert!(same(&live, &bounce(&frozen, &assets, "frozen.wav").unwrap()));

        // The same song on a computer without the instrument.
        frozen.frozen_tracks[0].active = false;
        frozen.tracks[0].instrument = Some(Device {
            id: DeviceId(960),
            bypassed: false,
            kind: serde_json::from_value(serde_json::json!({
                "Clap": { "plugin_id": "not.installed", "plugin_name": "Gone", "state": [], "param_values": [] }
            }))
            .unwrap(),
        });
        assert!(same(&live, &bounce(&frozen, &assets, "missing.wav").unwrap()));
        frozen.frozen_tracks.clear();
        assert!(bounce(&frozen, &assets, "error.wav").err().unwrap().contains("missing"));
    }

    #[test]
    fn flac_packing_is_accurate_and_refuses_what_would_clip() {
        let dir = tempfile::tempdir().unwrap();
        let wave = |gain: f32, n: usize| -> Vec<f32> { (0..n).map(|i| (i as f32 * 0.05).sin() * gain).collect() };
        for n in [4_096, 4_097, 50_001] {
            let buf = AudioBuffer::from_vecs(wave(0.9, n), wave(0.3, n));
            let file = dir.path().join("a.flac");
            std::fs::write(&file, encode_flac(&buf, 48_000).unwrap()).unwrap();
            let back = audio_files::decode_audio_file(&file, 48_000).unwrap().buffer;
            assert_eq!(back.len(), n);
            assert!(buf.left.iter().zip(back.left.iter()).all(|(a, b)| (a - b).abs() < 3e-6));
            assert!(buf.right.iter().zip(back.right.iter()).all(|(a, b)| (a - b).abs() < 3e-6));
        }
        assert!(encode_flac(&AudioBuffer::from_vecs(wave(1.4, 500), wave(0.3, 500)), 48_000).is_none());
    }

    /// A missing plugin on the master: the recorded mix plays until the song is changed.
    #[test]
    fn recorded_mix_covers_a_missing_master_plugin() {
        let mut p = Project::new_starter();
        p.master.gain_db = -6.0;
        p.master.effects.push(Device {
            id: DeviceId(970),
            bypassed: false,
            kind: serde_json::from_value(serde_json::json!({ "Clap": { "plugin_id": "not.installed" } })).unwrap(),
        });
        let asset = AssetId(971);
        let assets = HashMap::from([(asset, AudioBuffer::from_vecs(vec![0.1; 100], vec![0.1; 100]))]);
        p.mix_recording = Some(daw_core::MixRecording { asset, fingerprint: p.song_fingerprint() });
        let mut here = p.clone();
        assert_eq!(use_recordings_where_needed(&mut here, &assets, |_, _| false), 0);
        assert!(here.frozen_tracks.is_empty());
        let mut played = p.clone();
        use_recordings_where_needed(&mut played, &assets, |_, _| true);
        assert!(played.master.effects.is_empty() && played.frozen_tracks[0].asset == asset);
        p.master.gain_db = -3.0;
        use_recordings_where_needed(&mut p, &assets, |_, _| true);
        assert!(p.frozen_tracks.is_empty() && p.master.effects[0].bypassed);
    }

    #[test]
    fn fingerprint_ignores_the_mixer_but_not_the_music() {
        let mut p = Project::new_starter();
        let tid = p.tracks[0].id;
        let end = Tick(7_680);
        let first = p.track_fingerprint(tid, end);
        p.tracks[0].strip.gain_db = -3.0;
        p.tracks[0].solo = true;
        p.tracks[0].name = "Other".into();
        assert_eq!(p.track_fingerprint(tid, end), first);
        p.tempo_map[0].bpm += 1.0;
        assert_ne!(p.track_fingerprint(tid, end), first);
    }
}
