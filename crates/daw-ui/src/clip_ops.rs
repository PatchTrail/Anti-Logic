//! Timeline clip editing helpers (`duplicate`, `split at playhead`) and CPU-only
//! monophonic **Hum / Melody -> MIDI** extraction built on `daw_engine::YinPitchDetector`.

use crate::TaktApp;
use daw_core::{AutomationCurve, Clip, ClipId, IdGen, MidiNote, TempoMap, Tick, TrackId};
use daw_engine::{AudioBuffer, PitchDetector, YinPitchDetector};

/// Clone a MIDI or Audio clip directly after itself using fresh unique IDs.
pub(crate) fn duplicate_clip(clip: &Clip, ids: &mut IdGen, audio_len_ticks: Tick) -> Clip {
    match clip {
        Clip::Midi {
            name,
            start,
            length,
            content_offset_ticks,
            fade_in_ticks,
            fade_out_ticks,
            fade_in_curve,
            fade_out_curve,
            notes,
            pitch_bend,
            gain_db,
            automation,
            ..
        } => {
            let new_cid = ids.clip();
            let cloned_notes = notes
                .iter()
                .map(|n| MidiNote {
                    id: ids.note(),
                    pitch: n.pitch,
                    start: n.start,
                    length: n.length,
                    velocity: n.velocity,
                    muted: n.muted,
                })
                .collect();
            Clip::Midi {
                id: new_cid,
                name: format!("{name} (copy)"),
                start: Tick(start.0 + length.0),
                length: *length,
                content_offset_ticks: *content_offset_ticks,
                fade_in_ticks: *fade_in_ticks,
                fade_out_ticks: *fade_out_ticks,
                fade_in_curve: *fade_in_curve,
                fade_out_curve: *fade_out_curve,
                notes: cloned_notes,
                pitch_bend: pitch_bend.clone(),
                loop_enabled: false,
                gain_db: *gain_db,
                automation: daw_core::remap_clip_automation(automation, new_cid),
            }
        }
        Clip::Audio {
            name,
            start,
            asset,
            source_offset,
            source_length,
            fade_in_ticks,
            fade_out_ticks,
            fade_in_curve,
            fade_out_curve,
            gain_db,
            automation,
            reversed,
            ..
        } => {
            let new_cid = ids.clip();
            Clip::Audio {
                id: new_cid,
                name: format!("{name} (copy)"),
                start: Tick(start.0 + audio_len_ticks.0.max(240)),
                asset: *asset,
                source_offset: *source_offset,
                source_length: *source_length,
                fade_in_ticks: *fade_in_ticks,
                fade_out_ticks: *fade_out_ticks,
                fade_in_curve: *fade_in_curve,
                fade_out_curve: *fade_out_curve,
                loop_enabled: false,
                gain_db: *gain_db,
                automation: daw_core::remap_clip_automation(automation, new_cid),
                reversed: *reversed,
            }
        }
    }
}

