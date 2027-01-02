//! Project opening/closing, folder/asset reloading, unsaved-change confirmation
//! continuation, and theme.json export helpers for `TaktApp`.

use crate::*;

impl TaktApp {
    /// Stop active transport/recording, rewind scroll & playhead, and drop stale plugin handles
    /// before replacing the loaded project (prevents past-end minimap panics and lingering audio).
    pub(crate) fn reset_transport_and_views_for_project_load(&mut self) {
        self.playing = false;
        self.recording = false;
        self.recording_notes.clear();
        self.recording_wheel.clear();
        self.wheel_held = false;
        self.recording_clip = None;
        self.mic_rec_active = false;
        self.mic_rec_buffer.clear();
        self.mic_rec_target_track = None;
        self.mic_auto_created_track = None;
        self.playhead_samples = 0;
        if let Some(a) = &mut self.audio {
            a.send_transport(TransportCmd::Stop);
            a.send_transport(TransportCmd::Seek(0));
            a.all_notes_off();
            // Track ids repeat between projects: never feed a live mic into the next one unasked.
            let ring = a.monitor_ring();
            ring.set_enabled(false);
            ring.set_target_track(None);
        }
        self.armed_tracks.clear();
        self.live_notes.clear();
        self.mic_monitor_on = false;
        self.scroll_x_beats = 0.0;
        self.scroll_y_px = 0.0;
        self.piano_scroll_x_beats = 0.0;
        self.clap_instances.clear();
        self.restarting.clear();
        self.clap_params.clear();
        self.device_latencies.clear();
        self.plugin_errors.clear();
    }

    /// Open a project. Returns `false` (leaving the current project untouched) when it cannot be read.
    /// Add an audio file as a new track at the playhead.
    pub(crate) fn import_audio_path(&mut self, src: &std::path::Path) -> Result<(), String> {
        let decoded = audio_files::decode_audio_file(src, self.sample_rate)
            .map_err(|e| format!("Import failed: {e}"))?;
        let before = self.project.clone();
        let aid = self.ids.asset();
        if self.project_folder.is_none() {
            self.project_folder = project_io::create_session_dir("unsaved").ok();
        }
        let dir = self.project_folder.clone().ok_or("Could not create the project's working folder")?;
        let keeps_format = src
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| ["wav", "flac"].contains(&e.to_ascii_lowercase().as_str()));
        // MP3 and the like are stored decoded, so that every version of Anti-Logic can open the project.
        let rel = if keeps_format {
            project_io::copy_asset_into_project(&dir, src)?
        } else {
            let tmp = dir.join("import.tmp");
            let stem = src.file_stem().unwrap_or_default().to_string_lossy();
            let wav = tmp.join(format!("{stem}.wav"));
            audio_files::write_stereo_wav_f32(&wav, &decoded.buffer.left, &decoded.buffer.right, self.sample_rate)?;
            let rel = project_io::copy_asset_into_project(&dir, &wav);
            let _ = std::fs::remove_dir_all(&tmp);
            rel?
        };
        let loc = AssetLocation::Project { path: rel };
        let frame_len = decoded.buffer.len() as u64;
        self.project.assets.push(Asset {
            id: aid,
            location: loc,
            kind: AssetKind::Audio {
                sample_rate: self.sample_rate,
                frames: frame_len,
            },
        });
        self.peaks.insert(aid, decoded.peaks);
        self.audio_assets.insert(aid, decoded.buffer);

