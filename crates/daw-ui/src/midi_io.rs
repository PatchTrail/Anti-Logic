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
    let song_end = project.end_tick(&project.build_tempo_map(), 48_000);
    for (idx, tr) in project.tracks.iter().enumerate() {
        let mut evs: Vec<(u64, TrackEventKind<'_>)> = Vec::new();
        // Channel 10 (index 9) is percussion in General MIDI: drums only.
        let is_drums = matches!(tr.instrument.as_ref().map(|d| &d.kind), Some(DeviceKind::DrumSampler { .. }));
        let melodic = (idx % 15) as u8;
        let ch = u4::new(if is_drums { 9 } else { melodic + u8::from(melodic >= 9) });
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
                pitch_bend,
                loop_enabled,
                ..
            } = clip
            else {
                continue;
            };
            let win_lo = content_offset_ticks.0.max(0);
            let len = length.0.max(0);
            let stop = if *loop_enabled && len > 0 {
                daw_core::clip_loop_stop_tick(tr, clip.id(), *start, *length, song_end).0
            } else {
                start.0 + len
            };
            // Every repetition of a looped clip, as it is heard.
            for start in (start.0..stop).step_by(len.max(1) as usize).take(4096) {
                let win_hi = win_lo + len.min(stop - start);
                for (t, value) in pitch_bend.iter().filter(|(t, _)| (win_lo..win_hi).contains(&t.0)) {
                    let bend = midly::PitchBend::from_int((*value).clamp(-8192, 8191));
                    let at = (start + t.0 - win_lo).max(0) as u64;
                    evs.push((at, TrackEventKind::Midi { channel: ch, message: MidiMessage::PitchBend { bend } }));
                }
                for n in notes {
                    if n.muted {
                        continue;
                    }
                    let n_lo = n.start.0;
                    let n_hi = n.start.0 + n.length.0.max(1);
                    if n_hi <= win_lo || n_lo >= win_hi {
                        continue;
                    }
                    let abs_on = (start + (n_lo.max(win_lo) - win_lo)).max(0) as u64;
                    let abs_off = (start + (n_hi.min(win_hi) - win_lo)).max(abs_on as i64 + 1) as u64;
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
        }
        if evs.len() > 1 {
            evs.sort_by_key(|(t, k)| {
                let ord = match k {
                    TrackEventKind::Meta(_) => 0u8,
                    TrackEventKind::Midi {
                        message: MidiMessage::NoteOff { .. },
                        ..
                    } => 1u8,
                    TrackEventKind::Midi { message: MidiMessage::PitchBend { .. }, .. } => 2u8,
                    _ => 3u8,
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
    crate::project_io::write_file_atomic(out_path, &buf).map_err(|e| format!("MIDI write failed: {e}"))?;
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
    let mut imported_tempos: Vec<TempoEvent> = Vec::new();

    for (ti, tr) in smf.tracks.iter().enumerate() {
        let mut abs_src: u64 = 0;
        let mut name: Option<String> = None;
        let mut active: HashMap<(u8, u8), Vec<(i64, u8)>> = HashMap::new();
        let mut ch_notes: std::collections::BTreeMap<u8, (Vec<MidiNote>, i64)> =
            std::collections::BTreeMap::new();
        let mut ch_bends: HashMap<u8, Vec<(Tick, i16)>> = HashMap::new();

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
                TrackEventKind::Meta(MetaMessage::Tempo(us)) => {
                    let bpm = (60_000_000.0 / us.as_int().max(1) as f64).clamp(20.0, 400.0);
                    imported_tempos.push(TempoEvent::new(Tick(tick), bpm));
                }
                TrackEventKind::Meta(MetaMessage::TimeSignature(num, den_pow, _, _))
                    if ti == 0 && tick == 0 =>
                {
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
                    MidiMessage::NoteOff { key, .. } | MidiMessage::NoteOn { key, .. } => {
                        let ch = channel.as_int();
                        if let Some(stack) = active.get_mut(&(ch, key.as_int()))
                            && let Some((on_t, vel)) = stack.pop()
                        {
                            let len = (tick - on_t).max(60);
                            let entry = ch_notes.entry(ch).or_insert_with(|| (Vec::new(), 0));
                            entry.1 = entry.1.max(on_t + len);
                            entry.0.push(MidiNote {
                                id: ids.note(),
                                pitch: key.as_int(),
                                start: Tick(on_t),
                                length: Tick(len),
                                velocity: vel.clamp(1, 127),
                                muted: false,
                            });
                        }
                    }
                    MidiMessage::PitchBend { bend } => {
                        ch_bends.entry(channel.as_int()).or_default().push((Tick(tick), bend.as_int()));
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        let multi_channel = ch_notes.len() > 1;
        for (ch, (mut notes, max_end)) in ch_notes {
            if notes.is_empty() {
                continue;
            }
            notes.sort_by_key(|n| (n.start.0, n.pitch));
            // Many files only reset the wheel at the start: nothing worth showing.
            let pitch_bend = ch_bends.remove(&ch).filter(|b| b.iter().any(|p| p.1 != 0)).unwrap_or_default();
            notes_added += notes.len();
            let bar = daw_core::ticks_per_bar(project.time_sig);
            let clip_len = ((max_end + bar - 1) / bar).max(1) * bar;
            let base = name
                .clone()
                .unwrap_or_else(|| format!("MIDI Track {}", tracks_added + 1));
            let tname = if multi_channel {
                if ch == 9 {
                    format!("{base} (Ch 10 Drums)")
                } else {
                    format!("{base} (Ch {})", ch + 1)
                }
            } else if ch == 9 && name.is_none() {
                "MIDI Drums (Ch 10)".into()
            } else {
                base
            };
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
                    pitch_bend,
                    loop_enabled: false,
                    gain_db: 0.0,
                    automation: Vec::new(),
                }],
                automation: Vec::new(),
                color_index,
                locked: false,
            });
            tracks_added += 1;
        }
    }

    if !imported_tempos.is_empty() {
        imported_tempos.sort_by_key(|e| e.tick);
        let mut dedup: Vec<TempoEvent> = Vec::with_capacity(imported_tempos.len() + 1);
        for ev in imported_tempos {
            if let Some(last) = dedup.last_mut()
                && last.tick == ev.tick
            {
                *last = ev;
            } else {
                dedup.push(ev);
            }
        }
        if dedup[0].tick.0 > 0 {
            let base = project
                .tempo_map
                .first()
                .copied()
                .unwrap_or_else(|| TempoEvent::new(Tick::ZERO, 120.0));
            dedup.insert(0, TempoEvent::new(Tick::ZERO, base.bpm));
        }
        project.tempo_map = dedup;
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
        let mut proj = Project::new_starter();
        let bends = vec![(Tick(0), 0), (Tick(480), 8191), (Tick(960), -8192)];
        for clip in proj.tracks.iter_mut().flat_map(|t| &mut t.clips) {
            if let Clip::Midi { pitch_bend, .. } = clip {
                *pitch_bend = bends.clone();
            }
        }
        let exported = export_project_to_mid(&proj, &mid_path).unwrap();
        assert!(exported >= 4);

        let mut target = Project::new_starter();
        target.tracks.clear();
        target.tempo_map = vec![TempoEvent::new(Tick::ZERO, 95.0)];
        let mut ids = target.next_id_gen();
        let (tracks, notes) = import_mid_into_project(&mut target, &mut ids, &mid_path).unwrap();
        assert_eq!(tracks, 1);
        assert_eq!(notes, exported);
        assert!(matches!(&target.tracks[0].clips[0], Clip::Midi { pitch_bend, .. } if *pitch_bend == bends));
        assert!((target.build_tempo_map().initial_bpm() - 120.0).abs() < 0.5);
    }

    #[test]
    fn looped_clips_are_written_as_often_as_they_play() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("loop.mid");
        let mut p = Project::new_starter();
        let once = export_project_to_mid(&p, &path).unwrap();
        p.tracks.truncate(1);
        p.tracks[0].clips.truncate(1);
        let Clip::Midi { start, length, notes, loop_enabled, .. } = &mut p.tracks[0].clips[0] else { unreachable!() };
        (*start, *length, *loop_enabled) = (Tick::ZERO, Tick(960), true);
        notes.truncate(1);
        (notes[0].start, notes[0].length) = (Tick(480), Tick(240));
        p.loop_enabled = false;
        assert!(once > 0);
        assert_eq!(export_project_to_mid(&p, &path).unwrap(), 16); // four bars of four beats
        let mut back = Project::new_starter();
        back.tracks.clear();
        let mut ids = back.next_id_gen();
        import_mid_into_project(&mut back, &mut ids, &path).unwrap();
        let Clip::Midi { notes, .. } = &back.tracks[0].clips[0] else { unreachable!() };
        assert_eq!(notes.iter().map(|n| n.start.0).collect::<Vec<_>>(), (0..16).map(|k| 480 + 960 * k).collect::<Vec<_>>());
    }

    #[test]
    fn import_format0_splits_channels_and_keeps_mid_song_tempo() {
        let mid = midly::Smf {
            header: midly::Header::new(midly::Format::SingleTrack, midly::Timing::Metrical(480.into())),
            tracks: vec![vec![
                midly::TrackEvent { delta: 0.into(), kind: midly::TrackEventKind::Meta(MetaMessage::Tempo(500_000.into())) },
                midly::TrackEvent { delta: 0.into(), kind: midly::TrackEventKind::Midi { channel: 0.into(), message: MidiMessage::NoteOn { key: 60.into(), vel: 100.into() } } },
                midly::TrackEvent { delta: 480.into(), kind: midly::TrackEventKind::Midi { channel: 0.into(), message: MidiMessage::NoteOff { key: 60.into(), vel: 0.into() } } },
                midly::TrackEvent { delta: 0.into(), kind: midly::TrackEventKind::Meta(MetaMessage::Tempo(1_000_000.into())) },
                midly::TrackEvent { delta: 0.into(), kind: midly::TrackEventKind::Midi { channel: 9.into(), message: MidiMessage::NoteOn { key: 36.into(), vel: 110.into() } } },
                midly::TrackEvent { delta: 480.into(), kind: midly::TrackEventKind::Midi { channel: 9.into(), message: MidiMessage::NoteOff { key: 36.into(), vel: 0.into() } } },
                midly::TrackEvent { delta: 0.into(), kind: midly::TrackEventKind::Meta(MetaMessage::EndOfTrack) },
            ]],
        };
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("fmt0.mid");
        mid.save(&p).unwrap();
        let mut proj = Project::new_starter();
        proj.tracks.clear();
        let mut ids = proj.next_id_gen();
        let (tracks, notes) = import_mid_into_project(&mut proj, &mut ids, &p).unwrap();
        assert_eq!((tracks, notes), (2, 2));
        assert_eq!(proj.tempo_map.len(), 2);
        assert!(proj.tracks[1].name.contains("Drums"));
    }
}
