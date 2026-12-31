//! Remappable global keyboard shortcuts persisted in `<config_dir>/anti-logic/keymap.json`.
//! All default bindings match Anti-Logic's established transport and editing workflow while allowing
//! users to customize bindings cleanly without editing code.

use iced::keyboard::{Key, Modifiers};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ShortcutAction {
    PlayPause,
    RecordLoop,
    QuantizeClip,
    Undo,
    Redo,
    Save,
    ToggleMute,
    ToggleSolo,
    ToggleMetronome,
    DeleteSelected,
}

impl ShortcutAction {
    pub const ALL: &'static [Self] = &[
        Self::PlayPause,
        Self::RecordLoop,
        Self::QuantizeClip,
        Self::Undo,
        Self::Redo,
        Self::Save,
        Self::ToggleMute,
        Self::ToggleSolo,
        Self::ToggleMetronome,
        Self::DeleteSelected,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::PlayPause => "Play / Pause",
            Self::RecordLoop => "Record / Loop Overdub",
            Self::QuantizeClip => "Quantize Active Clip",
            Self::Undo => "Undo",
            Self::Redo => "Redo",
            Self::Save => "Save Project",
            Self::ToggleMute => "Toggle Track Mute",
            Self::ToggleSolo => "Toggle Track Solo",
            Self::ToggleMetronome => "Toggle Metronome",
            Self::DeleteSelected => "Delete Selected",
        }
    }

    pub fn default_binding(self) -> &'static str {
        match self {
            Self::PlayPause => "Space",
            Self::RecordLoop => "R",
            Self::QuantizeClip => "Q",
            Self::Undo => "Ctrl+Z",
            Self::Redo => "Ctrl+Y",
            Self::Save => "Ctrl+S",
            Self::ToggleMute => "Alt+M",
            Self::ToggleSolo => "Alt+S",
            Self::ToggleMetronome => "Alt+K",
            Self::DeleteSelected => "Delete",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyMap {
    pub bindings: BTreeMap<ShortcutAction, String>,
}

impl Default for KeyMap {
    fn default() -> Self {
        let mut bindings = BTreeMap::new();
        for &act in ShortcutAction::ALL {
            bindings.insert(act, act.default_binding().to_string());
        }
        Self { bindings }
    }
}

impl KeyMap {
    pub fn binding(&self, action: ShortcutAction) -> &str {
        self.bindings
            .get(&action)
            .map(String::as_str)
            .unwrap_or_else(|| action.default_binding())
    }

    pub fn set_binding(&mut self, action: ShortcutAction, spec: String) {
        self.bindings.insert(action, spec.trim().to_string());
    }

    pub fn reset_defaults(&mut self) {
        *self = Self::default();
    }

    /// Check whether an Iced `(Key, Modifiers)` event matches the configured binding for `action`.
    pub fn matches(&self, action: ShortcutAction, key: &Key, mods: Modifiers) -> bool {
        matches_binding_str(self.binding(action), key, mods)
    }
}

fn matches_binding_str(spec: &str, key: &Key, mods: Modifiers) -> bool {
    let mut need_ctrl = false;
    let mut need_shift = false;
    let mut need_alt = false;
    let mut key_tok = "";
    for part in spec.split('+') {
        let p = part.trim();
        match p.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => need_ctrl = true,
            "shift" => need_shift = true,
            "alt" => need_alt = true,
            "" => {}
            _ => key_tok = p,
        }
    }
    if mods.control() != need_ctrl || mods.shift() != need_shift || mods.alt() != need_alt {
        return false;
    }
    match (key_tok.to_ascii_lowercase().as_str(), key) {
        ("space", Key::Named(iced::keyboard::key::Named::Space)) => true,
        ("delete" | "del", Key::Named(iced::keyboard::key::Named::Delete)) => true,
        ("backspace", Key::Named(iced::keyboard::key::Named::Backspace)) => true,
        ("enter" | "return", Key::Named(iced::keyboard::key::Named::Enter)) => true,
        (tok, Key::Character(c)) => c.eq_ignore_ascii_case(tok),
        _ => false,
    }
}

pub fn keymap_path() -> Option<PathBuf> {
    crate::config::config_path().map(|p| p.with_file_name("keymap.json"))
}

pub fn load_keymap() -> KeyMap {
    keymap_path()
        .and_then(|p| load_keymap_from(&p).ok())
        .unwrap_or_default()
}

pub fn load_keymap_from(path: &Path) -> Result<KeyMap, String> {
    let raw = std::fs::read_to_string(path).map_err(|e| format!("read keymap failed: {e}"))?;
    let mut km: KeyMap = serde_json::from_str(&raw).map_err(|e| format!("parse keymap failed: {e}"))?;
    for &act in ShortcutAction::ALL {
        km.bindings
            .entry(act)
            .or_insert_with(|| act.default_binding().to_string());
    }
    Ok(km)
}

pub fn save_keymap(km: &KeyMap) -> Result<PathBuf, String> {
    let path = keymap_path().ok_or_else(|| "Could not determine config directory".to_string())?;
    save_keymap_to(km, &path)?;
    Ok(path)
}

pub fn save_keymap_to(km: &KeyMap, path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("mkdir keymap dir failed: {e}"))?;
    }
    let json = serde_json::to_string_pretty(km).map_err(|e| format!("serialize keymap failed: {e}"))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| format!("write keymap tmp failed: {e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("rename keymap failed: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keymap_roundtrips_and_matches_modifiers() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("keymap.json");
        let mut km = KeyMap::default();
        km.set_binding(ShortcutAction::Save, "Ctrl+Shift+S".into());
        save_keymap_to(&km, &path).unwrap();

        let loaded = load_keymap_from(&path).unwrap();
        assert_eq!(loaded.binding(ShortcutAction::Save), "Ctrl+Shift+S");
        assert!(loaded.matches(
            ShortcutAction::Save,
            &Key::Character("s".into()),
            Modifiers::CTRL | Modifiers::SHIFT
        ));
        assert!(!loaded.matches(
            ShortcutAction::Save,
            &Key::Character("s".into()),
            Modifiers::CTRL
        ));
        assert!(loaded.matches(
            ShortcutAction::PlayPause,
            &Key::Named(iced::keyboard::key::Named::Space),
            Modifiers::empty()
        ));
    }
}
