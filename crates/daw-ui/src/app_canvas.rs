//! Timeline, Piano Roll, recording state, viewport auto-framing, global input
//! events, and FrameTick telemetry/autosave handlers for `TaktApp`.

use crate::*;

/// Write recorded wheel movements (song positions) into a clip. What the clip had in between is
/// replaced. `repeat` is the clip's length if it repeats itself.
fn write_wheel(into: &mut Vec<(Tick, i16)>, wheel: &[(Tick, i16)], clip_start: Tick, offset: Tick, repeat: Option<i64>) {
    /// Closer movements than this cannot be heard as steps.
    const STEP: i64 = 10;
    let placed: Vec<(i64, i16)> = wheel
        .iter()
        .map(|&(t, value)| {
            let at = (t.0 - clip_start.0).max(0);
            (offset.0 + repeat.map_or(at, |len| at % len), value)
        })
        .collect();
    let mut at = 0;
    while at < placed.len() {
        // One pass of the loop.
        let mut pass: Vec<(Tick, i16)> = Vec::new();
        while let Some(&(t, value)) = placed.get(at) {
            match pass.last_mut() {
                Some(last) if t < last.0.0 => break,
                Some(last) if t < last.0.0 + STEP => last.1 = value,
                _ => pass.push((Tick(t), value)),
            }
            at += 1;
        }
        let (from, to) = (pass[0].0, pass[pass.len() - 1].0);
        into.retain(|p| p.0 < from || p.0 > to);
        into.extend(pass);
    }
    into.sort_by_key(|p| p.0);
}

impl TaktApp {
    pub(crate) fn auto_frame_piano_roll(&mut self) {
        let Some(tid) = self.selected_track else {
            return;
        };
        let Some(track) = self.project.tracks.iter().find(|t| t.id == tid) else {
            return;
        };
        if matches!(
            track.instrument.as_ref().map(|d| &d.kind),
            Some(DeviceKind::DrumSampler { .. })
        ) {
            self.piano_low_pitch = 36;
            // Auto-map typing keyboard to Oct 2 (MIDI 36..51 = Pads 1..16!)
            if self.prev_melodic_oct.is_none() {
                self.prev_melodic_oct = Some(self.kb.octave);
            }
            self.kb.octave = 2;
            return;
        }
        if let Some(prev) = self.prev_melodic_oct.take() {
            self.kb.octave = prev;
        }
        let clip_opt = self
            .selected_clip
            .and_then(|cid| track.clips.iter().find(|c| c.id() == cid));
        if let Some(Clip::Midi { notes, .. }) = clip_opt
            && !notes.is_empty()
        {
            let mut sum = 0i32;
            for n in notes {
                sum += n.pitch as i32;
            }
            let avg = sum / notes.len() as i32;
            self.piano_low_pitch = (avg - 13).clamp(12, 84);
        }
    }

    pub(crate) fn invalidate_timeline(&mut self) {
        self.grid_cache.clear();
        self.clips_cache.clear();
    }

    pub(crate) fn compile_and_send_snapshot(&mut self) {
        self.tempo_map = self.project.build_tempo_map();
        self.unfreeze_edited_tracks();
        let preview_proj;
        let need_iso = self.piano_isolate_notes
            && !self.selected_notes.is_empty()
            && self.selected_track.is_some()
            && self.selected_clip.is_some();
        let need_clip_raw = self.clip_preview_raw
            && self
                .selected_track
                .zip(self.selected_clip)
                .is_some_and(|(tid, cid)| {
                    self.project
                        .tracks
                        .iter()
                        .any(|t| t.id == tid && t.clips.iter().any(|c| c.id() == cid))
                });
        let proj_ref = if (need_iso || need_clip_raw)
            && let (Some(tid), Some(cid)) = (self.selected_track, self.selected_clip)
        {
            let mut p = self.project.clone();
            if need_clip_raw {
                // Non-destructive raw clip audition: bypass track volume, pan, automation, and FX
                // while keeping this clip's own gain, fades, and clip-local automation intact.
                for t in &mut p.tracks {
                    if t.id == tid {
                        t.solo = true;
                        t.strip.muted = false;
                        t.strip.gain_db = 0.0;
                        t.strip.pan = 0.0;
                        // Bypass rather than remove: the engine discards processors missing from a
                        // snapshot, which would leave the effects dead after the preview.
                        for fx in &mut t.strip.effects {
                            fx.bypassed = true;
                        }
                        t.automation.clear();
                        t.clips.retain(|c| c.id() == cid);
                    } else {
                        t.solo = false;
                        t.strip.muted = true;
                    }
                }
            }
            if need_iso
                && let Some(t) = p.tracks.iter_mut().find(|t| t.id == tid)
                && let Some(Clip::Midi { notes, .. }) = t.clips.iter_mut().find(|c| c.id() == cid)
            {
                notes.retain(|n| self.selected_notes.contains(&n.id));
            }
            preview_proj = p;
            &preview_proj
        } else {
            &self.project
        };
        let mut with_recordings;
        let proj_ref = if proj_ref.frozen_tracks.is_empty() && proj_ref.mix_recording.is_none() {
            proj_ref
        } else {
            with_recordings = proj_ref.clone();
            let loaded = &self.clap_instances;
            freeze::use_recordings_where_needed(&mut with_recordings, &self.audio_assets, |_, dev| {
                !loaded.contains_key(&dev)
            });
            &with_recordings
        };
        let snap = Arc::new(ArrangementSnapshot::compile(
            proj_ref,
            self.sample_rate,
            &self.audio_assets,
            &self.device_latencies,
        ));
        self.song_latency = snap.song_latency() as u64;
        if let Some(a) = &mut self.audio {
            a.send_snapshot(snap);
        }
        self.clips_cache.clear();
    }

    pub(crate) fn push_snapshot(&mut self) {
        self.compile_and_send_snapshot();
        self.dirty = true;
    }

    pub(crate) fn clear_note_selection(&mut self) {
        let was_iso = self.piano_isolate_notes;
        self.selected_notes.clear();
        self.piano_isolate_notes = false;
        if was_iso {
            self.compile_and_send_snapshot();
        }
    }

    /// Remove this session's recovery file. An earlier crashed session's file that the user has not
    /// answered for yet is left alone.
    pub(crate) fn clear_own_recovery(&self) {
        project_io::clear_recovery(&project_io::own_recovery_file(&project_io::default_autosave_dir()));
    }

    /// Re-validate everything that points into the project after it was replaced or the selection
    /// jumped to a new clip, and end note isolation / raw preview so nothing stays silenced.
    pub(crate) fn heal_selection(&mut self) {
        self.clip_menu = None;
        self.clip_preview_raw = false;
        self.piano_isolate_notes = false;
        let track = self
            .selected_track
            .and_then(|tid| self.project.tracks.iter().find(|t| t.id == tid))
            .or_else(|| self.project.tracks.first());
        self.selected_track = track.map(|t| t.id);
        let clip = track.and_then(|t| {
            self.selected_clip
                .and_then(|cid| t.clips.iter().find(|c| c.id() == cid))
                .or_else(|| t.clips.first())
        });
        self.selected_clip = clip.map(|c| c.id());
        match clip {
            Some(Clip::Midi { notes, .. }) => {
                self.selected_notes.retain(|id| notes.iter().any(|n| n.id == *id));
            }
            _ => self.selected_notes.clear(),
        }
    }

    pub(crate) fn commit_edit(&mut self, label: &str, before: Project) {
        self.undo.push(label, before, self.project.clone());
        self.push_snapshot();
    }

    pub(crate) fn current_tick(&self) -> Tick {
        self.project
            .build_tempo_map()
            .samples_to_tick(self.playhead_samples, self.sample_rate)
    }

    pub(crate) fn clip_duration_ticks(&self, clip: &Clip) -> Tick {
        match clip {
            Clip::Midi { length, .. } => Tick(length.0.max(1)),
            Clip::Audio {
                start,
                source_length,
                ..
            } => {
                let s0 = self.tempo_map.tick_to_samples(*start, self.sample_rate);
                let end_t = self
                    .tempo_map
                    .samples_to_tick(s0 + *source_length, self.sample_rate);
                Tick((end_t.0 - start.0).max(240))
            }
        }
    }

