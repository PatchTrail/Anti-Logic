//! New projects that are ready to play with, for people who do not know where to start.

use crate::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Template {
    Blank,
    Beat,
    Vocals,
    Song,
}

impl Template {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Blank => "New Blank Project",
            Self::Beat => "New Beat (drums, bass, chords)",
            Self::Vocals => "New Voice Recording",
            Self::Song => "New Song (drums, bass, keys, voice)",
        }
    }

    pub(crate) fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "blank" => Self::Blank,
            "beat" => Self::Beat,
            "vocals" => Self::Vocals,
            "song" => Self::Song,
            _ => return None,
        })
    }
}

const BARS: i64 = 4;

fn synth(waveform: u32, cutoff: f32, attack: f32, sustain: f32, release: f32, gain_db: f32) -> SynthParams {
    SynthParams {
        waveform: waveform as _,
        filter_cutoff_hz: cutoff,
        amp_attack_ms: attack,
        amp_sustain: sustain,
        amp_release_ms: release,
        gain_db,
        ..SynthParams::default()
    }
}

impl TaktApp {
    pub(crate) fn new_from_template(&mut self, template: Template) {
        self.force_new_project();
        if template == Template::Blank {
            return;
        }
        self.project.tracks.clear();
        let (name, bpm) = match template {
            Template::Beat => ("My Beat", 92.0),
            Template::Vocals => ("My Recording", 100.0),
            _ => ("My Song", 100.0),
        };
        self.project.name = name.into();
        self.project.tempo_map = vec![TempoEvent::new(Tick::ZERO, bpm)];
        let bar = Tick(daw_core::ticks_per_bar(self.project.time_sig));
        self.project.loop_start = Tick::ZERO;
        self.project.loop_end = Tick(bar.0 * BARS);
        self.project.loop_enabled = template == Template::Beat;

        if template != Template::Vocals {
            let _ = self.update(Message::AddDrumTrack(template == Template::Beat));
            let mut hits = Vec::new();
            if template == Template::Beat {
                for b in 0..BARS {
                    let at = b * bar.0;
                    hits.extend([0, 1_440, 1_920].map(|t| (36, at + t, 110)));
                    hits.extend([960, 2_880].map(|t| (38, at + t, 104)));
                    hits.extend((0..8).map(|i| (42, at + i * 480, if i % 2 == 0 { 84 } else { 62 })));
                }
            }
            self.name_and_fill("Drums", "Beat", &hits, 120);
            if let Some(t) = self.project.tracks.last_mut() {
                t.strip.gain_db = -8.0;
            }
            for (name, clip, params, notes) in [
                ("Bass", "Bass Line", synth(1, 600.0, 4.0, 0.8, 120.0, -12.0), [(33, 0), (33, 1), (29, 2), (31, 3)].as_slice()),
                (
                    "Keys",
                    "Chords",
                    synth(2, 2_400.0, 20.0, 0.7, 350.0, -15.0),
                    [(57, 0), (60, 0), (64, 0), (57, 1), (60, 1), (64, 1), (53, 2), (57, 2), (60, 2), (55, 3), (59, 3), (62, 3)].as_slice(),
                ),
            ] {
                let _ = self.update(Message::AddSynthTrack);
                if let Some(Track { instrument: Some(Device { kind: DeviceKind::BuiltinSynth(p), .. }), .. }) =
                    self.project.tracks.last_mut()
                {
                    *p = params;
                }
                let notes: Vec<_> = if template == Template::Beat {
                    notes.iter().map(|(pitch, b)| (*pitch, b * bar.0, 88)).collect()
                } else {
                    Vec::new()
                };
                self.name_and_fill(name, clip, &notes, bar.0 - 240);
            }
        }
        if template != Template::Beat {
            let names: &[&str] = if template == Template::Vocals { &["Voice", "Second Voice"] } else { &["Voice"] };
            for name in names {
                let id = self.ids.track();
                self.project.tracks.push(Track {
                    id,
                    name: (*name).into(),
                    strip: Default::default(),
                    solo: false,
                    instrument: None,
                    clips: Vec::new(),
                    automation: Vec::new(),
                    color_index: (self.project.tracks.len() % 6) as u8,
                    locked: false,
                });
            }
        }
        let pick = self.project.tracks.iter().find(|t| template != Template::Vocals || t.instrument.is_none());
        self.selected_track = pick.map(|t| t.id);
        self.selected_clip = pick.and_then(|t| t.clips.first()).map(|c| c.id());
        self.undo.clear();
        self.sync_drafts();
        self.hydrate_all_devices();
        self.push_snapshot();
        self.invalidate_timeline();
        self.auto_frame_piano_roll();
        self.dirty = false;
        self.notice = match template {
            Template::Beat => "Press Space to hear the beat. Click a clip to change its notes.",
            Template::Vocals => {
                self.mic_bar_open = true;
                if self.mic_devices.len() <= 1 {
                    self.refresh_mic_devices();
                }
                "Press Arm Mic, then R to record. Use headphones."
            }
            _ => "Pick a track and press R to record, or double-click a clip to draw notes.",
        }
        .into();
    }

    /// Name the newest track and give it a clip over the whole loop.
    fn name_and_fill(&mut self, track_name: &str, clip_name: &str, notes: &[(u8, i64, u8)], length: i64) {
        let id = self.ids.clip();
        let notes = notes
            .iter()
            .map(|&(pitch, start, velocity)| MidiNote {
                id: self.ids.note(),
                pitch,
                start: Tick(start),
                length: Tick(length),
                velocity,
                muted: false,
            })
            .collect();
        let bars = Tick(daw_core::ticks_per_bar(self.project.time_sig) * BARS);
        let Some(track) = self.project.tracks.last_mut() else { return };
        track.name = track_name.into();
        track.clips = vec![Clip::Midi {
            id,
            name: clip_name.into(),
            start: Tick::ZERO,
            length: bars,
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
        }];
    }
}
