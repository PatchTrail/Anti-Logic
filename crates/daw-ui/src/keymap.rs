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
    LoopClip,
    QuantizeClip,
    DuplicateTrack,
    ToggleLock,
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
        Self::LoopClip,
        Self::QuantizeClip,
        Self::DuplicateTrack,
        Self::ToggleLock,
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
            Self::LoopClip => "Loop Selected Clip",
            Self::QuantizeClip => "Quantize Active Clip",
            Self::DuplicateTrack => "Duplicate Track",
            Self::ToggleLock => "Lock / Unlock Track",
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
            Self::LoopClip => "Ctrl+L",
            Self::QuantizeClip => "Q",
            Self::DuplicateTrack => "Ctrl+D",
            Self::ToggleLock => "Alt+L",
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

    pub fn find_conflict(&self, action: ShortcutAction, spec: &str) -> Option<ShortcutAction> {
        let norm = spec.trim().to_ascii_lowercase();
        if norm.is_empty() {
            return None;
        }
        ShortcutAction::ALL.iter().copied().find(|&other| {
            other != action && self.binding(other).trim().to_ascii_lowercase() == norm
        })
    }

    /// Check whether an Iced `(Key, Modifiers)` event matches the configured binding for `action`.
    pub fn matches(&self, action: ShortcutAction, key: &Key, mods: Modifiers) -> bool {
        matches_binding_str(self.binding(action), key, mods)
    }
}

/// Format an Iced key-press event into a persisted shortcut string (e.g. `"Ctrl+Shift+L"`).
/// Returns `None` for bare modifier presses so capture waits for the actual key.
pub fn format_key_combo(key: &Key, mods: Modifiers) -> Option<String> {
    use iced::keyboard::key::Named;
    let tok = match key {
        Key::Named(Named::Control | Named::Shift | Named::Alt | Named::Super) => return None,
        Key::Named(Named::Space) => "Space".to_string(),
        Key::Named(Named::Delete) => "Delete".to_string(),
        Key::Named(Named::Backspace) => "Backspace".to_string(),
        Key::Named(Named::Enter) => "Enter".to_string(),
        Key::Named(Named::Tab) => "Tab".to_string(),
        Key::Named(Named::F1) => "F1".to_string(),
        Key::Named(Named::F2) => "F2".to_string(),
        Key::Named(Named::F3) => "F3".to_string(),
        Key::Named(Named::F4) => "F4".to_string(),
        Key::Named(Named::F5) => "F5".to_string(),
        Key::Named(Named::F6) => "F6".to_string(),
        Key::Named(Named::F7) => "F7".to_string(),
        Key::Named(Named::F8) => "F8".to_string(),
        Key::Named(Named::F9) => "F9".to_string(),
        Key::Named(Named::F10) => "F10".to_string(),
        Key::Named(Named::F11) => "F11".to_string(),
        Key::Named(Named::F12) => "F12".to_string(),
        Key::Character(c) => {
            let trimmed = c.trim();
            if trimmed.is_empty() {
                return None;
            }
            if trimmed == "+" {
                "Plus".to_string() // '+' is the separator in saved bindings
            } else {
                trimmed.to_ascii_uppercase()
            }
        }
        _ => return None,
    };
    let mut parts = Vec::new();
    if mods.control() {
        parts.push("Ctrl");
    }
    if mods.shift() {
        parts.push("Shift");
    }
    if mods.alt() {
        parts.push("Alt");
    }
    if mods.logo() {
        parts.push("Super");
    }
    parts.push(&tok);
    Some(parts.join("+"))
}