        let tid = self.ids.track();
        let cid = self.ids.clip();
        let name = src
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Audio")
            .to_string();
        let idx = self.project.tracks.len();
        self.project.tracks.push(Track {
            id: tid,
            name: name.clone(),
            strip: Default::default(),
            solo: false,
            instrument: None,
            clips: vec![Clip::Audio {
                id: cid,
                name,
                start: self.current_tick(),
                asset: aid,
                source_offset: 0,
                source_length: frame_len,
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
            color_index: (idx % 6) as u8,
            locked: false,
        });
        self.selected_track = Some(tid);
        self.selected_clip = Some(cid);
        self.sync_drafts();
        self.commit_edit("Import Audio", before);
        self.invalidate_timeline();
        self.notice = format!(
            "Imported {} ({} Hz -> {} Hz)",
            src.file_name().unwrap_or_default().to_string_lossy(),
            decoded.source_sample_rate,
            self.sample_rate
        );
        Ok(())
    }

    pub(crate) fn load_folder(&mut self, dir: &std::path::Path) -> bool {
        match project_io::load_project_any(dir) {
            Ok(loaded) => {
                self.reset_transport_and_views_for_project_load();
                self.project = loaded.project;
                self.project_folder = Some(loaded.folder.clone());
                self.project_file = loaded.alo_file.clone();
                let recent_entry = loaded.alo_file.clone().unwrap_or_else(|| loaded.folder.clone());
                self.app_config.push_recent(recent_entry);
                let _ = config::save_config(&self.app_config);
                self.recent_menu_open = false;
                self.ids = self.project.next_id_gen();
                self.undo.clear();
                self.selected_track = self.project.tracks.first().map(|t| t.id);
                self.selected_clip = self
                    .project
                    .tracks
                    .first()
                    .and_then(|t| t.clips.first())
                    .map(|c| c.id());
                self.selected_notes.clear();
                self.piano_isolate_notes = false;
                self.clip_preview_raw = false;
                self.sync_drafts();
                self.audio_assets.clear();
                self.peaks.clear();
                self.soundfonts.clear();
                let folder = self.project_folder.clone().unwrap();
                let mut load_warnings = loaded.missing_assets;
                self.reload_assets_from_folder(&folder, &mut load_warnings);
                self.hydrate_all_devices();
                self.auto_frame_piano_roll();
                self.push_snapshot();
                self.invalidate_timeline();
                self.dirty = false;
                self.missing_assets = load_warnings.clone();
                let recorded = self.recordings_in_use_for_missing_plugins();
                self.notice = if load_warnings.is_empty() && recorded > 0 {
                    "Opened. Some of its plugins are not on this computer, so you hear the author's recording of them.".into()
                } else if let Some(silent) = self.silent_plugins().filter(|_| load_warnings.is_empty()) {
                    format!("Opened, but you cannot hear these plugins: {silent}. The plugin's card tells why.")
                } else if load_warnings.is_empty() {
                    format!("Opened {}", dir.file_name().unwrap_or_default().to_string_lossy())
                } else {
                    format!("Missing assets: {}", load_warnings.join(", "))
                };
                true
            }
            Err(e) => {
                self.notice = format!("Open error: {e}");
                false
            }
        }
    }

    pub(crate) fn reload_assets_from_folder(&mut self, folder: &std::path::Path, warnings: &mut Vec<String>) {
        self.reload_assets_opt(Some(folder), warnings);
    }

    /// Save the song as an `.alo` file with everything in it.
    pub(crate) fn save_to(&mut self, path: &std::path::Path) -> Result<PathBuf, String> {
        self.prepare_for_saving()?;
        project_io::save_alo_file(path, &self.project, self.project_folder.as_deref())
    }

    /// Get plugin settings, samples of the user's own drum kits and lost files into the song.
    pub(crate) fn prepare_for_saving(&mut self) -> Result<(), String> {
        self.capture_all_clap_states();
        let kit_files: Vec<(AssetId, PathBuf)> = self
            .project
            .assets
            .iter()
            .filter_map(|a| match &a.location {
                AssetLocation::Bundled { key } if kit_library::is_users_sample(key) => {
                    Some((a.id, project_io::resolve_bundled_key(key)?))
                }
                _ => None,
            })
            .collect();
        let gone = |folder: Option<&std::path::Path>, a: &Asset| match &a.location {
            AssetLocation::Project { path } => !folder.is_some_and(|f| f.join(path).is_file()),
            AssetLocation::Bundled { .. } => false,
        };
        let lost: Vec<AssetId> = self
            .project
            .assets
            .iter()
            .filter(|a| self.audio_assets.contains_key(&a.id) && gone(self.project_folder.as_deref(), a))
            .map(|a| a.id)
            .collect();
        if kit_files.is_empty() && lost.is_empty() {
            return Ok(());
        }
        if !self.project_folder.as_deref().is_some_and(std::path::Path::is_dir) {
            self.project_folder = Some(project_io::create_session_dir(&self.project.name)?);
        }
        let dir = self.project_folder.clone().ok_or("The song has no working folder")?;
        let mut moved = Vec::new();
        for (id, file) in kit_files {
            moved.push((id, project_io::copy_asset_into_project(&dir, &file)?));
        }
        for id in lost {
            // The file is gone, for example with a USB stick, but its sound is still in memory.
            let rel = format!("assets/restored-{}.wav", id.0);
            let buf = &self.audio_assets[&id];
            audio_files::write_stereo_wav_f32(&dir.join(&rel), &buf.left, &buf.right, self.sample_rate)?;
            moved.push((id, rel));
        }
        for (id, path) in moved {
            if let Some(a) = self.project.assets.iter_mut().find(|a| a.id == id) {
                a.location = AssetLocation::Project { path };
                if let (AssetKind::Audio { sample_rate, frames }, Some(buf)) = (&mut a.kind, self.audio_assets.get(&id)) {
                    (*sample_rate, *frames) = (self.sample_rate, buf.len() as u64);
                }
            }
        }
        Ok(())
    }

    /// Recordings of tracks and of the finished song that fit the song as it is.
    fn current_recordings(&self, sample_rate: u32) -> (Vec<TrackId>, bool) {
        let p = &self.project;
        let fits = |f: &&daw_core::FrozenTrack| p.track_fingerprint(f.track, self.song_end(f.track, sample_rate)) == f.fingerprint;
        let tracks = p.frozen_tracks.iter().filter(fits).map(|f| f.track).collect();
        (tracks, p.mix_recording.is_some_and(|m| m.fingerprint == p.song_fingerprint()))
    }

    /// Reload project assets from `folder` (when known) while always resolving bundled assets
    /// (drums, SoundFont, procedural kits) even when recovering an unsaved project or demo.
    pub(crate) fn reload_assets_opt(&mut self, folder: Option<&std::path::Path>, warnings: &mut Vec<String>) {
        let stored_rate = self.project.assets.iter().find_map(|a| match (&a.location, &a.kind) {
            (AssetLocation::Project { .. }, AssetKind::Audio { sample_rate, .. }) => Some(*sample_rate),
            _ => None,
        });
        let (tracks, mix) = self.current_recordings(stored_rate.unwrap_or(self.sample_rate));
        for asset in self.project.assets.clone() {
            let resolved = match &asset.location {
                AssetLocation::Bundled { key } => project_io::resolve_bundled_key(key),
                AssetLocation::Project { .. } => {
                    folder.and_then(|dir| project_io::resolve_asset_path(dir, &asset.location))
                }
            };
            if let Some(path) = resolved {
                match asset.kind {
                    AssetKind::Audio { .. } => {
                        match audio_files::decode_audio_file(&path, self.sample_rate) {
                            Ok(dec) => {
                                // `dec` is resampled to the device rate: move clip positions along with it.
                                self.project.conform_audio_asset(asset.id, self.sample_rate, dec.buffer.len() as u64);
                                self.peaks.insert(asset.id, dec.peaks);
                                self.audio_assets.insert(asset.id, dec.buffer);
                            }
                            Err(e) => warnings.push(e),
                        }
                    }
                    AssetKind::SoundFont => match audio_files::load_soundfont(&path) {
                        Ok(sf) => {
                            self.soundfonts.insert(asset.id, sf);
                        }
                        Err(e) => warnings.push(e),
                    },
                }
            } else {
                match &asset.location {
                    AssetLocation::Project { path } => {
                        if folder.is_some() {
                            warnings.push(path.clone());
                        } else {
                            warnings.push(format!("{path} (original asset folder unknown)"));
                        }
                    }
                    AssetLocation::Bundled { key } => {
                        warnings.push(format!("Bundled asset '{key}'"));
                    }
                }
            }
        }
        // Clips were moved to this sound card's sample rate. The recordings are still right.
        for tid in tracks {
            let now = self.project.track_fingerprint(tid, self.song_end(tid, self.sample_rate));
            for f in self.project.frozen_tracks.iter_mut().filter(|f| f.track == tid) {
                f.fingerprint = now;
            }
        }
        if mix {
            let now = self.project.song_fingerprint();
            if let Some(m) = &mut self.project.mix_recording {
                m.fingerprint = now;
            }
        }
    }

    /// Load the bundled original demo song (`examples/Back-Again.alo`) on fresh launch so
    /// new users can press Space right away (like Blender's startup scene).
    pub(crate) fn load_bundled_demo(&mut self) {
        const DEMO_ALO: &[u8] = include_bytes!("../../../examples/Back-Again.alo");
        self.load_embedded_alo(
            DEMO_ALO,
            "Loaded demo: Back Again (117 BPM) — Space to play · File ▾ → New Blank Project",
        );
    }

    /// Load the clean 8-bar French-house tour starter (`examples/Robot-Intro.alo`).
    pub(crate) fn load_tour_demo(&mut self) {
        const TOUR_ALO: &[u8] = include_bytes!("../../../examples/Robot-Intro.alo");
        self.load_embedded_alo(
            TOUR_ALO,
            "Guided Tour: Robot Intro (122 BPM) — follow the Coach Card step by step!",
        );
    }

    fn load_embedded_alo(&mut self, bytes: &[u8], notice: &str) {
        let Ok(project) = project_io::load_alo_project_from_bytes(bytes) else {
            return;
        };
        self.reset_transport_and_views_for_project_load();
        self.project = project;
        self.project_folder = None;
        self.project_file = None;
        self.ids = self.project.next_id_gen();
        self.undo.clear();
        self.selected_track = self.project.tracks.first().map(|t| t.id);
        self.selected_clip = self
            .project
            .tracks
            .first()
            .and_then(|t| t.clips.first())
            .map(|c| c.id());
        self.selected_notes.clear();
        self.piano_isolate_notes = false;
        self.clip_preview_raw = false;
        self.audio_assets.clear();
        self.peaks.clear();
        self.soundfonts.clear();
        let mut warnings = Vec::new();
        self.reload_assets_from_folder(std::path::Path::new(""), &mut warnings);
        self.sync_drafts();
        self.hydrate_all_devices();
        self.auto_frame_piano_roll();
        self.push_snapshot();
        self.invalidate_timeline();
        self.dirty = false;
        self.missing_assets.clear();
        self.notice = notice.into();
    }

    pub(crate) fn force_new_project(&mut self) {
        self.reset_transport_and_views_for_project_load();
        let mut proj = Project::new_starter();
        proj.name = "Untitled".into();
        proj.loop_enabled = false;
        if let Some(t) = proj.tracks.first_mut() {
            t.name = "Synth 1".into();
            if let Some(Clip::Midi { notes, name, length, .. }) = t.clips.first_mut() {
                *name = "Clip 1".into();
                *length = Tick(daw_core::ticks_per_bar(proj.time_sig) * 4);
                notes.clear();
            }
        }
        self.project = proj;
        self.project_folder = None;
        self.project_file = None;
        self.missing_assets.clear();
        self.audio_assets.clear();
        self.peaks.clear();
        self.soundfonts.clear();
        self.ids = self.project.next_id_gen();
        self.undo.clear();
        self.selected_track = self.project.tracks.first().map(|t| t.id);
        self.selected_clip = self
            .project
            .tracks
            .first()
            .and_then(|t| t.clips.first())
            .map(|c| c.id());
        self.selected_notes.clear();
        self.piano_isolate_notes = false;
        self.clip_preview_raw = false;
        self.sync_drafts();
        self.hydrate_all_devices();
        self.push_snapshot();
        self.invalidate_timeline();
        self.dirty = false;
        self.notice = "New blank project — click in Piano Roll to draw notes or press R to record".into();
    }

    pub(crate) fn open_project_dialog(&mut self) {
        let mut dlg = rfd::FileDialog::new()
            .set_title("Open Anti-Logic Project (.alo or project.json)")
            .add_filter("Anti-Logic Projects", &["alo", "json"]);
        if let Some(dir) = self
            .project_file
            .as_ref()
            .and_then(|p| p.parent())
            .or(self.project_folder.as_deref())
        {
            dlg = dlg.set_directory(dir);
        }
        if let Some(file) = dlg.pick_file() {
            self.load_folder(&file);
        }
    }

    /// Plugin windows belong to the main window: close them properly before it goes.
    pub(crate) fn quit(&mut self) -> iced::Task<Message> {
        for plugin in self.clap_instances.values_mut() {
            plugin.close_editor();
        }
        iced::exit()
    }

    pub(crate) fn finish_pending_action(&mut self) -> iced::Task<Message> {
        match self.pending_action.take() {
            Some(PendingDiscardAction::Quit) => self.quit(),
            Some(PendingDiscardAction::NewProject(template)) => {
                self.new_from_template(template);
                iced::Task::none()
            }
            Some(PendingDiscardAction::OpenDialog) => {
                self.open_project_dialog();
                iced::Task::none()
            }
            Some(PendingDiscardAction::OpenRecent(path)) => {
                if path.exists() {
                    self.load_folder(&path);
                } else {
                    self.notice = format!("This song is not there any more: {}", path.file_name().unwrap_or_default().to_string_lossy());
                }
                iced::Task::none()
            }
            Some(PendingDiscardAction::StartTour) => {
                self.load_tour_demo();
                self.tour_state = tour::TourState::Active(0);
                iced::Task::none()
            }
            None => iced::Task::none(),
        }
    }

    pub(crate) fn export_theme_json_action(&mut self) {
        match theme::export_theme_json(self.app_config.theme_preset) {
            Ok(path) => {
                self.app_config.theme_preset = config::ThemePreset::Custom;
                let _ = config::save_config(&self.app_config);
                self.notice = format!("Your colours are in {}. Change them there, then choose My Own again.", path.display());
            }
            Err(e) => self.notice = format!("Theme export failed: {e}"),
        }
    }
}
