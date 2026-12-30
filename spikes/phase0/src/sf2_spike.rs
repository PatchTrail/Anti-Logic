//! Phase 0 Spike: Compare `rrgmc/rustysynth` (pinned fork) against FluidSynth on the same
//! GeneralUser GS SoundFont and MIDI files, verify which MIDI controllers respond, and prove
//! zero heap allocations inside `Synthesizer::render` using `assert_no_alloc`.

use assert_no_alloc::{AllocDisabler, assert_no_alloc};
use midly::{MidiMessage, Smf, TrackEventKind};
use rustysynth::{SoundFont, Synthesizer, SynthesizerSettings};
use std::fs::{self, File};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Instant;

#[global_allocator]
static ALLOC: AllocDisabler = AllocDisabler;

const SAMPLE_RATE: i32 = 48_000;
const BLOCK_SIZE: usize = 128;

fn write_wav_stereo(path: &Path, left: &[f32], right: &[f32], sr: u32) {
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: sr,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut w = hound::WavWriter::create(path, spec).expect("create wav");
    for (&l, &r) in left.iter().zip(right.iter()) {
        w.write_sample(l).unwrap();
        w.write_sample(r).unwrap();
    }
    w.finalize().unwrap();
}

fn read_wav_stats(path: &Path) -> (usize, f32, f64, Vec<f32>) {
    let mut reader = hound::WavReader::open(path).expect("open wav");
    let spec = reader.spec();
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().map(|s| s.unwrap()).collect(),
        hound::SampleFormat::Int => {
            let max = (1i64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|s| s.unwrap() as f32 / max)
                .collect()
        }
    };
    let mut peak = 0.0f32;
    let mut sum_sq = 0.0f64;
    for &s in &samples {
        let a = s.abs();
        if a > peak {
            peak = a;
        }
        sum_sq += (s as f64) * (s as f64);
    }
    let rms = if samples.is_empty() {
        0.0
    } else {
        (sum_sq / samples.len() as f64).sqrt()
    };
    (samples.len() / spec.channels.max(1) as usize, peak, rms, samples)
}

fn stats_lr(left: &[f32], right: &[f32]) -> (f32, f64) {
    let mut peak = 0.0f32;
    let mut sum_sq = 0.0f64;
    for (&l, &r) in left.iter().zip(right.iter()) {
        peak = peak.max(l.abs()).max(r.abs());
        sum_sq += (l as f64) * (l as f64) + (r as f64) * (r as f64);
    }
    let rms = (sum_sq / (left.len().max(1) * 2) as f64).sqrt();
    (peak, rms)
}

fn render_note_no_alloc(sf: &Arc<SoundFont>) {
    let mut settings = SynthesizerSettings::new(SAMPLE_RATE);
    settings.block_size = 64;
    settings.maximum_polyphony = 64;
    settings.enable_reverb_and_chorus = true;
    let mut synth = Synthesizer::new(sf, &settings).expect("synth new");
    synth.process_midi_message(0, 0xC0, 0, 0); // Piano
    synth.process_midi_message(0, 0x90, 60, 100);
    synth.process_midi_message(0, 0x90, 64, 96);
    synth.process_midi_message(0, 0x90, 67, 104);

    let mut left = [0.0f32; BLOCK_SIZE];
    let mut right = [0.0f32; BLOCK_SIZE];

    // Warm up? No, test immediately and across 200 blocks including note-off!
    let t0 = Instant::now();
    assert_no_alloc(|| {
        for block in 0..200 {
            if block == 50 {
                synth.process_midi_message(0, 0xB0, 64, 127); // Sustain on
            }
            if block == 80 {
                synth.process_midi_message(0, 0x80, 60, 0);
                synth.process_midi_message(0, 0x80, 64, 0);
                synth.process_midi_message(0, 0x80, 67, 0);
            }
            if block == 120 {
                synth.process_midi_message(0, 0xB0, 64, 0); // Sustain off
            }
            if block == 130 {
                synth.process_midi_message(0, 0xE0, 0, 96); // Pitch bend up
            }
            synth.render(&mut left, &mut right);
        }
    });
    let elapsed = t0.elapsed();
    let (peak, rms) = stats_lr(&left, &right);
    println!(
        "RT alloc check (assert_no_alloc): PASS (200 blocks x 128 frames in {:.2} ms, tail peak={peak:.4}, rms={rms:.5})",
        elapsed.as_secs_f64() * 1000.0
    );
}

