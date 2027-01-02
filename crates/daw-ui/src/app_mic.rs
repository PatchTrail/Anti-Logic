//! Live microphone / audio-input arming, metering, non-blocking capture polling,
//! WAV take commit (32-bit float, auto-resampled to project sample rate), and the
//! collapsible dark studio Mic bar UI.

use crate::icons::{IconKind, icon};
use crate::timeline::WaveformPeaks;
use crate::types::Message;
use crate::widgets::{MeterProgram, peak_db_label};
use crate::*;
use iced::widget::canvas::Canvas;
use iced::widget::{button, container, pick_list, row, slider, space, text};
use iced::{Alignment, Element, Length};

pub(crate) struct PreparedMicTake {
    pub(crate) rel_path: String,
    pub(crate) sample_rate: u32,
    pub(crate) buffer: AudioBuffer,
    pub(crate) peaks: WaveformPeaks,
    pub(crate) duration_sec: f32,
    pub(crate) peak: f32,
}

/// Pure helper that converts captured interleaved PCM into planar stereo resampled to
/// `target_sr`, writes a 32-bit float WAV under `session_dir/assets/`, and builds the
/// engine `AudioBuffer` + timeline `WaveformPeaks`.
pub(crate) fn prepare_and_write_mic_take(
    session_dir: &std::path::Path,
    take_number: u32,
    interleaved: &[f32],
    src_sr: u32,
    src_channels: u16,
    target_sr: u32,
) -> Result<PreparedMicTake, String> {
    if interleaved.is_empty() {
        return Err("No audio samples captured from microphone".into());
    }
    let (mono_l, mono_r) = daw_audio::interleaved_to_stereo(interleaved, src_channels);
    if mono_l.is_empty() {
        return Err("Captured zero complete audio frames".into());
    }
    let (left, right) = if src_sr != target_sr {
        audio_files::resample_stereo(&mono_l, &mono_r, src_sr, target_sr)?
    } else {
        (mono_l, mono_r)
    };
    let frames = left.len().min(right.len());
    if frames == 0 {
        return Err("Resampled take is empty".into());
    }
    let rel_path = format!("assets/mic-take-{take_number}.wav");
    let full_path = session_dir.join(&rel_path);
    audio_files::write_stereo_wav_f32(&full_path, &left, &right, target_sr)?;
    let peak = left
        .iter()
        .chain(right.iter())
        .fold(0.0f32, |acc, &s| acc.max(s.abs()));
    let peaks = WaveformPeaks::from_stereo(&left, &right, 256);
    let buffer = AudioBuffer::from_vecs(left, right);
    Ok(PreparedMicTake {
        rel_path,
        sample_rate: target_sr,
        buffer,
        peaks,
        duration_sec: frames as f32 / target_sr.max(1) as f32,
        peak,
    })
}

/// First take number after `last` whose file neither exists nor is used by the project, so
/// recording into a reopened song never overwrites an earlier take.
pub(crate) fn next_take_number(session_dir: &std::path::Path, assets: &[Asset], last: u32) -> u32 {
    let mut n = last + 1;
    loop {
        let rel = format!("assets/mic-take-{n}.wav");
        let used = assets
            .iter()
            .any(|a| matches!(&a.location, AssetLocation::Project { path } if *path == rel));
        if !used && !session_dir.join(&rel).exists() {
            return n;
        }
        n += 1;
    }
}

/// Compute `(aligned_start_tick, source_offset_frames, source_length_frames)` for a recorded
/// mic take after applying user-configured `offset_ms` latency compensation (`-100..=+100 ms`).
pub(crate) fn align_mic_take_timing(
    start_tick: Tick,
    offset_ms: f32,
    tempo_map: &TempoMap,
    sample_rate: u32,
    total_frames: u64,
) -> (Tick, u64, u64) {
    if total_frames == 0 || !offset_ms.is_finite() || offset_ms.abs() < 0.05 {
        return (start_tick, 0, total_frames);
    }
    let sr = sample_rate.max(1) as f64;
    let start_sample = tempo_map.tick_to_samples(start_tick, sample_rate) as i64;
    let delta_samples = (f64::from(offset_ms) * 0.001 * sr).round() as i64;
    let shifted = start_sample + delta_samples;
    if shifted >= 0 {
        (
            tempo_map.samples_to_tick(shifted as u64, sample_rate),
            0,
            total_frames,
        )
    } else {
        let trim = (-shifted) as u64;
        if trim >= total_frames {
            (Tick::ZERO, total_frames.saturating_sub(1), 1)
        } else {
            (Tick::ZERO, trim, total_frames - trim)
        }
    }
}

