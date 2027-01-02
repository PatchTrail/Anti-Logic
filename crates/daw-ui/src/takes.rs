//! Takes: several recordings of the same part. Each round of a loop becomes one, and so does
//! recording over an earlier recording. Cut the clip, then pick the best take for each part.

use crate::*;
use daw_core::{Take, TakeSet};

/// Blend where two takes meet, so that the change cannot click.
const JOIN_SECS: f64 = 0.01;
/// Shorter rounds are leftovers: the loop started again just before Stop, for example.
const SHORTEST_SECS: f64 = 0.5;

/// Where a clip's audio lies on the common time line of its takes.
fn clip_span(clip: &Clip, take: &Take) -> Option<(i64, i64)> {
    match clip {
        Clip::Audio { source_offset, source_length, .. } => {
            let from = *source_offset as i64 - take.from as i64 + take.at;
            Some((from, from + *source_length as i64))
        }
        Clip::Midi { .. } => None,
    }
}

/// The take a clip plays: same file, and the most audio in common.
fn playing_take(clip: &Clip, takes: &[Take]) -> Option<usize> {
    let Clip::Audio { asset, source_offset, source_length, reversed: false, loop_enabled: false, .. } = clip else {
        return None;
    };
    let common = |t: &Take| (source_offset + source_length).min(t.from + t.frames).saturating_sub(*source_offset.max(&t.from));
    (0..takes.len()).filter(|i| takes[*i].asset == *asset && common(&takes[*i]) > 0).max_by_key(|i| common(&takes[*i]))
}

/// Cut a recording that ran for several rounds of a loop into takes. `start` is where its first
/// frame plays in the song and may be before 0. All in frames; the loop start is time 0 of the takes.
pub(crate) fn loop_takes(asset: AssetId, frames: u64, start: i64, (from, to): (u64, u64), sample_rate: u32) -> Vec<Take> {
    let (from, to, frames) = (from as i64, to as i64, frames as i64);
    let round = to - from;
    if round <= 0 {
        return Vec::new();
    }
    let shortest = ((SHORTEST_SECS * f64::from(sample_rate)) as i64).min(round / 2);
    let mut takes = Vec::new();
    let mut begin = from;
    // A run-up before the loop is a part of its own.
    if (shortest..frames).contains(&(from - start)) {
        takes.push(Take { asset, from: 0, frames: (from - start) as u64, at: start - from });
    }
    while begin < start + frames {
        let a = (begin - start).clamp(0, frames);
        let b = (begin + round - start).clamp(0, frames);
        if b - a >= shortest {
            takes.push(Take { asset, from: a as u64, frames: (b - a) as u64, at: start + a - begin });
        }
        begin += round;
    }
    takes
}

/// Fill the whole time line: the longest take first (the latest of them, if several are complete),
/// others where it has nothing. Returns (take, from, to).
fn arrange(takes: &[Take], shortest: i64) -> Vec<(usize, i64, i64)> {
    let mut order: Vec<usize> = (0..takes.len()).collect();
    order.sort_by_key(|i| (std::cmp::Reverse(takes[*i].frames / 2_400), std::cmp::Reverse(*i)));
    let mut out: Vec<(usize, i64, i64)> = Vec::new();
    for i in order {
        let mut free = vec![(takes[i].at, takes[i].at + takes[i].frames as i64)];
        for (_, a, b) in &out {
            free = free.iter().flat_map(|(x, y)| [(*x, (*y).min(*a)), ((*x).max(*b), *y)]).filter(|(x, y)| y > x).collect();
        }
        out.extend(free.into_iter().filter(|(x, y)| y - x >= shortest || takes.len() == 1).map(|(x, y)| (i, x, y)));
    }
    out.sort_by_key(|p| p.1);
    out
}

impl TaktApp {
    fn take_set_of(&self, clip: &Clip) -> Option<(usize, usize)> {
        self.project.take_sets.iter().enumerate().find_map(|(s, set)| playing_take(clip, &set.takes).map(|t| (s, t)))
    }

    /// (number of takes, the one this clip plays, counted from 0)
    pub(crate) fn clip_takes(&self, clip: &Clip) -> Option<(usize, usize)> {
        self.take_set_of(clip).map(|(s, t)| (self.project.take_sets[s].takes.len(), t))
    }

