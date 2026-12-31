//! Physical QWERTY-to-MIDI keyboard controller.
//! Uses physical `KeyCode`s, ignores OS key-repeat, remembers exact started pitch per held key
//! so octave shifts never strand notes, and clears everything on window focus loss.

use iced::keyboard::key::{Code, Physical};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAction {
    NoteOn { pitch: u8, velocity: u8 },
    NoteOff { pitch: u8 },
    OctaveChanged(i8),
    VelocityChanged(u8),
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrumKeyAction {
    TriggerPad(u8), // Pad index 0..=15
    ToggleKit,
    None,
}

pub struct TypingKeyboard {
    pub octave: i8,            // Base octave (default 4 -> C4 = MIDI 60)
    pub velocity: u8,          // 1..=127 (default 100)
    pub enabled: bool,         // Disabled when typing inside a text field
    pub numpad_dot_held: bool, // Hold modifier on Linux so Numpad '.' + 1-8 triggers Pads 9-16
    held: HashMap<Code, u8>,
}

impl Default for TypingKeyboard {
    fn default() -> Self {
        Self {
            octave: 4,
            velocity: 100,
            enabled: true,
            numpad_dot_held: false,
            held: HashMap::new(),
        }
    }
}

impl TypingKeyboard {
    /// Semitone offset from base C (`A` to `;` white keys, row above black keys).
    fn key_semitone(code: Code) -> Option<i8> {
        match code {
            Code::KeyA => Some(0),       // C
            Code::KeyW => Some(1),       // C#
            Code::KeyS => Some(2),       // D
            Code::KeyE => Some(3),       // D#
            Code::KeyD => Some(4),       // E
            Code::KeyF => Some(5),       // F
            Code::KeyT => Some(6),       // F#
            Code::KeyG => Some(7),       // G
            Code::KeyY => Some(8),       // G#
            Code::KeyH => Some(9),       // A
            Code::KeyU => Some(10),      // A#
            Code::KeyJ => Some(11),      // B
            Code::KeyK => Some(12),      // C+1
            Code::KeyO => Some(13),      // C#+1
            Code::KeyL => Some(14),      // D+1
            Code::KeyP => Some(15),      // D#+1
            Code::Semicolon => Some(16), // E+1
            _ => None,
        }
    }

    pub fn handle_press(&mut self, physical: Physical, repeat: bool) -> KeyAction {
        if !self.enabled || repeat {
            return KeyAction::None;
        }
        let Physical::Code(code) = physical else {
            return KeyAction::None;
        };
        match code {
            Code::KeyZ => {
                self.octave = (self.octave - 1).clamp(1, 7);
                return KeyAction::OctaveChanged(self.octave);
            }
            Code::KeyX => {
                self.octave = (self.octave + 1).clamp(1, 7);
                return KeyAction::OctaveChanged(self.octave);
            }
            Code::KeyC => {
                self.velocity = self.velocity.saturating_sub(12).max(16);
                return KeyAction::VelocityChanged(self.velocity);
            }
            Code::KeyV => {
                self.velocity = (self.velocity + 12).min(127);
                return KeyAction::VelocityChanged(self.velocity);
            }
            _ => {}
        }
        if self.held.contains_key(&code) {
            return KeyAction::None;
        }
        if let Some(semi) = Self::key_semitone(code) {
            let pitch = ((self.octave as i16 + 1) * 12 + semi as i16).clamp(0, 127) as u8;
            self.held.insert(code, pitch);
            return KeyAction::NoteOn {
                pitch,
                velocity: self.velocity,
            };
        }
        KeyAction::None
    }

    pub fn handle_release(&mut self, physical: Physical) -> KeyAction {
        let Physical::Code(code) = physical else {
            return KeyAction::None;
        };
        if let Some(pitch) = self.held.remove(&code) {
            return KeyAction::NoteOff { pitch };
        }
        KeyAction::None
    }

    /// Update hold-modifier state (`Numpad .`). Returns `true` if the event was consumed.
    pub fn track_drum_modifier(&mut self, physical: Physical, pressed: bool) -> bool {
        if matches!(physical, Physical::Code(Code::NumpadDecimal)) {
            self.numpad_dot_held = pressed;
            return true;
        }
        false
    }

    /// Map drum-pad shortcut keys on Drum tracks:
    /// - `1–8` / `Numpad 1–8` -> Pads `1–8` (`0..=7`)
    /// - `Shift + 1–8` or holding `Numpad .` + `1–8` / `Numpad 1–8` -> Pads `9–16` (`8..=15`)
    /// - `9` / `Numpad 9` -> toggle Acoustic <-> Electronic kit
    /// - `F1–F9` remain intentionally unmapped.
    pub fn handle_drum_press(
        &self,
        physical: Physical,
        shift_held: bool,
        repeat: bool,
    ) -> DrumKeyAction {
        if !self.enabled || repeat {
            return DrumKeyAction::None;
        }
        let Physical::Code(code) = physical else {
            return DrumKeyAction::None;
        };
        let base = match code {
            Code::Digit1 | Code::Numpad1 => 0,
            Code::Digit2 | Code::Numpad2 => 1,
            Code::Digit3 | Code::Numpad3 => 2,
            Code::Digit4 | Code::Numpad4 => 3,
            Code::Digit5 | Code::Numpad5 => 4,
            Code::Digit6 | Code::Numpad6 => 5,
            Code::Digit7 | Code::Numpad7 => 6,
            Code::Digit8 | Code::Numpad8 => 7,
            Code::Digit9 | Code::Numpad9 => return DrumKeyAction::ToggleKit,
            _ => return DrumKeyAction::None,
        };
        let idx = base + if shift_held || self.numpad_dot_held { 8 } else { 0 };
        DrumKeyAction::TriggerPad(idx)
    }

    /// Clear all held keys (and hold modifiers) and return every pitch that needs an explicit NoteOff.
    pub fn release_all(&mut self) -> Vec<u8> {
        self.numpad_dot_held = false;
        self.held.drain().map(|(_, p)| p).collect()
    }

    pub fn held_pitches(&self) -> Vec<u8> {
        let mut out: Vec<u8> = self.held.values().copied().collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    pub fn note_name(pitch: u8) -> String {
        const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
        let name = NAMES[(pitch % 12) as usize];
        let oct = (pitch as i32 / 12) - 1;
        format!("{name}{oct}")
    }

    #[cfg(test)]
    pub fn held_count(&self) -> usize {
        self.held.len()
    }
}

/// Ordered 17-semitone typing-keyboard layout (`semitone_offset`, `keycap`, `is_black`).
pub const TYPING_KEYS_LAYOUT: &[(i8, &str, bool)] = &[
    (0, "A", false),
    (1, "W", true),
    (2, "S", false),
    (3, "E", true),
    (4, "D", false),
    (5, "F", false),
    (6, "T", true),
    (7, "G", false),
    (8, "Y", true),
    (9, "H", false),
    (10, "U", true),
    (11, "J", false),
    (12, "K", false),
    (13, "O", true),
    (14, "L", false),
    (15, "P", true),
    (16, ";", false),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn octave_shift_does_not_strand_held_note() {
        let mut kb = TypingKeyboard::default();
        assert_eq!(
            kb.handle_press(Physical::Code(Code::KeyA), false),
            KeyAction::NoteOn { pitch: 60, velocity: 100 }
        );
        // Key repeat must be ignored.
        assert_eq!(kb.handle_press(Physical::Code(Code::KeyA), true), KeyAction::None);
        // Shift octave up while holding A.
        assert_eq!(kb.handle_press(Physical::Code(Code::KeyX), false), KeyAction::OctaveChanged(5));
        // Releasing A must release MIDI 60, NOT 72!
        assert_eq!(kb.handle_release(Physical::Code(Code::KeyA)), KeyAction::NoteOff { pitch: 60 });
        assert_eq!(kb.held_count(), 0);
    }

    #[test]
    fn focus_loss_clears_all_held_keys() {
        let mut kb = TypingKeyboard::default();
        kb.handle_press(Physical::Code(Code::KeyA), false);
        kb.handle_press(Physical::Code(Code::KeyD), false);
        assert!(kb.track_drum_modifier(Physical::Code(Code::NumpadDecimal), true));
        let mut released = kb.release_all();
        released.sort();
        assert_eq!(released, vec![60, 64]);
        assert_eq!(kb.held_count(), 0);
        assert!(!kb.numpad_dot_held);
    }

    #[test]
    fn drum_mapping_supports_shift_and_numpad_dot_and_unmaps_f_keys() {
        let mut kb = TypingKeyboard::default();
        assert_eq!(kb.handle_drum_press(Physical::Code(Code::Digit1), false, false), DrumKeyAction::TriggerPad(0));
        assert_eq!(kb.handle_drum_press(Physical::Code(Code::Numpad8), false, false), DrumKeyAction::TriggerPad(7));
        assert_eq!(kb.handle_drum_press(Physical::Code(Code::Digit1), true, false), DrumKeyAction::TriggerPad(8));
        assert_eq!(kb.handle_drum_press(Physical::Code(Code::Digit8), true, false), DrumKeyAction::TriggerPad(15));
        assert_eq!(kb.handle_drum_press(Physical::Code(Code::Digit9), false, false), DrumKeyAction::ToggleKit);
        assert_eq!(kb.handle_drum_press(Physical::Code(Code::Numpad9), false, false), DrumKeyAction::ToggleKit);
        // Repeat ignored
        assert_eq!(kb.handle_drum_press(Physical::Code(Code::Digit1), false, true), DrumKeyAction::None);
        // Hold Numpad '.' -> bank 9-16 even without Shift (avoids Linux Shift+NumLock quirks)
        assert!(kb.track_drum_modifier(Physical::Code(Code::NumpadDecimal), true));
        assert_eq!(kb.handle_drum_press(Physical::Code(Code::Numpad1), false, false), DrumKeyAction::TriggerPad(8));
        assert_eq!(kb.handle_drum_press(Physical::Code(Code::Numpad8), false, false), DrumKeyAction::TriggerPad(15));
        assert!(kb.track_drum_modifier(Physical::Code(Code::NumpadDecimal), false));
        assert_eq!(kb.handle_drum_press(Physical::Code(Code::Numpad1), false, false), DrumKeyAction::TriggerPad(0));
        // F1-F9 stay strictly unmapped
        for fkey in [
            Code::F1, Code::F2, Code::F3, Code::F4, Code::F5,
            Code::F6, Code::F7, Code::F8, Code::F9,
        ] {
            assert_eq!(kb.handle_drum_press(Physical::Code(fkey), false, false), DrumKeyAction::None);
            assert_eq!(kb.handle_drum_press(Physical::Code(fkey), true, false), DrumKeyAction::None);
        }
    }
}
