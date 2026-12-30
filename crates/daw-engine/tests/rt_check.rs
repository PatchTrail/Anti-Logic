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
