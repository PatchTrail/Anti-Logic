//! Turns a recording into notes, several at once: piano, guitar, chords. Runs on the processor with
//! Spotify's Basic Pitch model (Apache-2.0). The model is not part of Anti-Logic: it is downloaded
//! once, on first use. The note search below is a Rust version of the one in Basic Pitch
//! (Copyright 2022 Spotify AB).

use crate::ai_task::{self, TaskDone, TaskState, TaskTarget};
use crate::*;
use std::path::Path;
use tract_onnx::prelude::*;

const MODEL_URL: &str = "https://raw.githubusercontent.com/spotify/basic-pitch/fa5997af0a8210982619003269994a1be25eddf3/basic_pitch/saved_models/icassp_2022/nmp.onnx";
const MODEL_SHA256: &str = "2c3c1d144bfa61ad236e92e169c13535c880469a12a047d4e73451f2c059a0ec";
const RATE: u32 = 22_050;
const HOP: usize = 256;
/// Samples and result rows of one run of the model.
const WINDOW: usize = 2 * RATE as usize - HOP;
const ROWS: usize = 172;
/// Rows dropped at each end of a run, where the model hears too little of the surroundings.
const EDGE: usize = 15;
const KEYS: usize = 88;
const LOWEST: u8 = 21;

const ONSET_LEVEL: f32 = 0.5;
const NOTE_LEVEL: f32 = 0.3;
const SHORTEST: usize = 11;
/// A note goes on through gaps shorter than this many rows.
const GAP: usize = 11;

type Rows = Vec<[f32; KEYS]>;

/// A note in seconds from the start of the recording.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FoundNote {
    pub(crate) start: f64,
    pub(crate) end: f64,
    pub(crate) pitch: u8,
    pub(crate) velocity: u8,
}

/// The model file, downloaded if it is not there yet.
fn model_file(state: &TaskState) -> Result<PathBuf, String> {
    let dir = neural_worker::own_env_dir().with_file_name("models");
    let file = dir.join("basic-pitch.onnx");
    if free_plugins::check_download(&file, MODEL_SHA256).is_ok() {
        return Ok(file);
    }
    state.set(0.01, "Downloading the note model (once)");
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    let part = dir.join(format!("basic-pitch.{}.part", std::process::id()));
    let res = free_plugins::run_curl(MODEL_URL, state, &part)
        .and_then(|()| free_plugins::check_download(&part, MODEL_SHA256))
        .and_then(|()| std::fs::rename(&part, &file).map_err(|e| e.to_string()));
    if res.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    res.map(|()| file)
}

/// `mono` has the sample rate [`RATE`].
fn listen(model: &Path, mono: &[f32], state: &TaskState) -> TractResult<Option<(Rows, Rows)>> {
    let model = tract_onnx::onnx()
        .model_for_path(model)?
        .with_input_fact(0, f32::fact([1, WINDOW, 1]).into())?
        .into_optimized()?
        .into_runnable()?;
    let step = WINDOW - 2 * EDGE * HOP;
    let lead = EDGE * HOP;
    let (mut notes, mut onsets) = (Rows::new(), Rows::new());
    let total = mono.len() + lead;
    for from in (0..total).step_by(step) {
        if state.is_cancelled() {
            return Ok(None);
        }
        state.set(0.05 + 0.9 * from as f32 / total as f32, "Listening for notes");
        let at = |i: usize| (from + i).checked_sub(lead).and_then(|i| mono.get(i)).copied().unwrap_or(0.0);
        let input = tract_ndarray::Array3::from_shape_fn((1, WINDOW, 1), |(_, i, _)| at(i));
        let out = model.run(tvec!(Tensor::from(input).into()))?;
        for (rows, tensor) in [(&mut onsets, &out[0]), (&mut notes, &out[1])] {
            let view = tensor.to_array_view::<f32>()?;
            rows.extend((EDGE..ROWS - EDGE).map(|r| std::array::from_fn(|k| view[[0, r, k]])));
        }
    }
    let heard = mono.len() * (ROWS - 2 * EDGE) / step;
    notes.truncate(heard);
    onsets.truncate(heard);
    Ok(Some((notes, onsets)))
}

