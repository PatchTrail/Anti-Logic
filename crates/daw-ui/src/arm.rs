//! Which track gets played and recorded: the one with its record dot on, or else the selected one.

use crate::*;

impl TaktApp {
    pub(crate) fn is_track_armed(&self, tid: TrackId) -> bool {
        self.armed_tracks.contains(&tid)
    }

    fn armed_or_selected(&self, plays_notes: bool) -> Option<TrackId> {
        let of_kind = |tid: &TrackId| {
            self.project.tracks.iter().any(|t| t.id == *tid && t.instrument.is_some() == plays_notes)
        };
        self.armed_tracks.iter().copied().find(of_kind).or(self.selected_track.filter(of_kind))
    }

    /// The track that MIDI devices, typing keys and the on-screen piano play.
    pub(crate) fn midi_target(&self) -> Option<TrackId> {
        self.armed_or_selected(true)
    }

    /// The audio track the microphone records onto.
    pub(crate) fn mic_target(&self) -> Option<TrackId> {
        self.armed_or_selected(false)
    }

    /// One track of each kind can be armed, so you can sing and play at the same time.
    pub(crate) fn set_track_armed(&mut self, tid: TrackId, on: bool) {
        let Some(track) = self.project.tracks.iter().find(|t| t.id == tid) else {
            return;
        };
        let (name, is_audio) = (track.name.clone(), track.instrument.is_none());
        if on && track.locked {
            self.notice = "Track is locked — unlock it to record on it".into();
            return;
        }
        if on == self.is_track_armed(tid) {
            return;
        }
        if on {
            let same_kind = |id: TrackId| {
                self.project.tracks.iter().any(|t| t.id == id && t.instrument.is_none() == is_audio)
            };
            self.armed_tracks.retain(|&id| !same_kind(id));
            self.armed_tracks.push(tid);
        } else {
            self.armed_tracks.retain(|&id| id != tid);
        }
        self.notice = match (on, is_audio) {
            (true, true) => format!("'{name}' is armed: the microphone records here"),
            (true, false) => format!("'{name}' is armed: your keys play and record here, whichever track is selected"),
            (false, _) => format!("'{name}' is no longer armed: the selected track is used again"),
        };
        if is_audio && on != self.mic_armed {
            let said = self.notice.clone();
            self.toggle_mic_arm();
            if on == self.mic_armed {
                self.notice = said; // otherwise the microphone did not open, which it says itself
            }
        }
        if let Some(a) = self.audio.as_ref().filter(|_| !self.mic_rec_active) {
            a.monitor_ring().set_target_track(self.mic_target());
        }
        self.invalidate_timeline();
    }

    pub(crate) fn live_note_on(&mut self, pitch: u8, velocity: u8) {
        let Some(tid) = self.midi_target() else {
            return;
        };
        if let Some(a) = &mut self.audio {
            a.send_live_midi(tid, LiveMidiMsg::NoteOn { pitch, velocity });
        }
        self.live_notes.insert(pitch, tid);
        if self.recording && self.playing {
            self.record_note_on_at(tid, pitch, velocity, self.current_tick());
        }
    }

    /// Ends the note on the track it started on, which may not be the target any more.
    pub(crate) fn live_note_off(&mut self, pitch: u8) {
        if let Some(tid) = self.live_notes.remove(&pitch)
            && let Some(a) = &mut self.audio
        {
            a.send_live_midi(tid, LiveMidiMsg::NoteOff { pitch });
        }
        if self.recording_notes.contains_key(&pitch) {
            self.record_note_off(pitch);
        }
    }

    /// Typing: shows the strip and lets the letter keys play notes, or neither.
    pub(crate) fn set_typing_keys(&mut self, on: bool) {
        self.keys_strip_open = on;
        if !on {
            for pitch in self.kb.release_all() {
                self.live_note_off(pitch);
            }
        }
    }
}