    fn clip_samples(&self, clip: &Clip) -> (i64, i64) {
        let start = self.tempo_map.tick_to_samples(clip.start(), self.sample_rate) as i64;
        let len = if let Clip::Audio { source_length, .. } = clip { *source_length as i64 } else { 0 };
        (start, start + len)
    }

    /// Put a new recording on its track. `takes` lie on a time line that begins at `origin` in the
    /// song. Earlier recordings at the same place become takes too and make room.
    pub(crate) fn place_recording(&mut self, tid: TrackId, mut takes: Vec<Take>, origin: i64, name: &str) -> Option<ClipId> {
        let shortest = (0.05 * f64::from(self.sample_rate)) as i64;
        let pieces = arrange(&takes, shortest);
        let (begin, end) = (pieces.first()?.1 + origin, pieces.iter().map(|p| p.2).max()? + origin);
        let pos = self.project.tracks.iter().position(|t| t.id == tid)?;

        // Earlier recordings here
        let mut kept = Vec::new();
        let mut earlier: Vec<Take> = Vec::new();
        for clip in std::mem::take(&mut self.project.tracks[pos].clips) {
            let (a, b) = self.clip_samples(&clip);
            let recorded = match &clip {
                Clip::Audio { asset, reversed: false, loop_enabled: false, .. } => self.project.assets.iter().any(|x| {
                    x.id == *asset
                        && matches!(&x.location, AssetLocation::Project { path } if path.starts_with("assets/mic-take-"))
                }),
                _ => false,
            };
            if !recorded || b.min(end) - a.max(begin) < shortest {
                kept.push(clip);
                continue;
            }
            let Clip::Audio { asset, source_offset, source_length, .. } = &clip else { continue };
            let (old, old_origin) = match self.take_set_of(&clip) {
                Some((s, t)) => {
                    let takes = self.project.take_sets[s].takes.clone();
                    let at = clip_span(&clip, &takes[t]).map_or(0, |span| span.0);
                    (takes, a - at)
                }
                None => (vec![Take { asset: *asset, from: *source_offset, frames: *source_length, at: 0 }], a),
            };
            for t in old {
                let t = Take { at: t.at + old_origin - origin, ..t };
                if !earlier.iter().any(|e| (e.asset, e.from) == (t.asset, t.from)) {
                    earlier.push(t);
                }
            }
            let tick = |s: i64| self.tempo_map.samples_to_tick(s.max(0) as u64, self.sample_rate);
            let mut rest = clip;
            if a < begin
                && let Some((left, right)) = clip_ops::split_clip_at_tick(&rest, tick(begin), &mut self.ids, &self.tempo_map, self.sample_rate)
            {
                kept.push(left);
                rest = right;
            }
            if b > end
                && let Some((_, right)) = clip_ops::split_clip_at_tick(&rest, tick(end), &mut self.ids, &self.tempo_map, self.sample_rate)
            {
                kept.push(right);
            }
        }

        let mut newest = None;
        for (i, from, to) in pieces {
            let t = takes[i];
            let id = self.ids.clip();
            let start = (from + origin).max(0);
            kept.push(Clip::Audio {
                id,
                name: name.to_string(),
                start: self.tempo_map.samples_to_tick(start as u64, self.sample_rate),
                asset: t.asset,
                source_offset: (t.from as i64 + from - t.at) as u64,
                source_length: (to - from) as u64,
                fade_in_ticks: Tick::ZERO,
                fade_out_ticks: Tick::ZERO,
                fade_in_curve: AutomationCurve::Linear,
                fade_out_curve: AutomationCurve::Linear,
                loop_enabled: false,
                gain_db: 0.0,
                automation: Vec::new(),
                reversed: false,
            });
            newest = Some(id);
        }
        self.project.tracks[pos].clips = kept;
        if !earlier.is_empty() || takes.len() > 1 {
            // Oldest first, so that the numbers stay the same when more takes are added.
            let known = |s: &TakeSet| s.takes.iter().any(|t| earlier.iter().any(|e| (e.asset, e.from) == (t.asset, t.from)));
            self.project.take_sets.retain(|s| !known(s));
            earlier.append(&mut takes);
            self.project.take_sets.push(TakeSet { takes: earlier });
        }
        if let Some(cid) = newest {
            self.blend_takes(tid, cid);
        }
        self.name_takes(tid);
        newest
    }