/// Split a MIDI or Audio clip at `split_tick`. Returns `None` if `split_tick` falls outside the clip.
pub(crate) fn split_clip_at_tick(
    clip: &Clip,
    split_tick: Tick,
    ids: &mut IdGen,
    tempo_map: &TempoMap,
    sample_rate: u32,
) -> Option<(Clip, Clip)> {
    match clip {
        Clip::Midi {
            name,
            start,
            length,
            content_offset_ticks,
            fade_in_ticks,
            fade_out_ticks,
            fade_in_curve,
            fade_out_curve,
            notes,
            pitch_bend,
            gain_db,
            automation,
            ..
        } => {
            let end = Tick(start.0 + length.0);
            if split_tick.0 <= start.0 + 120 || split_tick.0 >= end.0 - 120 {
                return None;
            }
            let vis_cut = split_tick.0 - start.0;
            let rel_cut = content_offset_ticks.0 + vis_cut;
            let mut left_notes = Vec::new();
            let mut right_notes = Vec::new();
            for n in notes {
                let ns = n.start.0;
                let ne = n.start.0 + n.length.0;
                if ne <= rel_cut {
                    left_notes.push(MidiNote { id: ids.note(), ..*n });
                } else if ns >= rel_cut {
                    right_notes.push(MidiNote {
                        id: ids.note(),
                        start: Tick(ns - rel_cut),
                        ..*n
                    });
                } else {
                    // Straddles the cut: slice cleanly into two contiguous notes
                    left_notes.push(MidiNote {
                        id: ids.note(),
                        length: Tick((rel_cut - ns).max(60)),
                        ..*n
                    });
                    right_notes.push(MidiNote {
                        id: ids.note(),
                        start: Tick::ZERO,
                        length: Tick((ne - rel_cut).max(60)),
                        ..*n
                    });
                }
            }
            let left_pb = pitch_bend.iter().copied().filter(|(t, _)| t.0 < rel_cut).collect();
            let right_pb = pitch_bend
                .iter()
                .copied()
                .filter(|(t, _)| t.0 >= rel_cut)
                .map(|(t, v)| (Tick(t.0 - rel_cut), v))
                .collect();
            let left_id = ids.clip();
            let right_id = ids.clip();
            let (left_auto, right_auto) = split_clip_automation(automation, Tick(vis_cut), left_id, right_id);
            let left = Clip::Midi {
                id: left_id,
                name: name.clone(),
                start: *start,
                length: Tick(vis_cut),
                content_offset_ticks: *content_offset_ticks,
                fade_in_ticks: Tick(fade_in_ticks.0.min(vis_cut)),
                fade_out_ticks: Tick::ZERO,
                fade_in_curve: *fade_in_curve,
                fade_out_curve: daw_core::AutomationCurve::Linear,
                notes: left_notes,
                pitch_bend: left_pb,
                loop_enabled: false,
                gain_db: *gain_db,
                automation: left_auto,
            };
            let right_len = end.0 - split_tick.0;
            let right = Clip::Midi {
                id: right_id,
                name: name.clone(),
                start: split_tick,
                length: Tick(right_len),
                content_offset_ticks: Tick::ZERO,
                fade_in_ticks: Tick::ZERO,
                fade_out_ticks: Tick(fade_out_ticks.0.min(right_len)),
                fade_in_curve: daw_core::AutomationCurve::Linear,
                fade_out_curve: *fade_out_curve,
                notes: right_notes,
                pitch_bend: right_pb,
                loop_enabled: false,
                gain_db: *gain_db,
                automation: right_auto,
            };
            Some((left, right))
        }
        Clip::Audio {
            name,
            start,
            asset,
            source_offset,
            source_length,
            fade_in_ticks,
            fade_out_ticks,
            fade_in_curve,
            fade_out_curve,
            gain_db,
            automation,
            reversed,
            ..
        } => {
            let start_s = tempo_map.tick_to_samples(*start, sample_rate);
            let cut_s = tempo_map.tick_to_samples(split_tick, sample_rate);
            if cut_s <= start_s + 256 || cut_s >= start_s + source_length.saturating_sub(256) {
                return None;
            }
            let left_len = cut_s - start_s;
            let right_len = *source_length - left_len;
            let left_ticks = (split_tick.0 - start.0).max(0);
            let end_tick = tempo_map.samples_to_tick(start_s + *source_length, sample_rate);
            let right_ticks = (end_tick.0 - split_tick.0).max(0);
            let (left_off, right_off) = if *reversed {
                (*source_offset + right_len, *source_offset)
            } else {
                (*source_offset, *source_offset + left_len)
            };
            let left_id = ids.clip();
            let right_id = ids.clip();
            let (left_auto, right_auto) =
                split_clip_automation(automation, Tick(left_ticks), left_id, right_id);
            let left = Clip::Audio {
                id: left_id,
                name: name.clone(),
                start: *start,
                asset: *asset,
                source_offset: left_off,
                source_length: left_len,
                fade_in_ticks: Tick(fade_in_ticks.0.min(left_ticks)),
                fade_out_ticks: Tick::ZERO,
                fade_in_curve: *fade_in_curve,
                fade_out_curve: daw_core::AutomationCurve::Linear,
                loop_enabled: false,
                gain_db: *gain_db,
                automation: left_auto,
                reversed: *reversed,
            };
            let right = Clip::Audio {
                id: right_id,
                name: name.clone(),
                start: split_tick,
                asset: *asset,
                source_offset: right_off,
                source_length: right_len,
                fade_in_ticks: Tick::ZERO,
                fade_out_ticks: Tick(fade_out_ticks.0.min(right_ticks)),
                fade_in_curve: daw_core::AutomationCurve::Linear,
                fade_out_curve: *fade_out_curve,
                loop_enabled: false,
                gain_db: *gain_db,
                automation: right_auto,
                reversed: *reversed,
            };
            Some((left, right))
        }
    }
}

