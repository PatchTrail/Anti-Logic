//! Bundled CC0-1.0 drum kit definitions (Acoustic & Electronic) and SoundFont track helpers.

use crate::audio_files;
use crate::project_io;
use crate::timeline::WaveformPeaks;
use daw_core::{
    Asset, AssetId, AssetKind, AssetLocation, Device, DeviceKind, DrumPad, IdGen, Project,
};
use daw_engine::AudioBuffer;
use std::collections::HashMap;

pub const ACOUSTIC_KIT: &[(&str, &str, Option<u8>)] = &[
    ("Kick", "drums/acoustic/00_kick.wav", None),
    ("Rim", "drums/acoustic/01_rim.wav", None),
    ("Snare", "drums/acoustic/02_snare.wav", None),
    ("Clap", "drums/acoustic/03_clap.wav", None),
    ("Snare 2", "drums/acoustic/04_snare_alt.wav", None),
    ("Floor Lo", "drums/acoustic/05_tom_floor_low.wav", None),
    ("CHH", "drums/acoustic/06_hat_closed.wav", Some(1)),
    ("Floor Hi", "drums/acoustic/07_tom_floor_hi.wav", None),
    ("Pedal HH", "drums/acoustic/08_hat_pedal.wav", Some(1)),
    ("Tom Lo", "drums/acoustic/09_tom_low.wav", None),
    ("OHH", "drums/acoustic/10_hat_open.wav", Some(1)),
    ("Tom Mid", "drums/acoustic/11_tom_mid.wav", None),
    ("Tom Hi", "drums/acoustic/12_tom_hi.wav", None),
    ("Crash", "drums/acoustic/13_crash.wav", None),
    ("Ride Bell", "drums/acoustic/14_ride_bell.wav", None),
    ("Ride", "drums/acoustic/15_ride.wav", None),
];

pub const ELECTRONIC_KIT: &[(&str, &str, Option<u8>)] = &[
    ("808 Kick", "drums/electronic/00_kick_808.wav", None),
    ("Rim", "drums/electronic/01_rim_elec.wav", None),
    ("909 Snare", "drums/electronic/02_snare_909.wav", None),
    ("Clap", "drums/electronic/03_clap_elec.wav", None),
    ("Tight Snr", "drums/electronic/04_snare_tight.wav", None),
    ("Sub Lo", "drums/electronic/05_tom_sub_low.wav", None),
    ("CHH", "drums/electronic/06_hat_closed.wav", Some(1)),
    ("Sub Hi", "drums/electronic/07_tom_sub_hi.wav", None),
    ("Pedal HH", "drums/electronic/08_hat_pedal.wav", Some(1)),
    ("Tom Lo", "drums/electronic/09_tom_low.wav", None),
    ("OHH", "drums/electronic/10_hat_open.wav", Some(1)),
    ("Tom Mid", "drums/electronic/11_tom_mid.wav", None),
    ("Tom Hi", "drums/electronic/12_tom_hi.wav", None),
    ("Crash", "drums/electronic/13_crash_elec.wav", None),
    ("Cowbell", "drums/electronic/14_cowbell.wav", None),
    ("Zap", "drums/electronic/15_zap.wav", None),
];

