//! Headless audio soak and offline WAV bounce CLI entry points.

use crate::{DEFAULT_BUFFER, DEFAULT_SR, audio_files, config, project_io};
use daw_audio::AudioHost;
use daw_core::{AssetKind, Project};
use daw_engine::{ArrangementSnapshot, LiveMidiMsg, TransportCmd};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(crate) fn run_headless_soak(seconds: u64) -> Result<(), String> {
    let project = Project::new_starter();
    let tid = project.tracks[0].id;
    let snap = Arc::new(ArrangementSnapshot::compile(
        &project,
        DEFAULT_SR,
        &HashMap::new(),
        &HashMap::new(),
    ));
    let mut audio = AudioHost::start(DEFAULT_SR, DEFAULT_BUFFER, snap.clone())?;
    audio.send_transport(TransportCmd::Play);
    let start = Instant::now();
    let mut iter = 0u64;
    let mut max_peak = 0.0f32;
    let mut retired = 0usize;
    while start.elapsed() < Duration::from_secs(seconds) {
        if iter % 5 == 0 {
            audio.send_live_midi(
                tid,
                LiveMidiMsg::NoteOn {
                    pitch: 48 + ((iter / 5) % 24) as u8,
                    velocity: 90,
                },
            );
        } else if iter % 5 == 3 {
            audio.send_live_midi(
                tid,
                LiveMidiMsg::NoteOff {
                    pitch: 48 + (((iter - 3) / 5) % 24) as u8,
                },
            );
        }
        if iter % 25 == 0 {
            audio.send_snapshot(snap.clone());
        }
        if let Some(t) = audio.poll_telemetry() {
            max_peak = max_peak.max(t.master_peak_l).max(t.master_peak_r);
        }
        retired += audio.reclaim_retired();
        iter += 1;
        std::thread::sleep(Duration::from_millis(20));
    }
    audio.all_notes_off();
    std::thread::sleep(Duration::from_millis(40));
    retired += audio.reclaim_retired();
    println!(
        "soak ({seconds}s): xruns={} max_peak={max_peak:.3} retired={retired}",
        audio.xruns()
    );
    if audio.xruns() > 0 {
        return Err(format!("xruns detected: {}", audio.xruns()));
    }
    Ok(())
}

pub(crate) fn run_headless_bounce(path: &std::path::Path, out_wav: &std::path::Path) -> Result<(), String> {
    let mut loaded = project_io::load_project_any(path)?;
    let session = project_io::is_session_dir(&loaded.folder).then(|| loaded.folder.clone());
    let result = bounce_loaded(&mut loaded, out_wav);
    if let Some(dir) = session {
        let _ = std::fs::remove_dir_all(dir); // private extraction of this one bounce
    }
    result
}

fn bounce_loaded(loaded: &mut project_io::LoadedProject, out_wav: &std::path::Path) -> Result<(), String> {
    if !loaded.missing_assets.is_empty() {
        eprintln!("Warning: missing assets: {}", loaded.missing_assets.join(", "));
    }
    let mut audio_assets = HashMap::new();
    let mut soundfonts = HashMap::new();
    for asset in loaded.project.assets.clone() {
        if let Some(path) = project_io::resolve_asset_path(&loaded.folder, &asset.location) {
            match asset.kind {
                AssetKind::Audio { .. } => {
                    let dec = audio_files::decode_audio_file(&path, DEFAULT_SR)?;
                    loaded.project.conform_audio_asset(asset.id, DEFAULT_SR, dec.buffer.len() as u64);
                    audio_assets.insert(asset.id, dec.buffer);
                }
                AssetKind::SoundFont => {
                    let sf = audio_files::load_soundfont(&path)?;
                    soundfonts.insert(asset.id, sf);
                }
            }
        }
    }
    let scanned_plugins = if audio_files::has_active_external_plugins(&loaded.project) {
        if let Some(bin) = daw_plugins::locate_scanner_binary() {
            let cfg = config::load_config();
            daw_plugins::scan_all_out_of_process_with_paths(
                &bin,
                &cfg.custom_clap_paths,
                &cfg.custom_vst3_paths,
                &cfg.custom_lv2_paths,
            )
            .0
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };
    let rep = audio_files::bounce_project_to_wav(
        &loaded.project,
        &audio_assets,
        &soundfonts,
        &HashMap::new(),
        &scanned_plugins,
        out_wav,
        DEFAULT_SR,
        2.0,
        &audio_files::ExportProgress::default(),
    )?;
    let peak_db = if rep.peak > 1e-5 { 20.0 * rep.peak.log10() } else { -100.0 };
    let rms_db = if rep.rms > 1e-5 { 20.0 * rep.rms.log10() } else { -100.0 };
    println!(
        "bounced {:.2}s ({} frames @ {}Hz) -> {} | peak={peak_db:.2} dBFS rms={rms_db:.2} dBFS",
        rep.frames as f64 / rep.sample_rate as f64,
        rep.frames,
        rep.sample_rate,
        out_wav.display()
    );
    Ok(())
}