/// Extract a monophonic MIDI melody clip from an audio region using `daw_engine::YinPitchDetector`.
/// Runs strictly on CPU (no GPU or downloads required) and rejects brief noise blips (< 65 ms).
pub(crate) fn extract_melody_to_midi(
    buffer: &AudioBuffer,
    source_offset: u64,
    source_length: u64,
    clip_start: Tick,
    clip_name: &str,
    tempo_map: &TempoMap,
    sample_rate: u32,
    ids: &mut IdGen,
) -> Clip {
    let sr = sample_rate as f32;
    let total_frames = buffer.len();
    let start_f = (source_offset as usize).min(total_frames);
    let end_f = ((source_offset + source_length) as usize).min(total_frames);
    let hop = 512usize;
    let win = 1024usize;
    let mut ring = vec![0.0f32; 2048];
    let mut det = YinPitchDetector::new(sr);
    let mut frames: Vec<(usize, Option<u8>, f32)> = Vec::new(); // (rel_sample, midi, rms)

    let mut pos = start_f;
    while pos + win <= end_f {
        let mut energy = 0.0f32;
        for i in 0..win {
            let s = 0.5 * (buffer.left[pos + i] + buffer.right[pos + i]);
            ring[i] = s;
            energy += s * s;
        }
        let rms = (energy / win as f32).sqrt();
        let midi = if rms >= 0.025 {
            det.detect_hz(&ring, win, sr)
                .map(|hz| (69.0 + 12.0 * (hz / 440.0).log2()).round().clamp(24.0, 108.0) as u8)
        } else {
            None
        };
        frames.push((pos - start_f, midi, rms));
        pos += hop;
    }

    let min_note_samples = (sr * 0.065) as usize;
    let start_song_s = tempo_map.tick_to_samples(clip_start, sample_rate);
    let mut notes = Vec::new();
    let mut cur: Option<(u8, usize, usize, f32, usize)> = None; // (pitch, s_start, s_end, rms_sum, count)

    let flush = |cur: &mut Option<(u8, usize, usize, f32, usize)>, out: &mut Vec<MidiNote>, ids: &mut IdGen| {
        if let Some((pitch, s0, s1, rms_sum, cnt)) = cur.take()
            && s1.saturating_sub(s0) >= min_note_samples
        {
            let t0 = tempo_map.samples_to_tick(start_song_s + s0 as u64, sample_rate);
            let t1 = tempo_map.samples_to_tick(start_song_s + s1 as u64, sample_rate);
            let avg_rms = rms_sum / cnt.max(1) as f32;
            let vel = (55.0 + avg_rms * 140.0).round().clamp(40.0, 118.0) as u8;
            out.push(MidiNote {
                id: ids.note(),
                pitch,
                start: Tick((t0.0 - clip_start.0).max(0)),
                length: Tick((t1.0 - t0.0).max(120)),
                velocity: vel,
                muted: false,
            });
        }
    };

    for (rel_s, midi_opt, rms) in frames {
        match (midi_opt, &mut cur) {
            (Some(p), Some((cp, _, s1, rms_sum, cnt))) if *cp == p => {
                *s1 = rel_s + hop;
                *rms_sum += rms;
                *cnt += 1;
            }
            (Some(p), _) => {
                flush(&mut cur, &mut notes, ids);
                cur = Some((p, rel_s, rel_s + hop, rms, 1));
            }
            (None, _) => flush(&mut cur, &mut notes, ids),
        }
    }
    flush(&mut cur, &mut notes, ids);

    let end_tick = tempo_map.samples_to_tick(start_song_s + end_f.saturating_sub(start_f) as u64, sample_rate);
    Clip::Midi {
        id: ids.clip(),
        name: format!("{clip_name} MIDI"),
        start: clip_start,
        length: Tick((end_tick.0 - clip_start.0).max(960)),
        content_offset_ticks: Tick::ZERO,
        fade_in_ticks: Tick::ZERO,
        fade_out_ticks: Tick::ZERO,
        fade_in_curve: daw_core::AutomationCurve::Linear,
        fade_out_curve: daw_core::AutomationCurve::Linear,
        notes,
        pitch_bend: Vec::new(),
        loop_enabled: false,
        gain_db: 0.0,
        automation: Vec::new(),
    }
}

