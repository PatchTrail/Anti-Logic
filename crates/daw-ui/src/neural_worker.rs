//! Optional out-of-process Neural Worker Bridge for stem separation (Demucs) and
//! polyphonic Audio-to-MIDI (Basic Pitch).
//!
//! Anti-Logic never commits or bundles pretrained model weights in git. When a user
//! installs an optional worker script/binary (documented in `docs/neural-worker.md`),
//! generated stems and MIDI outputs are written inside `<session_dir>/neural_cache/`
//! so `.alo` v2 ZIP archives pack them automatically for GPU-free playback anywhere.

use crate::*;
use std::path::{Path, PathBuf};
use std::process::Command;

const STEM_ORDER: &[(&str, &str)] = &[
    ("vocals", "Vocals"),
    ("instrumental", "Instrumental"),
    ("drums", "Drums"),
    ("bass", "Bass"),
    ("other", "Other"),
    ("guitar", "Guitar"),
    ("piano", "Piano"),
];

#[derive(Debug, Clone)]
pub(crate) struct StemOutput {
    pub(crate) label: String,
    pub(crate) rel_path: String,
    pub(crate) full_path: PathBuf,
}

/// Resolve the optional neural worker executable:
/// 1. Explicit `AppConfig::neural_worker_cmd`
/// 2. `<neural_models_dir>/anti-logic-worker` or `anti-logic-worker.py`
/// 3. `anti-logic-worker` on `PATH`
pub(crate) fn resolve_worker(cfg: &config::AppConfig) -> Option<PathBuf> {
    if let Some(p) = &cfg.neural_worker_cmd
        && p.is_file()
    {
        return Some(p.clone());
    }
    if let Some(dir) = &cfg.neural_models_dir {
        for cand in ["anti-logic-worker", "anti-logic-worker.py", "anti-logic-worker.exe"] {
            let p = dir.join(cand);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    #[cfg(not(windows))]
    let bin_name = "anti-logic-worker";
    #[cfg(windows)]
    let bin_name = "anti-logic-worker.exe";
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let p = dir.join(bin_name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let own = own_env_dir();
    own_python(&own).is_file().then(|| own.join(OWN_WORKER))
}

const OWN_WORKER: &str = "anti-logic-worker.py";
/// The worker ships inside the program, so the two always match.
const WORKER_SOURCE: &str = include_str!("../../../scripts/anti-logic-worker.py");

/// Where the in-app installer puts the separation engine: one folder, easy to remove.
pub(crate) fn own_env_dir() -> PathBuf {
    project_io::default_autosave_dir().with_file_name("neural")
}

fn own_python(env: &Path) -> PathBuf {
    if cfg!(windows) { env.join("venv/Scripts/python.exe") } else { env.join("venv/bin/python") }
}

pub(crate) fn separation_available(cfg: &config::AppConfig) -> bool {
    let own = own_env_dir();
    match resolve_worker(cfg) {
        Some(w) if w.starts_with(&own) => own.join("ready").is_file(),
        found => found.is_some(),
    }
}

/// Create the Python environment, download the packages and the model.
fn install_separation(voice: config::VoiceModel, state: &ai_task::TaskState) -> Result<(), String> {
    let env = own_env_dir();
    std::fs::create_dir_all(&env).map_err(|e| format!("Could not create {}: {e}", env.display()))?;
    let _ = std::fs::remove_file(env.join("ready"));
    let has = |prog: &str| Command::new(prog).arg("--version").output().is_ok_and(|o| o.status.success());
    let uv = has("uv");
    let python = own_python(&env);

    state.set(0.02, "Preparing");
    if !python.is_file() {
        let mut cmd = if uv {
            let mut c = Command::new("uv");
            c.args(["venv", "--python", "3.12"]);
            c
        } else {
            let sys = if cfg!(windows) { "python" } else { "python3" };
            if !has(sys) {
                return Err("Python is needed once for this. Install Python 3.12 (or 'uv') and try again".into());
            }
            let mut c = Command::new(sys);
            c.args(["-m", "venv"]);
            c
        };
        ai_task::run_command(cmd.arg(env.join("venv")), state, 0.02, 0.05)?;
    }

    state.set(0.05, "Downloading about 3 GB");
    let mut cmd = if uv {
        let mut c = Command::new("uv");
        c.args(["pip", "install", "--python"]).arg(&python);
        if cfg!(windows) {
            c.arg("--torch-backend=auto"); // the default Windows build cannot use the GPU
        }
        c
    } else {
        let mut c = Command::new(&python);
        c.args(["-m", "pip", "install", "--disable-pip-version-check"]);
        c
    };
    ai_task::run_command(cmd.args(["torch", "torchaudio", "demucs", "soundfile"]), state, 0.05, 0.85)?;

    state.set(0.85, "Downloading the separation models");
    let mut cmd = build_worker_command(&env.join(OWN_WORKER));
    ai_task::run_command(cmd.args(["setup", "--voice-model", voice.key()]), state, 0.85, 1.0)?;
    std::fs::write(env.join("ready"), b"1").map_err(|e| e.to_string())
}

fn build_worker_command(worker: &Path) -> Command {
    let own = own_env_dir();
    if worker.starts_with(&own) {
        let _ = std::fs::write(worker, WORKER_SOURCE);
        let mut cmd = Command::new(own_python(&own));
        cmd.arg(worker).env("TORCH_HOME", own.join("models")).env("HF_HOME", own.join("models")).env("PYTHONNOUSERSITE", "1");
        return cmd;
    }
    if worker
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("py"))
    {
        #[cfg(windows)]
        let py = "python";
        #[cfg(not(windows))]
        let py = "python3";
        let mut cmd = Command::new(py);
        cmd.arg(worker);
        cmd
    } else {
        Command::new(worker)
    }
}

/// Invoke the optional worker to separate `input_wav` into cached stem WAVs under
/// `<session_dir>/neural_cache/<job_id>/`.
pub(crate) fn run_stem_split_into_cache(
    worker: &Path,
    input_wav: &Path,
    session_dir: &Path,
    job_id: &str,
    model_hint: Option<&Path>,
    two_stems: bool,
    voice: config::VoiceModel,
    state: &ai_task::TaskState,
) -> Result<Vec<StemOutput>, String> {
    let rel_dir = format!("{}/{}", project_io::NEURAL_CACHE_DIR, job_id);
    let out_dir = session_dir.join(&rel_dir);
    std::fs::create_dir_all(&out_dir)
        .map_err(|e| format!("Failed to create neural cache dir {}: {e}", out_dir.display()))?;

    let mut cmd = build_worker_command(worker);
    cmd.arg("stem-split")
        .arg("--input")
        .arg(input_wav)
        .arg("--out-dir")
        .arg(&out_dir);
    if let Some(m) = model_hint {
        cmd.arg("--model").arg(m);
    }
    if two_stems {
        cmd.arg("--two-stems");
    }
    // A worker the user wrote may not know this option.
    if worker.starts_with(own_env_dir()) {
        cmd.args(["--voice-model", voice.key()]);
    }
    ai_task::run_command(&mut cmd, state, 0.0, 0.97)?;

    let mut stems = Vec::new();
    for &(stem_key, stem_label) in STEM_ORDER {
        let rel_path = format!("{rel_dir}/{stem_key}.wav");
        let full_path = session_dir.join(&rel_path);
        if full_path.is_file() {
            stems.push(StemOutput {
                label: stem_label.into(),
                rel_path,
                full_path,
            });
        }
    }
    if stems.is_empty() {
        return Err(
            "Worker exited 0 but produced no recognized stem WAVs (expected vocals.wav, drums.wav, bass.wav, other.wav)."
                .into(),
        );
    }
    Ok(stems)
}

/// Invoke the optional worker to transcribe `input_wav` into a cached `.mid` file under
/// `<session_dir>/neural_cache/<job_id>.mid`.
pub(crate) fn run_audio_to_midi_into_cache(
    worker: &Path,
    input_wav: &Path,
    session_dir: &Path,
    job_id: &str,
    model_hint: Option<&Path>,
) -> Result<PathBuf, String> {
    let cache_dir = session_dir.join(project_io::NEURAL_CACHE_DIR);
    std::fs::create_dir_all(&cache_dir)
        .map_err(|e| format!("Failed to create neural cache dir {}: {e}", cache_dir.display()))?;
    let out_midi = cache_dir.join(format!("{job_id}.mid"));

    let mut cmd = build_worker_command(worker);
    cmd.arg("audio-to-midi")
        .arg("--input")
        .arg(input_wav)
        .arg("--out-midi")
        .arg(&out_midi);
    if let Some(m) = model_hint {
        cmd.arg("--model").arg(m);
    }
    let output = cmd
        .output()
        .map_err(|e| format!("Failed to launch neural worker {}: {e}", worker.display()))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "Neural worker audio-to-midi failed ({}): {}",
            output.status,
            stderr.trim()
        ));
    }
    if !out_midi.is_file() {
        return Err("Worker exited 0 but did not write the output .mid file.".into());
    }
    Ok(out_midi)
}

