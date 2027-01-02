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
        self.mic_monitor_on = false;
        self.scroll_x_beats = 0.0;
        self.scroll_y_px = 0.0;
        self.piano_scroll_x_beats = 0.0;
        self.clap_instances.clear();
        self.clap_params.clear();
        self.device_latencies.clear();
    }

    /// Open a project. Returns `false` (leaving the current project untouched) when it cannot be read.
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
                self.notice = if load_warnings.is_empty() {
                    format!("Opened {}", dir.display())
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

    /// Reload project assets from `folder` (when known) while always resolving bundled assets
    /// (drums, SoundFont, procedural kits) even when recovering an unsaved project or demo.
    pub(crate) fn reload_assets_opt(&mut self, folder: Option<&std::path::Path>, warnings: &mut Vec<String>) {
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

    pub(crate) fn finish_pending_action(&mut self) -> iced::Task<Message> {
        match self.pending_action.take() {
            Some(PendingDiscardAction::Quit) => iced::exit(),
            Some(PendingDiscardAction::NewProject) => {
                self.force_new_project();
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
                    self.notice = format!("Project not found: {}", path.display());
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
            Ok(path) => self.notice = format!("Exported {}", path.display()),
            Err(e) => self.notice = format!("Theme export failed: {e}"),
        }
    }
}
