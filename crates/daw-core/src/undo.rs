//! Undo/redo history with drag coalescing so an entire drag counts as one undo step.

use crate::model::Project;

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
        self.redo.clear();
        self.undo.push(UndoEntry {
            label: label.into(),
            before,
            after,
        });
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
        if let Some((label, before)) = self.active_group.take() {
            self.push(label, before, after.clone());
        }
    }

    /// Cancel an in-progress gesture without pushing an undo step.
    pub fn cancel_group(&mut self) -> Option<Project> {
        self.active_group.take().map(|(_, before)| before)
    }

    pub fn undo(&mut self, current: &mut Project) -> Option<String> {
        self.active_group = None;
        let entry = self.undo.pop()?;
        *current = entry.before.clone();
        let label = entry.label.clone();
        self.redo.push(entry);
        Some(label)
    }

    pub fn redo(&mut self, current: &mut Project) -> Option<String> {
        self.active_group = None;
        let entry = self.redo.pop()?;
        *current = entry.after.clone();
        let label = entry.label.clone();
        self.undo.push(entry);
        Some(label)
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.active_group = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