impl TaktApp {
    pub(crate) fn pick_neural_worker(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Choose Optional Anti-Logic Neural Worker (binary or .py)")
            .pick_file()
        {
            self.app_config.neural_worker_cmd = Some(path.clone());
            let _ = config::save_config(&self.app_config);
            self.notice = format!("Neural worker set: {}", path.display());
        }
    }

    pub(crate) fn clear_neural_worker(&mut self) {
        self.app_config.neural_worker_cmd = None;
        let _ = config::save_config(&self.app_config);
        self.notice = "Cleared custom neural worker path".into();
    }

    fn resolve_audio_clip_source(
        &mut self,
        tid: TrackId,
        cid: ClipId,
    ) -> Result<(String, Tick, PathBuf), String> {
        let clip = self
            .project
            .tracks
            .iter()
            .find(|t| t.id == tid)
            .and_then(|t| t.clips.iter().find(|c| c.id() == cid))
            .ok_or("Audio clip not found")?;
        let (name, start, asset_id) = match clip {
            Clip::Audio { name, start, asset, .. } => (name.clone(), *start, *asset),
            _ => return Err("Select an audio clip first".into()),
        };
        let asset = self
            .project
            .assets
            .iter()
            .find(|a| a.id == asset_id)
            .ok_or("Clip asset record missing")?
            .clone();
        let folder = self
            .project_folder
            .clone()
            .ok_or("Project has no active session folder yet")?;
        let src_path = project_io::resolve_asset_path(&folder, &asset.location)
            .ok_or("Audio clip file could not be resolved on disk")?;
        Ok((name, start, src_path))
    }

