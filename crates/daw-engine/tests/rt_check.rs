//! Integration test proving `AudioEngine::process_planar` performs zero heap allocations.
#![cfg(feature = "rt-check")]

use assert_no_alloc::{AllocDisabler, assert_no_alloc};
use daw_core::Project;
use daw_engine::{ArrangementSnapshot, AudioEngine};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

#[global_allocator]
static ALLOC: AllocDisabler = AllocDisabler;

#[test]
fn audio_callback_path_is_zero_alloc() {
    let project = Project::new_starter();
    let snap = Arc::new(ArrangementSnapshot::compile(
        &project,
        48_000,
        &HashMap::new(),
        &HashMap::new(),
    ));
    let mut eng = AudioEngine::new(48_000, Arc::new(AtomicBool::new(false)), None, None, None);
    eng.set_team(daw_engine::Team::new(2, true, || true));
    eng.set_snapshot_direct(snap);
    eng.set_playing(true);

    let mut l = [0.0f32; 128];
    let mut r = [0.0f32; 128];
    assert_no_alloc(|| {
        for _ in 0..1000 {
            eng.process_planar(&mut l, &mut r);
        }
    });
    assert!(l.iter().chain(r.iter()).any(|&x| x.abs() > 0.0001) || eng.playhead_samples() == 128_000);
}

#[test]
fn live_queue_install_processor_is_zero_alloc() {
    use daw_core::{EffectParams, SynthParams};
    use daw_engine::{
        BuiltinEffectDsp, DrumSampler, EngineCommand, ExternalAudioProcessor,
        LiveProcessorPayload, SubtractiveSynth,
    };
    struct DummyExt;
    impl ExternalAudioProcessor for DummyExt {
        fn note_on(&mut self, _p: u8, _v: u8) {}
        fn note_off(&mut self, _p: u8) {}
        fn pitch_bend(&mut self, _v: i16) {}
        fn set_param(&mut self, _id: u32, _v: f64) {}
        fn all_notes_off(&mut self) {}
        fn reset(&mut self) {}
        fn process(&mut self, _l: &mut [f32], _r: &mut [f32], _p: bool, _s: u64, _bpm: f64) {}
    }
    let (mut cmd_tx, cmd_rx) = rtrb::RingBuffer::new(32);
    let (retired_tx, mut retired_rx) = rtrb::RingBuffer::new(32);
    let project = Project::new_starter();
    let dev_id = project.tracks[0].instrument.as_ref().unwrap().id;
    let snap = Arc::new(ArrangementSnapshot::compile(
        &project,
        48_000,
        &HashMap::new(),
        &HashMap::new(),
    ));
    let mut eng = AudioEngine::new(
        48_000,
        Arc::new(AtomicBool::new(false)),
        Some(cmd_rx),
        None,
        Some(retired_tx),
    );
    eng.set_snapshot_direct(snap.clone());
    eng.set_playing(true);

    // Pre-build replacement processors off the RT thread (Synth, Drums, Effect, External)
    let s1 = LiveProcessorPayload::Synth(Box::new(SubtractiveSynth::new(48_000.0, SynthParams::default())));
    let d1 = LiveProcessorPayload::Drums(Box::new(DrumSampler::new(48_000.0)));
    let e1 = LiveProcessorPayload::Effect(Box::new(BuiltinEffectDsp::from_params(
        EffectParams::Delay { time_ms: 250.0, feedback: 0.3, mix: 0.3 },
        48_000.0,
    )));
    let x1 = LiveProcessorPayload::External(Box::new(DummyExt));
    let s2 = LiveProcessorPayload::Synth(Box::new(SubtractiveSynth::new(48_000.0, SynthParams::default())));

    cmd_tx.push(EngineCommand::InstallProcessor { device: dev_id, payload: s1 }).unwrap();
    cmd_tx.push(EngineCommand::InstallProcessor { device: dev_id, payload: d1 }).unwrap();
    cmd_tx.push(EngineCommand::InstallProcessor { device: dev_id, payload: e1 }).unwrap();
    cmd_tx.push(EngineCommand::InstallProcessor { device: dev_id, payload: x1 }).unwrap();
    cmd_tx.push(EngineCommand::InstallProcessor { device: dev_id, payload: s2 }).unwrap();
    cmd_tx.push(EngineCommand::SetSnapshot(snap)).unwrap();

    let mut l = [0.0f32; 256];
    let mut r = [0.0f32; 256];
    assert_no_alloc(|| {
        eng.process_planar(&mut l, &mut r);
    });

    let mut reclaimed = 0usize;
    while retired_rx.pop().is_ok() {
        reclaimed += 1;
    }
    assert!(reclaimed >= 5, "expected 5 retired DSP objects on queue, got {reclaimed}");
}

#[test]
fn vocal_tune_is_zero_alloc() {
    let mut tune = daw_engine::BuiltinEffectDsp::from_params(daw_core::EffectParams::default_vocal_tune(), 48_000.0);
    let mut l = [0.0f32; 128];
    let mut r = [0.0f32; 128];
    let mut n = 0.0f32;
    let mut loudest = 0.0f32;
    assert_no_alloc(|| {
        for _ in 0..1000 {
            for (a, b) in l.iter_mut().zip(&mut r) {
                n += 1.0;
                *a = 0.4 * (n * 0.03).sin() + 0.2 * (n * 0.06).sin();
                *b = *a;
            }
            tune.process(&mut l, &mut r, 48_000.0);
            loudest = l.iter().fold(loudest, |m, x| m.max(x.abs()));
        }
    });
    assert!(loudest > 0.2);
}
