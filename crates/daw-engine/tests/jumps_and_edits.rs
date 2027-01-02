//! Stopping, jumping, muting and editing while the song plays: no clicks, no hanging notes, and
//! everything in time when a device delays the sound.

use daw_core::*;
use daw_engine::{ArrangementSnapshot, AudioBuffer, AudioEngine};
use std::collections::HashMap;
use std::sync::{Arc, atomic::AtomicBool};

const SR: u32 = 48_000;
const FX: DeviceId = DeviceId(900);

fn compile(p: &Project, assets: &HashMap<AssetId, AudioBuffer>, latency: u32) -> Arc<ArrangementSnapshot> {
    Arc::new(ArrangementSnapshot::compile(p, SR, assets, &HashMap::from([(FX, latency)])))
}

fn engine(snap: Arc<ArrangementSnapshot>) -> AudioEngine {
    let mut e = AudioEngine::new(SR, Arc::new(AtomicBool::new(false)), None, None, None);
    e.set_snapshot_direct(snap);
    e.set_playing(true);
    e
}

fn render(e: &mut AudioEngine, n: usize) -> Vec<f32> {
    let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
    e.process_planar(&mut l, &mut r);
    l
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, v| m.max(v.abs()))
}

fn biggest_step(x: &[f32]) -> f32 {
    x.windows(2).fold(0.0, |m, w| m.max((w[1] - w[0]).abs()))
}

/// One track with one long audio clip.
fn audio_song(sound: Vec<f32>) -> (Project, HashMap<AssetId, AudioBuffer>) {
    let mut p = Project::new_starter();
    let mut t = p.tracks[0].clone();
    t.instrument = None;
    t.strip = ChannelStrip::default();
    t.automation.clear();
    let frames = sound.len() as u64;
    p.assets.push(Asset {
        id: AssetId(500),
        location: AssetLocation::Project { path: "a.wav".into() },
        kind: AssetKind::Audio { sample_rate: SR, frames },
    });
    t.clips = vec![Clip::Audio {
        id: ClipId(500), name: "A".into(), start: Tick::ZERO, asset: AssetId(500), source_offset: 0, source_length: frames,
        fade_in_ticks: Tick::ZERO, fade_out_ticks: Tick::ZERO, fade_in_curve: AutomationCurve::Linear,
        fade_out_curve: AutomationCurve::Linear, loop_enabled: false, gain_db: 0.0, automation: Vec::new(), reversed: false,
    }];
    p.tracks = vec![t];
    p.loop_enabled = false;
    p.master = ChannelStrip::default();
    (p, HashMap::from([(AssetId(500), AudioBuffer::from_mono(sound))]))
}

#[test]
fn stopping_jumping_and_muting_do_not_click() {
    // Almost a constant: any sudden change is a big step.
    let (p, assets) = audio_song((0..SR * 4).map(|i| 0.5 + 1e-7 * i as f32).collect());
    let snap = compile(&p, &assets, 0);
    let level = {
        let mut e = engine(snap.clone());
        peak(&render(&mut e, 4_096))
    };
    assert!(level > 0.2);
    type Act<'a> = Box<dyn Fn(&mut AudioEngine) + 'a>;
    let mut muted = p.clone();
    muted.tracks[0].strip.muted = true;
    let acts: [Act; 3] = [
        Box::new(|e| e.set_playing(false)),
        Box::new(|e| e.seek(u64::from(SR) * 60)),
        Box::new(|e| e.set_snapshot_direct(compile(&muted, &assets, 0))),
    ];
    for (i, act) in acts.iter().enumerate() {
        let mut e = engine(snap.clone());
        let mut all = render(&mut e, 4_096);
        act(&mut e);
        all.extend(render(&mut e, 4_096));
        let step = biggest_step(&all[2_000..]);
        assert!(step < level * 0.05, "act {i}: a step of {step} at level {level}");
        assert!(peak(&render(&mut e, 256)) < 1e-3, "act {i} is not silent");
    }
}