/// Compute the non-destructive `gain_db` needed to normalize `[source_offset, +source_length)` to `target_dbfs`.
/// Returns `None` if the slice is effectively silent (`peak < 1e-6`).
pub(crate) fn compute_normalize_gain_db(
    buffer: &AudioBuffer,
    source_offset: u64,
    source_length: u64,
    target_dbfs: f32,
) -> Option<f32> {
    let len = buffer.len();
    let start = (source_offset as usize).min(len);
    let end = start.saturating_add(source_length as usize).min(len);
    if start >= end {
        return None;
    }
    let mut peak = 0.0f32;
    for i in start..end {
        peak = peak.max(buffer.left[i].abs()).max(buffer.right[i].abs());
    }
    if peak < 1e-6 || !peak.is_finite() {
        return None;
    }
    let peak_db = 20.0 * peak.log10();
    Some((target_dbfs - peak_db).clamp(-48.0, 12.0))
}

fn split_clip_automation(
    lanes: &[daw_core::AutomationLane],
    cut_local: Tick,
    left_id: daw_core::ClipId,
    right_id: daw_core::ClipId,
) -> (Vec<daw_core::AutomationLane>, Vec<daw_core::AutomationLane>) {
    let mut left = Vec::new();
    let mut right = Vec::new();
    for lane in lanes {
        let retarget = |cid: daw_core::ClipId| match &lane.target {
            daw_core::ParamId::ClipGain(_) => daw_core::ParamId::ClipGain(cid),
            daw_core::ParamId::ClipPan(_) => daw_core::ParamId::ClipPan(cid),
            other => other.clone(),
        };
        let cut_val = lane.evaluate(cut_local);
        let mut l_pts: Vec<_> = lane.points.iter().copied().filter(|p| p.tick < cut_local).collect();
        let mut r_pts: Vec<_> = lane
            .points
            .iter()
            .copied()
            .filter(|p| p.tick >= cut_local)
            .map(|p| daw_core::AutomationPoint { tick: Tick(p.tick.0 - cut_local.0), ..p })
            .collect();
        if let Some(cv) = cut_val {
            if l_pts.is_empty() && !r_pts.is_empty() {
                l_pts.push(daw_core::AutomationPoint {
                    tick: Tick::ZERO,
                    value: cv,
                    curve: daw_core::AutomationCurve::Linear,
                });
            } else if !l_pts.is_empty() {
                l_pts.push(daw_core::AutomationPoint {
                    tick: cut_local,
                    value: cv,
                    curve: daw_core::AutomationCurve::Linear,
                });
            }
            if r_pts.is_empty() && !l_pts.is_empty() {
                r_pts.push(daw_core::AutomationPoint {
                    tick: Tick::ZERO,
                    value: cv,
                    curve: daw_core::AutomationCurve::Linear,
                });
            } else if !r_pts.is_empty() && r_pts[0].tick != Tick::ZERO {
                r_pts.insert(
                    0,
                    daw_core::AutomationPoint {
                        tick: Tick::ZERO,
                        value: cv,
                        curve: daw_core::AutomationCurve::Linear,
                    },
                );
            }
        }
        if !l_pts.is_empty() {
            left.push(daw_core::AutomationLane {
                target: retarget(left_id),
                points: l_pts,
                mode: lane.mode,
            });
        }
        if !r_pts.is_empty() {
            right.push(daw_core::AutomationLane {
                target: retarget(right_id),
                points: r_pts,
                mode: lane.mode,
            });
        }
    }
    (left, right)
}

/// Length of the crossfade made where two clips only touch.
pub(crate) const CROSSFADE_SECS: f64 = 0.1;