/// Where a note gets suddenly louder it probably starts anew, even if the model saw no onset.
fn add_loudness_jumps(onsets: &mut Rows, notes: &Rows) {
    let max = |rows: &Rows| rows.iter().flatten().copied().fold(0.0f32, f32::max);
    let mut jumps: Rows = vec![[0.0; KEYS]; notes.len()];
    for r in 2..notes.len() {
        for k in 0..KEYS {
            jumps[r][k] = (notes[r][k] - notes[r - 1][k].max(notes[r - 2][k])).max(0.0);
        }
    }
    let (top_onset, top_jump) = (max(onsets), max(&jumps));
    if top_jump <= 0.0 {
        return;
    }
    for (o, j) in onsets.iter_mut().flatten().zip(jumps.iter().flatten()) {
        *o = o.max(j * top_onset / top_jump);
    }
}

/// Rows (from, to) and key of every note, with its strength from 0 to 1.
fn find_notes(notes: &Rows, mut onsets: Rows) -> Vec<(usize, usize, usize, f32)> {
    let n = notes.len();
    if n < 3 {
        return Vec::new();
    }
    add_loudness_jumps(&mut onsets, notes);
    let mut left = notes.clone();
    let mut found = Vec::new();
    let strength = |a: usize, b: usize, k: usize| notes[a..b].iter().map(|r| r[k]).sum::<f32>() / (b - a) as f32;
    // The neighbouring keys always sound along a little: they belong to the same note.
    let clear = |left: &mut Rows, r: usize, k: usize| left[r][k.saturating_sub(1)..=(k + 1).min(KEYS - 1)].fill(0.0);

    for start in (1..n - 1).rev() {
        for k in (0..KEYS).rev() {
            let level = onsets[start][k];
            if level < ONSET_LEVEL || level <= onsets[start - 1][k] || level <= onsets[start + 1][k] {
                continue;
            }
            let (mut i, mut quiet) = (start + 1, 0);
            while i < n - 1 && quiet < GAP {
                quiet = if left[i][k] < NOTE_LEVEL { quiet + 1 } else { 0 };
                i += 1;
            }
            let end = i - quiet;
            if end <= start + SHORTEST {
                continue;
            }
            (start..end).for_each(|r| clear(&mut left, r, k));
            found.push((start, end, k, strength(start, end, k)));
        }
    }

    // What still sounds are notes without a clear start. Loudest first.
    let mut rest: Vec<(usize, usize)> =
        (0..n).flat_map(|r| (0..KEYS).map(move |k| (r, k))).filter(|&(r, k)| left[r][k] > NOTE_LEVEL).collect();
    rest.sort_by(|a, b| left[b.0][b.1].total_cmp(&left[a.0][a.1]));
    for (mid, k) in rest {
        if left[mid][k] <= NOTE_LEVEL {
            continue; // part of a louder one
        }
        left[mid][k] = 0.0;
        let (mut i, mut quiet) = (mid + 1, 0);
        while i < n - 1 && quiet < GAP {
            quiet = if left[i][k] < NOTE_LEVEL { quiet + 1 } else { 0 };
            clear(&mut left, i, k);
            i += 1;
        }
        let end = i - 1 - quiet;
        let (mut i, mut quiet) = (mid.saturating_sub(1), 0);
        while i > 0 && quiet < GAP {
            quiet = if left[i][k] < NOTE_LEVEL { quiet + 1 } else { 0 };
            clear(&mut left, i, k);
            i -= 1;
        }
        let start = i + 1 + quiet;
        if end > start + SHORTEST {
            found.push((start, end, k, strength(start, end, k)));
        }
    }
    found.sort_by_key(|n| (n.0, n.2));
    found
}

/// Every run of the model covers a little less time than its rows say.
fn row_to_seconds(row: usize) -> f64 {
    let hop = HOP as f64 / f64::from(RATE);
    let drift = hop * (ROWS as f64 - WINDOW as f64 / HOP as f64) + 0.0018;
    (row as f64 * hop - drift * (row / ROWS) as f64).max(0.0)
}

pub(crate) fn recording_to_notes(left: &[f32], right: &[f32], sr: u32, state: &TaskState) -> Result<Vec<FoundNote>, String> {
    let model = model_file(state)?;
    state.set(0.03, "Preparing");
    let (l, r) = audio_files::resample_stereo(left, right, sr, RATE)?;
    let mono: Vec<f32> = l.iter().zip(&r).map(|(l, r)| 0.5 * (l + r)).collect();
    let rows = listen(&model, &mono, state).map_err(|e| format!("the note model failed: {e}"))?;
    let (notes, onsets) = rows.ok_or(ai_task::CANCELLED)?;
    state.set(0.96, "Writing the notes");
    Ok(find_notes(&notes, onsets)
        .into_iter()
        .map(|(a, b, key, strength)| FoundNote {
            start: row_to_seconds(a),
            end: row_to_seconds(b),
            pitch: LOWEST + key as u8,
            velocity: (strength * 127.0).round().clamp(1.0, 127.0) as u8,
        })
        .collect())
}