impl TaktApp {
    pub(crate) fn refresh_mic_devices(&mut self) {
        let mut devs = vec!["System Default".to_string()];
        for name in daw_audio::list_input_devices() {
            if !devs.contains(&name) {
                devs.push(name);
            }
        }
        self.mic_devices = devs;
    }

    pub(crate) fn selected_mic_label(&self) -> String {
        self.app_config
            .preferred_input_device
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "System Default".into())
    }

    fn open_mic_stream(&mut self) -> Result<(), String> {
        let pref = self.app_config.preferred_input_device.as_deref();
        let gain_lin = daw_core::db_to_linear(self.app_config.mic_input_gain_db);
        let mon_ring = self.audio.as_ref().map(|a| a.monitor_ring());
        if let Some(mr) = &mon_ring {
            let target = self.mic_target();
            mr.set_target_track(target);
            mr.set_enabled(self.mic_monitor_on);
            mr.set_gain_linear(1.0);
        }
        match daw_audio::AudioInputRecorder::start(pref, gain_lin, mon_ring) {
            Ok(rec) => {
                self.mic_rec_sr = rec.sample_rate();
                self.mic_rec_channels = rec.channels();
                let label = rec.device_name().to_string();
                let sr = rec.sample_rate();
                let ch = rec.channels();
                self.mic_input = Some(rec);
                self.notice = format!("Mic ready: {label} ({} kHz, {ch}ch)", sr / 1000);
                Ok(())
            }
            Err(e) => {
                self.mic_armed = false;
                self.mic_input = None;
                self.notice = format!("Mic error: {e}");
                Err(e)
            }
        }
    }

    pub(crate) fn set_mic_gain_db(&mut self, gain_db: f32) {
        let clamped = gain_db.clamp(-12.0, 18.0);
        self.app_config.mic_input_gain_db = clamped;
        let _ = config::save_config(&self.app_config);
        if let Some(rec) = &self.mic_input {
            rec.set_gain_linear(daw_core::db_to_linear(clamped));
        }
    }

    pub(crate) fn toggle_mic_monitor(&mut self) {
        self.mic_monitor_on = !self.mic_monitor_on;
        if let Some(a) = &self.audio {
            a.monitor_ring().set_enabled(self.mic_monitor_on);
        }
        self.notice = if self.mic_monitor_on {
            "Mic Monitor ON — use headphones to avoid feedback!".into()
        } else {
            "Mic Monitor OFF".into()
        };
    }

    pub(crate) fn toggle_mic_bar(&mut self) {
        self.mic_bar_open = !self.mic_bar_open;
        if self.mic_bar_open {
            if self.mic_devices.len() <= 1 {
                self.refresh_mic_devices();
            }
        } else if !self.mic_armed && !self.mic_rec_active {
            self.mic_input = None;
            self.mic_level = 0.0;
        }
    }

    pub(crate) fn toggle_mic_arm(&mut self) {
        if self.mic_armed {
            if self.mic_rec_active {
                self.finish_mic_recording();
            }
            self.mic_armed = false;
            self.mic_input = None;
            self.mic_level = 0.0;
            self.armed_tracks.retain(|&tid| self.project.tracks.iter().any(|t| t.id == tid && t.instrument.is_some()));
            self.invalidate_timeline();
            self.notice = "Mic disarmed (device released)".into();
        } else {
            self.mic_bar_open = true;
            if self.mic_devices.len() <= 1 {
                self.refresh_mic_devices();
            }
            self.mic_armed = true;
            let _ = self.open_mic_stream();
        }
    }

    pub(crate) fn select_mic_device(&mut self, name: String) {
        let pref = if name == "System Default" {
            None
        } else {
            Some(name.clone())
        };
        self.app_config.preferred_input_device = pref;
        let _ = config::save_config(&self.app_config);
        if self.mic_armed && !self.mic_rec_active {
            self.mic_input = None;
            let _ = self.open_mic_stream();
        } else {
            self.notice = format!("Mic input set to {name}");
        }
    }

    pub(crate) fn begin_mic_recording(&mut self) {
        if self.mic_input.is_none() && self.open_mic_stream().is_err() {
            return;
        }
        // Drain stale audio buffered before Record was pressed so the take starts cleanly on the beat.
        if let Some(rec) = &mut self.mic_input {
            rec.drain_into(None);
            self.mic_rec_sr = rec.sample_rate();
            self.mic_rec_channels = rec.channels();
            self.mic_rec_dropped = rec.dropped_samples();
        }
        // Record onto the armed or selected Audio track; otherwise auto-create a dedicated Mic Vocal track.
        self.mic_auto_created_track = None;
        let target_tid = self
            .mic_target()
            .filter(|tid| {
                self.project
                    .tracks
                    .iter()
                    .any(|t| t.id == *tid && t.instrument.is_none() && !t.locked)
            })
            .unwrap_or_else(|| {
                let before = self.project.clone();
                let tid = self.ids.track();
                let color_index = (self.project.tracks.len() % 8) as u8;
                self.project.tracks.push(Track {
                    id: tid,
                    name: format!("Mic Vocal {}", self.mic_take_counter + 1),
                    strip: daw_core::ChannelStrip::default(),
                    solo: false,
                    instrument: None,
                    clips: Vec::new(),
                    automation: Vec::new(),
                    color_index,
                    locked: false,
                });
                self.selected_track = Some(tid);
                self.mic_auto_created_track = Some(tid);
                self.sync_drafts();
                self.commit_edit("Add Mic Audio Track", before);
                self.invalidate_timeline();
                tid
            });

        self.mic_rec_target_track = Some(target_tid);
        if let Some(a) = &self.audio {
            a.monitor_ring().set_target_track(Some(target_tid));
        }
        self.mic_rec_start_tick = self.current_tick();
        self.mic_rec_loop = self.project.loop_enabled.then(|| {
            let at = |t| self.tempo_map.tick_to_samples(t, self.sample_rate);
            (at(self.project.loop_start), at(self.project.loop_end))
        });
        self.mic_rec_buffer.clear();
        self.mic_live_bins.clear();
        self.mic_rec_active = true;
        self.notice = "Recording microphone… Press Stop or R to commit WAV clip".into();
    }

    pub(crate) fn poll_mic_tick(&mut self) {
        let Some(rec) = &mut self.mic_input else {
            self.mic_level *= 0.80;
            self.mic_peak_hold *= 0.90;
            return;
        };
        let p = rec.take_peak();
        self.mic_level = p.max(self.mic_level * 0.82);
        self.mic_peak_hold = p.max(self.mic_peak_hold * 0.96);
        if self.mic_rec_active {
            let prev_len = self.mic_rec_buffer.len();
            rec.drain_into(Some(&mut self.mic_rec_buffer));
            if self.mic_rec_buffer.len() > prev_len {
                let slice = &self.mic_rec_buffer[prev_len..];
                let chunk_pk = slice.iter().fold(0.0f32, |acc, &s| acc.max(s.abs()));
                if self.mic_live_bins.len() >= 256 {
                    // Downsample rolling preview by 2x so the entire live take remains visible.
                    let mut compacted = Vec::with_capacity(128);
                    for pair in self.mic_live_bins.chunks(2) {
                        let m = pair.iter().copied().fold(0.0f32, f32::max);
                        compacted.push(m);
                    }
                    self.mic_live_bins = compacted;
                }
                self.mic_live_bins.push(chunk_pk);
            }
        } else {
            rec.drain_into(None);
        }
    }

    pub(crate) fn finish_mic_recording(&mut self) {
        if !self.mic_rec_active {
            return;
        }
        self.mic_rec_active = false;
        self.mic_live_bins.clear();
        if let Some(a) = &self.audio {
            let fallback = self.mic_target();
            a.monitor_ring().set_target_track(fallback);
        }
        let dropped_delta = if let Some(rec) = &mut self.mic_input {
            rec.drain_into(Some(&mut self.mic_rec_buffer));
            rec.dropped_samples().saturating_sub(self.mic_rec_dropped)
        } else {
            0
        };
        let auto_tid = self.mic_auto_created_track.take();
        let cleanup_empty_auto = |app: &mut Self| {
            if let Some(tid) = auto_tid
                && let Some(pos) = app
                    .project
                    .tracks
                    .iter()
                    .position(|t| t.id == tid && t.clips.is_empty())
            {
                app.project.tracks.remove(pos);
                app.selected_track = app.project.tracks.last().map(|t| t.id);
                app.undo.discard_last("Add Mic Audio Track");
                app.heal_selection();
                app.sync_drafts();
                app.compile_and_send_snapshot();
                app.invalidate_timeline();
            }
        };
        let raw = std::mem::take(&mut self.mic_rec_buffer);
        if raw.is_empty() {
            cleanup_empty_auto(self);
            self.notice = "Mic take was empty — nothing recorded".into();
            return;
        }
        if self.project_folder.is_none() {
            match project_io::create_session_dir(&self.project.name) {
                Ok(dir) => self.project_folder = Some(dir),
                Err(e) => {
                    cleanup_empty_auto(self);
                    self.notice = format!("Mic save failed: {e}");
                    return;
                }
            }
        }
        let session_dir = self.project_folder.clone().unwrap();
        let take_num = next_take_number(&session_dir, &self.project.assets, self.mic_take_counter);
        let prepared = match prepare_and_write_mic_take(
            &session_dir,
            take_num,
            &raw,
            self.mic_rec_sr.max(8_000),
            self.mic_rec_channels.max(1),
            self.sample_rate,
        ) {
            Ok(p) => p,
            Err(e) => {
                cleanup_empty_auto(self);
                self.notice = format!("Mic take failed: {e}");
                return;
            }
        };
        self.mic_take_counter = take_num;
        let frames = prepared.buffer.len() as u64;
        let before = self.project.clone();
        let aid = self.ids.asset();
        let target_tid = self
            .mic_rec_target_track
            .filter(|id| {
                self.project
                    .tracks
                    .iter()
                    .any(|t| t.id == *id && t.instrument.is_none() && !t.locked)
            });
        // Track deleted or locked while recording: keep the take on a new track of its own.
        let tid = target_tid.unwrap_or_else(|| {
            let tid = self.ids.track();
            self.project.tracks.push(Track {
                id: tid,
                name: format!("Mic Vocal {take_num}"),
                strip: daw_core::ChannelStrip::default(),
                solo: false,
                instrument: None,
                clips: Vec::new(),
                automation: Vec::new(),
                color_index: (self.project.tracks.len() % 8) as u8,
                locked: false,
            });
            tid
        });

        self.project.assets.push(Asset {
            id: aid,
            location: AssetLocation::Project {
                path: prepared.rel_path.clone(),
            },
            kind: AssetKind::Audio {
                sample_rate: prepared.sample_rate,
                frames,
            },
        });
        self.audio_assets.insert(aid, prepared.buffer);
        self.peaks.insert(aid, prepared.peaks);

        let mut started = self.tempo_map.tick_to_samples(self.mic_rec_start_tick, self.sample_rate);
        // The singer follows what is heard, which is a little behind the playhead.
        let offset_ms = self.app_config.mic_latency_offset_ms.clamp(-100.0, 100.0)
            - self.song_latency as f32 * 1000.0 / self.sample_rate as f32;
        let delay = (f64::from(offset_ms) * 0.001 * f64::from(self.sample_rate)) as i64;
        let rounds = match self.mic_rec_loop {
            Some((from, to)) if from < to => {
                if started >= to {
                    started = from; // playing from behind the loop jumps to its start
                    self.mic_rec_start_tick = self.tempo_map.samples_to_tick(from, self.sample_rate);
                }
                let start = started as i64 + delay;
                if start + frames as i64 > to as i64 {
                    takes::loop_takes(aid, frames, start, (from, to), self.sample_rate)
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        };
        let take_name = format!("Mic Take {take_num}");
        let (takes, origin) = if !rounds.is_empty() {
            (rounds, self.mic_rec_loop.map_or(0, |l| l.0 as i64))
        } else {
            let (start, from, frames) = align_mic_take_timing(
                self.mic_rec_start_tick,
                offset_ms,
                &self.tempo_map,
                self.sample_rate,
                frames,
            );
            let start = self.tempo_map.tick_to_samples(start, self.sample_rate) as i64;
            (vec![daw_core::Take { asset: aid, from, frames, at: 0 }], start)
        };
        let rounds = takes.len();
        let Some(cid) = self.place_recording(tid, takes, origin, &take_name) else {
            return;
        };
        let count = self
            .project
            .tracks
            .iter()
            .flat_map(|t| &t.clips)
            .find(|c| c.id() == cid)
            .and_then(|c| self.clip_takes(c))
            .map_or(1, |(n, _)| n);
        self.selected_track = Some(tid);
        self.selected_clip = Some(cid);
        self.heal_selection();
        self.sync_drafts();
        self.commit_edit("Record Mic Audio", before);
        self.invalidate_timeline();
        if count > 1 {
            self.notice = format!(
                "Recorded {rounds} take(s), {count} in total. Cut the clip and pick the best take for each part in Instrument & FX"
            );
        } else if dropped_delta > 0 {
            self.notice = format!(
                "Saved Mic Take {take_num} ({:.1}s, peak {}, {dropped_delta} dropped samples)",
                prepared.duration_sec,
                peak_db_label(prepared.peak)
            );
        } else {
            self.notice = format!(
                "Saved Mic Take {take_num} ({:.1}s, peak {}) — ready for FX / Hum-to-MIDI",
                prepared.duration_sec,
                peak_db_label(prepared.peak)
            );
        }
    }
}

pub(crate) fn render_mic_bar<'a>(
    mic_armed: bool,
    mic_rec_active: bool,
    mic_monitor_on: bool,
    mic_gain_db: f32,
    mic_level: f32,
    mic_peak_hold: f32,
    mic_devices: &'a [String],
    selected_device: String,
    captured_sec: f32,
) -> Element<'a, Message> {
    let arm_label = if mic_rec_active {
        format!("REC {:.1}s", captured_sec)
    } else if mic_armed {
        "ARMED".into()
    } else {
        "Arm Mic".into()
    };

    let dev_pick = pick_list(mic_devices, Some(selected_device), Message::SelectMicDevice)
        .style(theme::pick_list_style)
        .menu_style(theme::menu_style)
        .text_size(11.5)
        .width(Length::Fixed(185.0));

    let meter_color = if mic_peak_hold > 0.95 {
        theme::accent_red()
    } else if mic_peak_hold > 0.72 {
        theme::accent_yellow()
    } else {
        theme::lcd_teal()
    };

    let left = row![
        button(
            row![
                icon(
                    IconKind::Mic,
                    12.0,
                    if mic_armed || mic_rec_active {
                        iced::Color::WHITE
                    } else {
                        theme::accent_red()
                    }
                ),
                text(arm_label).size(11.5),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        )
        .style(if mic_armed || mic_rec_active {
            theme::btn_red
        } else {
            theme::btn_control
        })
        .padding([4, 9])
        .on_press(Message::ToggleMicArm),
        text("IN:").size(11.0).color(theme::text_muted()),
        dev_pick,
        button(text("↻").size(11.5))
            .style(theme::btn_neutral)
            .padding([3, 6])
            .on_press(Message::RefreshMicDevices),
        text(format!("GAIN {mic_gain_db:+.0}dB"))
            .size(11.0)
            .font(theme::FONT_NUMBERS)
            .color(theme::text_secondary())
            .width(Length::Fixed(64.0)),
        slider(-12.0..=18.0, mic_gain_db, Message::SetMicGainDb)
            .step(0.5_f32)
            .width(Length::Fixed(72.0))
            .style(theme::slider_style(theme::lcd_teal())),
        button(text(if mic_monitor_on { "Monitor ON" } else { "Monitor" }).size(11.0))
            .style(move |th, st| {
                if mic_monitor_on {
                    theme::btn_cycle(true)(th, st)
                } else {
                    theme::btn_control(th, st)
                }
            })
            .padding([3, 7])
            .on_press(Message::ToggleMicMonitor),
        Canvas::new(MeterProgram {
            peak_l: mic_level,
            peak_r: mic_level,
        })
        .width(Length::Fixed(88.0))
        .height(Length::Fixed(16.0)),
        text(peak_db_label(mic_peak_hold))
            .size(11.0)
            .font(theme::FONT_NUMBERS)
            .color(meter_color)
            .width(Length::Fixed(54.0)),
    ]
    .spacing(5)
    .align_y(Alignment::Center);

    let hint = text(if mic_monitor_on {
        "Headphones ON · Stop writes 32-bit WAV"
    } else {
        "Use headphones for Mon · Stop writes WAV"
    })
    .size(11.0)
    .color(if mic_monitor_on {
        theme::accent_yellow()
    } else {
        theme::text_muted()
    });

    container(
        row![left, space::horizontal(), hint]
            .spacing(8)
            .align_y(Alignment::Center),
    )
    .padding([4, 10])
    .width(Length::Fill)
    .style(theme::topbar_style)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn take_numbers_never_reuse_existing_recordings() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("assets")).unwrap();
        assert_eq!(next_take_number(dir.path(), &[], 0), 1);
        std::fs::write(dir.path().join("assets/mic-take-1.wav"), b"x").unwrap();
        let referenced = Asset {
            id: daw_core::AssetId(1),
            location: AssetLocation::Project { path: "assets/mic-take-2.wav".into() },
            kind: AssetKind::Audio { sample_rate: 48_000, frames: 1 },
        };
        assert_eq!(next_take_number(dir.path(), &[referenced], 0), 3);
    }

    #[test]
    fn prepare_and_write_mic_take_resamples_and_roundtrips_wav() {
        let dir = tempfile::tempdir().unwrap();
        let src_sr = 44_100u32;
        let dst_sr = 48_000u32;
        let frames = src_sr as usize / 2; // 0.5 s mono 440 Hz sine
        let mono: Vec<f32> = (0..frames)
            .map(|i| (std::f32::consts::TAU * 440.0 * i as f32 / src_sr as f32).sin() * 0.4)
            .collect();

        let take = prepare_and_write_mic_take(dir.path(), 1, &mono, src_sr, 1, dst_sr).unwrap();
        assert_eq!(take.rel_path, "assets/mic-take-1.wav");
        assert_eq!(take.sample_rate, dst_sr);
        assert!((take.duration_sec - 0.5).abs() < 0.02);
        assert!((take.peak - 0.4).abs() < 0.03);
        assert!(dir.path().join(&take.rel_path).exists());
        assert_eq!(take.buffer.left.len(), take.buffer.right.len());

        // Reload through the standard import decoder and confirm clean 440 Hz pitch.
        let dec = audio_files::decode_audio_file(&dir.path().join(&take.rel_path), dst_sr).unwrap();
        let start = dst_sr as usize / 10;
        let end = start + dst_sr as usize / 4;
        let mut first: Option<f32> = None;
        let mut last: Option<f32> = None;
        let mut crossings = 0usize;
        for i in (start + 1)..end {
            if dec.buffer.left[i - 1] <= 0.0 && dec.buffer.left[i] > 0.0 {
                let frac = (-dec.buffer.left[i - 1]) / (dec.buffer.left[i] - dec.buffer.left[i - 1]).max(1e-12);
                let pos = (i - 1) as f32 + frac;
                if first.is_none() {
                    first = Some(pos);
                }
                last = Some(pos);
                crossings += 1;
            }
        }
        let hz = match (first, last) {
            (Some(a), Some(b)) if crossings >= 2 && b > a => (crossings - 1) as f32 * dst_sr as f32 / (b - a),
            _ => crossings as f32 * dst_sr as f32 / (end - start) as f32,
        };
        assert!((hz - 440.0).abs() < 4.0, "expected ~440 Hz, got {hz:.2} Hz");
    }

    #[test]
    fn align_mic_take_timing_handles_positive_negative_and_bar1_clamp() {
        let tm = TempoMap::from_events(&[daw_core::TempoEvent {
            tick: Tick::ZERO,
            bpm: 120.0,
        }]); // 1 beat = 0.5 s = 24,000 samples @ 48 kHz = 960 ticks
        let sr = 48_000u32;
        let frames = 48_000u64;
        // Zero offset leaves take untouched.
        assert_eq!(align_mic_take_timing(Tick(960), 0.0, &tm, sr, frames), (Tick(960), 0, frames));
        // +50 ms shifts forward by ~96 ticks (0.05s / 0.5s * 960).
        let (pos_t, pos_off, pos_len) = align_mic_take_timing(Tick(960), 50.0, &tm, sr, frames);
        assert!((pos_t.0 - 1056).abs() <= 2, "got {}", pos_t.0);
        assert_eq!((pos_off, pos_len), (0, frames));
        // -50 ms from bar 1 (Tick 0) trims 2,400 leading samples cleanly.
        let (clamp_t, clamp_off, clamp_len) = align_mic_take_timing(Tick::ZERO, -50.0, &tm, sr, frames);
        assert_eq!(clamp_t, Tick::ZERO);
        assert_eq!(clamp_off, 2_400);
        assert_eq!(clamp_len, frames - 2_400);
        // -50 ms from beat 2 shifts backward cleanly without trimming.
        let (neg_t, neg_off, neg_len) = align_mic_take_timing(Tick(960), -50.0, &tm, sr, frames);
        assert!((neg_t.0 - 864).abs() <= 2, "got {}", neg_t.0);
        assert_eq!((neg_off, neg_len), (0, frames));
    }
}