/// Returns a human-readable warning if `spec` is a bare key that shadows Musical Typing,
/// drum pad/bank triggers, or live track mute pads.
pub fn reserved_typing_conflict(spec: &str) -> Option<&'static str> {
    let mut has_mod = false;
    let mut key_tok = "";
    for part in spec.split('+') {
        let p = part.trim();
        match p.to_ascii_lowercase().as_str() {
            "ctrl" | "control" | "shift" | "alt" | "super" | "meta" | "logo" | "cmd" => {
                has_mod = true;
            }
            "" => {}
            _ => key_tok = p,
        }
    }
    if has_mod {
        return None;
    }
    match key_tok.to_ascii_uppercase().as_str() {
        "A" | "S" | "D" | "F" | "G" | "H" | "J" | "K" | "L" | ";" | "W" | "E" | "T" | "Y"
        | "U" | "O" | "P" => Some("Musical Typing note key"),
        "Z" | "X" | "C" | "V" => Some("Musical Typing octave/velocity key"),
        "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" => Some("Drum pad trigger (1–8)"),
        "9" => Some("Drum Bank A/B flip (9)"),
        "F1" | "F2" | "F3" | "F4" | "F5" | "F6" | "F7" | "F8" | "F9" => {
            Some("Track mute pad (F1–F9)")
        }
        _ => None,
    }
}

fn matches_binding_str(spec: &str, key: &Key, mods: Modifiers) -> bool {
    use iced::keyboard::key::Named;
    let mut need_ctrl = false;
    let mut need_shift = false;
    let mut need_alt = false;
    let mut need_logo = false;
    let mut key_tok = "";
    for part in spec.split('+') {
        let p = part.trim();
        match p.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => need_ctrl = true,
            "shift" => need_shift = true,
            "alt" => need_alt = true,
            "super" | "meta" | "logo" | "cmd" => need_logo = true,
            "" => {}
            _ => key_tok = p,
        }
    }
    if mods.control() != need_ctrl
        || mods.shift() != need_shift
        || mods.alt() != need_alt
        || mods.logo() != need_logo
    {
        return false;
    }
    match (key_tok.to_ascii_lowercase().as_str(), key) {
        ("space", Key::Named(Named::Space)) => true,
        ("delete" | "del", Key::Named(Named::Delete)) => true,
        ("backspace", Key::Named(Named::Backspace)) => true,
        ("enter" | "return", Key::Named(Named::Enter)) => true,
        ("tab", Key::Named(Named::Tab)) => true,
        ("f1", Key::Named(Named::F1)) => true,
        ("f2", Key::Named(Named::F2)) => true,
        ("f3", Key::Named(Named::F3)) => true,
        ("f4", Key::Named(Named::F4)) => true,
        ("f5", Key::Named(Named::F5)) => true,
        ("f6", Key::Named(Named::F6)) => true,
        ("f7", Key::Named(Named::F7)) => true,
        ("f8", Key::Named(Named::F8)) => true,
        ("f9", Key::Named(Named::F9)) => true,
        ("f10", Key::Named(Named::F10)) => true,
        ("f11", Key::Named(Named::F11)) => true,
        ("f12", Key::Named(Named::F12)) => true,
        ("plus", Key::Character(c)) => c == "+",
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
    #[derive(Deserialize)]
    struct Saved {
        bindings: BTreeMap<String, String>,
    }
    let saved: Saved = serde_json::from_str(&raw).map_err(|e| format!("parse keymap failed: {e}"))?;
    // Skip actions this version does not know instead of dropping every custom shortcut.
    let mut km = KeyMap {
        bindings: saved
            .bindings
            .into_iter()
            .filter_map(|(k, v)| Some((serde_json::from_value(serde_json::Value::String(k)).ok()?, v)))
            .collect(),
    };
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
    let json = serde_json::to_string_pretty(km).map_err(|e| format!("serialize keymap failed: {e}"))?;
    crate::project_io::write_file_atomic(path, json.as_bytes())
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
        assert_eq!(
            format_key_combo(&Key::Character("l".into()), Modifiers::CTRL),
            Some("Ctrl+L".into())
        );
        assert_eq!(
            format_key_combo(&Key::Named(iced::keyboard::key::Named::Shift), Modifiers::SHIFT),
            None
        );
        assert_eq!(
            loaded.find_conflict(ShortcutAction::LoopClip, "ctrl+shift+s"),
            Some(ShortcutAction::Save)
        );
        assert_eq!(
            format_key_combo(&Key::Character("l".into()), Modifiers::LOGO),
            Some("Super+L".into())
        );
        assert!(reserved_typing_conflict("A").is_some());
        assert!(reserved_typing_conflict("Ctrl+L").is_none());
    }
}