impl TaktApp {
    /// Write down what an audio clip plays, as a new track below the others.
    pub(crate) fn clip_to_notes(&mut self, tid: TrackId, cid: ClipId) -> Result<(), String> {
        self.clip_menu = None;
        let clip = self.project.tracks.iter().find(|t| t.id == tid).and_then(|t| t.clips.iter().find(|c| c.id() == cid));
        let Some(Clip::Audio { name, asset, source_offset, source_length, reversed, .. }) = clip else {
            return Err("Select an audio clip first".into());
        };
        let audio = self.audio_assets.get(asset).cloned().ok_or("The clip's audio file is missing")?;
        let to = (source_offset.saturating_add(*source_length) as usize).min(audio.len());
        let (range, reversed) = ((*source_offset as usize).min(to)..to, *reversed);
        let sr = self.sample_rate;
        let (title, asset) = (format!("Finding the notes in {name}"), *asset);
        if self.project_folder.is_none() {
            self.project_folder = Some(project_io::create_session_dir(&self.project.name)?);
        }
        let target = TaskTarget::Notes { track: tid, clip: cid, asset, session_dir: self.project_folder.clone() };
        self.start_ai_task(title, target, move |state| {
            let (mut l, mut r) = (audio.left[range.clone()].to_vec(), audio.right[range].to_vec());
            if reversed {
                l.reverse();
                r.reverse();
            }
            recording_to_notes(&l, &r, sr, state).map(TaskDone::Notes)
        })
    }

    /// A new track with a synthesizer that plays `clip`, selected and open in the piano roll.
    pub(crate) fn add_notes_track(&mut self, name: String, clip: Clip, undo_name: &str) {
        let before = self.project.clone();
        let (track, device) = (self.ids.track(), self.ids.device());
        let params = daw_core::SynthParams::default();
        if let Some(a) = &mut self.audio {
            a.install_processor(
                device,
                LiveProcessorPayload::Synth(Box::new(SubtractiveSynth::new(self.sample_rate as f32, params))),
            );
        }
        self.selected_track = Some(track);
        self.selected_clip = Some(clip.id());
        self.project.tracks.push(Track {
            id: track,
            name,
            strip: Default::default(),
            solo: false,
            instrument: Some(Device { id: device, bypassed: false, kind: DeviceKind::BuiltinSynth(params) }),
            clips: vec![clip],
            automation: Vec::new(),
            color_index: (self.project.tracks.len() % 6) as u8,
            locked: false,
        });
        self.drawer_open = true;
        self.drawer_tab = DrawerTab::PianoRoll;
        self.auto_frame_piano_roll();
        self.sync_drafts();
        self.heal_selection();
        self.commit_edit(undo_name, before);
        self.invalidate_timeline();
    }

