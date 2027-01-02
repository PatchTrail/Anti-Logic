//! Undo/redo history with drag coalescing so an entire drag counts as one undo step.

use crate::model::{DeviceKind, Project};

const MAX_UNDO_DEPTH: usize = 200;

#[derive(Debug, Clone)]
pub struct UndoEntry {
    pub label: String,
    pub before: Project,
    pub after: Project,
}

#[derive(Debug, Default)]
pub struct UndoStack {
    undo: Vec<UndoEntry>,
    redo: Vec<UndoEntry>,
    active_group: Option<(String, Project)>,
}

impl UndoStack {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.undo.last().map(|e| e.label.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|e| e.label.as_str())
    }

    /// Record a completed single edit. Clears the redo stack.
    pub fn push(&mut self, label: impl Into<String>, before: Project, after: Project) {
        // A gesture that never got its release event must not swallow this unrelated edit:
        // close it as its own step, ending where this edit begins.
        if let Some((open_label, open_before)) = self.active_group.take() {
            self.push_entry(open_label, open_before, before.clone());
        }
        self.push_entry(label.into(), before, after);
    }

    fn push_entry(&mut self, label: String, before: Project, after: Project) {
        self.redo.clear();
        self.undo.push(UndoEntry { label, before, after });
        if self.undo.len() > MAX_UNDO_DEPTH {
            self.undo.remove(0);
        }
    }

    /// Start a coalesced gesture (e.g. pointer drag on a slider or note).
    pub fn begin_group(&mut self, label: impl Into<String>, current: &Project) {
        if self.active_group.is_none() {
            self.active_group = Some((label.into(), current.clone()));
        }
    }

    /// Finish a coalesced gesture and push it as a single undo entry.
    pub fn commit_group(&mut self, after: &Project) {
        // A click that moved nothing is not an edit.
        if let Some((label, before)) = self.active_group.take()
            && before != *after
        {
            self.push(label, before, after.clone());
        }
    }

    /// Cancel an in-progress gesture without pushing an undo step.
    pub fn cancel_group(&mut self) -> Option<Project> {
        self.active_group.take().map(|(_, before)| before)
    }

    pub fn undo(&mut self, current: &mut Project) -> Option<String> {
        self.commit_group(current); // an unfinished gesture is the most recent edit
        let entry = self.undo.pop()?;
        let mut restored = entry.before.clone();
        keep_live_plugin_state(&mut restored, current, &entry.after);
        *current = restored;
        let label = entry.label.clone();
        self.redo.push(entry);
        Some(label)
    }

    pub fn redo(&mut self, current: &mut Project) -> Option<String> {
        self.commit_group(current);
        let entry = self.redo.pop()?;
        let mut restored = entry.after.clone();
        keep_live_plugin_state(&mut restored, current, &entry.before);
        *current = restored;
        let label = entry.label.clone();
        self.undo.push(entry);
        Some(label)
    }

    /// Forget the newest entry if it is `label` (its edit was rolled back by the caller).
    pub fn discard_last(&mut self, label: &str) {
        if self.undo_label() == Some(label) {
            self.undo.pop();
        }
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.active_group = None;
    }
}

