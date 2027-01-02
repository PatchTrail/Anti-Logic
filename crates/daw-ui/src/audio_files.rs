//! Off-thread audio decoding (WAV/FLAC via `symphonia 0.6`), high-quality sinc resampling
//! (`rubato 5.2`), waveform peak generation, SoundFont loading (`rustysynth`), and
//! deterministic offline WAV bounce (`hound`) through the exact same `daw_engine::AudioEngine`.

use crate::timeline::WaveformPeaks;
use daw_core::{AssetId, DeviceId, DeviceKind, Project};
use daw_engine::{ArrangementSnapshot, AudioBuffer, AudioEngine, LiveProcessorPayload};
use rubato::audioadapter::Adapter;
use rubato::audioadapter_buffers::owned::SequentialOwned;
use rubato::{
    Async, FixedAsync, Resampler, SincInterpolationParameters, SincInterpolationType,
    WindowFunction,
};
use rustysynth::{SoundFont, Synthesizer, SynthesizerSettings};
use std::collections::HashMap;
use std::fs::File;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use symphonia::core::codecs::CodecParameters;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::TrackType;
use symphonia::core::io::MediaSourceStream;

#[derive(Clone)]
pub struct DecodedAudio {
    pub source_sample_rate: u32,
    #[allow(dead_code)]
    pub source_frames: u64,
    pub buffer: AudioBuffer, // resampled to target_sr
    pub peaks: WaveformPeaks,
}

#[derive(Debug, Clone)]
pub struct BounceReport {
    pub frames: u64,
    pub sample_rate: u32,
    pub peak: f32,
    pub rms: f32,
    /// Loudness of the whole song, and its highest peak including between samples.
    pub lufs: f32,
    pub true_peak: f32,
}

pub const EXPORT_CANCELLED: &str = "Export cancelled";

/// Shared between an export worker and whoever shows its progress or cancels it.
#[derive(Default)]
pub struct ExportProgress {
    permille: AtomicU32,
    cancel: AtomicBool,
    /// Files finished and files in total (track stems); 0 of 0 counts as a single file.
    file_idx: AtomicU32,
    file_count: AtomicU32,
}

impl ExportProgress {
    pub fn fraction(&self) -> f32 {
        let n = self.file_count.load(Ordering::Relaxed).max(1) as f32;
        let within = self.permille.load(Ordering::Relaxed) as f32 / 1000.0;
        ((self.file_idx.load(Ordering::Relaxed) as f32 + within) / n).clamp(0.0, 1.0)
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    pub(crate) fn start_file(&self, idx: usize, count: usize) {
        self.permille.store(0, Ordering::Relaxed);
        self.file_count.store(count as u32, Ordering::Relaxed);
        self.file_idx.store(idx as u32, Ordering::Relaxed);
    }

    pub(crate) fn set_within(&self, done: f64) {
        self.permille.store((done.clamp(0.0, 1.0) * 1000.0) as u32, Ordering::Relaxed);
    }
}

/// Write to a hidden file beside `dest` and put it in place only when `write` succeeded, so a
/// failed or cancelled export never damages a file that was already there.
fn write_then_replace<T>(
    dest: &Path,
    write: impl FnOnce(&Path) -> Result<T, String>,
) -> Result<T, String> {
    let dest = dest.canonicalize().unwrap_or_else(|_| dest.to_path_buf()); // keep symlinks working
    let name = dest.file_name().ok_or("Export path has no file name")?.to_string_lossy();
    let part = dest.with_file_name(format!(".anti-logic-{}-{name}", std::process::id()));
    let res = write(&part).and_then(|v| {
        std::fs::rename(&part, &dest)
            .map_err(|e| format!("Could not write {}: {e}", dest.display()))?;
        Ok(v)
    });
    if res.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    res
}

/// Write planar stereo `f32` audio as a 32-bit float WAV (headroom-safe for live mic takes).
pub fn write_stereo_wav_f32(
    path: &Path,
    left: &[f32],
    right: &[f32],
    sample_rate: u32,
) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create audio dir {}: {e}", parent.display()))?;
    }
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: sample_rate.max(8_000),
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut writer = hound::WavWriter::create(path, spec)
        .map_err(|e| format!("Failed to create WAV {}: {e}", path.display()))?;
    let frames = left.len().min(right.len());
    for i in 0..frames {
        writer
            .write_sample(left[i])
            .map_err(|e| format!("Write L sample failed: {e}"))?;
        writer
            .write_sample(right[i])
            .map_err(|e| format!("Write R sample failed: {e}"))?;
    }
    writer
        .finalize()
        .map_err(|e| format!("Finalize WAV failed: {e}"))
}

