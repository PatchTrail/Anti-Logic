//! Speed and pitch of an audio clip, changed independently. The result is an ordinary audio file
//! inside the project; the original recording stays too, and every change starts from it again.

use crate::ai_task::{TaskDone, TaskTarget};
use crate::*;
use daw_core::StretchVersion;

pub(crate) const SPEED_RANGE: std::ops::RangeInclusive<f64> = 0.5..=2.0;
pub(crate) const PITCH_RANGE: std::ops::RangeInclusive<f32> = -12.0..=12.0;

/// A slider position that has not been applied yet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SpeedDraft {
    pub(crate) clip: ClipId,
    pub(crate) speed: f64,
    pub(crate) semitones: f32,
}

/// Point `clip` at the other version of its recording, so that it plays the same part of it.
fn show_version(clip: &mut Clip, to: AssetId, from_speed: f64, to_speed: f64, frames: u64) {
    let scale = from_speed / to_speed;
    let Clip::Audio { asset, source_offset, source_length, fade_in_ticks, fade_out_ticks, automation, .. } = clip else {
        return;
    };
    let scaled = |v: u64| (v as f64 * scale).round() as u64;
    *asset = to;
    *source_offset = scaled(*source_offset).min(frames.saturating_sub(1));
    *source_length = scaled(*source_length).clamp(1, frames - *source_offset);
    let ticks = |t: Tick| Tick((t.0 as f64 * scale).round() as i64);
    *fade_in_ticks = ticks(*fade_in_ticks);
    *fade_out_ticks = ticks(*fade_out_ticks);
    for point in automation.iter_mut().flat_map(|l| &mut l.points) {
        point.tick = ticks(point.tick);
    }
}

impl TaktApp {
    fn asset_frames(&self, id: AssetId) -> u64 {
        self.audio_assets.get(&id).map_or(0, |b| b.len() as u64)
    }

    fn audio_clip(&self, tid: TrackId, cid: ClipId) -> Option<&Clip> {
        let track = self.project.tracks.iter().find(|t| t.id == tid)?;
        track.clips.iter().find(|c| c.id() == cid && matches!(c, Clip::Audio { .. }))
    }

    /// The recording behind an audio file, and the speed and pitch it is played with.
    fn stretch_of(&self, asset: AssetId) -> StretchVersion {
        self.project
            .stretch_versions
            .iter()
            .find(|v| v.stretched == asset)
            .copied()
            .unwrap_or(StretchVersion { original: asset, stretched: asset, speed: 1.0, semitones: 0.0 })
    }

    /// `(speed, semitones)` of an audio clip.
    pub(crate) fn clip_speed(&self, tid: TrackId, cid: ClipId) -> Option<(f64, f32)> {
        let Clip::Audio { asset, .. } = self.audio_clip(tid, cid)? else {
            return None;
        };
        let v = self.stretch_of(*asset);
        Some((v.speed, v.semitones))
    }