/// Plugin settings change outside the undo history (in the plugin's own window, captured on save).
/// Unless the entry itself loaded other settings, keep the current ones instead of the older copy
/// stored with the entry, and only move the knobs that the entry moved. `other` is the far side of
/// the entry being undone/redone.
fn keep_live_plugin_state(target: &mut Project, current: &Project, other: &Project) {
    fn plugin(p: &Project, id: crate::ids::DeviceId) -> Option<(&String, &Vec<u8>, &Vec<(u32, f64)>)> {
        p.devices().find(|d| d.id == id).and_then(|d| match &d.kind {
            DeviceKind::Clap { plugin_id, state, param_values, .. } => Some((plugin_id, state, param_values)),
            _ => None,
        })
    }
    for dev in target.devices_mut() {
        let id = dev.id;
        if let DeviceKind::Clap { plugin_id, state, param_values, .. } = &mut dev.kind
            && let Some((other_id, other_state, other_params)) = plugin(other, id)
            && (other_id, other_state) == (&*plugin_id, &*state)
            && let Some((cur_id, cur_state, cur_params)) = plugin(current, id)
            && cur_id == plugin_id
        {
            state.clone_from(cur_state);
            let entry_params = std::mem::replace(param_values, cur_params.clone());
            for moved in entry_params.into_iter().filter(|p| !other_params.contains(p)) {
                match param_values.iter_mut().find(|p| p.0 == moved.0) {
                    Some(p) => p.1 = moved.1,
                    None => param_values.push(moved),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_of_unrelated_edit_keeps_plugin_settings() {
        fn state(p: &mut Project) -> &mut Vec<u8> {
            match &mut p.tracks[0].instrument.as_mut().unwrap().kind {
                DeviceKind::Clap { state, .. } => state,
                _ => unreachable!(),
            }
        }
        let mut proj = Project::new_starter();
        proj.tracks[0].instrument = Some(crate::model::Device {
            id: crate::ids::DeviceId(9_001),
            bypassed: false,
            kind: DeviceKind::Clap {
                plugin_id: "x".into(),
                format: Default::default(),
                plugin_name: "X".into(),
                state: vec![1],
                param_values: Vec::new(),
            },
        });
        let mut stack = UndoStack::new();
        let before = proj.clone();
        proj.tracks[0].strip.muted = true;
        stack.push("Mute", before, proj.clone());
        *state(&mut proj) = vec![2]; // tweaked in the plugin window, captured by Save
        stack.undo(&mut proj);
        assert!(!proj.tracks[0].strip.muted);
        assert_eq!(*state(&mut proj), vec![2]);
        stack.redo(&mut proj);
        assert_eq!(*state(&mut proj), vec![2]);
        // An edit that changes the plugin itself is still undone.
        let before = proj.clone();
        *state(&mut proj) = vec![3];
        stack.push("Load patch", before, proj.clone());
        stack.undo(&mut proj);
        assert_eq!(*state(&mut proj), vec![2]);
        // Undoing a knob moves only that knob, whatever was changed and saved in between.
        fn knobs(p: &mut Project) -> &mut Vec<(u32, f64)> {
            match &mut p.tracks[0].instrument.as_mut().unwrap().kind {
                DeviceKind::Clap { param_values, .. } => param_values,
                _ => unreachable!(),
            }
        }
        *knobs(&mut proj) = vec![(7, 0.2)];
        let before = proj.clone();
        *knobs(&mut proj) = vec![(7, 0.8)];
        stack.push("Knob", before, proj.clone());
        *state(&mut proj) = vec![4];
        *knobs(&mut proj) = vec![(9, 0.5)];
        stack.undo(&mut proj);
        assert_eq!((state(&mut proj).clone(), knobs(&mut proj).clone()), (vec![4], vec![(9, 0.5), (7, 0.2)]));
        stack.redo(&mut proj);
        assert_eq!((state(&mut proj).clone(), knobs(&mut proj).clone()), (vec![4], vec![(9, 0.5), (7, 0.8)]));
    }

    #[test]
    fn unfinished_gesture_never_swallows_other_edits() {
        let mut stack = UndoStack::new();
        let mut proj = Project::new_starter();
        stack.begin_group("Gain", &proj);
        proj.tracks[0].strip.gain_db = -6.0; // released without commit_group
        let before = proj.clone();
        proj.tracks[0].strip.pan = 0.5;
        stack.push("Pan", before, proj.clone());
        assert_eq!(stack.undo(&mut proj).as_deref(), Some("Pan"));
        assert_eq!((proj.tracks[0].strip.gain_db, proj.tracks[0].strip.pan), (-6.0, 0.0));
        assert_eq!(stack.undo(&mut proj).as_deref(), Some("Gain"));
        assert_eq!(proj.tracks[0].strip.gain_db, 0.0);
        // Undo in the middle of a gesture reverts that gesture, not an older edit.
        stack.clear();
        stack.begin_group("Gain", &proj);
        proj.tracks[0].strip.gain_db = -3.0;
        assert_eq!(stack.undo(&mut proj).as_deref(), Some("Gain"));
        assert_eq!(proj.tracks[0].strip.gain_db, 0.0);
    }

    #[test]
    fn drag_coalescing_counts_as_one_undo_step() {
        let mut stack = UndoStack::new();
        let mut proj = Project::new_starter();

        stack.begin_group("Drag Gain", &proj);
        proj.tracks[0].strip.gain_db = -2.0;
        proj.tracks[0].strip.gain_db = -5.0;
        proj.tracks[0].strip.gain_db = -9.0;
        stack.commit_group(&proj);

        assert!(stack.can_undo());
        assert_eq!(stack.undo_label(), Some("Drag Gain"));
        stack.undo(&mut proj);
        assert_eq!(proj.tracks[0].strip.gain_db, 0.0);
        assert!(!stack.can_undo());
        stack.redo(&mut proj);
        assert_eq!(proj.tracks[0].strip.gain_db, -9.0);
    }
}