/// Make `a` blend into `b`, the next clip. Clips that touch first get some of the audio hidden
/// beyond their edges, so that there is something to blend.
pub(crate) fn crossfade_pair(
    a: &mut Clip,
    b: &mut Clip,
    (a_frames, b_frames): (u64, u64),
    secs: f64,
    tm: &TempoMap,
    sr: u32,
) -> Result<(), String> {
    let span = |c: &Clip| match c {
        Clip::Audio { start, source_length, .. } => {
            let s = tm.tick_to_samples(*start, sr);
            (s, s + source_length)
        }
        Clip::Midi { .. } => (0, 0),
    };
    if a.loop_enabled() {
        return Err("Stop looping the first clip before crossfading".into());
    }
    if span(b).0 > span(a).1 + u64::from(sr / 50) {
        return Err("Move the two clips together first".into());
    }
    let continues = match (&*a, &*b) {
        (
            Clip::Audio { asset, source_offset, reversed: false, .. },
            Clip::Audio { asset: asset_b, source_offset: offset_b, reversed: false, .. },
        ) => asset == asset_b && (source_offset + (span(b).0 - span(a).0)).abs_diff(*offset_b) < 64,
        _ => false,
    };
    let goal = (secs * f64::from(sr)) as i64;
    let missing = |a: &Clip, b: &Clip| (goal - (span(a).1 as i64 - span(b).0 as i64)).max(0);
    let trim = |c: &mut Clip, frames: u64, to: u64, left: bool| {
        if let Clip::Audio { start, source_offset, source_length, reversed, .. } = c {
            let tick = tm.samples_to_tick(to, sr);
            (*start, *source_offset, *source_length) = crate::timeline::trim_audio_clip(
                *start, *source_offset, *source_length, frames, tick, tm, sr, left, *reversed,
            );
        }
    };
    // Half from each side; if one side has nothing hidden, the other gives all of it.
    let half = missing(a, b) / 2;
    let to = span(a).1 + half as u64;
    if half > 0 {
        trim(a, a_frames, to, false);
        let (to, old) = (span(b).0.saturating_sub(missing(a, b) as u64), b.start());
        trim(b, b_frames, to, true);
        shift_clip_automation(b, Tick(old.0 - b.start().0));
    }
    if missing(a, b) > 2 {
        let to = span(a).1 + missing(a, b) as u64;
        trim(a, a_frames, to, false);
    }
    let (a_span, b_span) = (span(a), span(b));
    let overlap = a_span.1.saturating_sub(b_span.0);
    if overlap < u64::from(sr / 200) {
        return Err("Nothing to blend here: drag one clip over the end of the other first".into());
    }
    if overlap >= (a_span.1 - a_span.0).min(b_span.1 - b_span.0) {
        return Err("One clip covers the other completely. Leave some of both uncovered".into());
    }
    let ticks = |from: u64, to: u64| Tick(tm.samples_to_tick(to, sr).0 - tm.samples_to_tick(from, sr).0);
    a.set_fades(a.fade_in_ticks(), ticks(b_span.0, a_span.1), ticks(a_span.0, a_span.1));
    b.set_fades(ticks(b_span.0, a_span.1), b.fade_out_ticks(), ticks(b_span.0, b_span.1));
    // The same recording on both sides adds up exactly with straight lines. Different sounds
    // would dip in the middle, so they get fuller curves.
    let curve = if continues { AutomationCurve::Linear } else { AutomationCurve::EaseOut };
    a.set_fade_out_curve(curve);
    b.set_fade_in_curve(curve);
    Ok(())
}

/// Keep clip automation in place when the clip's start moves earlier.
fn shift_clip_automation(clip: &mut Clip, by: Tick) {
    if let Clip::Audio { automation, .. } = clip {
        for point in automation.iter_mut().flat_map(|l| &mut l.points) {
            point.tick.0 += by.0;
        }
    }
}

impl TaktApp {
    pub(crate) fn split_clip(&mut self, tid: TrackId, cid: ClipId, at: Tick) -> Result<(ClipId, ClipId), String> {
        self.clip_menu = None;
        if self.is_track_locked(tid) {
            return Err("Track is locked — unlock it to split clips".into());
        }
        let before = self.project.clone();
        let track = self.project.tracks.iter_mut().find(|t| t.id == tid).ok_or("Track not found")?;
        let pos = track.clips.iter().position(|c| c.id() == cid).ok_or("Clip not found")?;
        if track.clips[pos].loop_enabled() {
            return Err("This clip repeats. Switch its Loop off first, then split it".into());
        }
        let (left, right) =
            split_clip_at_tick(&track.clips[pos], at, &mut self.ids, &self.tempo_map, self.sample_rate)
                .ok_or("Move playhead inside the clip to split it")?;
        let (lid, rid) = (left.id(), right.id());
        track.clips[pos] = left;
        track.clips.insert(pos + 1, right);
        self.selected_track = Some(tid);
        self.selected_clip = Some(rid);
        self.heal_selection();
        self.commit_edit("Split Clip", before);
        self.invalidate_timeline();
        self.notice = "Split clip at playhead (Undo to revert)".into();
        Ok((lid, rid))
    }

