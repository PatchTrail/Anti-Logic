//! Plugins must be told the right song position, also after a tempo change.
use daw_core::{Device, DeviceId, DeviceKind, PluginFormat, Project, TempoEvent, Tick};
use daw_engine::{ArrangementSnapshot, AudioEngine, EngineCommand, ExternalAudioProcessor, LiveProcessorPayload};
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

struct Spy(Arc<Mutex<Vec<(u64, f64)>>>, f64);
impl ExternalAudioProcessor for Spy {
    fn note_on(&mut self, _p: u8, _v: u8) {}
    fn note_off(&mut self, _p: u8) {}
    fn pitch_bend(&mut self, _v: i16) {}
    fn set_param(&mut self, _id: u32, _v: f64) {}
    fn all_notes_off(&mut self) {}
    fn reset(&mut self) {}
    fn set_beat(&mut self, quarter_notes: f64) {
        self.1 = quarter_notes;
    }
    fn process(&mut self, _l: &mut [f32], _r: &mut [f32], _p: bool, pos: u64, _bpm: f64) {
        self.0.lock().unwrap().push((pos, self.1));
    }
}

#[test]
fn plugins_follow_tempo_changes() {
    let mut project = Project::new_starter();
    // 120 beats per minute for 4 beats (2 seconds), then 60.
    project.tempo_map = vec![TempoEvent::new(Tick::ZERO, 120.0), TempoEvent::new(Tick::from_beats(4), 60.0)];
    let id = DeviceId(9_999);
    project.master.effects.push(Device {
        id,
        bypassed: false,
        kind: DeviceKind::Clap {
            plugin_id: "spy".into(),
            format: PluginFormat::Clap,
            plugin_name: "Spy".into(),
            state: Vec::new(),
            param_values: Vec::new(),
        },
    });
    let snap = Arc::new(ArrangementSnapshot::compile(&project, 48_000, &HashMap::new(), &HashMap::new()));
    let (mut tx, rx) = rtrb::RingBuffer::new(8);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let payload = LiveProcessorPayload::External(Box::new(Spy(seen.clone(), -1.0)));
    tx.push(EngineCommand::InstallProcessor { device: id, payload }).ok().unwrap();
    let mut engine = AudioEngine::new(48_000, Arc::new(AtomicBool::new(false)), Some(rx), None, None);
    engine.set_snapshot_direct(snap);
    engine.set_playing(true);
    let (mut l, mut r) = ([0.0; 256], [0.0; 256]);
    for _ in 0..48_000 * 4 / 256 {
        engine.process_planar(&mut l, &mut r);
    }
    let seen = seen.lock().unwrap();
    assert!(seen.len() > 500);
    for &(pos, beat) in seen.iter() {
        let sec = pos as f64 / 48_000.0;
        let right = if sec < 2.0 { sec * 2.0 } else { 4.0 + (sec - 2.0) };
        assert!((beat - right).abs() < 1e-6, "{sec} s: {beat} instead of {right}");
    }
}