/// Load a bundled drum kit (`acoustic` or `electronic`), registering assets by stable key
/// (never copying bundled samples into the project folder).
pub fn load_drum_kit(
    project: &mut Project,
    ids: &mut IdGen,
    audio_assets: &mut HashMap<AssetId, AudioBuffer>,
    peaks: &mut HashMap<AssetId, WaveformPeaks>,
    sample_rate: u32,
    electronic: bool,
) -> (Vec<DrumPad>, Vec<String>) {
    let kit = if electronic {
        ELECTRONIC_KIT
    } else {
        ACOUSTIC_KIT
    };
    let mut pads = Vec::with_capacity(16);
    let mut missing = Vec::new();
    for (idx, &(name, key, choke_group)) in kit.iter().enumerate() {
        let existing_id = project.assets.iter().find_map(|a| match &a.location {
            AssetLocation::Bundled { key: k } if k == key => Some(a.id),
            _ => None,
        });
        let aid = if let Some(id) = existing_id {
            id
        } else {
            match project_io::resolve_bundled_key(key) {
                Some(path) => match audio_files::decode_audio_file(&path, sample_rate) {
                    Ok(dec) => {
                        let id = ids.asset();
                        let frames = dec.buffer.len() as u64;
                        audio_assets.insert(id, dec.buffer);
                        peaks.insert(id, dec.peaks);
                        project.assets.push(Asset {
                            id,
                            location: AssetLocation::Bundled { key: key.into() },
                            kind: AssetKind::Audio {
                                sample_rate,
                                frames,
                            },
                        });
                        id
                    }
                    Err(e) => {
                        missing.push(format!("{key}: {e}"));
                        pads.push(DrumPad {
                            index: idx as u8,
                            name: name.into(),
                            asset: None,
                            gain_db: 0.0,
                            pan: 0.0,
                            tune_semitones: 0.0,
                            muted: false,
                            choke_group,
                        });
                        continue;
                    }
                },
                None => {
                    missing.push(key.into());
                    pads.push(DrumPad {
                        index: idx as u8,
                        name: name.into(),
                        asset: None,
                        gain_db: 0.0,
                        pan: 0.0,
                        tune_semitones: 0.0,
                        muted: false,
                        choke_group,
                    });
                    continue;
                }
            }
        };
        pads.push(DrumPad {
            index: idx as u8,
            name: name.into(),
            asset: Some(aid),
            gain_db: 0.0,
            pan: 0.0,
            tune_semitones: 0.0,
            muted: false,
            choke_group,
        });
    }
    (pads, missing)
}

pub fn make_soundfont_device(ids: &mut IdGen, asset: AssetId, bank: u16, program: u8) -> Device {
    Device {
        id: ids.device(),
        bypassed: false,
        kind: DeviceKind::SoundFont {
            asset,
            bank,
            program,
            volume: 100,
            pan: 64,
            expression: 127,
            reverb_send: 40,
            chorus_send: 10,
            gain_db: -6.0, // Phase 0 calibrated trim vs FluidSynth
        },
    }
}

/// Curated GeneralUser GS preset catalog for human-readable dropdown selection.
pub const SOUNDFONT_PRESETS: &[(&str, u16, u8)] = &[
    ("Grand Piano", 0, 0),
    ("Bright Grand Piano", 0, 1),
    ("Electric Grand Piano", 0, 2),
    ("Tine Electric Piano", 0, 4),
    ("FM Electric Piano", 0, 5),
    ("Nylon Guitar", 0, 24),
    ("Steel Guitar", 0, 25),
    ("12-String Guitar", 8, 25),
    ("Mandolin", 16, 25),
    ("Jazz Guitar", 0, 26),
    ("Clean Guitar", 0, 27),
    ("Muted Guitar", 0, 28),
    ("Overdrive Guitar", 0, 29),
    ("Distortion Guitar", 0, 30),
    ("Acoustic Bass", 0, 32),
    ("Finger Bass", 0, 33),
    ("Pick Bass", 0, 34),
    ("Fretless Bass", 0, 35),
    ("Slap Bass 1", 0, 36),
    ("Cello", 0, 42),
    ("Tremolo Strings", 0, 44),
    ("Pizzicato Strings", 0, 45),
    ("Orchestral Harp", 0, 46),
    ("Fast Strings", 0, 48),
    ("Slow Strings", 0, 49),
    ("Synth Strings 1", 0, 50),
    ("Warm Pad", 0, 89),
    ("Halo Pad", 0, 94),
    ("Sweep Pad", 0, 95),
];

pub fn soundfont_preset_name(bank: u16, program: u8) -> String {
    SOUNDFONT_PRESETS
        .iter()
        .find(|(_, b, p)| *b == bank && *p == program)
        .map(|(n, _, _)| (*n).to_string())
        .unwrap_or_else(|| format!("Bank {bank} · Prog {program}"))
}