    /// Show on each clip which take it plays. Names given by the user stay.
    fn name_takes(&mut self, tid: TrackId) {
        let sets = &self.project.take_sets;
        let Some(track) = self.project.tracks.iter_mut().find(|t| t.id == tid) else { return };
        for clip in &mut track.clips {
            let Some(n) = sets.iter().find_map(|s| playing_take(clip, &s.takes)) else { continue };
            if let Clip::Audio { name, .. } = clip
                && (name.starts_with("Mic Take ") || name.starts_with("Take "))
            {
                *name = format!("Take {}", n + 1);
            }
        }
    }

    /// Smooth over the places where this clip meets another part of the same takes.
    fn blend_takes(&mut self, tid: TrackId, cid: ClipId) {
        let Some(track) = self.project.tracks.iter().find(|t| t.id == tid) else { return };
        let Some(clip) = track.clips.iter().find(|c| c.id() == cid) else { return };
        let Some((set, _)) = self.take_set_of(clip) else { return };
        let (a, b) = self.clip_samples(clip);
        let near = i64::from(self.sample_rate / 50);
        let mut pairs = Vec::new();
        for other in track.clips.iter().filter(|c| c.id() != cid && self.take_set_of(c).is_some_and(|(s, _)| s == set)) {
            let (x, y) = self.clip_samples(other);
            if x < a && (y - a).abs() <= near {
                pairs.push((other.id(), cid));
            } else if x > a && (b - x).abs() <= near {
                pairs.push((cid, other.id()));
            }
        }
        for (first, second) in pairs {
            let track = self.project.tracks.iter_mut().find(|t| t.id == tid).expect("found above");
            let find = |id| track.clips.iter().position(|c| c.id() == id);
            let (Some(i), Some(j)) = (find(first), find(second)) else { continue };
            let frames = |c: &Clip| match c {
                Clip::Audio { asset, .. } => self.audio_assets.get(asset).map_or(0, |b| b.len() as u64),
                Clip::Midi { .. } => 0,
            };
            let (mut a, mut b) = (track.clips[i].clone(), track.clips[j].clone());
            let sizes = (frames(&a), frames(&b));
            if clip_ops::crossfade_pair(&mut a, &mut b, sizes, JOIN_SECS, &self.tempo_map, self.sample_rate).is_ok() {
                track.clips[i] = a;
                track.clips[j] = b;
            }
        }
    }

    /// Let a clip play take `n` (counted from 0). Where that take has nothing, the old one stays.
    pub(crate) fn pick_take(&mut self, tid: TrackId, cid: ClipId, n: usize) -> Result<(), String> {
        if self.is_track_locked(tid) {
            return Err("Track is locked — unlock it first".into());
        }
        let pos = self.project.tracks.iter().position(|t| t.id == tid).ok_or("Track not found")?;
        let at = self.project.tracks[pos].clips.iter().position(|c| c.id() == cid).ok_or("Clip not found")?;
        let mut piece = self.project.tracks[pos].clips[at].clone();
        let (set, now) = self.take_set_of(&piece).ok_or("This clip has only one take")?;
        let takes = &self.project.take_sets[set].takes;
        let (old, new) = (takes[now], *takes.get(n).ok_or_else(|| format!("There are only {} takes", takes.len()))?);
        if n == now {
            return Ok(());
        }
        // Blends reach a little beyond the edges of a take.
        let sr = i64::from(self.sample_rate);
        let file = self.audio_assets.get(&new.asset).map_or(0, |b| b.len() as i64);
        let lo = new.at - (new.from as i64).min(sr / 20);
        let hi = new.at + new.frames as i64 + (file - (new.from + new.frames) as i64).clamp(0, sr / 20);
        let (t0, t1) = clip_span(&piece, &old).ok_or("Not an audio clip")?;
        if t1.min(hi) - t0.max(lo) < sr / 10 {
            return Err(format!("Take {} has nothing recorded here", n + 1));
        }
        let before = self.project.clone();
        let (song, _) = self.clip_samples(&piece);
        let tick = |t: i64| self.tempo_map.samples_to_tick((song + t - t0).max(0) as u64, self.sample_rate);
        let mut out = Vec::new();
        if t0 < lo {
            let (left, right) = clip_ops::split_clip_at_tick(&piece, tick(lo), &mut self.ids, &self.tempo_map, self.sample_rate)
                .ok_or_else(|| format!("Take {} starts a moment later", n + 1))?;
            out.push(left);
            piece = right;
        }
        if t1 > hi {
            let (left, right) = clip_ops::split_clip_at_tick(&piece, tick(hi), &mut self.ids, &self.tempo_map, self.sample_rate)
                .ok_or_else(|| format!("Take {} ends a moment earlier", n + 1))?;
            out.push(right);
            piece = left;
        }
        if let Clip::Audio { asset, source_offset, source_length, .. } = &mut piece {
            let t = *source_offset as i64 - old.from as i64 + old.at;
            *asset = new.asset;
            *source_offset = (new.from as i64 + t - new.at).max(0) as u64;
            *source_length = (*source_length).min((file as u64).saturating_sub(*source_offset));
        }
        let id = piece.id();
        out.push(piece);
        self.project.tracks[pos].clips.splice(at..=at, out);
        self.blend_takes(tid, id);
        self.name_takes(tid);
        self.selected_clip = Some(id);
        self.commit_edit("Pick Take", before);
        self.invalidate_timeline();
        self.notice = format!("Playing take {}", n + 1);
        Ok(())
    }