    fn find_installed_model_hint(&self, id_substr: &str) -> Option<PathBuf> {
        self.installed_models
            .iter()
            .find(|m| m.manifest.id.to_ascii_lowercase().contains(id_substr))
            .map(|m| m.file_path.clone())
    }

    pub(crate) fn install_separation_engine(&mut self) {
        let voice = self.app_config.voice_model;
        let res = self.start_ai_task("Setting up separation".into(), ai_task::TaskTarget::Install, move |state| {
            install_separation(voice, state).map(|()| ai_task::TaskDone::Installed)
        });
        if let Err(e) = res {
            self.notice = e;
        }
    }

    /// Split an audio clip into voice + music, or into voice, drums, bass and the rest.
    pub(crate) fn separate_clip_stems(&mut self, tid: TrackId, cid: ClipId, two_stems: bool) -> Result<(), String> {
        self.separate_clip_with(tid, cid, two_stems, self.app_config.voice_model)
    }

    pub(crate) fn separate_clip_with(
        &mut self,
        tid: TrackId,
        cid: ClipId,
        two_stems: bool,
        voice: config::VoiceModel,
    ) -> Result<(), String> {
        self.clip_menu = None;
        if !separation_available(&self.app_config) {
            self.settings_tab = SettingsTab::Neural;
            self.settings_open = true;
            self.kb.enabled = false;
            return Err("Separation needs a one-time setup. Press Install below.".into());
        }
        let worker = resolve_worker(&self.app_config).ok_or("Separation is not set up")?;
        let clip = self
            .project
            .tracks
            .iter()
            .find(|t| t.id == tid)
            .and_then(|t| t.clips.iter().find(|c| c.id() == cid))
            .cloned()
            .ok_or("Clip not found")?;
        let Clip::Audio { name, asset, .. } = &clip else {
            return Err("Select an audio clip first".into());
        };
        let audio = self.audio_assets.get(asset).cloned().ok_or("The clip's audio file is missing")?;
        if self.project_folder.is_none() {
            self.project_folder = Some(project_io::create_session_dir(&self.project.name)?);
        }
        let session_dir = self.project_folder.clone().ok_or("Project has no working folder")?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let job_id = format!("stems_c{}_{stamp}", cid.0);
        let job_dir = session_dir.join(project_io::NEURAL_CACHE_DIR).join(&job_id);
        let hint = self.find_installed_model_hint("demucs");
        let sr = self.sample_rate;
        let title = format!("Separating {name}");
        let target = ai_task::TaskTarget::Stems {
            track: tid,
            clip: Box::new(clip.clone()),
            session_dir: session_dir.clone(),
            job_dir: job_dir.clone(),
        };
        self.start_ai_task(title, target, move |state| {
            // Hand over what is heard (any file type, project sample rate): the parts then line up.
            let input = job_dir.join("input.tmp");
            audio_files::write_stereo_wav_f32(&input, &audio.left, &audio.right, sr)?;
            let res = run_stem_split_into_cache(
                &worker, &input, &session_dir, &job_id, hint.as_deref(), two_stems, voice, state,
            );
            let _ = std::fs::remove_file(&input);
            state.set(0.98, "Loading the parts");
            let stems = res?
                .into_iter()
                .map(|out| {
                    let audio = audio_files::decode_audio_file(&out.full_path, sr)?;
                    Ok(ai_task::DecodedStem { out, audio })
                })
                .collect::<Result<Vec<_>, String>>()?;
            if state.is_cancelled() {
                return Err(ai_task::CANCELLED.into());
            }
            Ok(ai_task::TaskDone::Stems(stems))
        })
    }