#[test]
fn notes_end_when_they_are_moved_or_shortened_while_they_sound() {
    let mut p = Project::new_starter();
    p.loop_enabled = false;
    p.tracks.truncate(1);
    p.tracks[0].strip = ChannelStrip::default();
    p.tracks[0].instrument =
        Some(Device { id: DeviceId(1), bypassed: false, kind: DeviceKind::BuiltinSynth(SynthParams::default()) });
    let edit = |p: &Project, pitch: u8, len: i64| {
        let mut p = p.clone();
        if let Clip::Midi { notes, length, .. } = &mut p.tracks[0].clips[0] {
            *length = Tick(960 * 16);
            *notes = vec![MidiNote { id: NoteId(1), pitch, start: Tick::ZERO, length: Tick(len), velocity: 110, muted: false }];
        }
        p
    };
    let first = compile(&edit(&p, 60, 960 * 12), &HashMap::new(), 0);
    for (pitch, len, sounds) in [(72, 960 * 12, false), (60, 200, false), (60, 960 * 14, true)] {
        let mut e = engine(first.clone());
        assert!(peak(&render(&mut e, 24_000)) > 0.01);
        e.set_snapshot_direct(compile(&edit(&p, pitch, len), &HashMap::new(), 0));
        render(&mut e, 72_000);
        let rest = peak(&render(&mut e, 4_096));
        assert_eq!(rest > 1e-3, sounds, "pitch {pitch}, length {len}: {rest}");
    }
}

/// An effect that reports a delay, without actually causing one.
fn late_effect(mix: f32) -> Device {
    let kind = DeviceKind::BuiltinEffect(EffectParams::Filter { cutoff_hz: 12_000.0, resonance: 0.7, mode: 0, mix });
    Device { id: FX, bypassed: false, kind }
}

#[test]
fn a_loop_has_no_gap_when_another_track_is_late() {
    let (mut p, assets) = audio_song(vec![0.5; SR as usize * 4]);
    let mut late = p.tracks[0].clone();
    late.id = TrackId(77);
    late.clips.clear();
    late.strip.effects = vec![late_effect(0.0)];
    p.tracks.push(late);
    (p.loop_enabled, p.loop_start, p.loop_end) = (true, Tick::ZERO, Tick(960));
    let mut e = engine(compile(&p, &assets, 3_000));
    let all = render(&mut e, 120_000);
    assert!(peak(&all[..2_900]) < 1e-6, "compensated at the start");
    let quietest = all[4_000..].iter().fold(1.0f32, |m, v| m.min(v.abs()));
    assert!(quietest > 0.2, "{quietest}");

    // Switched off and on again: nothing old comes back.
    let mut off = p.clone();
    off.tracks[1].strip.effects[0].bypassed = true;
    off.tracks[0].strip.muted = true;
    e.set_snapshot_direct(compile(&off, &assets, 3_000));
    render(&mut e, 24_000);
    off.tracks[1].strip.effects[0].bypassed = false;
    e.set_snapshot_direct(compile(&off, &assets, 3_000));
    assert!(peak(&render(&mut e, 12_000)) < 1e-4);
}

#[test]
fn the_fader_and_the_click_follow_the_delayed_sound() {
    let (mut p, assets) = audio_song(vec![0.5; SR as usize * 4]);
    p.tempo_map = vec![TempoEvent::new(Tick::ZERO, 120.0)];
    let tid = p.tracks[0].id;
    p.tracks[0].strip.effects = vec![late_effect(0.0)];
    let point = |tick, value| AutomationPoint { tick: Tick(tick), value, curve: AutomationCurve::Step };
    p.tracks[0].automation = vec![AutomationLane {
        target: ParamId::TrackGain(tid),
        points: vec![point(0, -90.0), point(960, 0.0)],
        mode: AutomationMode::Absolute,
    }];
    let mut e = engine(compile(&p, &assets, 6_000));
    let all = render(&mut e, 48_000);
    assert!(peak(&all[..29_000]) < 1e-3, "silent from the first sample until the sound of beat 2 comes out");
    assert!(peak(&all[31_000..]) > 0.2);
    assert_eq!(compile(&p, &assets, 6_000).song_latency(), 6_000);
    p.tracks[0].automation.clear();
    p.master.effects = std::mem::take(&mut p.tracks[0].strip.effects);
    assert_eq!(compile(&p, &assets, 6_000).song_latency(), 6_000);
}