    pub(crate) fn finish_clip_to_notes(&mut self, tid: TrackId, cid: ClipId, playing: AssetId, found: &[FoundNote]) {
        let clip = self.project.tracks.iter().find(|t| t.id == tid).and_then(|t| t.clips.iter().find(|c| c.id() == cid));
        let Some(Clip::Audio { name, start, asset, source_length, .. }) = clip else {
            self.notice = "The notes are ready, but their clip was deleted.".into();
            return;
        };
        if *asset != playing {
            self.notice = "The clip was changed meanwhile. Please try again.".into();
            return;
        }
        if found.is_empty() {
            self.notice = "No notes were found in this clip.".into();
            return;
        }
        let (name, start, length) = (name.clone(), *start, *source_length);
        let from = self.tempo_map.tick_to_samples(start, self.sample_rate);
        let tick = |samples: u64| Tick(self.tempo_map.samples_to_tick(from + samples, self.sample_rate).0 - start.0);
        let tick_at = |seconds: f64| tick((seconds * f64::from(self.sample_rate)).round() as u64);
        let end = tick(length).0.max(960);
        let mut notes = Vec::with_capacity(found.len());
        for n in found {
            let at = tick_at(n.start).0.clamp(0, end - 1);
            notes.push(daw_core::MidiNote {
                id: self.ids.note(),
                pitch: n.pitch,
                start: Tick(at),
                length: Tick((tick_at(n.end).0 - at).max(30)),
                velocity: n.velocity,
                muted: false,
            });
        }
        let count = notes.len();
        let clip = Clip::Midi {
            id: self.ids.clip(),
            name: format!("{name} Notes"),
            start,
            length: Tick(end),
            content_offset_ticks: Tick::ZERO,
            fade_in_ticks: Tick::ZERO,
            fade_out_ticks: Tick::ZERO,
            fade_in_curve: AutomationCurve::Linear,
            fade_out_curve: AutomationCurve::Linear,
            notes,
            pitch_bend: Vec::new(),
            loop_enabled: false,
            gain_db: 0.0,
            automation: Vec::new(),
        };
        self.add_notes_track(format!("{name} Notes"), clip, "Turn into Notes");
        self.notice = format!("Found {count} notes. They are on a new track, where you can change them and choose an instrument.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_search_joins_short_gaps_and_ignores_neighbours() {
        let (mut notes, mut onsets) = (vec![[0.0f32; KEYS]; 120], vec![[0.0f32; KEYS]; 120]);
        for r in 10..50 {
            // It dips for a moment: still one note.
            (notes[r][40], notes[r][41]) = if (25..30).contains(&r) { (0.25, 0.1) } else { (0.5, 0.4) };
        }
        notes[70..75].iter_mut().for_each(|r| r[20] = 0.9); // too short
        onsets[10][40] = 0.9;
        let found = find_notes(&notes, onsets);
        assert_eq!(found.iter().map(|n| (n.0, n.1, n.2)).collect::<Vec<_>>(), vec![(10, 50, 40)]);
        assert!(find_notes(&vec![[0.0; KEYS]; 50], vec![[0.0; KEYS]; 50]).is_empty());
    }

    /// The notes Spotify's own program finds in the same recording.
    #[test]
    #[ignore = "downloads the model"]
    fn finds_chords_melody_and_bass() {
        let mut x = vec![0.0f32; RATE as usize * 6];
        let mut tone = |pitch: f32, from: f32, to: f32, level: f32| {
            let hz = 440.0 * ((pitch - 69.0) / 12.0).exp2();
            for (i, s) in x.iter_mut().enumerate() {
                let t = i as f32 / RATE as f32;
                if (from..to).contains(&t) {
                    let u = t - from;
                    let wave: f32 = (1..6).map(|h| (std::f32::consts::TAU * hz * h as f32 * u).sin() / (h as f32).powf(1.5)).sum();
                    *s += level * wave * (-1.2 * u).exp() * (u / 0.005).min(1.0) * ((to - t) / 0.02).min(1.0);
                }
            }
        };
        for p in [60.0, 64.0, 67.0] {
            tone(p, 0.5, 1.9, 0.12);
        }
        for p in [57.0, 60.0, 64.0] {
            tone(p, 2.0, 3.4, 0.12);
        }
        for (n, p) in [72.0, 74.0, 76.0, 79.0].into_iter().enumerate() {
            let t = 3.6 + n as f32 * 0.5;
            tone(p, t, t + 0.45, 0.15);
        }
        tone(36.0, 3.6, 5.5, 0.2);

        let found = recording_to_notes(&x, &x, RATE, &TaskState::default()).unwrap();
        let played = [
            (60, 0.5), (64, 0.5), (67, 0.5), (57, 2.0), (60, 2.0), (64, 2.0),
            (72, 3.6), (36, 3.6), (74, 4.1), (76, 4.6), (79, 5.1),
        ];
        for (pitch, at) in played {
            assert!(found.iter().any(|n| n.pitch == pitch && (n.start - at).abs() < 0.04), "{pitch} at {at} s: {found:?}");
        }
        assert_eq!(found.len(), 14, "{found:?}"); // three faint overtones, as in the original
    }

    #[test]
    #[ignore = "downloads the model"]
    fn silence_and_very_short_clips_have_no_notes() {
        for len in [0, 10, 3000, 50_000] {
            assert_eq!(recording_to_notes(&vec![0.0; len], &vec![0.0; len], 48_000, &TaskState::default()), Ok(Vec::new()));
        }
    }
}