fn render_cc_matrix(sf: &Arc<SoundFont>) {
    println!("\n--- MIDI Controller & Velocity-Brightness Probe ---");
    let make_synth = || {
        let mut settings = SynthesizerSettings::new(SAMPLE_RATE);
        settings.block_size = 64;
        settings.maximum_polyphony = 64;
        settings.enable_reverb_and_chorus = true;
        Synthesizer::new(sf, &settings).unwrap()
    };

    let render_case = |program: i32, setup: &dyn Fn(&mut Synthesizer), vel: i32, hold_blocks: usize, tail_blocks: usize| -> (Vec<f32>, Vec<f32>) {
        let mut s = make_synth();
        s.process_midi_message(0, 0xC0, program, 0);
        setup(&mut s);
        s.process_midi_message(0, 0x90, 60, vel);
        let total = (hold_blocks + tail_blocks) * BLOCK_SIZE;
        let mut l = vec![0.0f32; total];
        let mut r = vec![0.0f32; total];
        for i in 0..hold_blocks {
            let st = i * BLOCK_SIZE;
            s.render(&mut l[st..st + BLOCK_SIZE], &mut r[st..st + BLOCK_SIZE]);
        }
        s.process_midi_message(0, 0x80, 60, 0);
        for i in 0..tail_blocks {
            let st = (hold_blocks + i) * BLOCK_SIZE;
            s.render(&mut l[st..st + BLOCK_SIZE], &mut r[st..st + BLOCK_SIZE]);
        }
        (l, r)
    };

    let base = render_case(0, &|_| {}, 100, 100, 50);
    let (_, base_rms) = stats_lr(&base.0, &base.1);

    let cc7 = render_case(0, &|s| s.process_midi_message(0, 0xB0, 7, 32), 100, 100, 50);
    let (_, cc7_rms) = stats_lr(&cc7.0, &cc7.1);
    println!("  CC7  Volume=32 vs 100:       rms {cc7_rms:.5} vs {base_rms:.5} (ratio {:.3})", cc7_rms / base_rms.max(1e-9));

    let cc11 = render_case(0, &|s| s.process_midi_message(0, 0xB0, 11, 32), 100, 100, 50);
    let (_, cc11_rms) = stats_lr(&cc11.0, &cc11.1);
    println!("  CC11 Expression=32 vs 127:   rms {cc11_rms:.5} vs {base_rms:.5} (ratio {:.3})", cc11_rms / base_rms.max(1e-9));

    let cc10 = render_case(0, &|s| s.process_midi_message(0, 0xB0, 10, 0), 100, 100, 50);
    let l_rms = (cc10.0.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / cc10.0.len() as f64).sqrt();
    let r_rms = (cc10.1.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / cc10.1.len() as f64).sqrt();
    println!("  CC10 Pan=0 (hard left):      L={l_rms:.5}, R={r_rms:.5} (L/R={:.2})", l_rms / r_rms.max(1e-9));

    let cc64_off = render_case(0, &|_| {}, 100, 20, 200);
    let cc64_on = render_case(0, &|s| s.process_midi_message(0, 0xB0, 64, 127), 100, 20, 200);
    let tail_start = 100 * BLOCK_SIZE;
    let (_, off_tail) = stats_lr(&cc64_off.0[tail_start..], &cc64_off.1[tail_start..]);
    let (_, on_tail) = stats_lr(&cc64_on.0[tail_start..], &cc64_on.1[tail_start..]);
    println!("  CC64 Sustain=127 tail:       rms {on_tail:.5} vs {off_tail:.5} (ratio {:.2}x)", on_tail / off_tail.max(1e-9));

    let pb = render_case(0, &|s| s.process_midi_message(0, 0xE0, 0, 127), 100, 60, 20);
    let diff_pb: f64 = base.0[..60 * BLOCK_SIZE]
        .iter()
        .zip(pb.0[..60 * BLOCK_SIZE].iter())
        .map(|(a, b)| (*a as f64 - *b as f64).abs())
        .sum::<f64>()
        / (60 * BLOCK_SIZE) as f64;
    println!("  Pitch Bend max up mean diff: {diff_pb:.5}");

    let rev_off = render_case(0, &|s| s.process_midi_message(0, 0xB0, 91, 0), 100, 40, 240);
    let rev_on = render_case(0, &|s| s.process_midi_message(0, 0xB0, 91, 127), 100, 40, 240);
    let rev_tail = 180 * BLOCK_SIZE;
    let (_, roff_rms) = stats_lr(&rev_off.0[rev_tail..], &rev_off.1[rev_tail..]);
    let (_, ron_rms) = stats_lr(&rev_on.0[rev_tail..], &rev_on.1[rev_tail..]);
    println!("  CC91 Reverb=127 vs 0 tail:   rms {ron_rms:.5} vs {roff_rms:.5}");

    let ch_off = render_case(0, &|s| s.process_midi_message(0, 0xB0, 93, 0), 100, 80, 40);
    let ch_on = render_case(0, &|s| s.process_midi_message(0, 0xB0, 93, 127), 100, 80, 40);
    let ch_diff: f64 = ch_off.0.iter().zip(ch_on.0.iter()).map(|(a, b)| (*a as f64 - *b as f64).abs()).sum::<f64>() / ch_off.0.len() as f64;
    println!("  CC93 Chorus=127 vs 0 diff:   {ch_diff:.5}");

    let mod_off = render_case(48, &|_| {}, 100, 140, 20); // Strings
    let mod_on = render_case(48, &|s| s.process_midi_message(0, 0xB0, 1, 127), 100, 140, 20);
    let mod_diff: f64 = mod_off.0.iter().zip(mod_on.0.iter()).map(|(a, b)| (*a as f64 - *b as f64).abs()).sum::<f64>() / mod_off.0.len() as f64;
    println!("  CC1  ModWheel=127 (Strings): {mod_diff:.5}");

    // High-frequency energy ratio via simple 1st-difference proxy for brightness (velocity modulator).
    let hf_ratio = |buf: &[f32]| -> f64 {
        let energy: f64 = buf.iter().map(|x| (*x as f64).powi(2)).sum();
        let diff: f64 = buf.windows(2).map(|w| (w[1] as f64 - w[0] as f64).powi(2)).sum();
        diff / energy.max(1e-12)
    };
    let soft = render_case(0, &|_| {}, 30, 80, 20);
    let loud = render_case(0, &|_| {}, 127, 80, 20);
    println!(
        "  Velocity brightness proxy:   vel=30 hf={:.4}, vel=127 hf={:.4} (ratio {:.2}x)",
        hf_ratio(&soft.0),
        hf_ratio(&loud.0),
        hf_ratio(&loud.0) / hf_ratio(&soft.0).max(1e-9)
    );
}