    /// Blend the clip into the one after it.
    pub(crate) fn crossfade_clip(&mut self, tid: TrackId, cid: ClipId, secs: f64) -> Result<(), String> {
        self.clip_menu = None;
        if self.is_track_locked(tid) {
            return Err("Track is locked — unlock it first".into());
        }
        let before = self.project.clone();
        let track = self.project.tracks.iter_mut().find(|t| t.id == tid).ok_or("Track not found")?;
        let first = track.clips.iter().position(|c| c.id() == cid).ok_or("Clip not found")?;
        let from = track.clips[first].start();
        let next = (0..track.clips.len())
            .filter(|i| *i != first && matches!(track.clips[*i], Clip::Audio { .. }) && track.clips[*i].start() > from)
            .min_by_key(|i| track.clips[*i].start())
            .ok_or("There is no audio clip after this one to blend into")?;
        let frames = |c: &Clip| match c {
            Clip::Audio { asset, .. } => self.audio_assets.get(asset).map_or(0, |b| b.len() as u64),
            Clip::Midi { .. } => 0,
        };
        let (mut a, mut b) = (track.clips[first].clone(), track.clips[next].clone());
        if !matches!(a, Clip::Audio { .. }) {
            return Err("Crossfades are for audio clips".into());
        }
        let sizes = (frames(&a), frames(&b));
        crossfade_pair(&mut a, &mut b, sizes, secs, &self.tempo_map, self.sample_rate)?;
        track.clips[first] = a;
        track.clips[next] = b;
        self.commit_edit("Crossfade", before);
        self.invalidate_timeline();
        self.notice = "Crossfade added. Drag the fade dots to change it.".into();
        Ok(())
    }
}

