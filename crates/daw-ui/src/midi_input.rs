//! MIDI keyboards and controllers. Every connected device plays the selected track; devices can
//! come and go at any time. Notes take the direct way to the audio thread, and a copy with its exact
//! time goes to the window for recording.

use crate::*;
use daw_engine::MidiInbox;
use midir::{Ignore, MidiInput, MidiInputConnection};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

const SCAN_EVERY: Duration = Duration::from_secs(2);
const CLIENT: &str = "Anti-Logic";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoteEvent {
    On { pitch: u8, velocity: u8 },
    Off { pitch: u8 },
    Wheel { value: i16 },
}

/// Turns device messages into notes. The sustain pedal is handled here, so that it works with every
/// instrument: notes simply end when the pedal goes up.
struct Player {
    inbox: Option<Arc<MidiInbox>>,
    events: Sender<(Instant, NoteEvent)>,
    down: [bool; 128],
    sustained: [bool; 128],
    pedal: bool,
}

impl Player {
    fn send(&self, msg: LiveMidiMsg) {
        if let Some(inbox) = &self.inbox {
            inbox.push(msg);
        }
    }

    fn end(&self, pitch: u8) {
        self.send(LiveMidiMsg::NoteOff { pitch });
        let _ = self.events.send((Instant::now(), NoteEvent::Off { pitch }));
    }

    fn receive(&mut self, bytes: &[u8]) {
        let &[status, a, ref rest @ ..] = bytes else {
            return;
        };
        let (a, b) = (a & 127, rest.first().copied().unwrap_or(0) & 127);
        let i = usize::from(a);
        match status & 0xF0 {
            0x90 if b > 0 => {
                if self.down[i] || self.sustained[i] {
                    self.end(a);
                }
                (self.down[i], self.sustained[i]) = (true, false);
                self.send(LiveMidiMsg::NoteOn { pitch: a, velocity: b });
                let _ = self.events.send((Instant::now(), NoteEvent::On { pitch: a, velocity: b }));
            }
            0x80 | 0x90 if self.down[i] => {
                self.down[i] = false;
                if self.pedal {
                    self.sustained[i] = true;
                } else {
                    self.end(a);
                }
            }
            0xB0 if a == 64 => {
                self.pedal = b >= 64;
                if !self.pedal {
                    for pitch in 0..128u8 {
                        if std::mem::take(&mut self.sustained[usize::from(pitch)]) {
                            self.end(pitch);
                        }
                    }
                }
            }
            // "All sound off" and "all notes off"
            0xB0 if a == 120 || a == 123 => self.release_all(),
            0xB0 => self.send(LiveMidiMsg::ControlChange { cc: a, value: b }),
            0xE0 => {
                let value = (i16::from(b) << 7 | i16::from(a)) - 8192;
                self.send(LiveMidiMsg::PitchBend { value });
                let _ = self.events.send((Instant::now(), NoteEvent::Wheel { value }));
            }
            _ => {}
        }
    }

    fn release_all(&mut self) {
        self.pedal = false;
        for pitch in 0..128u8 {
            let i = usize::from(pitch);
            if std::mem::take(&mut self.down[i]) | std::mem::take(&mut self.sustained[i]) {
                self.end(pitch);
            }
        }
    }
}

/// ALSA adds numbers that mean nothing to a person: "KeyLab mkII:KeyLab mkII MIDI 20:0".
fn friendly_name(port: &str) -> String {
    let name = match port.rsplit_once(' ') {
        Some((name, nums)) if nums.contains(':') && nums.chars().all(|c| c.is_ascii_digit() || c == ':') => name,
        _ => port,
    };
    name.split_once(':').map_or(name, |(client, _)| client).trim().to_string()
}

pub(crate) struct MidiInputs {
    player: Arc<Mutex<Player>>,
    events: Receiver<(Instant, NoteEvent)>,
    devices: Arc<Mutex<Vec<String>>>,
    shown: Vec<String>,
    stop: Arc<AtomicBool>,
}