/// Decode WAV or FLAC to planar stereo `f32`, resample to `target_sr` if needed, and compute peaks.
pub fn decode_audio_file(path: &Path, target_sr: u32) -> Result<DecodedAudio, String> {
    let file = File::open(path).map_err(|e| format!("Failed to open {}: {e}", path.display()))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let mut probed = symphonia::default::get_probe()
        .probe(&hint, mss, Default::default(), Default::default())
        .map_err(|e| format!("Unsupported or invalid audio file {}: {e}", path.display()))?;

    let track = probed
        .default_track(TrackType::Audio)
        .ok_or_else(|| format!("No audio track found in {}", path.display()))?;
    let track_id = track.id;
    let audio_params = match &track.codec_params {
        Some(CodecParameters::Audio(ap)) => ap.clone(),
        _ => return Err(format!("Missing audio codec parameters in {}", path.display())),
    };
    let source_sr = audio_params
        .sample_rate
        .ok_or_else(|| format!("Unknown sample rate in {}", path.display()))?;

    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&audio_params, &Default::default())
        .map_err(|e| format!("Failed to create audio decoder: {e}"))?;

    let mut left = Vec::new();
    let mut right = Vec::new();
    let mut planes: Vec<Vec<f32>> = Vec::new();

    while let Some(packet) = probed
        .next_packet()
        .map_err(|e| format!("Demux error reading {}: {e}", path.display()))?
    {
        if packet.track_id != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(symphonia::core::errors::Error::DecodeError(_)) => continue,
            Err(e) => return Err(format!("Decode error in {}: {e}", path.display())),
        };
        planes.clear();
        decoded.copy_to_vecs_planar::<f32>(&mut planes);
        if planes.is_empty() {
            continue;
        }
        if planes.len() == 1 {
            left.extend_from_slice(&planes[0]);
            right.extend_from_slice(&planes[0]);
        } else if planes.len() == 2 {
            left.extend_from_slice(&planes[0]);
            right.extend_from_slice(&planes[1]);
        } else {
            // Proper ITU-style folddown for >2-channel surround files (keeps center/surrounds audible).
            let frames = planes[0].len();
            let center_w = std::f32::consts::FRAC_1_SQRT_2;
            for i in 0..frames {
                let mut l = planes[0][i];
                let mut r = planes[1][i];
                if planes.len() >= 3 {
                    let c = planes[2][i] * center_w;
                    l += c;
                    r += c;
                }
                for extra in &planes[3..] {
                    let s = extra[i] * 0.5;
                    l += s;
                    r += s;
                }
                left.push(l.clamp(-1.0, 1.0));
                right.push(r.clamp(-1.0, 1.0));
            }
        }
    }

    if left.is_empty() {
        return Err(format!("Decoded zero frames from {}", path.display()));
    }
    let source_frames = left.len() as u64;

    let (final_l, final_r) = if source_sr != target_sr {
        resample_stereo(&left, &right, source_sr, target_sr)?
    } else {
        (left, right)
    };

    let peaks = WaveformPeaks::from_stereo(&final_l, &final_r, 256);
    let buffer = AudioBuffer::from_vecs(final_l, final_r);
    Ok(DecodedAudio {
        source_sample_rate: source_sr,
        source_frames,
        buffer,
        peaks,
    })
}

/// High-quality sinc resampling of stereo audio via `rubato 5.2`.
pub fn resample_stereo(
    left: &[f32],
    right: &[f32],
    from_sr: u32,
    to_sr: u32,
) -> Result<(Vec<f32>, Vec<f32>), String> {
    if from_sr == to_sr {
        return Ok((left.to_vec(), right.to_vec()));
    }
    let ratio = to_sr as f64 / from_sr.max(1) as f64;
    let params = SincInterpolationParameters {
        sinc_len: 128,
        f_cutoff: Some(0.95),
        interpolation: SincInterpolationType::Linear,
        oversampling_factor: 128,
        window: WindowFunction::BlackmanHarris2,
    };
    let chunk = 1024usize;
    let mut resampler = Async::<f32>::new_sinc(
        ratio,
        1.1,
        &params,
        chunk,
        2,
        FixedAsync::Input,
    )
    .map_err(|e| format!("Failed to construct resampler: {e}"))?;

    let delay = resampler.output_delay();
    let expected_out = ((left.len() as f64) * ratio).ceil() as usize;
    let total_in_needed = left.len() + ((delay as f64 / ratio).ceil() as usize) + chunk;
    let mut out_l = Vec::with_capacity(expected_out + delay + chunk);
    let mut out_r = Vec::with_capacity(expected_out + delay + chunk);

    let mut pos = 0usize;
    let mut in_flat = vec![0.0f32; chunk * 2];
    let mut out_buf = SequentialOwned::new(0.0f32, 2, resampler.output_frames_max());

    // Push all real samples plus trailing zero-pad chunks to flush the sinc filter's output delay.
    while pos < total_in_needed {
        let take = if pos < left.len() {
            (left.len() - pos).min(chunk)
        } else {
            0
        };
        if take > 0 {
            in_flat[..take].copy_from_slice(&left[pos..pos + take]);
            in_flat[chunk..chunk + take].copy_from_slice(&right[pos..pos + take]);
        }
        if take < chunk {
            in_flat[take..chunk].fill(0.0);
            in_flat[chunk + take..chunk * 2].fill(0.0);
        }
        let in_buf = SequentialOwned::new_from(in_flat.clone(), 2, chunk)
            .map_err(|e| format!("Resampler input adapter error: {e}"))?;
        let (_nbr_in, nbr_out) = resampler
            .process_into_buffer(&in_buf, &mut out_buf, None)
            .map_err(|e| format!("Resampling failed: {e}"))?;
        for f_idx in 0..nbr_out {
            out_l.push(out_buf.read_sample(0, f_idx).unwrap_or(0.0));
            out_r.push(out_buf.read_sample(1, f_idx).unwrap_or(0.0));
        }
        pos += chunk;
    }

    // Trim leading sinc filter group delay so transients stay sample-aligned.
    let drop_n = delay.min(out_l.len());
    if drop_n > 0 {
        out_l.drain(..drop_n);
        out_r.drain(..drop_n);
    }
    out_l.truncate(expected_out);
    out_r.truncate(expected_out);
    Ok((out_l, out_r))
}

