//! Live notes from MIDI devices on their direct way into the audio thread: fixed size, lock-free,
//! no allocation. One side writes at a time and the engine reads.

use crate::messages::LiveMidiMsg;
use daw_core::TrackId;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

const CAPACITY: usize = 512;
const NO_TRACK: u64 = u64::MAX;

pub struct MidiInbox {
    slots: Box<[AtomicU64]>,
    write: AtomicUsize,
    read: AtomicUsize,
    /// A message was lost: everything is released, so that no note can hang.
    lost: AtomicBool,
    track: AtomicU64,
}

impl Default for MidiInbox {
    fn default() -> Self {
        Self {
            slots: (0..CAPACITY).map(|_| AtomicU64::new(0)).collect(),
            write: AtomicUsize::new(0),
            read: AtomicUsize::new(0),
            lost: AtomicBool::new(false),
            track: AtomicU64::new(NO_TRACK),
        }
    }
}

fn pack(msg: LiveMidiMsg) -> u64 {
    let (kind, a, b) = match msg {
        LiveMidiMsg::NoteOn { pitch, velocity } => (0, pitch, u16::from(velocity)),
        LiveMidiMsg::NoteOff { pitch } => (1, pitch, 0),
        LiveMidiMsg::PitchBend { value } => (2, 0, value as u16),
        LiveMidiMsg::ControlChange { cc, value } => (3, cc, u16::from(value)),
    };
    kind << 32 | u64::from(a) << 16 | u64::from(b)
}

fn unpack(v: u64) -> LiveMidiMsg {
    let (a, b) = ((v >> 16) as u8, v as u16);
    match v >> 32 {
        0 => LiveMidiMsg::NoteOn { pitch: a, velocity: b as u8 },
        1 => LiveMidiMsg::NoteOff { pitch: a },
        2 => LiveMidiMsg::PitchBend { value: b as i16 },
        _ => LiveMidiMsg::ControlChange { cc: a, value: b as u8 },
    }
}

impl MidiInbox {
    /// The track that devices play.
    pub fn set_track(&self, track: Option<TrackId>) {
        self.track.store(track.map_or(NO_TRACK, |t| t.0), Ordering::Relaxed);
    }

    pub fn track(&self) -> Option<TrackId> {
        let raw = self.track.load(Ordering::Relaxed);
        (raw != NO_TRACK).then_some(TrackId(raw))
    }

    /// Callers must take turns: only one thread may write at a time.
    pub fn push(&self, msg: LiveMidiMsg) {
        let w = self.write.load(Ordering::Relaxed);
        if w.wrapping_sub(self.read.load(Ordering::Acquire)) >= CAPACITY {
            self.lost.store(true, Ordering::Release);
            return;
        }
        self.slots[w % CAPACITY].store(pack(msg), Ordering::Relaxed);
        self.write.store(w.wrapping_add(1), Ordering::Release);
    }

    pub(crate) fn pop(&self) -> Option<LiveMidiMsg> {
        let r = self.read.load(Ordering::Relaxed);
        if r == self.write.load(Ordering::Acquire) {
            return None;
        }
        let msg = unpack(self.slots[r % CAPACITY].load(Ordering::Relaxed));
        self.read.store(r.wrapping_add(1), Ordering::Release);
        Some(msg)
    }

    pub(crate) fn take_lost(&self) -> bool {
        self.lost.swap(false, Ordering::AcqRel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_arrive_in_order_and_a_full_inbox_is_noticed() {
        let inbox = MidiInbox::default();
        let sent = [
            LiveMidiMsg::NoteOn { pitch: 127, velocity: 1 },
            LiveMidiMsg::PitchBend { value: -8192 },
            LiveMidiMsg::ControlChange { cc: 64, value: 127 },
            LiveMidiMsg::NoteOff { pitch: 127 },
        ];
        for round in 0..300 {
            sent.iter().for_each(|m| inbox.push(*m));
            for m in sent {
                assert_eq!(format!("{:?}", inbox.pop()), format!("{:?}", Some(m)), "round {round}");
            }
        }
        assert!(inbox.pop().is_none() && !inbox.take_lost());
        (0..=CAPACITY).for_each(|_| inbox.push(sent[0]));
        assert!(inbox.take_lost());
    }
}