impl Drop for MidiInputs {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Ok(mut p) = self.player.lock() {
            p.release_all();
            p.inbox = None;
        }
    }
}

impl MidiInputs {
    pub(crate) fn start() -> Self {
        let (tx, events) = channel();
        let player = Player { inbox: None, events: tx, down: [false; 128], sustained: [false; 128], pedal: false };
        let me = Self {
            player: Arc::new(Mutex::new(player)),
            events,
            devices: Arc::default(),
            shown: Vec::new(),
            stop: Arc::default(),
        };
        let (player, devices, stop) = (me.player.clone(), me.devices.clone(), me.stop.clone());
        let _ = std::thread::Builder::new()
            .name("anti-logic-midi".into())
            .spawn(move || watch_devices(&player, &devices, &stop));
        me
    }

    pub(crate) fn devices(&self) -> &[String] {
        &self.shown
    }
}

fn open(player: &Arc<Mutex<Player>>) -> Option<(MidiInput, impl FnMut(u64, &[u8], &mut ()) + Send + 'static)> {
    let mut input = MidiInput::new(CLIENT).ok()?;
    input.ignore(Ignore::All); // clock, system messages and active sensing
    let player = player.clone();
    Some((input, move |_: u64, bytes: &[u8], (): &mut ()| {
        if let Ok(mut p) = player.lock() {
            p.receive(bytes);
        }
    }))
}