/// Build a `rustysynth::Synthesizer` instance off the audio thread.
pub fn build_soundfont_synth(
    sf: &Arc<SoundFont>,
    sample_rate: u32,
    bank: u16,
    program: u8,
) -> Result<Box<Synthesizer>, String> {
    let mut settings = SynthesizerSettings::new(sample_rate as i32);
    settings.block_size = 64;
    settings.maximum_polyphony = 64;
    settings.enable_reverb_and_chorus = true;
    let mut synth =
        Synthesizer::new(sf, &settings).map_err(|e| format!("SoundFont init error: {e}"))?;
    daw_engine::select_soundfont_preset(&mut synth, bank, program);
    Ok(Box::new(synth))
}

pub fn load_soundfont(path: &Path) -> Result<Arc<SoundFont>, String> {
    let mut f = File::open(path).map_err(|e| format!("Failed to open SF2 {}: {e}", path.display()))?;
    let sf = SoundFont::new(&mut f).map_err(|e| format!("Invalid SoundFont {}: {e}", path.display()))?;
    Ok(Arc::new(sf))
}

/// What is missing from tracks that can be heard: recordings, samples and SoundFonts.
pub fn missing_sounds(
    project: &Project,
    audio: &HashMap<AssetId, AudioBuffer>,
    soundfonts: &HashMap<AssetId, Arc<SoundFont>>,
) -> Vec<String> {
    let any_solo = project.any_solo();
    let mut missing = Vec::new();
    for t in project.tracks.iter().filter(|t| !t.strip.muted && (!any_solo || t.solo)) {
        if project.frozen_tracks.iter().any(|f| f.active && f.track == t.id && audio.contains_key(&f.asset)) {
            continue;
        }
        let clips = t.clips.iter().any(|c| matches!(c, daw_core::Clip::Audio { asset, .. } if !audio.contains_key(asset)));
        let plays = t.clips.iter().any(|c| matches!(c, daw_core::Clip::Midi { notes, .. } if !notes.is_empty()));
        let instrument = match t.instrument.as_ref().filter(|d| plays && !d.bypassed).map(|d| &d.kind) {
            Some(DeviceKind::SoundFont { asset, .. }) => !soundfonts.contains_key(asset),
            Some(DeviceKind::DrumSampler { pads, pads_b, .. }) => {
                pads.iter().chain(pads_b).any(|p| !p.muted && p.asset.is_some_and(|a| !audio.contains_key(&a)))
            }
            _ => false,
        };
        if clips || instrument {
            missing.push(t.name.clone());
        }
    }
    missing
}

/// Returns true if any audible track or the Master Bus has a non-bypassed external plugin.
pub fn has_active_external_plugins(project: &Project) -> bool {
    let any_solo = project.any_solo();
    let track_has = project.tracks.iter().any(|t| {
        if t.strip.muted || (any_solo && !t.solo) {
            return false;
        }
        let inst_has = t
            .instrument
            .as_ref()
            .is_some_and(|d| !d.bypassed && matches!(d.kind, DeviceKind::Clap { .. }));
        let fx_has = t
            .strip
            .effects
            .iter()
            .any(|d| !d.bypassed && matches!(d.kind, DeviceKind::Clap { .. }));
        inst_has || fx_has
    });
    let master_has = project
        .master
        .effects
        .iter()
        .any(|d| !d.bypassed && matches!(d.kind, DeviceKind::Clap { .. }));
    track_has || master_has
}

