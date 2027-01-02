//! Data-driven drum kit library supporting bundled CC0 kits, procedurally generated royalty-free
//! studio kits (`lofi`, `synthwave`, `trap`, `percussion`), and user-installed `kit.json` folders
//! under `<data_dir>/anti-logic/kits/<name>/`.

use crate::audio_files;
use crate::kits::{ACOUSTIC_KIT, ELECTRONIC_KIT};
use crate::project_io;
use crate::timeline::WaveformPeaks;
use daw_core::{Asset, AssetId, AssetKind, AssetLocation, DrumPad, IdGen, Project};
use daw_engine::AudioBuffer;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::f32::consts::TAU;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KitPadDef {
    pub name: String,
    pub file: String,
    #[serde(default)]
    pub choke_group: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KitManifest {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub pads: Vec<KitPadDef>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrumKitEntry {
    pub id: String,
    pub name: String,
    pub root_dir: Option<PathBuf>, // None = built-in/bundled kit
    pub pads: Vec<(String, String, Option<u8>)>,
}

impl std::fmt::Display for DrumKitEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

pub fn user_kits_dir() -> Option<PathBuf> {
    project_io::user_kits_root()
}

/// Return all available drum kits: bundled (`acoustic`, `electronic`), built-in procedural
/// studio kits (`lofi`, `synthwave`, `trap`, `percussion`), plus any user `kit.json` directories.
pub fn discover_drum_kits() -> Vec<DrumKitEntry> {
    let mut kits = vec![
        DrumKitEntry {
            id: "acoustic".into(),
            name: "Acoustic Drums".into(),
            root_dir: None,
            pads: ACOUSTIC_KIT.iter().map(|&(n, r, c)| (n.to_string(), r.to_string(), c)).collect(),
        },
        DrumKitEntry {
            id: "electronic".into(),
            name: "Electronic (808/909)".into(),
            root_dir: None,
            pads: ELECTRONIC_KIT.iter().map(|&(n, r, c)| (n.to_string(), r.to_string(), c)).collect(),
        },
        DrumKitEntry {
            id: "lofi".into(),
            name: "Lo-Fi Dusty".into(),
            root_dir: None,
            pads: vec![
                ("Dusty Kick".into(), "00_kick.wav".into(), None),
                ("Wood Rim".into(), "01_rim.wav".into(), None),
                ("Warm Snare".into(), "02_snare.wav".into(), None),
                ("Soft Clap".into(), "03_clap.wav".into(), None),
                ("Tape Snare".into(), "04_snare2.wav".into(), None),
                ("Low Tom".into(), "05_tom_lo.wav".into(), None),
                ("CHH".into(), "06_chh.wav".into(), Some(1)),
                ("Mid Tom".into(), "07_tom_mid.wav".into(), None),
                ("Pedal HH".into(), "08_phh.wav".into(), Some(1)),
                ("Floor Tom".into(), "09_tom_flr.wav".into(), None),
                ("OHH".into(), "10_ohh.wav".into(), Some(1)),
                ("Hi Tom".into(), "11_tom_hi.wav".into(), None),
                ("Shaker".into(), "12_shaker.wav".into(), None),
                ("Vinyl Crkl".into(), "13_crackle.wav".into(), None),
                ("Bell".into(), "14_bell.wav".into(), None),
                ("Blip".into(), "15_blip.wav".into(), None),
            ],
        },
        DrumKitEntry {
            id: "synthwave".into(),
            name: "Synthwave / Gated".into(),
            root_dir: None,
            pads: vec![
                ("Punch Kick".into(), "00_kick.wav".into(), None),
                ("FM Rim".into(), "01_rim.wav".into(), None),
                ("Gated Snr".into(), "02_snare.wav".into(), None),
                ("Retro Clap".into(), "03_clap.wav".into(), None),
                ("Lin Snare".into(), "04_snare2.wav".into(), None),
                ("Simmons Lo".into(), "05_tom_lo.wav".into(), None),
                ("CHH".into(), "06_chh.wav".into(), Some(1)),
                ("Simmons Md".into(), "07_tom_mid.wav".into(), None),
                ("Pedal HH".into(), "08_phh.wav".into(), Some(1)),
                ("Simmons Hi".into(), "09_tom_hi.wav".into(), None),
                ("OHH".into(), "10_ohh.wav".into(), Some(1)),
                ("Cowbell".into(), "11_cowbell.wav".into(), None),
                ("Laser Tom".into(), "12_laser.wav".into(), None),
                ("Crash".into(), "13_crash.wav".into(), None),
                ("Metal Ping".into(), "14_bell.wav".into(), None),
                ("Sweep FX".into(), "15_fx.wav".into(), None),
            ],
        },
        DrumKitEntry {
            id: "trap".into(),
            name: "Trap / Sub 808".into(),
            root_dir: None,
            pads: vec![
                ("Sub 808 C".into(), "00_sub_c.wav".into(), None),
                ("Hard Rim".into(), "01_rim.wav".into(), None),
                ("Crisp Snr".into(), "02_snare.wav".into(), None),
                ("Trap Clap".into(), "03_clap.wav".into(), None),
                ("Sub 808 D#".into(), "04_sub_ds.wav".into(), None),
                ("Sub 808 F".into(), "05_sub_f.wav".into(), None),
                ("Tick CHH".into(), "06_chh.wav".into(), Some(1)),
                ("Sub 808 G".into(), "07_sub_g.wav".into(), None),
                ("Pedal HH".into(), "08_phh.wav".into(), Some(1)),
                ("Snap".into(), "09_snap.wav".into(), None),
                ("OHH".into(), "10_ohh.wav".into(), Some(1)),
                ("808 Cow".into(), "11_cowbell.wav".into(), None),
                ("Zap".into(), "12_zap.wav".into(), None),
                ("Crash".into(), "13_crash.wav".into(), None),
                ("Triangle".into(), "14_tri.wav".into(), None),
                ("Sub Drop".into(), "15_drop.wav".into(), None),
            ],
        },
        DrumKitEntry {
            id: "percussion".into(),
            name: "Percussion / Brush".into(),
            root_dir: None,
            pads: vec![
                ("Cajon Bass".into(), "00_cajon_lo.wav".into(), None),
                ("Woodblock".into(), "01_wood.wav".into(), None),
                ("Cajon Slap".into(), "02_cajon_hi.wav".into(), None),
                ("Hand Clap".into(), "03_clap.wav".into(), None),
                ("Brush Swp".into(), "04_brush.wav".into(), None),
                ("Bongo Lo".into(), "05_bongo_lo.wav".into(), None),
                ("Shaker 1".into(), "06_shaker1.wav".into(), Some(1)),
                ("Bongo Hi".into(), "07_bongo_hi.wav".into(), None),
                ("Cabasa".into(), "08_cabasa.wav".into(), Some(1)),
                ("Conga Lo".into(), "09_conga_lo.wav".into(), None),
                ("Shaker 2".into(), "10_shaker2.wav".into(), Some(1)),
                ("Conga Hi".into(), "11_conga_hi.wav".into(), None),
                ("Clave".into(), "12_clave.wav".into(), None),
                ("Triangle".into(), "13_tri.wav".into(), None),
                ("Agogo".into(), "14_agogo.wav".into(), None),
                ("FingerSnp".into(), "15_snap.wav".into(), None),
            ],
        },
    ];

    if let Some(root) = user_kits_dir()
        && let Ok(entries) = std::fs::read_dir(root)
    {
        for e in entries.flatten() {
            let dir = e.path();
            let manifest_path = dir.join("kit.json");
            if manifest_path.is_file()
                && let Ok(raw) = std::fs::read_to_string(&manifest_path)
                && let Ok(m) = serde_json::from_str::<KitManifest>(&raw)
                && !kits.iter().any(|k| k.id == m.id)
                // Paths outside the kit folder would make any project using the kit unsaveable.
                && !m.id.is_empty()
                && !m.id.contains('/')
                && m.pads.iter().all(|p| daw_core::is_safe_bundled_key(&format!("kit:{}/{}", m.id, p.file)))
            {
                let pads = m
                    .pads
                    .into_iter()
                    .take(16)
                    .map(|p| (p.name, p.file, p.choke_group))
                    .collect();
                kits.push(DrumKitEntry {
                    id: m.id,
                    name: m.name,
                    root_dir: Some(dir),
                    pads,
                });
            }
        }
    }
    kits
}

/// The file behind a `kit:<id>/<file>` sample that is not where it should be. Sounds of the built-in
/// kits are made again; a kit of the user may be in a folder with another name.
pub fn find_sample(key: &str) -> Option<PathBuf> {
    let (id, file) = key.strip_prefix("kit:")?.split_once('/')?;
    let kit = discover_drum_kits().into_iter().find(|k| k.id == id)?;
    let pad = kit.pads.iter().position(|p| p.1 == file)?;
    if let Some(root) = kit.root_dir {
        return Some(root.join(file)).filter(|p| p.is_file());
    }
    if id == "acoustic" || id == "electronic" {
        return None; // these come with the app
    }
    let path = user_kits_dir()?.join(id).join(file);
    const SR: u32 = 48_000;
    write_mono_wav(&path, &synthesize_kit_pad(id, pad, SR), SR).ok()?;
    Some(path)
}

/// Samples of the user's own kits have to travel inside the song.
pub fn is_users_sample(key: &str) -> bool {
    let id = key.strip_prefix("kit:").and_then(|k| k.split_once('/')).map(|k| k.0);
    id.is_some_and(|id| !["acoustic", "electronic", "lofi", "synthwave", "trap", "percussion"].contains(&id))
}

pub fn find_kit(kit_id: &str) -> DrumKitEntry {
    let all = discover_drum_kits();
    all.iter()
        .find(|k| k.id == kit_id)
        .cloned()
        .unwrap_or_else(|| all[0].clone())
}

/// Load any kit by ID (bundled CC0 WAVs, procedural royalty-free kit, or user `kit.json` folder).
#[allow(clippy::too_many_arguments)]
pub fn load_kit_by_id(
    project: &mut Project,
    ids: &mut IdGen,
    audio_assets: &mut HashMap<AssetId, AudioBuffer>,
    peaks: &mut HashMap<AssetId, WaveformPeaks>,
    target_sr: u32,
    kit_id: &str,
) -> (Vec<DrumPad>, Vec<String>) {
    let kit = find_kit(kit_id);
    if kit.id == "acoustic" {
        return crate::kits::load_drum_kit(project, ids, audio_assets, peaks, target_sr, false);
    }
    if kit.id == "electronic" {
        return crate::kits::load_drum_kit(project, ids, audio_assets, peaks, target_sr, true);
    }

    let mut pads = Vec::with_capacity(16);
    let mut missing = Vec::new();
    let gen_root = user_kits_dir().map(|d| d.join(&kit.id));

    for (idx, (name, rel_file, choke)) in kit.pads.iter().enumerate().take(16) {
        let bundled_key = format!("kit:{}/{rel_file}", kit.id);
        let existing_id = project.assets.iter().find_map(|a| match &a.location {
            AssetLocation::Bundled { key } if *key == bundled_key => Some(a.id),
            _ => None,
        });
        let asset_id = existing_id.unwrap_or_else(|| ids.asset());
        let disk_path = if let Some(ref root) = kit.root_dir {
            Some(root.join(rel_file))
        } else {
            gen_root.as_ref().map(|d| d.join(rel_file))
        };

        let buf_opt = if let Some(ref p) = disk_path {
            if !p.exists() && kit.root_dir.is_none() {
                let synth = synthesize_kit_pad(&kit.id, idx, target_sr);
                let _ = write_mono_wav(p, &synth, target_sr);
                Some(AudioBuffer::from_mono(synth))
            } else {
                audio_files::decode_audio_file(p, target_sr).ok().map(|d| d.buffer)
            }
        } else if kit.root_dir.is_none() {
            Some(AudioBuffer::from_mono(synthesize_kit_pad(&kit.id, idx, target_sr)))
        } else {
            None
        };

        let (frames, loc, ok) = if let Some(buf) = buf_opt {
            let f = buf.len() as u64;
            peaks.insert(asset_id, WaveformPeaks::from_stereo(&buf.left, &buf.right, 256));
            audio_assets.insert(asset_id, buf);
            (f, AssetLocation::Bundled { key: bundled_key }, true)
        } else {
            missing.push(format!("{name} ({rel_file})"));
            (0, AssetLocation::Bundled { key: bundled_key }, false)
        };

        let asset_opt = if ok {
            if existing_id.is_none() {
                project.assets.push(Asset {
                    id: asset_id,
                    location: loc,
                    kind: AssetKind::Audio {
                        sample_rate: target_sr,
                        frames,
                    },
                });
            }
            Some(asset_id)
        } else {
            None
        };
        pads.push(DrumPad {
            index: idx as u8,
            name: name.clone(),
            asset: asset_opt,
            gain_db: 0.0,
            pan: 0.0,
            tune_semitones: 0.0,
            muted: false,
            choke_group: *choke,
        });
    }
    (pads, missing)
}

fn write_mono_wav(path: &Path, samples: &[f32], sr: u32) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: sr,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec).map_err(|e| e.to_string())?;
    for &s in samples {
        let q = (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        writer.write_sample(q).map_err(|e| e.to_string())?;
    }
    writer.finalize().map_err(|e| e.to_string())
}

/// Deterministic, 100% royalty-free procedural percussion synthesis so extra kits work out-of-the-box.
fn synthesize_kit_pad(kit_id: &str, pad: usize, sr: u32) -> Vec<f32> {
    let sr_f = sr.max(8_000) as f32;
    let seed_base = (pad as u32).wrapping_mul(2654435761) ^ kit_id.bytes().fold(0u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    let mut rng = seed_base.max(1);
    let mut noise = || -> f32 {
        rng ^= rng << 13;
        rng ^= rng >> 17;
        rng ^= rng << 5;
        (rng as f32 / u32::MAX as f32) * 2.0 - 1.0
    };

    let dur_s: f32 = match pad {
        0 => if kit_id == "trap" { 0.85 } else { 0.42 },
        4 | 5 | 7 if kit_id == "trap" => 0.72,
        10 | 13 | 15 => 0.65,
        _ => 0.24,
    };
    let n = (dur_s * sr_f) as usize;
    let mut out = vec![0.0f32; n];
    let mut phase = 0.0f32;
    let mut lp = 0.0f32;

    for (i, slot) in out.iter_mut().enumerate() {
        let t = i as f32 / sr_f;
        let sample = match (kit_id, pad) {
            // Trap tuned sub 808s
            ("trap", 0 | 4 | 5 | 7 | 15) => {
                let base_f = match pad { 0 => 65.4, 4 => 77.8, 5 => 87.3, 7 => 98.0, _ => 48.0 };
                let f = base_f + 135.0 * (-t * 28.0).exp();
                phase += TAU * f / sr_f;
                (phase.sin() * 1.45).tanh() * (-t * 3.8).exp() * 0.92
            }
            // Kick drums
            (_, 0) => {
                let start_f = if kit_id == "synthwave" { 195.0 } else { 150.0 };
                let end_f = if kit_id == "lofi" { 54.0 } else if kit_id == "percussion" { 82.0 } else { 48.0 };
                let f = end_f + (start_f - end_f) * (-t * 32.0).exp();
                phase += TAU * f / sr_f;
                let click = noise() * (-t * 160.0).exp() * if kit_id == "lofi" { 0.12 } else { 0.25 };
                (phase.sin() * 1.3).tanh() * (-t * 7.5).exp() * 0.9 + click
            }
            // Snares / Cajon slap
            (_, 2 | 4) => {
                let body_f = if kit_id == "lofi" { 175.0 } else if kit_id == "percussion" { 240.0 } else { 195.0 };
                phase += TAU * body_f / sr_f;
                let body = phase.sin() * (-t * 22.0).exp() * 0.45;
                let nz_decay = if kit_id == "synthwave" && pad == 2 {
                    if t < 0.19 { (-t * 3.2).exp() } else { (-((t - 0.19) * 45.0)).exp() * 0.5 }
                } else {
                    (-t * if kit_id == "lofi" { 16.0 } else { 20.0 }).exp()
                };
                let nz = noise() * nz_decay * 0.65;
                body + nz
            }
            // Claps / snaps
            (_, 3 | 9) if kit_id == "trap" || pad == 3 => {
                let burst = if t < 0.012 { 1.0 } else if t > 0.018 && t < 0.030 { 0.9 } else if t > 0.035 { (-((t - 0.035) * 26.0)).exp() } else { 0.3 };
                noise() * burst * 0.7
            }
            // Closed / Pedal / Open hats & shakers
            (_, 6 | 8 | 10) => {
                let dec = if pad == 10 { 6.5 } else if pad == 8 { 28.0 } else { 42.0 };
                let nz = noise();
                lp += (nz - lp) * if kit_id == "lofi" { 0.35 } else { 0.85 };
                let hp = nz - lp * 0.5;
                hp * (-t * dec).exp() * if pad == 10 { 0.55 } else { 0.45 }
            }
            // Toms / bongos / congas
            (_, 5 | 7 | 9 | 11) => {
                let f0 = 95.0 + (pad as f32) * 16.0;
                let f = f0 + 70.0 * (-t * 24.0).exp();
                phase += TAU * f / sr_f;
                phase.sin() * (-t * 11.0).exp() * 0.8
            }
            // Rim / woodblock / clave / bells / crash / fx
            (_, 1 | 12 | 14) => {
                let f0 = match (kit_id, pad) {
                    ("percussion", 1) => 620.0,
                    ("percussion", 12) => 1850.0,
                    (_, 14) => 880.0,
                    _ => 520.0 + pad as f32 * 55.0,
                };
                phase += TAU * f0 / sr_f;
                (phase.sin() + (phase * 1.48).sin() * 0.45) * (-t * 18.0).exp() * 0.65
            }
            _ => {
                let dec = if pad == 13 { 3.5 } else { 14.0 };
                noise() * (-t * dec).exp() * 0.45
            }
        };

        // Subtle Lo-Fi warmth / quantization texture
        let final_s = if kit_id == "lofi" {
            lp += (sample - lp) * 0.38;
            (lp * 24.0).round() / 24.0
        } else {
            sample
        };
        let fade_out = ((n - i) as f32 / (0.008 * sr_f).max(1.0)).min(1.0);
        *slot = (final_s * fade_out).clamp(-0.98, 0.98);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_six_builtin_kits_and_synthesizes_clean_audio() {
        let kits = discover_drum_kits();
        assert!(kits.len() >= 6);
        for id in ["lofi", "synthwave", "trap", "percussion"] {
            let kick = synthesize_kit_pad(id, 0, 48_000);
            let peak = kick.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
            assert!(peak > 0.25 && peak <= 1.0, "{id} kick peak out of range: {peak}");
        }
    }

    #[test]
    fn load_kit_by_id_deduplicates_assets() {
        let mut proj = Project::new_starter();
        let mut ids = proj.next_id_gen();
        let mut aa = HashMap::new();
        let mut peaks = HashMap::new();
        let _ = load_kit_by_id(&mut proj, &mut ids, &mut aa, &mut peaks, 48_000, "lofi");
        let count1 = proj.assets.len();
        let _ = load_kit_by_id(&mut proj, &mut ids, &mut aa, &mut peaks, 48_000, "lofi");
        assert_eq!(proj.assets.len(), count1);
    }

    #[test]
    fn sounds_of_built_in_kits_are_made_again_where_they_are_missing() {
        let Some(path) = find_sample("kit:lofi/00_kick.wav") else { panic!("not made") };
        let decoded = audio_files::decode_audio_file(&path, 48_000).unwrap();
        assert!(decoded.buffer.left.iter().any(|x| x.abs() > 0.1));
        assert!(find_sample("kit:lofi/nothing.wav").is_none());
        assert!(is_users_sample("kit:my-kit/kick.wav") && !is_users_sample("kit:trap/00_kick.wav"));
    }
}