/// Read every real preset (`name`, `bank`, `program`) directly from a loaded `.sf2` file.
pub fn soundfont_presets_from_sf(sf: &rustysynth::SoundFont) -> Vec<(String, u16, u8)> {
    let mut out: Vec<(String, u16, u8)> = sf
        .get_presets()
        .iter()
        .filter_map(|p| {
            let bank = u16::try_from(p.get_bank_number()).ok()?;
            let prog = u8::try_from(p.get_patch_number()).ok()?;
            let name = p.get_name().trim();
            if name.is_empty() {
                None
            } else {
                Some((name.to_string(), bank, prog))
            }
        })
        .collect();
    out.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.2.cmp(&b.2)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio_files::bounce_project_to_wav;
    use daw_core::{Clip, EffectParams, MidiNote, Tick, Track};
    use rustysynth::SoundFont;
    use std::sync::Arc;

    #[test]
    fn phase3b_exit_bounce_synth_drums_soundfont_effects_and_reopen() {
        let mut proj = Project::new_starter();
        let mut ids = proj.next_id_gen();
        let mut audio_assets = HashMap::new();
        let mut peaks = HashMap::new();
        let mut soundfonts: HashMap<AssetId, Arc<SoundFont>> = HashMap::new();

        // Add all 6 built-in effects across tracks + master to test every DSP path.
        let fx_chain = vec![
            EffectParams::default_filter(),
            EffectParams::default_eq(),
            EffectParams::default_compressor(),
            EffectParams::default_delay(),
            EffectParams::default_reverb(),
            EffectParams::default_drive(),
        ];
        for fx in fx_chain {
            proj.tracks[0].strip.effects.push(Device {
                id: ids.device(),
                bypassed: false,
                kind: DeviceKind::BuiltinEffect(fx),
            });
        }

        // Acoustic drum kit track with kick, snare, closed hat, and choked open hat!
        let (pads, missing) = load_drum_kit(&mut proj, &mut ids, &mut audio_assets, &mut peaks, 48_000, false);
        assert!(missing.is_empty(), "Missing bundled acoustic kit files: {missing:?}");
        let drum_tid = ids.track();
        proj.tracks.push(Track {
            id: drum_tid,
            name: "Drums".into(),
            strip: Default::default(),
            solo: false,
            instrument: Some(Device {
                id: ids.device(),
                bypassed: false,
                kind: DeviceKind::DrumSampler {
                    kit_id: "acoustic".into(),
                    pads,
                    kit_b_id: String::new(),
                    pads_b: Vec::new(),
                },
            }),
            clips: vec![Clip::Midi {
                id: ids.clip(),
                name: "Beat".into(),
                start: Tick::ZERO,
                length: Tick::from_bars(1, 4),
                content_offset_ticks: Tick::ZERO,
                fade_in_ticks: Tick::ZERO,
                fade_out_ticks: Tick::ZERO,
                fade_in_curve: daw_core::AutomationCurve::Linear,
                fade_out_curve: daw_core::AutomationCurve::Linear,
                notes: vec![
                    MidiNote { id: ids.note(), pitch: 36, start: Tick(0), length: Tick(240), velocity: 110, muted: false },
                    MidiNote { id: ids.note(), pitch: 46, start: Tick(480), length: Tick(480), velocity: 90, muted: false },
                    MidiNote { id: ids.note(), pitch: 42, start: Tick(720), length: Tick(240), velocity: 95, muted: false }, // chokes open hat!
                    MidiNote { id: ids.note(), pitch: 38, start: Tick(960), length: Tick(240), velocity: 105, muted: false },
                ],
                pitch_bend: Vec::new(),
                loop_enabled: false,
                gain_db: 0.0,
                automation: Vec::new(),
            }],
            automation: Vec::new(),
            color_index: 2,
            locked: false,
        });

        // SoundFont track using GeneralUser GS if downloaded locally.
        if let Some(sf_path) = project_io::resolve_bundled_key("generaluser-gs") {
            let sf = audio_files::load_soundfont(&sf_path).unwrap();
            let sf_aid = ids.asset();
            soundfonts.insert(sf_aid, sf);
            proj.assets.push(Asset {
                id: sf_aid,
                location: AssetLocation::Bundled { key: "generaluser-gs".into() },
                kind: AssetKind::SoundFont,
            });
            proj.tracks.push(Track {
                id: ids.track(),
                name: "GS Piano".into(),
                strip: Default::default(),
                solo: false,
                instrument: Some(make_soundfont_device(&mut ids, sf_aid, 0, 0)),
                clips: vec![Clip::Midi {
                    id: ids.clip(),
                    name: "Chords".into(),
                    start: Tick::ZERO,
                    length: Tick::from_bars(1, 4),
                    content_offset_ticks: Tick::ZERO,
                    fade_in_ticks: Tick::ZERO,
                    fade_out_ticks: Tick::ZERO,
                    fade_in_curve: daw_core::AutomationCurve::Linear,
                    fade_out_curve: daw_core::AutomationCurve::Linear,
                    notes: vec![
                        MidiNote { id: ids.note(), pitch: 60, start: Tick(0), length: Tick(1920), velocity: 96, muted: false },
                        MidiNote { id: ids.note(), pitch: 67, start: Tick(0), length: Tick(1920), velocity: 92, muted: false },
                    ],
                    pitch_bend: Vec::new(),
                    loop_enabled: false,
                    gain_db: 0.0,
                    automation: Vec::new(),
                }],
                automation: Vec::new(),
                color_index: 3,
                locked: false,
            });
        }

        let dir = tempfile::tempdir().unwrap();
        let out_wav = dir.path().join("phase3b_full.wav");
        let report = bounce_project_to_wav(&proj, &audio_assets, &soundfonts, &HashMap::new(), &[], &out_wav, 48_000, 1.0, &crate::audio_files::ExportProgress::default()).unwrap();
        assert!(report.peak.is_finite() && report.peak > 0.05, "expected real audio, got peak={}", report.peak);
        assert!(report.rms.is_finite() && report.rms > 0.005, "expected real rms, got {}", report.rms);

        // Save and reopen atomically — verify all settings survive intact!
        let proj_dir = dir.path().join("song_proj");
        project_io::save_project_folder(&proj_dir, &proj).unwrap();
        let loaded = project_io::load_project_folder(&proj_dir).unwrap();
        assert!(loaded.missing_assets.is_empty(), "missing after reopen: {:?}", loaded.missing_assets);
        assert_eq!(loaded.project.tracks.len(), proj.tracks.len());
        assert_eq!(loaded.project.tracks[0].strip.effects.len(), 6);
        assert!(matches!(
            loaded.project.tracks[1].instrument.as_ref().unwrap().kind,
            DeviceKind::DrumSampler { ref pads, .. } if pads.len() == 16
        ));
    }

    #[test]
    fn soundfont_bank_128_plays_drums_not_piano() {
        let Some(home) = std::env::var_os("HOME") else { return };
        let path = std::path::Path::new(&home).join(".local/share/takt/bundled/GeneralUser-GS.sf2");
        if !path.exists() {
            return;
        }
        let sf = crate::audio_files::load_soundfont(&path).unwrap();
        let render = |bank| {
            let mut synth = crate::audio_files::build_soundfont_synth(&sf, 48_000, bank, 0).unwrap();
            synth.process_midi_message(0, 0x90, 42, 110); // closed hi-hat, or a low piano note
            let (mut l, mut r) = (vec![0.0f32; 24_000], vec![0.0f32; 24_000]);
            synth.render(&mut l, &mut r);
            let crossings = l.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count();
            assert!(l.iter().any(|x| x.abs() > 1e-4), "bank {bank} is silent");
            crossings
        };
        assert!(render(128) > render(0) * 5, "a hi-hat is far noisier than a piano note");
    }
}