    pub(crate) fn takes_row(&self, tid: TrackId, cid: ClipId) -> Option<Element<'_, Message>> {
        let clip = self.project.tracks.iter().find(|t| t.id == tid)?.clips.iter().find(|c| c.id() == cid)?;
        let (count, now) = self.clip_takes(clip)?;
        let mut line = row![text("Take").size(13.0).color(theme::text_primary())].spacing(4).align_y(iced::Alignment::Center);
        for n in 0..count {
            line = line.push(
                button(text((n + 1).to_string()).size(12.0))
                    .style(theme::btn_tab(n == now))
                    .padding([5, 10])
                    .on_press(Message::PickTake(tid, cid, n)),
            );
        }
        let hint = text("Cut the clip at the playhead, then pick the best take for each part")
            .size(11.0)
            .color(theme::text_muted());
        Some(iced::widget::column![line.wrap(), hint].spacing(4).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: u32 = 48_000;
    const A: AssetId = AssetId(1);

    #[test]
    fn a_looped_recording_is_cut_into_rounds() {
        // Loop from 2 s to 6 s, recording from 4 s: half a round, two full ones, then a leftover.
        let s = |secs: f64| (secs * f64::from(SR)) as u64;
        let t = loop_takes(A, s(10.1), s(4.0) as i64, (s(2.0), s(6.0)), SR);
        let got: Vec<_> = t.iter().map(|t| (t.from, t.frames, t.at)).collect();
        assert_eq!(got, [(0, s(2.0), s(2.0) as i64), (s(2.0), s(4.0), 0), (s(6.0), s(4.0), 0)]);
        assert_eq!(arrange(&t, 2_400), [(2, 0, s(4.0) as i64)]);
        // Recording began one second before the loop: that second stays, and the last round plays.
        let t = loop_takes(A, s(9.0), s(1.0) as i64, (s(2.0), s(6.0)), SR);
        assert_eq!((t[0].from, t[0].at, t[0].frames), (0, -(s(1.0) as i64), s(1.0)));
        assert_eq!(arrange(&t, 2_400), [(0, -(s(1.0) as i64), 0), (2, 0, s(4.0) as i64)]);
        // The microphone is heard 10 ms late: everything moves forward, and the start is cut off.
        let t = loop_takes(A, s(8.0), -480, (0, s(4.0)), SR);
        assert_eq!((t[0].from, t[0].at, t[0].frames), (480, 0, s(4.0)));
        assert_eq!((t[1].from, t[1].at, t[1].frames), (s(4.0) + 480, 0, s(4.0) - 480));
        // Two halves fill the loop together.
        let t = loop_takes(A, s(3.0), s(2.0) as i64, (0, s(4.0)), SR);
        assert_eq!(arrange(&t, 2_400), [(1, 0, s(1.0) as i64), (0, s(2.0) as i64, s(4.0) as i64)]);
    }
}