    pub(crate) fn find_clip_mut(&mut self, track_id: TrackId, clip_id: ClipId) -> Option<&mut Clip> {
        self.project
            .tracks
            .iter_mut()
            .find(|t| t.id == track_id)?
            .clips
            .iter_mut()
            .find(|c| c.id() == clip_id)
    }

    pub(crate) fn record_note_on_at(&mut self, tid: TrackId, pitch: u8, velocity: u8, tick: Tick) {
        if self.is_track_locked(tid) {
            self.notice = "Track is locked — unlock it to record notes".into();
            return;
        }
        let is_audio = self
            .project
            .tracks
            .iter()
            .find(|t| t.id == tid)
            .is_some_and(|t| t.instrument.is_none());
        if is_audio {
            return;
        }
        let bar_ticks = ticks_per_bar(self.project.time_sig);
        // The selected clip, unless it only begins later in the song, or else the clip at this place.
        let clips = self.project.tracks.iter().find(|t| t.id == tid).map_or(&[][..], |t| &t.clips);
        let mut midi_clips = clips.iter().rev().filter_map(|c| match c {
            Clip::Midi { id, start, length, .. } => Some((*id, start.0, start.0 + length.0)),
            _ => None,
        });
        let existing = match self.selected_clip {
            Some(cid) if clips.iter().any(|c| {
                c.id() == cid && matches!(c, Clip::Midi { start, .. } if *start <= tick)
            }) => Some(cid),
            _ => midi_clips.find(|(_, start, end)| (*start..end + bar_ticks).contains(&tick.0)).map(|(id, ..)| id),
        };
        let clip_id = if let Some(cid) = existing {
            cid
        } else {
            let cid = self.ids.clip();
            let clip_start = Tick((tick.0 / bar_ticks) * bar_ticks);
            let before = self.project.clone();
            if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
                t.clips.push(Clip::Midi {
                    id: cid,
                    name: "Recorded".into(),
                    start: clip_start,
                    length: Tick(bar_ticks * 2),
                    content_offset_ticks: Tick::ZERO,
                    fade_in_ticks: Tick::ZERO,
                    fade_out_ticks: Tick::ZERO,
                    fade_in_curve: AutomationCurve::Linear,
                    fade_out_curve: AutomationCurve::Linear,
                    notes: Vec::new(),
                    pitch_bend: Vec::new(),
                    loop_enabled: false,
                    gain_db: 0.0,
                    automation: Vec::new(),
                });
            }
            if self.selected_track == Some(tid) {
                self.selected_clip = Some(cid);
                self.heal_selection();
            }
            self.commit_edit("Record MIDI Clip", before);
            self.invalidate_timeline();
            cid
        };
        self.recording_notes.insert(pitch, (clip_id, tick, velocity));
        self.recording_clip = Some(clip_id);
    }

    pub(crate) fn record_note_off(&mut self, pitch: u8) {
        self.record_note_off_at(pitch, self.heard_tick());
    }

    pub(crate) fn record_note_off_at(&mut self, pitch: u8, end_abs: Tick) {
        let Some((cid, start_abs, velocity)) = self.recording_notes.remove(&pitch) else {
            return;
        };
        // The clip decides the track: another one may have been selected while the key was held.
        let owner = self.project.tracks.iter().find(|t| t.clips.iter().any(|c| c.id() == cid));
        let Some(tid) = owner.filter(|t| !t.locked).map(|t| t.id) else {
            return;
        };
        let p = &self.project;
        let loop_end = (p.loop_enabled && p.loop_end > p.loop_start).then_some(p.loop_end);
        let before = self.project.clone();
        let nid = self.ids.note();
        let wheel = std::mem::take(&mut self.recording_wheel);
        if let Some(Clip::Midi {
            start: clip_start,
            length: clip_len,
            content_offset_ticks,
            notes,
            pitch_bend,
            loop_enabled,
            ..
        }) = self.find_clip_mut(tid, cid)
        {
            let mut dur = match loop_end {
                Some(loop_end) => looper::looped_note_length(loop_end, start_abs, end_abs),
                None => Tick((end_abs.0 - start_abs.0).max(180)),
            };
            let mut rel_start = Tick((start_abs.0 - clip_start.0).max(0));
            let repeat = (*loop_enabled && clip_len.0 > 0).then_some(clip_len.0);
            if let Some(len) = repeat {
                // Played over a later round of a clip that repeats itself.
                rel_start = Tick(rel_start.0 % len);
                dur = Tick(dur.0.min(len - rel_start.0));
            }
            let end = rel_start.0 + dur.0;
            if end > clip_len.0 {
                let room = loop_end.map_or(i64::MAX, |e| e.0 - clip_start.0);
                *clip_len = Tick((end + TICKS_PER_QUARTER).min(room).max(end));
            }
            write_wheel(pitch_bend, &wheel, *clip_start, *content_offset_ticks, repeat);
            notes.push(MidiNote {
                id: nid,
                pitch,
                start: Tick(rel_start.0 + content_offset_ticks.0),
                length: dur,
                velocity,
                muted: false,
            });
            self.commit_edit("Record MIDI Note", before);
        }
    }

    pub(crate) fn flush_recording_notes(&mut self) {
        let held: Vec<u8> = self.recording_notes.keys().copied().collect();
        for pitch in held {
            self.record_note_off(pitch);
        }
        // The wheel usually springs back after the last note. Let go of it if it is still held.
        let clip = self.recording_clip.take();
        let mut wheel = std::mem::take(&mut self.recording_wheel);
        let found = self.project.tracks.iter().filter(|t| !t.locked).find_map(|t| {
            t.clips.iter().find(|c| Some(c.id()) == clip).map(|c| (t.id, c))
        });
        let Some((tid, Clip::Midi { id, .. })) = found else {
            return;
        };
        let (cid, now) = (*id, self.heard_tick());
        if std::mem::take(&mut self.wheel_held) {
            wheel.push((now, 0));
        }
        if wheel.is_empty() {
            return;
        }
        let before = self.project.clone();
        if let Some(Clip::Midi { start, length, content_offset_ticks, pitch_bend, loop_enabled, .. }) =
            self.find_clip_mut(tid, cid)
        {
            let repeat = (*loop_enabled && length.0 > 0).then_some(length.0);
            write_wheel(pitch_bend, &wheel, *start, *content_offset_ticks, repeat);
            self.commit_edit("Record Pitch Wheel", before);
        }
    }

    pub(crate) fn timeline_visible_beats(&self) -> f32 {
        let insp = if self.inspector_open && matches!(self.inspector_mode, PanelMode::Docked) {
            self.inspector_w + 14.0
        } else {
            0.0
        };
        let avail = (self.win_size.width - insp - timeline::HEADER_WIDTH - 36.0).max(160.0);
        avail / self.px_per_beat.max(1.0)
    }

    pub(crate) fn handle_timeline_msg(&mut self, tmsg: TimelineMsg) -> iced::Task<Message> {
        match tmsg {
                TimelineMsg::OpenClipMenu { track, clip, x, y } => {
                    if self.selected_clip != Some(clip) {
                        self.clear_note_selection();
                    }
                    self.selected_track = Some(track);
                    self.selected_clip = Some(clip);
                    self.clip_menu = Some((track, clip, x, y));
                }
                TimelineMsg::DeleteClip(tid, cid) => {
                    self.clip_menu = None;
                    if self.is_track_locked(tid) {
                        self.notice = "Track is locked — unlock it to delete clips".into();
                        return iced::Task::none();
                    }
                    let before = self.project.clone();
                    let mut removed = false;
                    if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
                        let prev = t.clips.len();
                        t.clips.retain(|c| c.id() != cid);
                        removed = t.clips.len() < prev;
                    }
                    if removed {
                        if self.selected_clip == Some(cid) {
                            self.selected_clip = None;
                            self.selected_notes.clear();
                            self.piano_isolate_notes = false;
                            self.clip_preview_raw = false;
                        }
                        self.commit_edit("Delete Clip", before);
                        self.invalidate_timeline();
                        self.notice = "Deleted clip (Undo to restore)".into();
                    }
                }
                TimelineMsg::SetLoopRange { start, end } => {
                    self.undo.begin_group("Edit Loop Range", &self.project);
                    self.project.loop_enabled = true;
                    self.project.loop_start = start;
                    self.project.loop_end = end;
                    self.push_snapshot();
                    self.invalidate_timeline();
                }
                TimelineMsg::ClearLoop => return self.update(Message::ClearLoop),
                TimelineMsg::Seek(tick) => {
                    let s = self
                        .project
                        .build_tempo_map()
                        .tick_to_samples(tick, self.sample_rate);
                    self.playhead_samples = s;
                    if let Some(a) = &mut self.audio {
                        a.send_transport(TransportCmd::Seek(s));
                    }
                }
                TimelineMsg::SelectTrack(tid) => return self.update(Message::SelectTrack(tid)),
                TimelineMsg::ToggleMute(tid) => return self.update(Message::ToggleMute(tid)),
                TimelineMsg::ToggleSolo(tid) => return self.update(Message::ToggleSolo(tid)),
                TimelineMsg::ToggleArm(tid) => return self.update(Message::ToggleTrackArm(tid)),
                TimelineMsg::ToggleLock(tid) => return self.update(Message::ToggleTrackLock(tid)),
                TimelineMsg::SelectClip(tid, cid) => {
                    let changed = self.selected_track != Some(tid) || self.selected_clip != Some(cid);
                    let was_preview = self.clip_preview_raw && changed;
                    if was_preview {
                        self.clip_preview_raw = false;
                    }
                    self.selected_track = Some(tid);
                    self.selected_clip = Some(cid);
                    self.clear_note_selection();
                    self.piano_scroll_x_beats = 0.0;
                    self.drawer_open = true;
                    self.auto_frame_piano_roll();
                    self.sync_drafts();
                    if was_preview {
                        self.compile_and_send_snapshot();
                    }
                    self.invalidate_timeline();
                }
                TimelineMsg::DragClipTo { track, clip, start } => {
                    if self.is_track_locked(track) {
                        return iced::Task::none();
                    }
                    self.undo.begin_group("Move Clip", &self.project);
                    if let Some(c) = self.find_clip_mut(track, clip) {
                        c.set_start(start);
                    }
                    self.push_snapshot();
                }
                TimelineMsg::ResizeClipLeft { track, clip, target_tick } => {
                    if self.is_track_locked(track) {
                        return iced::Task::none();
                    }
                    self.undo.begin_group("Trim Clip Left", &self.project);
                    let tm = self.tempo_map.clone();
                    let sr = self.sample_rate;
                    let total_frames_opt = self
                        .project
                        .tracks
                        .iter()
                        .find(|t| t.id == track)
                        .and_then(|t| t.clips.iter().find(|c| c.id() == clip))
                        .and_then(|c| match c {
                            Clip::Audio { asset, .. } => {
                                self.audio_assets.get(asset).map(|b| b.len() as u64)
                            }
                            _ => None,
                        });
                    if let Some(c) = self.find_clip_mut(track, clip) {
                        let old_start = c.start();
                        match c {
                            Clip::Midi {
                                start,
                                length,
                                content_offset_ticks,
                                fade_in_ticks,
                                fade_out_ticks,
                                ..
                            } => {
                                let (ns, nl, no) = timeline::trim_midi_clip(
                                    *start,
                                    *length,
                                    *content_offset_ticks,
                                    target_tick,
                                    true,
                                );
                                *start = ns;
                                *length = nl;
                                *content_offset_ticks = no;
                                let (fi, fo) = (fade_in_ticks.0, fade_out_ticks.0);
                                if fi + fo > nl.0 {
                                    let scale = nl.0 as f64 / (fi + fo).max(1) as f64;
                                    *fade_in_ticks = Tick((fi as f64 * scale).round() as i64);
                                    *fade_out_ticks = Tick(nl.0 - fade_in_ticks.0);
                                }
                            }
                            Clip::Audio {
                                start,
                                source_offset,
                                source_length,
                                reversed,
                                ..
                            } => {
                                if let Some(total) = total_frames_opt {
                                    let (ns, no, nl) = timeline::trim_audio_clip(
                                        *start,
                                        *source_offset,
                                        *source_length,
                                        total,
                                        target_tick,
                                        &tm,
                                        sr,
                                        true,
                                        *reversed,
                                    );
                                    *start = ns;
                                    *source_offset = no;
                                    *source_length = nl;
                                    let s0 = tm.tick_to_samples(ns, sr);
                                    let len_t = Tick((tm.samples_to_tick(s0 + nl, sr).0 - ns.0).max(240));
                                    let fi = c.fade_in_ticks();
                                    let fo = c.fade_out_ticks();
                                    c.set_fades(fi, fo, len_t);
                                }
                            }
                        }
                        c.shift_automation(old_start.0 - c.start().0);
                    }
                    self.push_snapshot();
                    self.invalidate_timeline();
                }
                TimelineMsg::ResizeClipRight { track, clip, target_tick } => {
                    if self.is_track_locked(track) {
                        return iced::Task::none();
                    }
                    self.undo.begin_group("Trim Clip Right", &self.project);
                    let tm = self.tempo_map.clone();
                    let sr = self.sample_rate;
                    let total_frames_opt = self
                        .project
                        .tracks
                        .iter()
                        .find(|t| t.id == track)
                        .and_then(|t| t.clips.iter().find(|c| c.id() == clip))
                        .and_then(|c| match c {
                            Clip::Audio { asset, .. } => {
                                self.audio_assets.get(asset).map(|b| b.len() as u64)
                            }
                            _ => None,
                        });
                    if let Some(c) = self.find_clip_mut(track, clip) {
                        match c {
                            Clip::Midi {
                                start,
                                length,
                                content_offset_ticks,
                                fade_in_ticks,
                                fade_out_ticks,
                                ..
                            } => {
                                let (ns, nl, no) = timeline::trim_midi_clip(
                                    *start,
                                    *length,
                                    *content_offset_ticks,
                                    target_tick,
                                    false,
                                );
                                *start = ns;
                                *length = nl;
                                *content_offset_ticks = no;
                                let (fi, fo) = (fade_in_ticks.0, fade_out_ticks.0);
                                if fi + fo > nl.0 {
                                    let scale = nl.0 as f64 / (fi + fo).max(1) as f64;
                                    *fade_in_ticks = Tick((fi as f64 * scale).round() as i64);
                                    *fade_out_ticks = Tick(nl.0 - fade_in_ticks.0);
                                }
                            }
                            Clip::Audio {
                                start,
                                source_offset,
                                source_length,
                                reversed,
                                ..
                            } => {
                                if let Some(total) = total_frames_opt {
                                    let (ns, no, nl) = timeline::trim_audio_clip(
                                        *start,
                                        *source_offset,
                                        *source_length,
                                        total,
                                        target_tick,
                                        &tm,
                                        sr,
                                        false,
                                        *reversed,
                                    );
                                    *start = ns;
                                    *source_offset = no;
                                    *source_length = nl;
                                    let s0 = tm.tick_to_samples(ns, sr);
                                    let len_t = Tick((tm.samples_to_tick(s0 + nl, sr).0 - ns.0).max(240));
                                    let fi = c.fade_in_ticks();
                                    let fo = c.fade_out_ticks();
                                    c.set_fades(fi, fo, len_t);
                                }
                            }
                        }
                    }
                    self.push_snapshot();
                    self.invalidate_timeline();
                }
                TimelineMsg::SetClipFade { track, clip, fade_in, fade_out } => {
                    if self.is_track_locked(track) {
                        return iced::Task::none();
                    }
                    self.undo.begin_group("Edit Clip Fade", &self.project);
                    let tm = self.tempo_map.clone();
                    let sr = self.sample_rate;
                    if let Some(c) = self.find_clip_mut(track, clip) {
                        let len_t = match c {
                            Clip::Midi { length, .. } => *length,
                            Clip::Audio { start, source_length, .. } => {
                                let s0 = tm.tick_to_samples(*start, sr);
                                Tick((tm.samples_to_tick(s0 + *source_length, sr).0 - start.0).max(240))
                            }
                        };
                        c.set_fades(fade_in, fade_out, len_t);
                    }
                    self.push_snapshot();
                    self.invalidate_timeline();
                }
                TimelineMsg::SetClipGain { track, clip, gain_db } => {
                    if self.is_track_locked(track) {
                        return iced::Task::none();
                    }
                    self.undo.begin_group("Edit Clip Gain", &self.project);
                    if let Some(c) = self.find_clip_mut(track, clip) {
                        c.set_gain_db(gain_db);
                    }
                    self.push_snapshot();
                    self.invalidate_timeline();
                    self.notice = format!("Clip Gain: {gain_db:+.1} dB (pre-FX)");
                }
                TimelineMsg::SlipAudioClip { track, clip, source_offset: new_off } => {
                    if self.is_track_locked(track) {
                        return iced::Task::none();
                    }
                    let asset_frames_opt = self
                        .project
                        .tracks
                        .iter()
                        .find(|t| t.id == track)
                        .and_then(|t| t.clips.iter().find(|c| c.id() == clip))
                        .and_then(|c| match c {
                            Clip::Audio { asset, .. } => {
                                self.audio_assets.get(asset).map(|b| b.len() as u64)
                            }
                            _ => None,
                        });
                    let sr = self.sample_rate.max(1) as f32;
                    self.undo.begin_group("Slip Audio Clip", &self.project);
                    if let Some(total) = asset_frames_opt
                        && let Some(Clip::Audio { source_offset, source_length, .. }) =
                            self.find_clip_mut(track, clip)
                    {
                        let max_off = total.saturating_sub(*source_length);
                        *source_offset = new_off.min(max_off);
                        self.notice = format!(
                            "Slip offset: {:.2}s / {:.2}s",
                            *source_offset as f32 / sr,
                            total as f32 / sr
                        );
                    }
                    self.push_snapshot();
                    self.invalidate_timeline();
                }
                TimelineMsg::EndClipDrag => {
                    self.undo.commit_group(&self.project);
                }
                TimelineMsg::CreateMidiClip { track, start } => {
                    if self.is_track_locked(track) {
                        self.notice = "Track is locked — unlock it to create clips".into();
                        return iced::Task::none();
                    }
                    let before = self.project.clone();
                    let cid = self.ids.clip();
                    let len = Tick(ticks_per_bar(self.project.time_sig));
                    if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == track) {
                        t.clips.push(Clip::Midi {
                            id: cid,
                            name: "Clip".into(),
                            start,
                            length: len,
                            content_offset_ticks: Tick::ZERO,
                            fade_in_ticks: Tick::ZERO,
                            fade_out_ticks: Tick::ZERO,
                            fade_in_curve: AutomationCurve::Linear,
                            fade_out_curve: AutomationCurve::Linear,
                            notes: Vec::new(),
                            pitch_bend: Vec::new(),
                            loop_enabled: false,
                            gain_db: 0.0,
                            automation: Vec::new(),
                        });
                    }
                    self.selected_track = Some(track);
                    self.selected_clip = Some(cid);
                    self.drawer_open = true;
                    self.drawer_tab = DrawerTab::PianoRoll;
                    self.sync_drafts();
                    self.commit_edit("Create MIDI Clip", before);
                    self.invalidate_timeline();
                }
                TimelineMsg::ScrollX(x) => {
                    self.scroll_x_beats = x;
                    self.invalidate_timeline();
                }
                TimelineMsg::ScrollY(y) => {
                    self.scroll_y_px = y;
                    self.invalidate_timeline();
                }
                TimelineMsg::ZoomDelta(factor) => {
                    self.px_per_beat = (self.px_per_beat * factor).clamp(16.0, 220.0);
                    self.invalidate_timeline();
                }
                TimelineMsg::OverviewJump { center_beats } => {
                    let vis = self.timeline_visible_beats();
                    let total = self
                        .project
                        .end_tick(&self.tempo_map, self.sample_rate)
                        .as_beats_f64()
                        .max(8.0) as f32;
                    let max_scroll = (total - vis * 0.5).max(0.0);
                    self.scroll_x_beats = (center_beats - vis * 0.5).clamp(0.0, max_scroll);
                    self.invalidate_timeline();
                }
                TimelineMsg::OverviewSeek(tick) => return self.update(Message::Timeline(TimelineMsg::Seek(tick))),
        }
        iced::Task::none()
    }

    pub(crate) fn handle_waveform_msg(
        &mut self,
        wmsg: crate::waveform_view::WaveformMsg,
    ) -> iced::Task<Message> {
        use crate::waveform_view::WaveformMsg;
        match wmsg {
            WaveformMsg::TrimLeft {
                track,
                clip,
                source_offset: new_off,
                source_length: new_len,
            } => {
                if self.is_track_locked(track) {
                    return iced::Task::none();
                }
                self.undo.begin_group("Trim Audio Clip", &self.project);
                let tm = self.tempo_map.clone();
                let sr = self.sample_rate;
                if let Some(c) = self.find_clip_mut(track, clip)
                    && let Clip::Audio {
                        start,
                        source_offset,
                        source_length,
                        reversed,
                        ..
                    } = c
                {
                    let old_off = std::mem::replace(source_offset, new_off);
                    let reversed = *reversed;
                    *source_length = new_len;
                    let s0 = tm.tick_to_samples(*start, sr);
                    let len_t = Tick((tm.samples_to_tick(s0 + new_len, sr).0 - start.0).max(240));
                    let fi = c.fade_in_ticks();
                    let fo = c.fade_out_ticks();
                    c.set_fades(fi, fo, len_t);
                    // The clip stays put here, so forward audio slides under it: move automation along.
                    // (On reversed clips this handle cuts the tail, which leaves the start aligned.)
                    if !reversed {
                        let at = |off: u64| tm.samples_to_tick(s0 + off, sr).0;
                        c.shift_automation(at(old_off) - at(new_off));
                    }
                }
                self.push_snapshot();
                self.invalidate_timeline();
            }
            WaveformMsg::TrimRight {
                track,
                clip,
                source_length: new_len,
            } => {
                if self.is_track_locked(track) {
                    return iced::Task::none();
                }
                self.undo.begin_group("Trim Audio Clip", &self.project);
                let tm = self.tempo_map.clone();
                let sr = self.sample_rate;
                if let Some(c) = self.find_clip_mut(track, clip)
                    && let Clip::Audio {
                        start,
                        source_length,
                        reversed,
                        ..
                    } = c
                {
                    let old_len = std::mem::replace(source_length, new_len);
                    let reversed = *reversed;
                    let s0 = tm.tick_to_samples(*start, sr);
                    let len_t = Tick((tm.samples_to_tick(s0 + new_len, sr).0 - start.0).max(240));
                    let fi = c.fade_in_ticks();
                    let fo = c.fade_out_ticks();
                    c.set_fades(fi, fo, len_t);
                    // A reversed clip starts at the end of its window, so this cuts what is heard first.
                    if reversed {
                        let at = |len: u64| tm.samples_to_tick(s0 + len, sr).0;
                        c.shift_automation(at(new_len) - at(old_len));
                    }
                }
                self.push_snapshot();
                self.invalidate_timeline();
            }
            WaveformMsg::Slip {
                track,
                clip,
                source_offset: new_off,
            } => {
                return self.handle_timeline_msg(TimelineMsg::SlipAudioClip {
                    track,
                    clip,
                    source_offset: new_off,
                });
            }
            WaveformMsg::SetGainDb {
                track,
                clip,
                gain_db,
            } => {
                return self.handle_timeline_msg(TimelineMsg::SetClipGain {
                    track,
                    clip,
                    gain_db,
                });
            }
            WaveformMsg::EndDrag => self.undo.commit_group(&self.project),
        }
        iced::Task::none()
    }

    pub(crate) fn handle_piano_roll_msg(&mut self, pmsg: PianoRollMsg) -> iced::Task<Message> {
        let locked_target = match &pmsg {
            PianoRollMsg::AddNote { track, .. }
            | PianoRollMsg::DeleteNote { track, .. }
            | PianoRollMsg::ToggleMuteNote { track, .. }
            | PianoRollMsg::MuteNotesSmart { track, .. }
            | PianoRollMsg::MoveNote { track, .. }
            | PianoRollMsg::MoveNotes { track, .. }
            | PianoRollMsg::ResizeNote { track, .. }
            | PianoRollMsg::SetVelocity { track, .. }
            | PianoRollMsg::ClearPitchBend { track, .. }
            | PianoRollMsg::SetPitchBend { track, .. } => self.is_track_locked(*track),
            _ => false,
        };
        if locked_target {
            self.notice = "Track is locked — unlock it to edit notes".into();
            return iced::Task::none();
        }
        match pmsg {
                PianoRollMsg::Seek(tick) => return self.update(Message::Timeline(TimelineMsg::Seek(tick))),
                PianoRollMsg::AddNote { track, clip, pitch, start, length } => {
                    let before = self.project.clone();
                    let nid = self.ids.note();
                    let vel = self.kb.velocity;
                    if let Some(Clip::Midi { notes, .. }) = self.find_clip_mut(track, clip) {
                        notes.push(MidiNote {
                            id: nid,
                            pitch,
                            start,
                            length,
                            velocity: vel,
                            muted: false,
                        });
                    }
                    self.piano_isolate_notes = false;
                    self.selected_notes.clear();
                    self.selected_notes.insert(nid);
                    self.commit_edit("Add Note", before);
                }
                PianoRollMsg::DeleteNote { track, clip, note } => {
                    let before = self.project.clone();
                    if let Some(Clip::Midi { notes, .. }) = self.find_clip_mut(track, clip) {
                        notes.retain(|n| n.id != note);
                    }
                    self.selected_notes.remove(&note);
                    if self.selected_notes.is_empty() {
                        self.piano_isolate_notes = false;
                    }
                    self.commit_edit("Delete Note", before);
                }
                PianoRollMsg::ToggleMuteNote { track, clip, note } => {
                    let before = self.project.clone();
                    if let Some(Clip::Midi { notes, .. }) = self.find_clip_mut(track, clip)
                        && let Some(n) = notes.iter_mut().find(|n| n.id == note)
                    {
                        n.muted = !n.muted;
                    }
                    self.commit_edit("Toggle Note Mute", before);
                }
                PianoRollMsg::MuteNotesSmart { track, clip, notes: ids } => {
                    let id_set: HashSet<NoteId> = ids.into_iter().collect();
                    let count = id_set.len();
                    let before = self.project.clone();
                    let mut muted_now = false;
                    if let Some(Clip::Midi { notes, .. }) = self.find_clip_mut(track, clip) {
                        let any_unmuted = notes.iter().any(|n| id_set.contains(&n.id) && !n.muted);
                        muted_now = any_unmuted;
                        for n in notes.iter_mut() {
                            if id_set.contains(&n.id) {
                                n.muted = any_unmuted;
                            }
                        }
                    }
                    self.commit_edit("Quick Mute Notes", before);
                    self.notice = format!(
                        "{} {count} note(s) via Alt+drag",
                        if muted_now { "Muted" } else { "Unmuted" }
                    );
                }
                PianoRollMsg::SelectNote(n) => {
                    let was_isolated = self.piano_isolate_notes;
                    self.selected_notes.clear();
                    if let Some(id) = n {
                        self.selected_notes.insert(id);
                    } else {
                        self.piano_isolate_notes = false;
                    }
                    if was_isolated {
                        self.compile_and_send_snapshot();
                    }
                }
                PianoRollMsg::SetSelectedNotes(ids) => {
                    self.selected_notes = ids.into_iter().collect();
                    let count = self.selected_notes.len();
                    if count == 0 {
                        self.piano_isolate_notes = false;
                    }
                    if self.piano_isolate_notes || count == 0 {
                        self.compile_and_send_snapshot();
                    }
                    self.notice = if count == 0 {
                        "Cleared note selection".into()
                    } else {
                        format!("Selected {count} note(s) — Del/Mute/Solo Sel or drag to move")
                    };
                }
                PianoRollMsg::ToggleSelectNote(id) => {
                    let was_isolated = self.piano_isolate_notes;
                    if !self.selected_notes.remove(&id) {
                        self.selected_notes.insert(id);
                    }
                    if self.selected_notes.is_empty() {
                        self.piano_isolate_notes = false;
                    }
                    if was_isolated {
                        self.compile_and_send_snapshot();
                    }
                }
                PianoRollMsg::MoveNote { track, clip, note, pitch, start } => {
                    self.undo.begin_group("Move Note", &self.project);
                    if let Some(Clip::Midi { notes, .. }) = self.find_clip_mut(track, clip)
                        && let Some(n) = notes.iter_mut().find(|n| n.id == note)
                    {
                        n.pitch = pitch;
                        n.start = start;
                    }
                    self.push_snapshot();
                }
                PianoRollMsg::MoveNotes { track, clip, moves } => {
                    self.undo.begin_group("Move Notes", &self.project);
                    if let Some(Clip::Midi { notes, .. }) = self.find_clip_mut(track, clip) {
                        for (id, pitch, start) in moves {
                            if let Some(n) = notes.iter_mut().find(|n| n.id == id) {
                                n.pitch = pitch;
                                n.start = start;
                            }
                        }
                    }
                    self.push_snapshot();
                }
                PianoRollMsg::ResizeNote { track, clip, note, length } => {
                    self.undo.begin_group("Resize Note", &self.project);
                    if let Some(Clip::Midi { notes, .. }) = self.find_clip_mut(track, clip)
                        && let Some(n) = notes.iter_mut().find(|n| n.id == note)
                    {
                        n.length = length;
                    }
                    self.push_snapshot();
                }
                PianoRollMsg::SetVelocity { track, clip, note, velocity } => {
                    self.undo.begin_group("Edit Velocity", &self.project);
                    if let Some(Clip::Midi { notes, .. }) = self.find_clip_mut(track, clip)
                        && let Some(n) = notes.iter_mut().find(|n| n.id == note)
                    {
                        n.velocity = velocity;
                    }
                    self.push_snapshot();
                }
                PianoRollMsg::SetPitchBend { track, clip, rel_tick, value } => {
                    self.undo.begin_group("Edit Pitch Bend", &self.project);
                    if let Some(Clip::Midi { pitch_bend, .. }) = self.find_clip_mut(track, clip) {
                        let near = |t: Tick| (t.0 - rel_tick.0).abs() < 120;
                        if let Some(i) = pitch_bend.iter().position(|p| near(p.0)) {
                            pitch_bend[i].1 = value;
                            // A recorded movement has many positions close together.
                            let keep = pitch_bend[i].0;
                            pitch_bend.retain(|p| p.0 == keep || !near(p.0));
                        } else {
                            pitch_bend.push((rel_tick, value));
                        }
                        pitch_bend.sort_by_key(|p| p.0);
                    }
                    self.push_snapshot();
                }
                PianoRollMsg::ClearPitchBend { track, clip } => {
                    let before = self.project.clone();
                    if let Some(Clip::Midi { pitch_bend, .. }) = self.find_clip_mut(track, clip) {
                        pitch_bend.clear();
                        self.commit_edit("Clear Pitch Bend", before);
                        self.notice = "Removed the pitch bend of this clip (Undo to restore)".into();
                    }
                }
                PianoRollMsg::ScrollPitch(delta) => {
                    let max_low = (108 - self.piano_pitch_span).clamp(12, 96);
                    self.piano_low_pitch = (self.piano_low_pitch + delta).clamp(12, max_low);
                }
                PianoRollMsg::ScrollX(beats) => {
                    self.piano_scroll_x_beats = beats.max(0.0);
                }
                PianoRollMsg::ZoomX(factor) => {
                    self.piano_px_per_beat = (self.piano_px_per_beat * factor).clamp(24.0, 260.0);
                }
                PianoRollMsg::ZoomRows(delta) => {
                    self.piano_pitch_span = (self.piano_pitch_span + delta).clamp(12, 60);
                    let max_low = (108 - self.piano_pitch_span).clamp(12, 96);
                    self.piano_low_pitch = self.piano_low_pitch.clamp(12, max_low);
                }
                PianoRollMsg::EndEdit => self.undo.commit_group(&self.project),
        }
        iced::Task::none()
    }

    pub(crate) fn handle_app_event(&mut self, ev: Event) -> iced::Task<Message> {
        match ev {
                Event::Window(WinEvent::Resized(size)) => {
                    self.win_size = size;
                    self.invalidate_timeline();
                }
                Event::Mouse(mouse::Event::CursorMoved { position }) => {
                    self.cursor_pos = position;
                    let dx = position.x - self.drag_start_pos.x;
                    let dy = position.y - self.drag_start_pos.y;
                    match self.drag_handle {
                        DragHandle::None => {}
                        DragHandle::InspectorSplit => {
                            self.inspector_w = (self.drag_start_val.0 + dx).clamp(205.0, 420.0);
                            self.invalidate_timeline();
                        }
                        DragHandle::EditorSplit => {
                            let body_h = (self.win_size.height - 86.0).max(240.0);
                            self.drawer_ratio = (self.drag_start_val.0 + dy / body_h).clamp(0.28, 0.80);
                            self.invalidate_timeline();
                        }
                        DragHandle::FloatMove(PanelId::Inspector) => {
                            let (_, _, w, h) = self.drag_start_val;
                            let nx = (self.drag_start_val.0 + dx).clamp(0.0, (self.win_size.width - 120.0).max(0.0));
                            let ny = (self.drag_start_val.1 + dy).clamp(52.0, (self.win_size.height - 100.0).max(52.0));
                            self.inspector_mode = PanelMode::Undocked { x: nx, y: ny, w, h };
                        }
                        DragHandle::FloatResize(PanelId::Inspector) => {
                            let (x, y, _, _) = self.drag_start_val;
                            let nw = (self.drag_start_val.2 + dx).clamp(220.0, (self.win_size.width - 40.0).max(220.0));
                            let nh = (self.drag_start_val.3 + dy).clamp(280.0, (self.win_size.height - 80.0).max(280.0));
                            self.inspector_mode = PanelMode::Undocked { x, y, w: nw, h: nh };
                        }
                        DragHandle::FloatMove(PanelId::Editor) => {
                            let (_, _, w, h) = self.drag_start_val;
                            let nx = (self.drag_start_val.0 + dx).clamp(0.0, (self.win_size.width - 200.0).max(0.0));
                            let ny = (self.drag_start_val.1 + dy).clamp(52.0, (self.win_size.height - 120.0).max(52.0));
                            self.editor_mode = PanelMode::Undocked { x: nx, y: ny, w, h };
                        }
                        DragHandle::FloatResize(PanelId::Editor) => {
                            let (x, y, _, _) = self.drag_start_val;
                            let nw = (self.drag_start_val.2 + dx).clamp(420.0, (self.win_size.width - 40.0).max(420.0));
                            let nh = (self.drag_start_val.3 + dy).clamp(220.0, (self.win_size.height - 90.0).max(220.0));
                            self.editor_mode = PanelMode::Undocked { x, y, w: nw, h: nh };
                        }
                    }
                }
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                    self.drag_handle = DragHandle::None;
                    self.undo.commit_group(&self.project); // ends slider drags; no-op when none is open
                    return iced::Task::batch(
                        crate::types::TEXT_INPUT_IDS
                            .iter()
                            .enumerate()
                            .map(|(i, id)| {
                                iced::widget::operation::is_focused(iced::widget::Id::new(*id))
                                    .map(move |focused| Message::TextFocusResult(i, focused))
                            }),
                    );
                }
                Event::Keyboard(KbEvent::ModifiersChanged(m)) => {
                    self.kb_modifiers = m;
                }
                Event::Keyboard(KbEvent::KeyPressed { key, physical_key, repeat, modifiers, .. }) => {
                    self.kb_modifiers = modifiers;
                    if self.pending_recovery.is_some() || self.close_confirm_open {
                        return iced::Task::none(); // a modal question is open: no edits behind it
                    }
                    if let Some(act) = self.listening_shortcut {
                        if repeat {
                            return iced::Task::none();
                        }
                        if matches!(key, iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape)) {
                            return self.update(Message::CancelKeyCapture);
                        }
                        if let Some(combo) = keymap::format_key_combo(&key, modifiers) {
                            self.listening_shortcut = None;
                            self.kb.enabled = !self.settings_open;
                            self.update_key_binding(act, combo);
                        }
                        return iced::Task::none();
                    }
                    if !self.kb.enabled
                        && !self.settings_open
                        && matches!(key, iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape))
                    {
                        self.text_focus = [false; 4];
                        self.kb.enabled = true;
                        return iced::Task::none();
                    }
                    // Windows over the song: only Play/Pause and Escape work, nothing is edited behind them.
                    if self.manual_open || self.clap_browser_open || self.recent_menu_open {
                        if matches!(key, iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape)) {
                            (self.manual_open, self.clap_browser_open, self.recent_menu_open) = (false, false, false);
                            self.text_focus = [false; 4];
                            self.kb.enabled = !self.settings_open;
                        } else if self.kb.enabled && !repeat && self.keymap.matches(keymap::ShortcutAction::PlayPause, &key, modifiers) {
                            return self.update(Message::TogglePlay);
                        }
                        return iced::Task::none();
                    }
                    if self.kb.enabled && !repeat && modifiers.command() && modifiers.shift() && !modifiers.alt() {
                        use iced::keyboard::key::{Code, Physical};
                        match physical_key {
                            Physical::Code(Code::KeyZ) => return self.update(Message::Redo),
                            Physical::Code(Code::KeyS) => return self.update(Message::SaveProjectAs),
                            _ => {}
                        }
                    }
                    if self.kb.enabled && !repeat {
                        if let Some(m) = self.match_keymap_message(&key, modifiers) {
                            return self.update(m);
                        }
                    }
                    if self.kb.enabled && !repeat && modifiers.control() && !modifiers.alt() {
                        if let iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::KeyI) = physical_key
                            && self.drawer_open
                            && self.drawer_tab == DrawerTab::PianoRoll
                        {
                            return self.update(Message::ToggleIsolateNotes);
                        }
                    }
                    if self.kb.enabled && !repeat && !modifiers.control() && !modifiers.alt() {
                        if let Some(idx) = looper::track_hotkey_index(physical_key)
                            && let Some(tid) = self.project.tracks.get(idx).map(|t| t.id)
                        {
                            return self.update(Message::ToggleMute(tid));
                        }
                        if let iced::keyboard::key::Physical::Code(code) = physical_key {
                            use iced::keyboard::key::Code;
                            match code {
                                Code::Escape => {
                                    if self.clip_menu.take().is_some() {
                                        return iced::Task::none();
                                    }
                                    if !self.selected_notes.is_empty() || self.piano_isolate_notes {
                                        self.clear_note_selection();
                                        self.notice = "Cleared note selection".into();
                                    }
                                    return iced::Task::none();
                                }
                                Code::KeyR if modifiers.shift() => {
                                    return self.update(Message::ClearActiveLoopClip);
                                }
                                Code::Backspace => {
                                    if self.drawer_open
                                        && self.drawer_tab == DrawerTab::PianoRoll
                                        && !self.selected_notes.is_empty()
                                    {
                                        return self.update(Message::DeleteSelectedNote);
                                    }
                                    if self.selected_clip.is_some() {
                                        return self.update(Message::DeleteSelectedClip);
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    if self.kb.track_drum_modifier(physical_key, true) {
                        return iced::Task::none();
                    }
                    if !self.keys_strip_open {
                        return iced::Task::none(); // Typing is off: only shortcuts, which were handled above
                    }
                    let target = self.midi_target();
                    let is_drum_track = target.is_some_and(|tid| {
                        self.project
                            .tracks
                            .iter()
                            .find(|t| t.id == tid)
                            .is_some_and(|t| matches!(t.instrument.as_ref().map(|d| &d.kind), Some(DeviceKind::DrumSampler { .. })))
                    });
                    if is_drum_track {
                        // On Instrument & FX, Shift peeks the companion bank so Shift doesn't also remap 1-8 to 9-16
                        // (Numpad . + 1-8 handles Pads 9-16 of whichever bank is exposed!).
                        let shift_for_pads = if self.drawer_open && self.drawer_tab == DrawerTab::Instrument {
                            false
                        } else {
                            modifiers.shift()
                        };
                        match self.kb.handle_drum_press(physical_key, shift_for_pads, repeat) {
                            DrumKeyAction::ToggleKit => {
                                return self.update(Message::ToggleDrumBank);
                            }
                            DrumKeyAction::TriggerPad { pad: idx, bank_b_override } => {
                                let bank_b = bank_b_override.unwrap_or_else(|| self.effective_drum_bank_b());
                                let pitch = (if bank_b { DRUM_BANK_B_BASE_NOTE } else { DRUM_BASE_NOTE }) + idx;
                                let pad_name = target.and_then(|tid| {
                                    self.project.tracks.iter().find(|t| t.id == tid).and_then(|t| match t.instrument.as_ref().map(|d| &d.kind) {
                                        Some(DeviceKind::DrumSampler { pads, pads_b, .. }) => {
                                            let bp = if bank_b { pads_b } else { pads };
                                            bp.iter().find(|p| p.index == idx).map(|p| p.name.clone())
                                        }
                                        _ => None,
                                    })
                                }).unwrap_or_else(|| format!("Pad {}", idx + 1));
                                self.selected_drum_pad = idx;
                                let raw_note = format!("{} {pad_name}", if bank_b { "B" } else { "A" });
                                self.last_note_label = timeline::truncate_canvas_text(&raw_note, 82.0, 10.0);
                                if let Some(tid) = target
                                    && let Some(a) = &mut self.audio
                                {
                                    a.send_live_midi(tid, LiveMidiMsg::NoteOn { pitch, velocity: self.kb.velocity });
                                }
                                if let Some(tid) = target.filter(|_| self.recording && self.playing) {
                                    self.record_note_on_at(tid, pitch, self.kb.velocity, self.heard_tick());
                                    // One-shot drum hits have no KeyReleased match in TypingKeyboard,
                                    // so commit the note immediately to avoid stranding it in recording_notes.
                                    self.record_note_off(pitch);
                                }
                                return iced::Task::none();
                            }
                            DrumKeyAction::None => {}
                        }
                    }
                    match self.kb.handle_press(physical_key, repeat) {
                        KeyAction::NoteOn { pitch, velocity } => {
                            let label = if is_drum_track && (36..=51).contains(&pitch) {
                                target.and_then(|tid| {
                                    self.project.tracks.iter().find(|t| t.id == tid).and_then(|t| match t.instrument.as_ref().map(|d| &d.kind) {
                                        Some(DeviceKind::DrumSampler { pads, .. }) => pads.iter().find(|p| p.index == pitch - 36).map(|p| p.name.clone()),
                                        _ => None,
                                    })
                                }).unwrap_or_else(|| TypingKeyboard::note_name(pitch))
                            } else {
                                TypingKeyboard::note_name(pitch)
                            };
                            self.last_note_label = format!("{label} v{velocity}");
                            self.live_note_on(pitch, velocity);
                        }
                        KeyAction::OctaveChanged(o) => self.notice = format!("Octave: {o}"),
                        KeyAction::VelocityChanged(v) => self.notice = format!("Velocity: {v}"),
                        _ => {}
                    }
                }
                Event::Keyboard(KbEvent::KeyReleased { physical_key, modifiers, .. }) => {
                    self.kb_modifiers = modifiers;
                    if self.kb.track_drum_modifier(physical_key, false) {
                        return iced::Task::none();
                    }
                    if let KeyAction::NoteOff { pitch } = self.kb.handle_release(physical_key) {
                        self.live_note_off(pitch);
                    }
                }
                Event::Window(WinEvent::Unfocused) => {
                    self.kb_modifiers = iced::keyboard::Modifiers::empty();
                    self.undo.commit_group(&self.project); // the release may never reach us
                    // Keys and clicks whose release we will not hear of. The song plays on.
                    self.kb.release_all();
                    for pitch in self.live_notes.keys().copied().collect::<Vec<_>>() {
                        self.live_note_off(pitch);
                    }
                }
                _ => {}
        }
        iced::Task::none()
    }

    pub(crate) fn handle_frame_tick(&mut self) -> iced::Task<Message> {
                if let Some(a) = &mut self.audio {
                    a.reclaim_retired();
                    if let Some(t) = a.poll_telemetry() {
                        self.playhead_samples = t.playhead_samples;
                        self.peak_l = t.master_peak_l.max(self.peak_l * 0.85);
                        self.peak_r = t.master_peak_r.max(self.peak_r * 0.85);
                        (self.lufs, self.lufs_now, self.true_peak) = (t.lufs, t.lufs_now, t.true_peak);
                        self.cpu_load = t.cpu_load;
                        if self.app_config.asio_starting {
                            self.app_config.asio_starting = false;
                            let _ = config::save_config(&self.app_config);
                        }
                        self.audio_helpers = t.helpers;
                        self.xruns = t.xruns;
                    } else {
                        self.peak_l *= 0.85;
                        self.peak_r *= 0.85;
                    }
                    if self.drawer_open && self.drawer_tab == DrawerTab::Mixer {
                        for t in &self.project.tracks {
                            let p = self.track_peaks.entry(t.id).or_default();
                            *p = a.take_track_peak(t.id).max(*p * 0.85);
                        }
                    }
                    if a.take_device_lost() {
                        self.notice = "The sound device was changed or disconnected. Save your song and restart Anti-Logic.".into();
                    }
                    let info = a.info();
                    self.status_line = format!(
                        "{} {} kHz · buffer {}",
                        info.host_name,
                        info.sample_rate / 1000,
                        info.requested_buffer,
                    );
                }
                self.poll_midi_inputs();
                if let Some(n) = self.dropouts.check(self.xruns, self.playing, Instant::now()) {
                    let what = if self.app_config.buffer_size < 512 {
                        "choose a larger Buffer Size in Prefs > Audio & Theme"
                    } else {
                        "close other programs, or freeze tracks with many effects"
                    };
                    self.notice = format!("The sound crackled {n} times: your computer could not keep up. To fix it, {what}.");
                }
                // Pump main-thread callbacks, timers, throttled POSIX FDs, and X11 wrapper chrome.
                let mut need_save = false;
                let mut show_controls = false;
                let mut plugin_edited = false;
                let mut window_closed = false;
                let mut latency_changed = false;
                self.render_plugins.poll();
                let read_knobs = Instant::now() >= self.next_knob_check;
                let reading = Instant::now();
                for (id, host) in &mut self.clap_instances {
                    if host.take_restart_request()
                        && let Some(a) = &mut self.audio
                        && !self.restarting.contains(id)
                    {
                        a.install_processor(*id, LiveProcessorPayload::External(Box::new(render_plugins::PassThrough)));
                        self.restarting.push(*id);
                    }
                    if self.restarting.contains(id)
                        && let Some(res) = host.reactivate(self.sample_rate)
                    {
                        self.restarting.retain(|r| r != id);
                        if let (Ok(proc), Some(a)) = (res, &mut self.audio) {
                            let frames = proc.latency_samples();
                            latency_changed |= self.device_latencies.insert(*id, frames) != Some(frames);
                            a.install_processor(*id, LiveProcessorPayload::External(proc));
                        }
                    }
                    if read_knobs && host.is_editor_open() {
                        self.clap_params.insert(*id, host.params(usize::MAX)); // moved in its window
                    }
                    if let Some(frames) = host.latency_change() {
                        latency_changed |= self.device_latencies.insert(*id, frames) != Some(frames);
                    }
                    for act in host.poll_editor() {
                        match act {
                            EditorAction::SaveState => need_save = true,
                            EditorAction::ShowControls => show_controls = true,
                            EditorAction::StateDirty => plugin_edited = true,
                            EditorAction::Closed => window_closed = true,
                        }
                    }
                }
                if read_knobs {
                    self.next_knob_check = Instant::now() + (reading.elapsed() * 50).max(Duration::from_millis(400));
                }
                if latency_changed {
                    self.compile_and_send_snapshot(); // keeps the tracks in time with each other
                }
                self.dirty |= plugin_edited;
                if window_closed {
                    self.note_plugin_window_edits();
                }
                if need_save {
                    self.capture_all_clap_states();
                    self.dirty = true;
                    self.notice = "Captured plugin state".into();
                }
                if show_controls {
                    self.drawer_open = true;
                    if matches!(self.editor_mode, PanelMode::Minimized) {
                        self.editor_mode = PanelMode::Docked;
                    }
                    self.drawer_tab = DrawerTab::Instrument;
                }
                // Auto-follow playhead in Timeline and/or Piano Roll during playback (page-turn catch)
                if self.playing {
                    let ph_tick = self.tempo_map.samples_to_tick(self.playhead_samples, self.sample_rate);
                    let ph_beats = ph_tick.as_beats_f64() as f32;
                    if self.timeline_follow_playhead {
                        let vis_tl = self.timeline_visible_beats();
                        if ph_beats < self.scroll_x_beats {
                            self.scroll_x_beats = (ph_beats - 0.5).max(0.0);
                            self.invalidate_timeline();
                        } else if ph_beats > self.scroll_x_beats + vis_tl * 0.94 {
                            self.scroll_x_beats = (ph_beats - vis_tl * 0.1).max(0.0);
                            self.invalidate_timeline();
                        }
                    }
                    if self.piano_follow_playhead
                        && self.drawer_open
                        && self.drawer_tab == DrawerTab::PianoRoll
                        && let (Some(tid), Some(cid)) = (self.selected_track, self.selected_clip)
                        && let Some(track) = self.project.tracks.iter().find(|t| t.id == tid)
                        && let Some(Clip::Midi { start, length, content_offset_ticks, .. }) = track.clips.iter().find(|c| c.id() == cid)
                    {
                        let rel_b = (ph_tick.0 - start.0 + content_offset_ticks.0) as f32 / daw_core::TICKS_PER_QUARTER as f32;
                        let clip_b = (content_offset_ticks.0 + length.0) as f32 / daw_core::TICKS_PER_QUARTER as f32;
                        if rel_b >= 0.0 && rel_b <= clip_b + 0.5 {
                            let insp = if self.inspector_open && matches!(self.inspector_mode, PanelMode::Docked) {
                                self.inspector_w + 14.0
                            } else {
                                0.0
                            };
                            let avail_w = (self.win_size.width - insp - 104.0).max(200.0);
                            let vis_pr = avail_w / self.piano_px_per_beat.max(1.0);
                            if rel_b < self.piano_scroll_x_beats {
                                self.piano_scroll_x_beats = (rel_b - 0.5).max(0.0);
                            } else if rel_b > self.piano_scroll_x_beats + vis_pr * 0.94 {
                                self.piano_scroll_x_beats = (rel_b - vis_pr * 0.1).max(0.0);
                            }
                        }
                    }
                }
                // Poll live microphone peak meter and drain recording ring buffer off the RT thread.
                self.poll_mic_tick();
                // Drain opt-in localhost AI Agent Bridge requests onto the UI thread.
                self.poll_agent_bridge();
                // Poll out-of-process background plugin scan without blocking the UI thread.
                if let Some(rx) = &self.plugin_scan_rx {
                    match rx.try_recv() {
                        Ok((plugins, failures)) => {
                            let _ = config::save_plugin_cache(&plugins);
                            let total = plugins.len();
                            self.scanned_plugins = plugins;
                            self.plugin_scan_rx = None;
                            let restored = self.rehydrate_missing_clap_devices();
                            self.notice = format!("Found {total} plugins.");
                            if restored > 0 {
                                self.notice.push_str(&format!(" This song got back {restored} that were missing."));
                            }
                            if !failures.is_empty() {
                                let (shown, more) = (failures.len().min(3), failures.len().saturating_sub(3));
                                self.notice.push_str(&format!(" Could not use: {}", failures[..shown].join(", ")));
                                self.notice.push_str(&if more > 0 { format!(" and {more} more.") } else { ".".into() });
                            }
                            self.plugin_scan_failures = failures;
                        }
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            self.plugin_scan_rx = None;
                            self.notice = "Plugin scan ended unexpectedly.".into();
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => {}
                    }
                }
                // Poll non-blocking Save As dialog without freezing the UI event loop.
                if let Some(rx) = &self.save_dialog_rx {
                    match rx.try_recv() {
                        Ok(Some(path)) => {
                            self.save_dialog_rx = None;
                            match self.save_to(&path) {
                                Ok(saved) => {
                                    if self.project_folder.is_none() {
                                        self.project_folder = project_io::create_session_dir(&saved.display().to_string()).ok();
                                    }
                                    self.project_file = Some(saved.clone());
                                    self.app_config.push_recent(saved.clone());
                                    let _ = config::save_config(&self.app_config);
                                    self.clear_own_recovery();
                                    self.dirty = false;
                                    self.notice = format!("Saved {}", saved.file_name().unwrap_or_default().to_string_lossy());
                                    if self.pending_action.is_some() {
                                        return self.finish_pending_action();
                                    }
                                }
                                Err(e) => {
                                    self.pending_action = None;
                                    self.notice = format!("Save error: {e}");
                                }
                            }
                        }
                        Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            self.save_dialog_rx = None;
                            self.pending_action = None;
                            self.notice = "Save cancelled.".into();
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => {}
                    }
                }
                // Poll non-blocking Export Audio dialog and kick off offline bounce on a worker thread.
                if let Some(rx) = &self.bounce_dialog_rx {
                    match rx.try_recv() {
                        Ok(Some(out)) => {
                            self.bounce_dialog_rx = None;
                            if let Err(e) = self.start_export(out, export_job::ExportKind::Mixdown, false) {
                                self.notice = e;
                            }
                        }
                        Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            self.bounce_dialog_rx = None;
                            self.notice = "Export cancelled.".into();
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => {}
                    }
                }
                self.poll_export();
                self.poll_ai_task();
                if let Some(rx) = &self.share_dialog_rx {
                    match rx.try_recv() {
                        Ok(Some(path)) => {
                            self.share_dialog_rx = None;
                            if let Err(e) = self.save_sharing_copy(path) {
                                self.notice = e;
                            }
                        }
                        Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected) => self.share_dialog_rx = None,
                        Err(std::sync::mpsc::TryRecvError::Empty) => {}
                    }
                }
                // Always autosave into internal app data dir (with folder/file context) so startup
                // always detects unsaved work — including legacy folder projects — with zero stray files.
                if !self.editor_baselines.is_empty() && self.last_autosave.elapsed() >= Duration::from_secs(20) {
                    self.note_plugin_window_edits();
                    if !self.dirty {
                        self.last_autosave = Instant::now(); // nothing to save: look again in a while
                    }
                }
                if self.dirty
                    && self.pending_recovery.is_none()
                    && self.last_autosave.elapsed() >= Duration::from_secs(20)
                {
                    let dir = project_io::default_autosave_dir();
                    // Include unsaved edits made in plugin windows.
                    let mut recovery = self.project.clone();
                    Self::capture_states_into(&mut recovery, &mut self.clap_instances);
                    let _ = project_io::autosave_recovery_with_context(
                        &dir,
                        &recovery,
                        self.project_folder.as_deref(),
                        self.project_file.as_deref(),
                    );
                    self.last_autosave = Instant::now();
                }
        iced::Task::none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_movements_replace_what_was_there() {
        let wheel = [(Tick(1000), 100), (Tick(1004), 200), (Tick(1100), 300)];
        let mut bends = vec![(Tick(0), 1), (Tick(50), 2), (Tick(500), 3)];
        write_wheel(&mut bends, &wheel, Tick(960), Tick::ZERO, None);
        assert_eq!(bends, [(Tick(0), 1), (Tick(40), 200), (Tick(140), 300), (Tick(500), 3)]);

        // Around the end of a loop, in a clip whose first beat was cut off.
        let mut bends = Vec::new();
        write_wheel(&mut bends, &[(Tick(1900), 5), (Tick(970), 6)], Tick(960), Tick(960), Some(960));
        assert_eq!(bends, [(Tick(970), 6), (Tick(1900), 5)]);

        // Moved before the clip starts: only the last position counts.
        let mut bends = Vec::new();
        write_wheel(&mut bends, &[(Tick(100), 5), (Tick(600), 6)], Tick(960), Tick::ZERO, None);
        assert_eq!(bends, [(Tick(0), 6)]);
    }
}