fn watch_devices(player: &Arc<Mutex<Player>>, devices: &Mutex<Vec<String>>, stop: &AtomicBool) {
    let Ok(scan) = MidiInput::new(CLIENT) else {
        return;
    };
    // Lets other programs play Anti-Logic.
    #[cfg(unix)]
    let _virtual = {
        use midir::os::unix::VirtualInput;
        open(player).and_then(|(input, play)| input.create_virtual("Input", play, ()).ok())
    };
    let mut open_ports: Vec<(String, String, MidiInputConnection<()>)> = Vec::new();
    while !stop.load(Ordering::Relaxed) {
        let ports: Vec<_> = scan
            .ports()
            .into_iter()
            .filter_map(|p| scan.port_name(&p).ok().map(|name| (p.id(), name, p)))
            .filter(|(_, name, _)| !name.starts_with("Midi Through") && !name.starts_with(CLIENT))
            .collect();
        let before = open_ports.len();
        open_ports.retain(|(id, ..)| ports.iter().any(|(p, ..)| p == id));
        let mut changed = open_ports.len() != before;
        if changed && let Ok(mut p) = player.lock() {
            p.release_all(); // the device can no longer send the end of its notes
        }
        for (id, name, port) in ports {
            if open_ports.iter().any(|(o, ..)| *o == id) {
                continue;
            }
            // Another program may be using it: tried again on the next round.
            if let Some((input, play)) = open(player)
                && let Ok(c) = input.connect(&port, "Input", play, ())
            {
                open_ports.push((id, friendly_name(&name), c));
                changed = true;
            }
        }
        if changed && let Ok(mut d) = devices.lock() {
            *d = open_ports.iter().map(|(_, name, _)| name.clone()).collect();
            d.dedup();
        }
        let waited = Instant::now();
        while waited.elapsed() < SCAN_EVERY && !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

impl TaktApp {
    pub(crate) fn set_midi_input(&mut self, on: bool) {
        self.app_config.midi_input = on;
        let _ = config::save_config(&self.app_config);
        self.midi_inputs = on.then(MidiInputs::start);
    }

    /// The part of the song that is being heard now.
    pub(crate) fn heard_tick(&self) -> Tick {
        self.tick_at(Instant::now())
    }

    /// Part of the song that was heard at `when`, a moment ago.
    fn tick_at(&self, when: Instant) -> Tick {
        let ago = (when.elapsed().as_secs_f64() * f64::from(self.sample_rate)) as u64 + self.song_latency;
        let mut at = self.playhead_samples.saturating_sub(ago);
        if self.project.loop_enabled {
            let start = self.tempo_map.tick_to_samples(self.project.loop_start, self.sample_rate);
            let end = self.tempo_map.tick_to_samples(self.project.loop_end, self.sample_rate);
            if at < start && self.playhead_samples >= start {
                at = (at + end.saturating_sub(start)).max(start); // played just before the loop jumped back
            }
        }
        self.tempo_map.samples_to_tick(at, self.sample_rate)
    }

    /// Once per frame: aim the devices at the armed or selected track and record what was played.
    pub(crate) fn poll_midi_inputs(&mut self) {
        let target = self.midi_target();
        let Some(midi) = &mut self.midi_inputs else {
            return;
        };
        if let Some(a) = &self.audio {
            let inbox = a.midi_inbox();
            inbox.set_track(target);
            if let Ok(mut p) = midi.player.lock()
                && !p.inbox.as_ref().is_some_and(|i| Arc::ptr_eq(i, inbox))
            {
                p.inbox = Some(inbox.clone()); // the audio device was opened again
            }
        }
        let now = midi.devices.lock().map(|d| d.clone()).unwrap_or_default();
        if now != midi.shown {
            if let Some(new) = now.iter().find(|n| !midi.shown.contains(n)) {
                self.notice = format!("MIDI device connected: {new}. It plays the selected track.");
            } else if let Some(gone) = midi.shown.iter().find(|n| !now.contains(n)) {
                self.notice = format!("MIDI device disconnected: {gone}");
            }
            midi.shown = now;
        }
        let events: Vec<_> = midi.events.try_iter().collect();
        for (when, event) in events {
            match event {
                NoteEvent::On { pitch, velocity } => {
                    self.last_note_label = format!("{} v{velocity}", TypingKeyboard::note_name(pitch));
                    if let Some(tid) = target.filter(|_| self.recording && self.playing) {
                        self.record_note_on_at(tid, pitch, velocity, self.tick_at(when));
                    }
                }
                NoteEvent::Off { pitch } => {
                    if self.recording_notes.contains_key(&pitch) {
                        self.record_note_off_at(pitch, self.tick_at(when));
                    }
                }
                NoteEvent::Wheel { value } => {
                    if target.is_some() && self.recording && self.playing {
                        self.recording_wheel.push((self.tick_at(when), value));
                        self.wheel_held = value != 0;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pedal_holds_notes_and_silent_note_on_ends_them() {
        let (tx, rx) = channel();
        let mut p = Player { inbox: None, events: tx, down: [false; 128], sustained: [false; 128], pedal: false };
        let mut play = |bytes: &[u8]| {
            p.receive(bytes);
            rx.try_iter().map(|(_, e)| e).collect::<Vec<_>>()
        };
        assert_eq!(play(&[0x93, 60, 100]), [NoteEvent::On { pitch: 60, velocity: 100 }]);
        assert_eq!(play(&[0x93, 60, 0]), [NoteEvent::Off { pitch: 60 }]);
        play(&[0xB0, 64, 127]);
        play(&[0x90, 64, 80]);
        assert_eq!(play(&[0x80, 64, 0]), []); // held by the pedal
        assert_eq!(play(&[0x90, 64, 90]).len(), 2); // struck again: the old one ends first
        assert_eq!(play(&[0xB0, 64, 0]), []); // pedal up, but the key is still down
        assert_eq!(play(&[0x80, 64, 0]), [NoteEvent::Off { pitch: 64 }]);
        play(&[0x90, 50, 90]);
        assert_eq!(play(&[0xB0, 123, 0]), [NoteEvent::Off { pitch: 50 }]);
        assert_eq!(play(&[0xF8]), []);
        assert_eq!(play(&[0xE0, 0, 64]), [NoteEvent::Wheel { value: 0 }]);
        assert_eq!(play(&[0xE0, 127, 127]), [NoteEvent::Wheel { value: 8191 }]);
    }

    #[test]
    fn port_names_are_readable() {
        assert_eq!(friendly_name("KeyLab mkII:KeyLab mkII MIDI 20:0"), "KeyLab mkII");
        assert_eq!(friendly_name("LPK25"), "LPK25");
    }
}
