//! Cohesive `impl TaktApp` actions for v2.0.0 customization & I/O:
//! Theme presets, remappable `keymap.json` shortcuts, `.mid` import/export, and stem bounce.

use crate::config::{self, StartupProjectMode, ThemePreset};
use crate::keymap::{self, ShortcutAction};
use crate::types::Message;
use crate::{TaktApp, audio_files, midi_io};
use iced::keyboard::{Key, Modifiers};

impl TaktApp {
    pub(crate) fn set_theme_preset(&mut self, preset: ThemePreset) {
        self.app_config.theme_preset = preset;
        let _ = config::save_config(&self.app_config);
        self.notice = format!("Theme set to {}", preset.label());
    }

    pub(crate) fn set_startup_mode(&mut self, mode: StartupProjectMode) {
        self.app_config.startup_mode = mode;
        let _ = config::save_config(&self.app_config);
        self.notice = format!("Startup project set to {} (applies on next launch)", mode.label());
    }

    pub(crate) fn import_midi_dialog(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Import Standard MIDI File (.mid)")
            .add_filter("MIDI Files", &["mid", "midi"])
            .pick_file()
        else {
            return;
        };
        let before = self.project.clone();
        let prev = Self::project_device_kinds(&self.project);
        match midi_io::import_mid_into_project(&mut self.project, &mut self.ids, &path) {
            Ok((tracks, notes)) => {
                self.selected_track = self.project.tracks.last().map(|t| t.id);
                self.selected_clip = self
                    .project
                    .tracks
                    .last()
                    .and_then(|t| t.clips.first())
                    .map(|c| c.id());
                self.hydrate_missing_devices(&prev); // only the new tracks: keep live plugins untouched
                self.auto_frame_piano_roll();
                self.sync_drafts();
                self.commit_edit("Import MIDI", before);
                self.invalidate_timeline();
                self.notice = format!(
                    "Imported {tracks} MIDI track(s), {notes} note(s) from {}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                );
            }
            Err(e) => self.notice = format!("MIDI import failed: {e}"),
        }
    }

    pub(crate) fn export_midi_dialog(&mut self) {
        let base = sanitize_slug(&self.project.name);
        let mut dlg = rfd::FileDialog::new()
            .set_title("Export Standard MIDI File (.mid)")
            .add_filter("MIDI File (.mid)", &["mid"])
            .set_file_name(format!("{base}.mid"));
        if let Some(dir) = &self.app_config.export_dir {
            dlg = dlg.set_directory(dir);
        }
        let Some(path) = dlg.save_file() else {
            return;
        };
        match midi_io::export_project_to_mid(&self.project, &path) {
            Ok(count) => {
                self.notice = format!("Exported {count} note(s) -> {}", path.display());
            }
            Err(e) => self.notice = format!("MIDI export failed: {e}"),
        }
    }

    pub(crate) fn bounce_stems_dialog(&mut self) {
        let mut dlg = rfd::FileDialog::new().set_title("Choose Output Folder for Track Stems (.wav)");
        if let Some(dir) = &self.app_config.export_dir {
            dlg = dlg.set_directory(dir);
        }
        let Some(out_dir) = dlg.pick_folder() else {
            return;
        };
        self.capture_all_clap_states();
        self.ensure_plugins_for_bounce();
        match audio_files::bounce_project_stems(
            &self.project,
            &self.audio_assets,
            &self.soundfonts,
            &self.device_latencies,
            &self.scanned_plugins,
            &out_dir,
            self.sample_rate,
            2.0,
            "wav",
        ) {
            Ok(files) => {
                self.notice = format!("Bounced {} stem(s) into {}", files.len(), out_dir.display());
            }
            Err(e) => self.notice = format!("Stem bounce failed: {e}"),
        }
    }

    pub(crate) fn reset_keymap(&mut self) {
        self.keymap.reset_defaults();
        self.listening_shortcut = None;
        self.kb.enabled = !self.settings_open;
        let _ = keymap::save_keymap(&self.keymap);
        self.notice = "Reset shortcuts to defaults (keymap.json)".into();
    }

    pub(crate) fn update_key_binding(&mut self, action: ShortcutAction, spec: String) {
        let conflict = self.keymap.find_conflict(action, &spec);
        let reserved = keymap::reserved_typing_conflict(&spec);
        self.keymap.set_binding(action, spec.clone());
        let _ = keymap::save_keymap(&self.keymap);
        self.notice = if let Some(other) = conflict {
            format!("Bound '{}' to {} (conflicts with '{}')", action.label(), spec, other.label())
        } else if let Some(what) = reserved {
            format!("Bound '{}' to {} (shadows {what})", action.label(), spec)
        } else {
            format!("Bound '{}' to {}", action.label(), spec)
        };
    }

    /// Dispatch a user-remappable shortcut from `keymap.json` if matched.
    pub(crate) fn match_keymap_message(&self, key: &Key, mods: Modifiers) -> Option<Message> {
        let km = &self.keymap;
        if km.matches(ShortcutAction::Undo, key, mods) {
            return Some(Message::Undo);
        }
        if km.matches(ShortcutAction::Redo, key, mods) {
            return Some(Message::Redo);
        }
        if km.matches(ShortcutAction::Save, key, mods) {
            return Some(Message::SaveProject);
        }
        if km.matches(ShortcutAction::PlayPause, key, mods) {
            return Some(Message::TogglePlay);
        }
        if km.matches(ShortcutAction::RecordLoop, key, mods) {
            return Some(Message::ToggleLoopRecord);
        }
        if km.matches(ShortcutAction::LoopClip, key, mods) {
            return Some(Message::ToggleSelectedClipLoop);
        }
        if km.matches(ShortcutAction::QuantizeClip, key, mods) {
            return Some(Message::QuantizeActiveClip);
        }
        if km.matches(ShortcutAction::DuplicateTrack, key, mods)
            && let Some(tid) = self.selected_track
        {
            return Some(Message::DuplicateTrack(tid));
        }
        if km.matches(ShortcutAction::ToggleLock, key, mods)
            && let Some(tid) = self.selected_track
        {
            return Some(Message::ToggleTrackLock(tid));
        }
        if km.matches(ShortcutAction::ToggleMetronome, key, mods) {
            return Some(Message::ToggleMetronome);
        }
        if km.matches(ShortcutAction::ToggleMute, key, mods)
            && let Some(tid) = self.selected_track
        {
            return Some(Message::ToggleMute(tid));
        }
        if km.matches(ShortcutAction::ToggleSolo, key, mods)
            && let Some(tid) = self.selected_track
        {
            return Some(Message::ToggleSolo(tid));
        }
        if km.matches(ShortcutAction::DeleteSelected, key, mods) {
            if self.drawer_open
                && self.drawer_tab == crate::types::DrawerTab::PianoRoll
                && !self.selected_notes.is_empty()
            {
                return Some(Message::DeleteSelectedNote);
            }
            if self.selected_clip.is_some() {
                return Some(Message::DeleteSelectedClip);
            }
        }
        None
    }
}

fn sanitize_slug(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .collect();
    let trimmed = s.trim_matches('-');
    if trimmed.is_empty() {
        "Anti-Logic-Export".to_string()
    } else {
        trimmed.to_string()
    }
}