    pub(crate) fn set_clip_speed(&mut self, tid: TrackId, cid: ClipId, speed: f64, semitones: f32) -> Result<(), String> {
        self.clip_menu = None;
        self.speed_draft = None;
        if !SPEED_RANGE.contains(&speed) || !PITCH_RANGE.contains(&semitones) {
            return Err("Speed can go from 50% to 200%, and pitch 12 semitones up or down".into());
        }
        if self.is_track_locked(tid) {
            return Err("Track is locked — unlock it first".into());
        }
        let Some(Clip::Audio { asset, name, .. }) = self.audio_clip(tid, cid) else {
            return Err("Select an audio clip first".into());
        };
        let (playing, title) = (*asset, format!("Changing speed of {name}"));
        let now = self.stretch_of(playing);
        let same = |v: &StretchVersion| (v.speed - speed).abs() < 1e-7 && (v.semitones - semitones).abs() < 1e-3;
        if same(&now) {
            return Ok(());
        }
        let plain = StretchVersion { original: now.original, stretched: now.original, speed: 1.0, semitones: 0.0 };
        let ready = self.project.stretch_versions.iter().filter(|v| v.original == now.original).copied();
        if let Some(v) = std::iter::once(plain).chain(ready).find(|v| same(v)) {
            self.use_stretch(tid, cid, v);
            return Ok(());
        }
        let audio = self.audio_assets.get(&now.original).cloned().ok_or("The clip's audio file is missing")?;
        if self.project_folder.is_none() {
            self.project_folder = Some(project_io::create_session_dir(&self.project.name)?);
        }
        let session_dir = self.project_folder.clone().ok_or("Project has no working folder")?;
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let rel_path = format!("{}/speed_a{}_{stamp}/audio.wav", project_io::NEURAL_CACHE_DIR, now.original.0);
        let full = session_dir.join(&rel_path);
        let sr = self.sample_rate;
        let target = TaskTarget::Stretch {
            track: tid,
            clip: cid,
            playing,
            version: StretchVersion { original: now.original, stretched: now.original, speed, semitones },
            session_dir,
            rel_path,
        };
        self.start_ai_task(title, target, move |state| {
            state.set(0.2, "Working");
            let frames = (audio.left.len() as f64 / speed).round() as usize;
            let (l, r) = daw_stretch::stretch(&audio.left, &audio.right, sr, frames, semitones)?;
            if state.is_cancelled() {
                return Err(ai_task::CANCELLED.into());
            }
            state.set(0.9, "Saving");
            audio_files::write_stereo_wav_f32(&full, &l, &r, sr)?;
            audio_files::decode_audio_file(&full, sr).map(TaskDone::Cleaned)
        })
    }

    fn use_stretch(&mut self, tid: TrackId, cid: ClipId, to: StretchVersion) {
        let frames = self.asset_frames(to.stretched);
        let Some(Clip::Audio { asset, .. }) = self.audio_clip(tid, cid) else {
            return;
        };
        let from = self.stretch_of(*asset).speed;
        if frames == 0 {
            self.notice = "The clip's audio file is missing".into();
            return;
        }
        let before = self.project.clone();
        if let Some(clip) = self.find_clip_mut(tid, cid) {
            show_version(clip, to.stretched, from, to.speed, frames);
        }
        self.commit_edit("Clip Speed & Pitch", before);
        self.invalidate_timeline();
        self.notice = format!("Speed {:.0}%, pitch {:+.0} semitones. The original is kept.", to.speed * 100.0, to.semitones);
    }

    pub(crate) fn finish_stretch(
        &mut self,
        tid: TrackId,
        cid: ClipId,
        playing: AssetId,
        mut version: StretchVersion,
        rel_path: String,
        audio: audio_files::DecodedAudio,
    ) {
        if !matches!(self.audio_clip(tid, cid), Some(Clip::Audio { asset, .. }) if *asset == playing) {
            if let Some(dir) = self.project_folder.as_ref().and_then(|d| d.join(&rel_path).parent().map(PathBuf::from)) {
                let _ = std::fs::remove_dir_all(dir);
            }
            self.notice = "The clip changed meanwhile, so its speed was left as it is.".into();
            return;
        }
        version.stretched = self.ids.asset();
        // Known from here on, also after an undo: choosing the same speed again is instant.
        self.project.assets.push(Asset {
            id: version.stretched,
            location: AssetLocation::Project { path: rel_path },
            kind: AssetKind::Audio { sample_rate: self.sample_rate, frames: audio.buffer.len() as u64 },
        });
        self.project.stretch_versions.push(version);
        self.audio_assets.insert(version.stretched, audio.buffer);
        self.peaks.insert(version.stretched, audio.peaks);
        self.use_stretch(tid, cid, version);
    }