/// Deterministically bounce a `Project` to a 32-bit float stereo WAV using the exact same
/// `daw_engine::AudioEngine` used in live playback.
#[allow(clippy::too_many_arguments)]
pub fn bounce_project_to_wav(
    project: &Project,
    audio_assets: &HashMap<AssetId, AudioBuffer>,
    soundfonts: &HashMap<AssetId, Arc<SoundFont>>,
    device_latencies: &HashMap<DeviceId, u32>,
    scanned_plugins: &[daw_plugins::ScannedPlugin],
    output_path: &Path,
    sample_rate: u32,
    tail_secs: f32,
    progress: &ExportProgress,
) -> Result<BounceReport, String> {
    let mut bounce_proj = project.clone();
    // Tracks whose plugins are not on this computer play their recording, if the project has one.
    crate::freeze::use_recordings_where_needed(&mut bounce_proj, audio_assets, |plugin_id, _| {
        !scanned_plugins.iter().any(|p| p.id == plugin_id)
    });
    // Live playback leaves out master effects that are missing. A file must not, without a word.
    let left_out = |d: &&daw_core::Device| bounce_proj.master.effects.iter().any(|b| b.id == d.id && b.bypassed && !d.bypassed);
    if let Some(d) = project.master.effects.iter().find(left_out) {
        let name = match &d.kind {
            DeviceKind::Clap { plugin_name, .. } => plugin_name.as_str(),
            _ => "an effect",
        };
        return Err(format!("The master effect '{name}' is not on this computer. Install it, or switch it off to export without it."));
    }

    // Instantiate external plugins BEFORE compiling the snapshot so PDC matches live playback,
    // and fail loudly instead of silently dropping unbypassed plugins.
    let mut hosted_plugins: Vec<crate::HostedPlugin> = Vec::new();
    let mut ext_payloads: Vec<(DeviceId, LiveProcessorPayload)> = Vec::new();
    let mut bounce_latencies = device_latencies.clone();
    let any_solo = bounce_proj.any_solo();

    let mut load_dev = |dev: &daw_core::Device, is_inst_slot: bool| -> Result<(), String> {
        if dev.bypassed {
            return Ok(());
        }
        let DeviceKind::Clap {
            plugin_id,
            plugin_name,
            state,
            param_values,
            ..
        } = &dev.kind
        else {
            return Ok(());
        };
        let meta = scanned_plugins
            .iter()
            .find(|p| p.id == *plugin_id)
            .ok_or_else(|| {
                format!(
                    "Cannot bounce: plugin '{plugin_name}' ({plugin_id}) is missing — scan Plugins or bypass/remove it."
                )
            })?;
        let (hosted, _params, proc) = crate::app_devices::load_external_plugin(
            meta,
            is_inst_slot && meta.is_instrument,
            sample_rate,
            state,
            param_values,
        )?;
        bounce_latencies.insert(dev.id, proc.latency_samples());
        ext_payloads.push((dev.id, LiveProcessorPayload::External(proc)));
        hosted_plugins.push(hosted);
        Ok(())
    };

    for track in &bounce_proj.tracks {
        if track.strip.muted || (any_solo && !track.solo) {
            continue;
        }
        if bounce_proj.frozen_tracks.iter().any(|f| f.active && f.track == track.id) {
            continue;
        }
        if let Some(inst) = &track.instrument {
            load_dev(inst, true)?;
        }
        for fx in &track.strip.effects {
            load_dev(fx, false)?;
        }
    }
    for fx in &bounce_proj.master.effects {
        load_dev(fx, false)?;
    }

    let tempo_map = bounce_proj.build_tempo_map();
    let end_tick = bounce_proj.song_end_tick(&tempo_map, sample_rate);
    let content_frames = tempo_map.tick_to_samples(end_tick, sample_rate);
    let tail_frames = (tail_secs.max(0.0) * sample_rate as f32).round() as u64;
    let total_frames = (content_frames + tail_frames).max(sample_rate as u64);

    let mut snap = ArrangementSnapshot::compile(&bounce_proj, sample_rate, audio_assets, &bounce_latencies);
    snap.loop_enabled = false; // from start to end once
    let snap = Arc::new(snap);

    let latency_frames = snap.song_latency();

    let mut engine = AudioEngine::new(sample_rate, Arc::new(AtomicBool::new(false)), None, None, None);
    let helpers = std::thread::available_parallelism().map_or(0, |n| n.get().saturating_sub(2)).min(6);
    engine.set_team(daw_engine::Team::new(helpers, true, || true));
    engine.set_snapshot_direct(snap.clone());

    for (dev_id, payload) in ext_payloads {
        engine.install_processor_direct(dev_id, payload);
    }

    // Install off-thread SoundFonts and drum pad buffers directly into the offline engine.
    for track in &bounce_proj.tracks {
        if let Some(inst) = &track.instrument {
            match &inst.kind {
                DeviceKind::SoundFont {
                    asset,
                    bank,
                    program,
                    volume,
                    pan,
                    expression,
                    reverb_send,
                    chorus_send,
                    ..
                } => {
                    if let Some(sf) = soundfonts.get(asset) {
                        let mut synth = build_soundfont_synth(sf, sample_rate, *bank, *program)?;
                        synth.process_midi_message(0, 0xB0, 7, *volume as i32);
                        synth.process_midi_message(0, 0xB0, 10, *pan as i32);
                        synth.process_midi_message(0, 0xB0, 11, *expression as i32);
                        synth.process_midi_message(0, 0xB0, 91, *reverb_send as i32);
                        synth.process_midi_message(0, 0xB0, 93, *chorus_send as i32);
                        engine.install_processor_direct(
                            inst.id,
                            LiveProcessorPayload::SoundFont(synth),
                        );
                    }
                }
                DeviceKind::DrumSampler { pads, pads_b, .. } => {
                    for (bank_offset, bank_pads) in [(0usize, pads), (daw_core::DRUM_PAD_COUNT, pads_b)] {
                        for pad in bank_pads {
                            if let Some(aid) = pad.asset
                                && let Some(buf) = audio_assets.get(&aid)
                            {
                                engine.install_processor_direct(
                                    inst.id,
                                    LiveProcessorPayload::DrumPad {
                                        pad_index: bank_offset + pad.index as usize,
                                        buffer: Some(daw_engine::PadBuffer {
                                            left: buf.left.clone(),
                                            right: buf.right.clone(),
                                        }),
                                    },
                                );
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    // Re-apply snapshot after installing SoundFont processors so saved bank, program,
    // CCs, and per-device gain trim override LiveProcessorPayload defaults cleanly.
    engine.set_snapshot_direct(snap);
    engine.set_playing(true);

    let spec = hound::WavSpec {
        channels: 2,
        sample_rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut writer = hound::WavWriter::create(output_path, spec)
        .map_err(|e| format!("Failed to create WAV {}: {e}", output_path.display()))?;

    let block = 256usize;
    let mut left = vec![0.0f32; block];
    let mut right = vec![0.0f32; block];
    let mut rendered = 0u64;
    let mut peak = 0.0f32;
    let mut sum_sq = 0.0f64;
    let mut loudness = daw_engine::LoudnessMeter::new(sample_rate);

    // Plugin delay compensation starts every track late by the same amount; leave that out so
    // exports and track stems begin exactly at bar 1.
    let mut lead_in = latency_frames;
    while lead_in > 0 {
        let take = lead_in.min(block);
        engine.process_planar(&mut left[..take], &mut right[..take]);
        lead_in -= take;
    }

    // Then until reverb and echoes have faded away.
    let longest = content_frames + u64::from(sample_rate) * 30;
    let mut quiet_for = 0u64;
    while rendered < total_frames || (tail_secs > 0.0 && quiet_for < u64::from(sample_rate) / 2 && rendered < longest) {
        if progress.is_cancelled() {
            return Err(EXPORT_CANCELLED.into());
        }
        progress.set_within((rendered as f64 / total_frames as f64).min(1.0));
        let take = total_frames.checked_sub(rendered).filter(|n| *n > 0).unwrap_or(block as u64).min(block as u64) as usize;
        engine.process_planar(&mut left[..take], &mut right[..take]);
        loudness.process(&left[..take], &right[..take]);
        let loudest = left[..take].iter().chain(&right[..take]).fold(0.0f32, |m, x| m.max(x.abs()));
        quiet_for = if loudest < 2.5e-4 { quiet_for + take as u64 } else { 0 }; // -72 dB
        for i in 0..take {
            let l = left[i];
            let r = right[i];
            peak = peak.max(l.abs()).max(r.abs());
            sum_sq += (l as f64) * (l as f64) + (r as f64) * (r as f64);
            writer
                .write_sample(l)
                .map_err(|e| format!("WAV write error: {e}"))?;
            writer
                .write_sample(r)
                .map_err(|e| format!("WAV write error: {e}"))?;
        }
        rendered += take as u64;
    }
    writer
        .finalize()
        .map_err(|e| format!("WAV finalize error: {e}"))?;
    drop(engine); // audio processors must go before the plugin instances that own them
    drop(hosted_plugins);

    let rms = (sum_sq / (rendered.max(1) * 2) as f64).sqrt() as f32;
    Ok(BounceReport {
        frames: rendered,
        sample_rate,
        peak,
        rms,
        lufs: loudness.integrated(),
        true_peak: loudness.true_peak(),
    })
}

/// Export a rendered WAV file to WAV (no-op copy), MP3 (320 kbps), AAC (`.m4a` / `.aac`, 256 kbps),
/// or FLAC using `ffmpeg` when available on `PATH`.
pub fn transcode_wav_for_export(
    wav_path: &Path,
    out_path: &Path,
    progress: &ExportProgress,
) -> Result<(), String> {
    let ext = out_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if ext == "wav" || ext.is_empty() {
        if wav_path != out_path {
            std::fs::copy(wav_path, out_path).map_err(|e| format!("WAV copy failed: {e}"))?;
        }
        return Ok(());
    }
    let mut cmd = std::process::Command::new("ffmpeg");
    cmd.arg("-nostdin").arg("-y").arg("-v").arg("error").arg("-i").arg(wav_path);
    match ext.as_str() {
        "mp3" => {
            cmd.args(["-codec:a", "libmp3lame", "-b:a", "320k"]);
        }
        "m4a" => {
            cmd.args(["-codec:a", "aac", "-b:a", "256k", "-movflags", "+faststart"]);
        }
        "aac" => {
            cmd.args(["-codec:a", "aac", "-b:a", "256k", "-f", "adts"]);
        }
        "flac" => {
            cmd.args(["-codec:a", "flac"]);
        }
        other => {
            return Err(format!(
                "Unsupported export format '.{other}' (use .wav, .mp3, .m4a, .aac, or .flac)"
            ));
        }
    }
    let mut child = cmd
        .arg(out_path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                "MP3/AAC/FLAC export requires 'ffmpeg' installed and on PATH.".to_string()
            } else {
                format!("Failed to launch ffmpeg: {e}")
            }
        })?;
    while matches!(child.try_wait(), Ok(None)) {
        if progress.is_cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(EXPORT_CANCELLED.into());
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    let output = child
        .wait_with_output()
        .map_err(|e| format!("ffmpeg export failed: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("ffmpeg export failed: {}", stderr.trim()));
    }
    Ok(())
}

/// Bounce a project directly to `.wav`, `.mp3`, `.m4a`, `.aac`, or `.flac` based on `out_path` extension.
#[allow(clippy::too_many_arguments)]
pub fn bounce_project_to_path(
    project: &Project,
    audio_assets: &HashMap<AssetId, AudioBuffer>,
    soundfonts: &HashMap<AssetId, Arc<rustysynth::SoundFont>>,
    device_latencies: &HashMap<DeviceId, u32>,
    scanned_plugins: &[daw_plugins::ScannedPlugin],
    out_path: &Path,
    sample_rate: u32,
    tail_seconds: f32,
    progress: &ExportProgress,
) -> Result<BounceReport, String> {
    let is_wav = out_path
        .extension()
        .and_then(|e| e.to_str())
        .is_none_or(|e| e.eq_ignore_ascii_case("wav"));
    write_then_replace(out_path, |part| {
        let render = |to: &Path| {
            bounce_project_to_wav(
                project,
                audio_assets,
                soundfonts,
                device_latencies,
                scanned_plugins,
                to,
                sample_rate,
                tail_seconds,
                progress,
            )
        };
        if is_wav {
            return render(part);
        }
        // Rendered beside the target rather than in /tmp, which is often kept in memory.
        let tmp_wav = part.with_extension("render.wav");
        let rep = render(&tmp_wav)
            .and_then(|rep| transcode_wav_for_export(&tmp_wav, part, progress).map(|_| rep));
        let _ = std::fs::remove_file(&tmp_wav);
        rep
    })
}

/// Bounce each audible track individually into numbered stem files (`01-track-name.<ext>`).
#[allow(clippy::too_many_arguments)]
pub fn bounce_project_stems(
    project: &Project,
    audio_assets: &HashMap<AssetId, AudioBuffer>,
    soundfonts: &HashMap<AssetId, Arc<rustysynth::SoundFont>>,
    device_latencies: &HashMap<DeviceId, u32>,
    scanned_plugins: &[daw_plugins::ScannedPlugin],
    out_dir: &Path,
    sample_rate: u32,
    tail_secs: f32,
    format_ext: &str,
    progress: &ExportProgress,
) -> Result<Vec<std::path::PathBuf>, String> {
    std::fs::create_dir_all(out_dir).map_err(|e| format!("Create stem dir failed: {e}"))?;
    let any_solo = project.any_solo();
    let ext = format_ext.trim().trim_start_matches('.').to_ascii_lowercase();
    let ext = if ext.is_empty() { "wav".to_string() } else { ext };
    let mut written = Vec::new();
    let total = project.tracks.iter().filter(|t| !t.strip.muted && (!any_solo || t.solo)).count();

    for (idx, tr) in project.tracks.iter().enumerate() {
        if tr.strip.muted || (any_solo && !tr.solo) {
            continue;
        }
        progress.start_file(written.len(), total);
        let mut isolated = project.clone();
        for t in &mut isolated.tracks {
            t.solo = t.id == tr.id;
            t.strip.muted = t.id != tr.id;
        }
        let safe_name: String = tr
            .name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect::<String>()
            .trim_matches('-')
            .to_ascii_lowercase();
        let slug = if safe_name.is_empty() {
            format!("track-{}", idx + 1)
        } else {
            safe_name
        };
        let dest = out_dir.join(format!("{:02}-{slug}.{ext}", idx + 1));
        bounce_project_to_path(
            &isolated,
            audio_assets,
            soundfonts,
            device_latencies,
            scanned_plugins,
            &dest,
            sample_rate,
            tail_secs,
            progress,
        )?;
        written.push(dest);
    }
    if written.is_empty() {
        return Err("No audible tracks available to bounce as stems".into());
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::{
        Asset, AssetKind, AssetLocation, AutomationCurve, AutomationLane, AutomationPoint, Clip,
        ClipId, ParamId, Tick, Track,
    };

    #[test]
    fn decode_wav_and_resample_44k_to_48k() {
        let dir = tempfile::tempdir().unwrap();
        let wav_path = dir.path().join("tone_44k.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 44_100,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(&wav_path, spec).unwrap();
        for i in 0..4_410 {
            let s = (i as f32 * 440.0 * std::f32::consts::TAU / 44_100.0).sin() * 0.5;
            w.write_sample((s * i16::MAX as f32) as i16).unwrap();
        }
        w.finalize().unwrap();

        let decoded = decode_audio_file(&wav_path, 48_000).unwrap();
        assert_eq!(decoded.source_sample_rate, 44_100);
        assert_eq!(decoded.source_frames, 4_410);
        let len = decoded.buffer.len();
        assert!((len as i64 - 4_800).abs() <= 4, "expected ~4800 frames, got {len}");
        assert!(!decoded.peaks.buckets.is_empty());
    }

    #[test]
    fn transcode_wav_to_mp3_and_aac_if_ffmpeg_present() {
        if std::process::Command::new("ffmpeg").arg("-version").output().is_err() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("src.wav");
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut w = hound::WavWriter::create(&wav, spec).unwrap();
        for i in 0..24_000 {
            let s = (i as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.25;
            w.write_sample(s).unwrap();
            w.write_sample(s).unwrap();
        }
        w.finalize().unwrap();
        for ext in ["mp3", "m4a", "aac", "flac"] {
            let out = dir.path().join(format!("out.{ext}"));
            transcode_wav_for_export(&wav, &out, &ExportProgress::default()).unwrap_or_else(|e| panic!("{ext} failed: {e}"));
            let meta = std::fs::metadata(&out).unwrap();
            assert!(meta.len() > 1000, "{ext} output suspiciously small: {}", meta.len());
        }
    }

    #[test]
    fn double_bounce_is_bit_identical_with_synth_audio_and_automation() {
        let mut proj = Project::new_starter();
        let mut ids = proj.next_id_gen();
        let aid = ids.asset();
        let audio_frames = 24_000usize;
        let mono: Vec<f32> = (0..audio_frames)
            .map(|i| (i as f32 * 220.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.2)
            .collect();
        let buf = AudioBuffer::from_mono(mono);
        proj.assets.push(Asset {
            id: aid,
            location: AssetLocation::Project { path: "assets/test.wav".into() },
            kind: AssetKind::Audio { sample_rate: 48_000, frames: audio_frames as u64 },
        });
        let audio_tid = ids.track();
        proj.tracks.push(Track {
            id: audio_tid,
            name: "Imported Audio".into(),
            strip: Default::default(),
            solo: false,
            instrument: None,
            clips: vec![Clip::Audio {
                id: ClipId(ids.alloc()),
                name: "Test Tone".into(),
                start: Tick::from_beats(1),
                asset: aid,
                source_offset: 0,
                source_length: audio_frames as u64,
                fade_in_ticks: Tick::ZERO,
                fade_out_ticks: Tick::ZERO,
                fade_in_curve: AutomationCurve::Linear,
                fade_out_curve: AutomationCurve::Linear,
                loop_enabled: false,
                gain_db: 0.0,
                automation: Vec::new(),
                reversed: false,
            }],
            automation: vec![AutomationLane {
                target: ParamId::TrackGain(audio_tid),
                points: vec![
                    AutomationPoint { tick: Tick::ZERO, value: -12.0, curve: AutomationCurve::Linear },
                    AutomationPoint { tick: Tick::from_beats(4), value: 0.0, curve: AutomationCurve::Linear },
                ],
                mode: daw_core::AutomationMode::Absolute,
            }],
            color_index: 1,
            locked: false,
        });

        let mut assets = HashMap::new();
        assets.insert(aid, buf);
        let dir = tempfile::tempdir().unwrap();
        let wav1 = dir.path().join("bounce1.wav");
        let wav2 = dir.path().join("bounce2.wav");

        let r1 = bounce_project_to_wav(&proj, &assets, &HashMap::new(), &HashMap::new(), &[], &wav1, 48_000, 0.5, &ExportProgress::default()).unwrap();
        let r2 = bounce_project_to_wav(&proj, &assets, &HashMap::new(), &HashMap::new(), &[], &wav2, 48_000, 0.5, &ExportProgress::default()).unwrap();
        assert!(r1.peak > 0.05);
        assert_eq!(r1.frames, r2.frames);
        assert_eq!(
            std::fs::read(&wav1).unwrap(),
            std::fs::read(&wav2).unwrap(),
            "two bounces of the same project must match byte-for-byte!"
        );
    }

    #[test]
    fn bounce_stems_writes_one_file_per_audible_track() {
        use daw_core::TrackId;
        let mut proj = Project::new_starter();
        let mut second = proj.tracks[0].clone();
        second.id = TrackId(99);
        second.name = "Muted Track".into();
        second.strip.muted = true;
        if let Some(inst) = &mut second.instrument {
            inst.id = DeviceId(99);
        }
        proj.tracks.push(second);

        let dir = tempfile::tempdir().unwrap();
        let stems = bounce_project_stems(
            &proj,
            &HashMap::new(),
            &HashMap::new(),
            &HashMap::new(),
            &[],
            dir.path(),
            48_000,
            0.25,
            "wav",
            &ExportProgress::default(),
        )
        .unwrap();
        assert_eq!(stems.len(), 1);
        assert!(stems[0].file_name().unwrap().to_string_lossy().starts_with("01-synth-lead"));
        assert!(std::fs::metadata(&stems[0]).unwrap().len() > 1000);
    }

    #[test]
    fn cancelled_export_keeps_the_old_file_and_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("song.wav");
        std::fs::write(&out, b"earlier export").unwrap();
        let proj = Project::new_starter();
        let run = |progress: &ExportProgress| {
            let none = HashMap::new();
            bounce_project_to_path(&proj, &none, &HashMap::new(), &HashMap::new(), &[], &out, 48_000, 0.1, progress)
        };
        let cancelled = ExportProgress::default();
        cancelled.cancel();
        assert_eq!(run(&cancelled).unwrap_err(), EXPORT_CANCELLED);
        assert_eq!(std::fs::read(&out).unwrap(), b"earlier export");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);

        run(&ExportProgress::default()).unwrap();
        assert!(std::fs::metadata(&out).unwrap().len() > 1000);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn bounce_fails_loudly_on_missing_active_external_plugin() {
        let mut proj = Project::new_starter();
        proj.master.effects.push(daw_core::Device {
            id: DeviceId(777),
            bypassed: false,
            kind: DeviceKind::Clap {
                plugin_id: "org.test.missing".into(),
                format: daw_core::PluginFormat::Clap,
                plugin_name: "Ghost Reverb".into(),
                state: Vec::new(),
                param_values: Vec::new(),
            },
        });
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out.wav");
        let err = bounce_project_to_wav(&proj, &HashMap::new(), &HashMap::new(), &HashMap::new(), &[], &out, 48_000, 0.25, &ExportProgress::default())
            .expect_err("bounce must not silently drop an unbypassed missing plugin");
        assert!(err.contains("Ghost Reverb"), "unexpected error: {err}");

        proj.master.effects[0].bypassed = true;
        bounce_project_to_wav(&proj, &HashMap::new(), &HashMap::new(), &HashMap::new(), &[], &out, 48_000, 0.25, &ExportProgress::default())
            .expect("bypassed missing plugin should not block bounce");
    }

    #[test]
    fn resample_stereo_preserves_impulse_alignment_and_downmixes_6ch() {
        let dir = tempfile::tempdir().unwrap();
        let imp = dir.path().join("imp_44k.wav");
        let spec = hound::WavSpec { channels: 1, sample_rate: 44_100, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
        let mut w = hound::WavWriter::create(&imp, spec).unwrap();
        for i in 0..200 {
            w.write_sample(if i == 100 { 1.0f32 } else { 0.0f32 }).unwrap();
        }
        w.finalize().unwrap();
        let dec = decode_audio_file(&imp, 48_000).unwrap();
        let (max_idx, max_val) = dec.buffer.left.iter().enumerate().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).unwrap();
        let expected = (100.0f64 * 48_000.0 / 44_100.0).round() as i64;
        assert!((max_idx as i64 - expected).abs() <= 2, "expected peak near {expected}, got {max_idx} (val={max_val})");

        let surr = dir.path().join("center_only_6ch.wav");
        let spec6 = hound::WavSpec { channels: 6, sample_rate: 48_000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut w6 = hound::WavWriter::create(&surr, spec6).unwrap();
        for _ in 0..500 {
            for ch in 0..6 {
                w6.write_sample(if ch == 2 { 20_000i16 } else { 0i16 }).unwrap();
            }
        }
        w6.finalize().unwrap();
        let dec6 = decode_audio_file(&surr, 48_000).unwrap();
        assert!(dec6.buffer.left.iter().fold(0.0f32, |m, x| m.max(x.abs())) > 0.3);
    }
}
