//! Standard MIDI File (`.mid` SMF Format 1) import and export using `midly 0.5`.
//! Respects Anti-Logic's non-destructive clip trimming (`content_offset_ticks`) and tempo/time-signature maps.

use daw_core::{
    AutomationCurve, Clip, Device, DeviceKind, IdGen, MidiNote, Project, SynthParams,
    TICKS_PER_QUARTER, TempoEvent, Tick, Track,
};
use midly::num::{u15, u24, u28, u4, u7};
use midly::{Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind};
use std::collections::HashMap;
use std::path::Path;

/// Export all MIDI tracks from `project` to a Standard MIDI File (`.mid`, Format 1, 960 PPQ).
/// Returns total number of exported note-on events.
pub fn export_project_to_mid(project: &Project, out_path: &Path) -> Result<usize, String> {
    let ppq = TICKS_PER_QUARTER as u16;
    let mut tracks_out: Vec<Vec<TrackEvent<'_>>> = Vec::new();
    let name_bufs: Vec<Vec<u8>> = project
        .tracks
        .iter()
        .map(|t| t.name.clone().into_bytes())
        .collect();

    // Track 0: tempo + time signature conductor track
    let mut meta_track: Vec<(u64, TrackEventKind<'_>)> = Vec::new();
    let bpm = project.build_tempo_map().initial_bpm().clamp(20.0, 300.0);
    let us_per_beat = (60_000_000.0 / bpm).round() as u32;
    meta_track.push((0, TrackEventKind::Meta(MetaMessage::Tempo(u24::new(us_per_beat)))));
    let sig_den_pow = (project.time_sig.1.max(1) as f32).log2().round().clamp(0.0, 7.0) as u8;
    meta_track.push((
        0,
        TrackEventKind::Meta(MetaMessage::TimeSignature(
            project.time_sig.0.max(1),
            sig_den_pow,
            24,
            8,
        )),
    ));
    for ev in &project.tempo_map {
        if ev.tick.0 > 0 {
            let us = (60_000_000.0 / ev.bpm.clamp(20.0, 300.0)).round() as u32;
            meta_track.push((
                ev.tick.0 as u64,
                TrackEventKind::Meta(MetaMessage::Tempo(u24::new(us))),
            ));
        }
    }
    tracks_out.push(to_delta_events(meta_track));

    let mut total_notes = 0usize;
    for (idx, tr) in project.tracks.iter().enumerate() {
        let mut evs: Vec<(u64, TrackEventKind<'_>)> = Vec::new();
        let ch = u4::new((idx % 16) as u8);
        evs.push((
            0,
            TrackEventKind::Meta(MetaMessage::TrackName(name_bufs[idx].as_slice())),
        ));
        for clip in &tr.clips {
            let Clip::Midi {
                start,
                length,
                content_offset_ticks,
                notes,
                ..
            } = clip
            else {
                continue;
            };
            let win_lo = content_offset_ticks.0.max(0);
            let win_hi = win_lo + length.0.max(0);
            for n in notes {
                if n.muted {
                    continue;
                }
                let n_lo = n.start.0;
                let n_hi = n.start.0 + n.length.0.max(1);
                if n_hi <= win_lo || n_lo >= win_hi {
                    continue;
                }
                let abs_on = (start.0 + (n_lo.max(win_lo) - win_lo)).max(0) as u64;
                let abs_off = (start.0 + (n_hi.min(win_hi) - win_lo)).max(abs_on as i64 + 1) as u64;
                let key = u7::new(n.pitch.min(127));
                let vel = u7::new(n.velocity.clamp(1, 127));
                evs.push((
                    abs_on,
                    TrackEventKind::Midi {
                        channel: ch,
                        message: MidiMessage::NoteOn { key, vel },
                    },
                ));
                evs.push((
                    abs_off,
                    TrackEventKind::Midi {
                        channel: ch,
                        message: MidiMessage::NoteOff {
                            key,
                            vel: u7::new(0),
                        },
                    },
                ));
                total_notes += 1;
            }
        }
        if evs.len() > 1 {
            evs.sort_by_key(|(t, k)| {
                let ord = match k {
                    TrackEventKind::Meta(_) => 0u8,
                    TrackEventKind::Midi {
                        message: MidiMessage::NoteOff { .. },
                        ..
                    } => 1u8,
                    _ => 2u8,
                };
                (*t, ord)
            });
            tracks_out.push(to_delta_events(evs));
        }
    }

    let smf = Smf {
        header: Header {
            format: Format::Parallel,
            timing: Timing::Metrical(u15::new(ppq)),
        },
        tracks: tracks_out,
    };
    let mut buf = Vec::new();
    smf.write_std(&mut buf)
        .map_err(|e| format!("MIDI encode failed: {e}"))?;
    if let Some(parent) = out_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::write(out_path, buf).map_err(|e| format!("MIDI write failed: {e}"))?;
    Ok(total_notes)
}

fn to_delta_events<'a>(mut evs: Vec<(u64, TrackEventKind<'a>)>) -> Vec<TrackEvent<'a>> {
    evs.sort_by_key(|(t, _)| *t);
    let mut out = Vec::with_capacity(evs.len() + 1);
    let mut prev = 0u64;
    for (t, kind) in evs {
        let delta = t.saturating_sub(prev);
        prev = t;
        out.push(TrackEvent {
            delta: u28::new(delta.min(0x0FFF_FFFF) as u32),
            kind,
        });
    }
    out.push(TrackEvent {
        delta: u28::new(0),
        kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
    });
    out
}