fn render_midi_rustysynth(sf: &Arc<SoundFont>, midi_path: &Path, max_secs: f64) -> (Vec<f32>, Vec<f32>) {
    let bytes = fs::read(midi_path).expect("read midi");
    let smf = Smf::parse(&bytes).expect("parse midi");
    let ppqn = match smf.header.timing {
        midly::Timing::Metrical(t) => t.as_int() as f64,
        _ => 480.0,
    };

    #[derive(Clone)]
    struct Ev {
        tick: u64,
        kind: TrackEventKind<'static>,
    }
    let mut events = Vec::new();
    for track in &smf.tracks {
        let mut tick = 0u64;
        for ev in track {
            tick += ev.delta.as_int() as u64;
            let k = match ev.kind {
                TrackEventKind::Midi { channel, message } => TrackEventKind::Midi { channel, message },
                TrackEventKind::Meta(midly::MetaMessage::Tempo(t)) => TrackEventKind::Meta(midly::MetaMessage::Tempo(t)),
                _ => continue,
            };
            events.push(Ev { tick, kind: k });
        }
    }
    events.sort_by_key(|e| e.tick);

    let mut settings = SynthesizerSettings::new(SAMPLE_RATE);
    settings.block_size = 64;
    settings.maximum_polyphony = 128;
    settings.enable_reverb_and_chorus = true;
    let mut synth = Synthesizer::new(sf, &settings).unwrap();

    let total_frames = (max_secs * SAMPLE_RATE as f64) as usize;
    let mut left = vec![0.0f32; total_frames];
    let mut right = vec![0.0f32; total_frames];

    let mut tempo_us_per_qn = 500_000.0f64;
    let mut cur_tick = 0.0f64;
    let mut cur_frame = 0usize;
    let mut idx = 0usize;

    while cur_frame < total_frames {
        let end_frame = (cur_frame + 64).min(total_frames);
        let frames_per_tick = (tempo_us_per_qn / 1_000_000.0) * SAMPLE_RATE as f64 / ppqn;
        let end_tick = cur_tick + (end_frame - cur_frame) as f64 / frames_per_tick;

        while idx < events.len() && (events[idx].tick as f64) <= end_tick {
            match events[idx].kind {
                TrackEventKind::Meta(midly::MetaMessage::Tempo(t)) => {
                    tempo_us_per_qn = t.as_int() as f64;
                }
                TrackEventKind::Midi { channel, message } => {
                    let ch = channel.as_int() as i32;
                    match message {
                        MidiMessage::NoteOn { key, vel } => {
                            synth.process_midi_message(ch, 0x90, key.as_int() as i32, vel.as_int() as i32);
                        }
                        MidiMessage::NoteOff { key, vel } => {
                            synth.process_midi_message(ch, 0x80, key.as_int() as i32, vel.as_int() as i32);
                        }
                        MidiMessage::Controller { controller, value } => {
                            synth.process_midi_message(ch, 0xB0, controller.as_int() as i32, value.as_int() as i32);
                        }
                        MidiMessage::ProgramChange { program } => {
                            synth.process_midi_message(ch, 0xC0, program.as_int() as i32, 0);
                        }
                        MidiMessage::PitchBend { bend } => {
                            let raw = bend.0.as_int() as i32;
                            synth.process_midi_message(ch, 0xE0, raw & 0x7F, (raw >> 7) & 0x7F);
                        }
                        MidiMessage::ChannelAftertouch { vel } => {
                            synth.process_midi_message(ch, 0xD0, vel.as_int() as i32, 0);
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
            idx += 1;
        }

        synth.render(&mut left[cur_frame..end_frame], &mut right[cur_frame..end_frame]);
        cur_tick = end_tick;
        cur_frame = end_frame;
    }
    (left, right)
}

fn main() {
    let sf2_path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| format!("{}/.local/share/takt/bundled/GeneralUser-GS.sf2", std::env::var("HOME").unwrap()));
    let midi_path = std::env::args()
        .nth(2)
        .unwrap_or_else(|| "/tmp/daw-test-assets/Bond.mid".into());
    let out_dir = Path::new("/tmp/daw-test-assets/phase0_sf2");
    fs::create_dir_all(out_dir).unwrap();

    println!("Loading SoundFont: {sf2_path}");
    let t_load = Instant::now();
    let mut f = File::open(&sf2_path).expect("open sf2");
    let sf = Arc::new(SoundFont::new(&mut f).expect("parse sf2"));
    println!(
        "Loaded SF2 in {:.2} ms: {} presets, {} warnings",
        t_load.elapsed().as_secs_f64() * 1000.0,
        sf.get_presets().len(),
        sf.get_warning_count()
    );

    render_note_no_alloc(&sf);
    render_cc_matrix(&sf);

    println!("\n--- MIDI Render Comparison (first 15s of {midi_path}) ---");
    let t_rs = Instant::now();
    let (rs_l, rs_r) = render_midi_rustysynth(&sf, Path::new(&midi_path), 15.0);
    let rs_ms = t_rs.elapsed().as_secs_f64() * 1000.0;
    let rs_wav = out_dir.join("rustysynth_bond_15s.wav");
    write_wav_stereo(&rs_wav, &rs_l, &rs_r, SAMPLE_RATE as u32);
    let (rs_peak, rs_rms) = stats_lr(&rs_l, &rs_r);
    println!("rustysynth: rendered 15s in {rs_ms:.1} ms ({:.1}x realtime), peak={rs_peak:.4}, rms={rs_rms:.5}", 15_000.0 / rs_ms);

    let fs_wav = out_dir.join("fluidsynth_bond_full.wav");
    let status = Command::new("fluidsynth")
        .args([
            "-ni",
            "-F",
            fs_wav.to_str().unwrap(),
            "-r",
            "48000",
            &sf2_path,
            &midi_path,
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();

    match status {
        Ok(s) if s.success() => {
            let (fs_frames, fs_peak, fs_rms, fs_inter) = read_wav_stats(&fs_wav);
            let n_frames = (15 * SAMPLE_RATE as usize).min(fs_frames);
            let slice = &fs_inter[..n_frames * 2];
            let fs15_peak = slice.iter().map(|x| x.abs()).fold(0.0f32, f32::max);
            let fs15_rms = (slice.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / slice.len().max(1) as f64).sqrt();
            println!(
                "fluidsynth: full={:.2}s (full peak={fs_peak:.4}, rms={fs_rms:.5}); first 15s peak={fs15_peak:.4}, rms={fs15_rms:.5}",
                fs_frames as f64 / SAMPLE_RATE as f64
            );
            println!("RMS ratio (rustysynth / fluidsynth, 15s): {:.3}", rs_rms / fs15_rms.max(1e-9));
            println!("WAV outputs saved to {}", out_dir.display());
        }
        Ok(s) => eprintln!("fluidsynth exited with {s}"),
        Err(e) => eprintln!("fluidsynth failed to run: {e}"),
    }
}