    /// Change the speed so that the clip lasts a whole number of bars (or beats, if it is shorter).
    pub(crate) fn fit_clip_to_bars(&mut self, tid: TrackId, cid: ClipId) -> Result<(), String> {
        let Some(Clip::Audio { start, source_length, .. }) = self.audio_clip(tid, cid) else {
            return Err("Select an audio clip first".into());
        };
        let (speed, semitones) = self.clip_speed(tid, cid).unwrap_or((1.0, 0.0));
        let first = self.tempo_map.tick_to_samples(*start, self.sample_rate);
        let ticks = self.tempo_map.samples_to_tick(first + source_length, self.sample_rate).0 - start.0;
        let bar = ticks_per_bar(self.project.time_sig);
        let unit = if ticks * 4 < bar * 3 { daw_core::TICKS_PER_QUARTER } else { bar };
        let goal = Tick(((ticks as f64 / unit as f64).round() as i64).max(1) * unit);
        let want = self.tempo_map.tick_to_samples(Tick(start.0 + goal.0), self.sample_rate) - first;
        let new_speed = speed * *source_length as f64 / want as f64;
        if !SPEED_RANGE.contains(&new_speed) {
            return Err("This clip is too far from a whole beat or bar. Trim it a little first".into());
        }
        self.set_clip_speed(tid, cid, new_speed, semitones)
    }
}

impl TaktApp {
    /// Sliders for the selected audio clip. They take effect when released.
    pub(crate) fn clip_speed_row(&self, tid: TrackId, cid: ClipId) -> Element<'_, Message> {
        let (now_speed, now_semitones) = self.clip_speed(tid, cid).unwrap_or((1.0, 0.0));
        let (speed, semitones) = match self.speed_draft {
            Some(d) if d.clip == cid => (d.speed, d.semitones),
            _ => (now_speed, now_semitones),
        };
        let label = |t: String| text(t).size(12.0).color(theme::lcd_teal()).width(Length::Fixed(38.0));
        let draft = move |speed, semitones| Message::DraftClipSpeed(SpeedDraft { clip: cid, speed, semitones });
        let small = |t, msg| button(text(t).size(12.0)).style(theme::btn_control).padding([5, 10]).on_press(msg);
        let mut line = row![
            text("Speed").size(13.0).color(theme::text_primary()),
            slider(50.0..=200.0, (speed * 100.0) as f32, move |v: f32| draft(f64::from(v.round()) / 100.0, semitones))
                .style(theme::slider_style(theme::lcd_teal()))
                .on_release(Message::ApplyClipSpeed(tid, cid))
                .width(Length::Fixed(110.0)),
            label(format!("{:.0}%", speed * 100.0)),
            text("Pitch").size(13.0).color(theme::text_primary()),
            slider(-12.0..=12.0, semitones, move |v: f32| draft(speed, v.round()))
                .style(theme::slider_style(theme::lcd_teal()))
                .on_release(Message::ApplyClipSpeed(tid, cid))
                .width(Length::Fixed(90.0)),
            label(format!("{semitones:+.0}")),
            crate::widgets::with_tooltip(
                small("Fit to Bars", Message::FitClipToBars(tid, cid)),
                "Changes the speed a little so the clip fills whole bars and loops in time",
            ),
        ]
        .spacing(6)
        .align_y(iced::Alignment::Center);
        if (now_speed, now_semitones) != (1.0, 0.0) {
            line = line.push(small("Reset", Message::ResetClipSpeed(tid, cid)));
        }
        line.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slower_version_plays_the_same_part_and_goes_back() {
        let mut clip = clip_ops::test_audio_clip(1, 7, 0, 12_000, 48_000);
        clip.set_fades(Tick(100), Tick(200), Tick(1_920));
        let before = clip.clone();
        show_version(&mut clip, AssetId(8), 1.0, 0.5, 192_000);
        let Clip::Audio { asset, source_offset, source_length, .. } = &clip else { unreachable!() };
        assert_eq!((*asset, *source_offset, *source_length), (AssetId(8), 24_000, 96_000));
        assert_eq!((clip.fade_in_ticks(), clip.fade_out_ticks()), (Tick(200), Tick(400)));
        show_version(&mut clip, AssetId(7), 0.5, 1.0, 96_000);
        assert_eq!(format!("{clip:?}"), format!("{before:?}"));
    }
}