/// Import a Standard MIDI File (`.mid`) into `project` as new Synth tracks.
/// Returns `(tracks_added, notes_added)`.
pub fn import_mid_into_project(
    project: &mut Project,
    ids: &mut IdGen,
    mid_path: &Path,
) -> Result<(usize, usize), String> {
    let bytes = std::fs::read(mid_path).map_err(|e| format!("Read MIDI failed: {e}"))?;
    let smf = Smf::parse(&bytes).map_err(|e| format!("Parse MIDI failed: {e}"))?;
    let ppq = match smf.header.timing {
        Timing::Metrical(t) => t.as_int().max(1) as f64,
        Timing::Timecode(_, _) => {
            return Err("SMPTE timecode MIDI files are not yet supported (expected PPQ metrical timing)".into());
        }
    };
    let scale = TICKS_PER_QUARTER as f64 / ppq;
    let mut tracks_added = 0usize;
    let mut notes_added = 0usize;

    for (ti, tr) in smf.tracks.iter().enumerate() {
        let mut abs_src: u64 = 0;
        let mut name: Option<String> = None;
        let mut active: HashMap<(u8, u8), Vec<(i64, u8)>> = HashMap::new();
        let mut notes: Vec<MidiNote> = Vec::new();
        let mut max_end: i64 = 0;

        for ev in tr {
            abs_src += ev.delta.as_int() as u64;
            let tick = (abs_src as f64 * scale).round() as i64;
            match ev.kind {
                TrackEventKind::Meta(MetaMessage::TrackName(raw)) => {
                    let s = String::from_utf8_lossy(raw).trim().to_string();
                    if !s.is_empty() {
                        name = Some(s);
                    }
                }
                TrackEventKind::Meta(MetaMessage::Tempo(us)) if ti == 0 && tick == 0 => {
                    let bpm = (60_000_000.0 / us.as_int().max(1) as f64).clamp(20.0, 300.0);
                    if project.tempo_map.is_empty() {
                        project.tempo_map.push(TempoEvent::new(Tick::ZERO, bpm));
                    } else {
                        project.tempo_map[0].bpm = bpm;
                    }
                }
                TrackEventKind::Meta(MetaMessage::TimeSignature(num, den_pow, _, _)) if ti == 0 && tick == 0 => {
                    let den = 1u8.checked_shl(den_pow as u32).unwrap_or(4).max(1);
                    project.time_sig = (num.max(1), den);
                }
                TrackEventKind::Midi { channel, message } => match message {
                    MidiMessage::NoteOn { key, vel } if vel.as_int() > 0 => {
                        active
                            .entry((channel.as_int(), key.as_int()))
                            .or_default()
                            .push((tick, vel.as_int()));
                    }
                    MidiMessage::NoteOff { key, .. }
                    | MidiMessage::NoteOn { key, .. } => {
                        if let Some(stack) = active.get_mut(&(channel.as_int(), key.as_int()))
                            && let Some((on_t, vel)) = stack.pop()
                        {
                            let len = (tick - on_t).max(60);
                            max_end = max_end.max(on_t + len);
                            notes.push(MidiNote {
                                id: ids.note(),
                                pitch: key.as_int(),
                                start: Tick(on_t),
                                length: Tick(len),
                                velocity: vel.clamp(1, 127),
                                muted: false,
                            });
                        }
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        if notes.is_empty() {
            continue;
        }
        notes.sort_by_key(|n| (n.start.0, n.pitch));
        notes_added += notes.len();
        let bar = daw_core::ticks_per_bar(project.time_sig);
        let clip_len = ((max_end + bar - 1) / bar).max(1) * bar;
        let tname = name.unwrap_or_else(|| format!("MIDI Track {}", tracks_added + 1));
        let dev_id = ids.device();
        let color_index = (project.tracks.len() % 8) as u8;
        project.tracks.push(Track {
            id: ids.track(),
            name: tname.clone(),
            strip: Default::default(),
            solo: false,
            instrument: Some(Device {
                id: dev_id,
                bypassed: false,
                kind: DeviceKind::BuiltinSynth(SynthParams::default()),
            }),
            clips: vec![Clip::Midi {
                id: ids.clip(),
                name: tname,
                start: Tick::ZERO,
                length: Tick(clip_len),
                content_offset_ticks: Tick::ZERO,
                fade_in_ticks: Tick::ZERO,
                fade_out_ticks: Tick::ZERO,
                fade_in_curve: AutomationCurve::Linear,
                fade_out_curve: AutomationCurve::Linear,
                notes,
                pitch_bend: Vec::new(),
                loop_enabled: false,
            }],
            automation: Vec::new(),
            color_index,
            locked: false,
        });
        tracks_added += 1;
    }

    if tracks_added == 0 {
        return Err("MIDI file contained no playable note tracks".into());
    }
    Ok((tracks_added, notes_added))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mid_roundtrip_preserves_tempo_tracks_and_notes() {
        let tmp = tempfile::tempdir().unwrap();
        let mid_path = tmp.path().join("roundtrip.mid");
        let proj = Project::new_starter();
        let exported = export_project_to_mid(&proj, &mid_path).unwrap();
        assert!(exported >= 4);

        let mut target = Project::new_starter();
        target.tracks.clear();
        target.tempo_map = vec![TempoEvent::new(Tick::ZERO, 95.0)];
        let mut ids = target.next_id_gen();
        let (tracks, notes) = import_mid_into_project(&mut target, &mut ids, &mid_path).unwrap();
        assert_eq!(tracks, 1);
        assert_eq!(notes, exported);
        assert!((target.build_tempo_map().initial_bpm() - 120.0).abs() < 0.5);
    }
}