    pub(crate) fn extract_poly_midi(&mut self, tid: TrackId, cid: ClipId) {
        self.clip_menu = None;
        let Some(worker) = resolve_worker(&self.app_config) else {
            self.notice = "No neural worker configured — use 'Convert Melody to MIDI' (CPU) or set worker in Prefs".into();
            return;
        };
        let (clip_name, start_tick, src_path) = match self.resolve_audio_clip_source(tid, cid) {
            Ok(v) => v,
            Err(e) => {
                self.notice = format!("Audio->MIDI unavailable: {e}");
                return;
            }
        };
        if self.project_folder.is_none() {
            match project_io::create_session_dir(&self.project.name) {
                Ok(dir) => self.project_folder = Some(dir),
                Err(e) => {
                    self.notice = format!("Audio->MIDI unavailable: {e}");
                    return;
                }
            }
        }
        let Some(session_dir) = self.project_folder.clone() else {
            return;
        };
        let job_id = format!("midi_c{}_{}", cid.0, start_tick.0);
        let hint = self.find_installed_model_hint("basic-pitch");
        let out_midi = match run_audio_to_midi_into_cache(&worker, &src_path, &session_dir, &job_id, hint.as_deref()) {
            Ok(p) => p,
            Err(e) => {
                self.notice = e;
                return;
            }
        };
        let before = self.project.clone();
        let prev_tracks = self.project.tracks.len();
        let prev_kinds = Self::project_device_kinds(&self.project);
        match midi_io::import_mid_into_project(&mut self.project, &mut self.ids, &out_midi) {
            Ok((tracks_added, notes_added)) => {
                if tracks_added == 0 {
                    self.notice = "Basic Pitch worker returned 0 MIDI tracks".into();
                    return;
                }
                for tr in &mut self.project.tracks[prev_tracks..] {
                    tr.name = format!("{clip_name} · Basic Pitch");
                    for cl in &mut tr.clips {
                        if let Clip::Midi { start, .. } = cl {
                            start.0 += start_tick.0;
                        }
                    }
                }
                if let Some(last) = self.project.tracks.last() {
                    self.selected_track = Some(last.id);
                    self.selected_clip = last.clips.first().map(|c| c.id());
                }
                self.hydrate_missing_devices(&prev_kinds);
                self.sync_drafts();
                self.commit_edit("Extract Polyphonic MIDI", before);
                self.invalidate_timeline();
                self.auto_frame_piano_roll();
                self.notice = format!("Imported {notes_added} note(s) via Basic Pitch worker ({tracks_added} track)");
            }
            Err(e) => self.notice = format!("Failed to read worker MIDI: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// End-to-end test proving an out-of-process worker writes stems into `neural_cache/`,
    /// `.alo` v2 packs them with zero stray files, and reopening without any worker plays
    /// all 4 cached stems cleanly.
    #[test]
    fn mock_worker_stem_split_caches_into_alo_v2_for_gpu_free_reopen() {
        let tmp = tempfile::tempdir().unwrap();
        let src_dir = tmp.path().join("session");
        std::fs::create_dir_all(src_dir.join("assets")).unwrap();
        let input_wav = src_dir.join("assets/song.wav");
        let n = 12_000usize; // 0.25s @ 48 kHz
        let l: Vec<f32> = (0..n)
            .map(|i| (std::f32::consts::TAU * 440.0 * i as f32 / 48_000.0).sin() * 0.3)
            .collect();
        audio_files::write_stereo_wav_f32(&input_wav, &l, &l, 48_000).unwrap();

        #[cfg(unix)]
        let worker = {
            use std::os::unix::fs::PermissionsExt;
            let p = tmp.path().join("mock-worker.sh");
            std::fs::write(
                &p,
                "#!/bin/sh\nOUT=\"\"\nIN=\"\"\nwhile [ $# -gt 0 ]; do\n  case \"$1\" in\n    --input) IN=\"$2\"; shift 2;;\n    --out-dir) OUT=\"$2\"; shift 2;;\n    *) shift;;\n  esac\ndone\nmkdir -p \"$OUT\"\ncp \"$IN\" \"$OUT/vocals.wav\"\ncp \"$IN\" \"$OUT/drums.wav\"\ncp \"$IN\" \"$OUT/bass.wav\"\ncp \"$IN\" \"$OUT/other.wav\"\n",
            )
            .unwrap();
            let mut perm = std::fs::metadata(&p).unwrap().permissions();
            perm.set_mode(0o755);
            std::fs::set_permissions(&p, perm).unwrap();
            p
        };

        #[cfg(unix)]
        {
            let stems = run_stem_split_into_cache(&worker, &input_wav, &src_dir, "stems_test", None, false, Default::default(), &Default::default()).unwrap();
            assert_eq!(stems.len(), 4);

            let mut proj = Project::new_starter();
            let mut ids = proj.next_id_gen();
            for st in &stems {
                let aid = ids.asset();
                proj.assets.push(Asset {
                    id: aid,
                    location: AssetLocation::Project { path: st.rel_path.clone() },
                    kind: AssetKind::Audio { sample_rate: 48_000, frames: n as u64 },
                });
            }

            let out_dir = tmp.path().join("portable");
            std::fs::create_dir_all(&out_dir).unwrap();
            let alo_path = project_io::save_alo_file(&out_dir.join("WithStems.alo"), &proj, Some(&src_dir)).unwrap();
            // Zero stray folders beside the saved .alo!
            let entries: Vec<_> = std::fs::read_dir(&out_dir).unwrap().flatten().collect();
            assert_eq!(entries.len(), 1);

            // Reopen with zero worker configured and verify all 4 cached stems resolve and decode.
            let loaded = project_io::load_project_any(&alo_path).unwrap();
            assert!(loaded.missing_assets.is_empty());
            for asset in &loaded.project.assets {
                let resolved = project_io::resolve_asset_path(&loaded.folder, &asset.location).unwrap();
                let dec = audio_files::decode_audio_file(&resolved, 48_000).unwrap();
                assert_eq!(dec.buffer.len(), n);
            }
            let _ = std::fs::remove_dir_all(&loaded.folder);
        }
    }
}