/// An audio clip for tests: `offset..offset + len` of asset `asset`.
#[cfg(test)]
pub(crate) fn test_audio_clip(id: u64, asset: u64, start: i64, offset: u64, len: u64) -> Clip {
    Clip::Audio {
        id: ClipId(id),
        name: "Take".into(),
        start: Tick(start),
        asset: daw_core::AssetId(asset),
        source_offset: offset,
        source_length: len,
        fade_in_ticks: Tick::ZERO,
        fade_out_ticks: Tick::ZERO,
        fade_in_curve: AutomationCurve::Linear,
        fade_out_curve: AutomationCurve::Linear,
        loop_enabled: false,
        gain_db: 0.0,
        automation: Vec::new(),
        reversed: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::TempoEvent;
    use std::f32::consts::TAU;
    use std::sync::Arc;

    #[test]
    fn duplicate_and_split_midi_clip_preserve_notes() {
        let mut ids = IdGen::new(1);
        let tm = TempoMap::from_events(&[TempoEvent::new(Tick::ZERO, 120.0)]);
        let clip = Clip::Midi {
            id: ids.clip(),
            name: "Lead".into(),
            start: Tick(0),
            length: Tick(3840),
            content_offset_ticks: Tick::ZERO,
            fade_in_ticks: Tick::ZERO,
            fade_out_ticks: Tick::ZERO,
            fade_in_curve: daw_core::AutomationCurve::Linear,
            fade_out_curve: daw_core::AutomationCurve::Linear,
            notes: vec![MidiNote {
                id: ids.note(),
                pitch: 64,
                start: Tick(960),
                length: Tick(1920),
                velocity: 90,
                muted: false,
            }],
            pitch_bend: Vec::new(),
            loop_enabled: false,
            gain_db: 0.0,
            automation: Vec::new(),
        };
        let dup = duplicate_clip(&clip, &mut ids, Tick::ZERO);
        assert_eq!(dup.start(), Tick(3840));
        assert_ne!(dup.id(), clip.id());

        let (l, r) = split_clip_at_tick(&clip, Tick(1920), &mut ids, &tm, 48_000).unwrap();
        let Clip::Midi { notes: ln, length: ll, .. } = l else { panic!() };
        let Clip::Midi { notes: rn, start: rs, .. } = r else { panic!() };
        assert_eq!(ll, Tick(1920));
        assert_eq!(rs, Tick(1920));
        assert_eq!(ln[0].length, Tick(960));
        assert_eq!(rn[0].start, Tick::ZERO);
        assert_eq!(rn[0].length, Tick(960));
    }

    #[test]
    fn extract_melody_to_midi_detects_a4_then_c5() {
        let sr = 48_000u32;
        let half = 24_000usize; // 0.5s each
        let mut samples = vec![0.0f32; half * 2];
        for i in 0..half {
            samples[i] = (TAU * 440.0 * i as f32 / sr as f32).sin() * 0.45;
        }
        for i in 0..half {
            samples[half + i] = (TAU * 523.25 * i as f32 / sr as f32).sin() * 0.45;
        }
        let arc: Arc<[f32]> = Arc::from(samples);
        let buf = AudioBuffer { left: arc.clone(), right: arc };
        let tm = TempoMap::from_events(&[TempoEvent::new(Tick::ZERO, 120.0)]);
        let mut ids = IdGen::new(1);
        let clip = extract_melody_to_midi(&buf, 0, (half * 2) as u64, Tick::ZERO, "Hum", &tm, sr, &mut ids);
        let Clip::Midi { notes, .. } = clip else { panic!() };
        let pitches: Vec<u8> = notes.iter().map(|n| n.pitch).collect();
        assert_eq!(pitches, vec![69, 72], "expected A4 (69) then C5 (72), got {notes:?}");
    }

    #[test]
    fn duplicate_and_split_remap_and_split_clip_automation() {
        let mut ids = IdGen::new(10);
        let tm = TempoMap::from_events(&[TempoEvent::new(Tick::ZERO, 120.0)]);
        let cid = ids.clip();
        let clip = Clip::Midi {
            id: cid,
            name: "Auto".into(),
            start: Tick(0),
            length: Tick(3840),
            content_offset_ticks: Tick::ZERO,
            fade_in_ticks: Tick::ZERO,
            fade_out_ticks: Tick::ZERO,
            fade_in_curve: daw_core::AutomationCurve::Linear,
            fade_out_curve: daw_core::AutomationCurve::Linear,
            notes: Vec::new(),
            pitch_bend: Vec::new(),
            loop_enabled: false,
            gain_db: -3.5,
            automation: vec![daw_core::AutomationLane {
                target: daw_core::ParamId::ClipGain(cid),
                points: vec![
                    daw_core::AutomationPoint { tick: Tick(0), value: -12.0, curve: daw_core::AutomationCurve::Linear },
                    daw_core::AutomationPoint { tick: Tick(3840), value: 0.0, curve: daw_core::AutomationCurve::Linear },
                ],
                mode: daw_core::AutomationMode::Relative,
            }],
        };
        let dup = duplicate_clip(&clip, &mut ids, Tick::ZERO);
        assert_eq!(dup.gain_db(), -3.5);
        assert_eq!(dup.automation()[0].target, daw_core::ParamId::ClipGain(dup.id()));

        let (l, r) = split_clip_at_tick(&clip, Tick(1920), &mut ids, &tm, 48_000).unwrap();
        assert_eq!(l.gain_db(), -3.5);
        assert_eq!(r.gain_db(), -3.5);
        assert_eq!(l.automation()[0].target, daw_core::ParamId::ClipGain(l.id()));
        assert_eq!(r.automation()[0].target, daw_core::ParamId::ClipGain(r.id()));
        assert!((l.automation()[0].evaluate(Tick(1920)).unwrap() - (-6.0)).abs() < 1e-4);
        assert!((r.automation()[0].evaluate(Tick(0)).unwrap() - (-6.0)).abs() < 1e-4);

        // Leading held value: single point after the cut still preserves value on left half.
        let mut late_pt = clip.clone();
        late_pt.automation_mut()[0].points = vec![daw_core::AutomationPoint {
            tick: Tick(2880),
            value: -9.0,
            curve: daw_core::AutomationCurve::Step,
        }];
        let (ll, rr) = split_clip_at_tick(&late_pt, Tick(1920), &mut ids, &tm, 48_000).unwrap();
        assert_eq!(ll.automation()[0].evaluate(Tick(0)), Some(-9.0));
        assert_eq!(rr.automation()[0].evaluate(Tick(960)), Some(-9.0));
    }

    #[test]
    fn normalize_and_reversed_audio_split_compute_exact_values() {
        let buf = AudioBuffer::from_mono(vec![0.25f32; 48_000]);
        let g = compute_normalize_gain_db(&buf, 0, 48_000, -1.0).unwrap();
        // 0.25 peak = -12.04 dBFS -> normalizing to -1.0 dBFS requires +11.04 dB
        assert!((g - 11.041).abs() < 0.05, "expected ~+11.04 dB, got {g}");
        assert!(compute_normalize_gain_db(&AudioBuffer::from_mono(vec![0.0; 1024]), 0, 1024, -1.0).is_none());

        let mut ids = IdGen::new(20);
        let tm = TempoMap::from_events(&[TempoEvent::new(Tick::ZERO, 120.0)]);
        // 1 second at 120 BPM = 2 beats = 1920 ticks; split in half at tick 960 (24,000 samples)
        let clip = Clip::Audio {
            id: ids.clip(),
            name: "Rev".into(),
            start: Tick::ZERO,
            asset: daw_core::AssetId(1),
            source_offset: 1000,
            source_length: 48_000,
            fade_in_ticks: Tick::ZERO,
            fade_out_ticks: Tick::ZERO,
            fade_in_curve: daw_core::AutomationCurve::Linear,
            fade_out_curve: daw_core::AutomationCurve::Linear,
            loop_enabled: false,
            gain_db: 0.0,
            automation: Vec::new(),
            reversed: true,
        };
        let (l, r) = split_clip_at_tick(&clip, Tick(960), &mut ids, &tm, 48_000).unwrap();
        let (Clip::Audio { source_offset: lo, source_length: ll, reversed: lr, .. },
             Clip::Audio { source_offset: ro, source_length: rl, reversed: rr, .. }) = (l, r) else { panic!() };
        assert!(lr && rr);
        assert_eq!((lo, ll), (25_000, 24_000));
        assert_eq!((ro, rl), (1_000, 24_000));
    }

    /// Two clips on one track, rendered by the engine without any effects.
    fn play(a: Clip, b: Clip, audio: &[f32], frames: usize) -> Vec<f32> {
        use std::sync::Arc;
        let mut p = daw_core::Project::new_starter();
        p.tracks.truncate(1);
        p.tracks[0].instrument = None;
        p.tracks[0].clips = vec![a, b];
        let buf = daw_engine::AudioBuffer { left: audio.into(), right: audio.into() };
        let assets = std::collections::HashMap::from([(daw_core::AssetId(7), buf)]);
        let snap = daw_engine::ArrangementSnapshot::compile(&p, 48_000, &assets, &Default::default());
        let mut eng = daw_engine::AudioEngine::new(48_000, Arc::new(Default::default()), None, None, None);
        eng.set_snapshot_direct(Arc::new(snap));
        eng.set_playing(true);
        let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
        for (l, r) in l.chunks_mut(256).zip(r.chunks_mut(256)) {
            eng.process_planar(l, r);
        }
        l
    }

    #[test]
    fn a_split_and_crossfaded_recording_sounds_untouched() {
        let tm = TempoMap::from_events(&[daw_core::TempoEvent::new(Tick::ZERO, 120.0)]);
        let audio: Vec<f32> = (0..96_000).map(|i| 0.3 * (i as f32 * 0.05).sin()).collect();
        let whole = test_audio_clip(1, 7, 0, 0, 96_000);
        let (mut a, mut b) = split_clip_at_tick(&whole, Tick(1920), &mut IdGen::new(50), &tm, 48_000).unwrap();
        crossfade_pair(&mut a, &mut b, (96_000, 96_000), 0.1, &tm, 48_000).unwrap();
        let (joined, plain) = (play(a, b, &audio, 90_000), play(whole, test_audio_clip(9, 7, 999_999, 0, 10), &audio, 90_000));
        let off = joined.iter().zip(&plain).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max);
        assert!(plain[40_000..60_000].iter().any(|v| v.abs() > 0.1));
        assert!(off < 0.01, "differs by {off}");
    }

    #[test]
    fn crossfades_need_clips_that_meet_and_audio_to_blend() {
        let tm = TempoMap::from_events(&[daw_core::TempoEvent::new(Tick::ZERO, 120.0)]);
        let run = |a: &mut Clip, b: &mut Clip| crossfade_pair(a, b, (48_000, 48_000), 0.1, &tm, 48_000);
        // 48000 frames are 1920 ticks here. Nothing is hidden beyond the edges of a whole recording.
        assert!(run(&mut test_audio_clip(1, 7, 0, 0, 48_000), &mut test_audio_clip(2, 7, 1920, 0, 48_000)).is_err());
        assert!(run(&mut test_audio_clip(1, 7, 0, 0, 48_000), &mut test_audio_clip(2, 7, 3000, 0, 48_000)).is_err());
        let (mut a, mut b) = (test_audio_clip(1, 7, 0, 0, 48_000), test_audio_clip(2, 7, 1440, 0, 48_000));
        run(&mut a, &mut b).unwrap();
        assert_eq!((a.fade_out_ticks(), b.fade_in_ticks()), (Tick(480), Tick(480)));
        assert_eq!(a.fade_out_curve(), AutomationCurve::EaseOut);
    }
}
