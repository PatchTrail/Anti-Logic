//! Zero-GPU Smart Chord & Progression Starter (`+Chords`).
//! Generates three editable Synth tracks (Pad Chords, Bass Line, Top Arp) in curated keys & moods
//! so hobbyists without hardware controllers can start arranging immediately.

use daw_core::{
    AutomationCurve, Clip, Device, DeviceKind, IdGen, MidiNote, Project, SynthParams,
    TICKS_PER_QUARTER, Tick, Track, ticks_per_bar,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChordMoodPreset {
    DMajorMelancholy,
    AMinorHopeful,
    FMajorNostalgic,
    CMinorMoody,
    GMajorUplifting,
}

impl std::fmt::Display for ChordMoodPreset {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

impl ChordMoodPreset {
    pub const ALL: &'static [Self] = &[
        Self::DMajorMelancholy,
        Self::AMinorHopeful,
        Self::FMajorNostalgic,
        Self::CMinorMoody,
        Self::GMajorUplifting,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::DMajorMelancholy => "D Maj · Melancholy",
            Self::AMinorHopeful => "A Min · Hopeful",
            Self::FMajorNostalgic => "F Maj · Nostalgic",
            Self::CMinorMoody => "C Min · Moody",
            Self::GMajorUplifting => "G Maj · Uplifting",
        }
    }

    /// Four 1-bar chord voicings `(bass_midi, chord_triad_or_7th)`.
    pub fn chords(self) -> [(u8, [u8; 4]); 4] {
        match self {
            // Dmaj7 - Bm7 - Gmaj7 - Aadd9
            Self::DMajorMelancholy => [
                (38, [57, 61, 62, 66]),
                (47, [59, 62, 66, 69]),
                (43, [55, 59, 62, 66]),
                (45, [57, 59, 61, 64]),
            ],
            // Am7 - Fmaj7 - Cmaj7 - G6
            Self::AMinorHopeful => [
                (45, [57, 60, 64, 67]),
                (41, [57, 60, 64, 65]),
                (48, [55, 59, 60, 64]),
                (43, [55, 59, 62, 64]),
            ],
            // Fmaj7 - Dm7 - Bbmaj7 - Csus4
            Self::FMajorNostalgic => [
                (41, [57, 60, 64, 65]),
                (38, [57, 60, 62, 65]),
                (46, [58, 62, 65, 69]),
                (48, [55, 60, 62, 64]),
            ],
            // Cm7 - Abmaj7 - Ebmaj7 - Bb6
            Self::CMinorMoody => [
                (36, [55, 58, 60, 63]),
                (44, [55, 56, 60, 63]),
                (39, [55, 58, 62, 63]),
                (46, [55, 58, 62, 65]),
            ],
            // Gmaj7 - Em7 - Cmaj7 - Dadd9
            Self::GMajorUplifting => [
                (43, [55, 59, 62, 66]),
                (40, [55, 59, 62, 64]),
                (48, [55, 59, 60, 64]),
                (38, [57, 62, 64, 66]),
            ],
        }
    }
}

/// Append 3 editable Synth tracks (Chord Pad, Bass, Top Arp) starting at `start_tick`.
/// Returns number of tracks added (`3`).
pub fn insert_chord_progression(
    project: &mut Project,
    ids: &mut IdGen,
    preset: ChordMoodPreset,
    start_tick: Tick,
) -> usize {
    let bar = ticks_per_bar(project.time_sig).max(TICKS_PER_QUARTER);
    let total_len = Tick(bar * 4);
    let chords = preset.chords();

    let mut pad_notes = Vec::new();
    let mut bass_notes = Vec::new();
    let mut arp_notes = Vec::new();

    for (bi, &(bass, voicing)) in chords.iter().enumerate() {
        let bar_start = bi as i64 * bar;
        // Warm sustained chord pad
        for &p in &voicing {
            pad_notes.push(MidiNote {
                id: ids.note(),
                pitch: p,
                start: Tick(bar_start),
                length: Tick((bar - 60).max(120)),
                velocity: 74,
                muted: false,
            });
        }
        // Solid root bass note
        bass_notes.push(MidiNote {
            id: ids.note(),
            pitch: bass,
            start: Tick(bar_start),
            length: Tick((bar - 80).max(120)),
            velocity: 92,
            muted: false,
        });
        // Gentle eighth-note top arpeggio
        let step = (bar / 8).max(120);
        for si in 0..8i64 {
            let p = voicing[(si as usize) % voicing.len()] + 12;
            arp_notes.push(MidiNote {
                id: ids.note(),
                pitch: p.min(108),
                start: Tick(bar_start + si * step),
                length: Tick((step - 40).max(60)),
                velocity: if si % 2 == 0 { 72 } else { 54 },
                muted: false,
            });
        }
    }

    let make_track = |name: String,
                      color_idx: u8,
                      gain_db: f32,
                      params: SynthParams,
                      notes: Vec<MidiNote>,
                      ids: &mut IdGen| {
        Track {
            id: ids.track(),
            name: name.clone(),
            strip: daw_core::ChannelStrip {
                gain_db,
                ..Default::default()
            },
            solo: false,
            instrument: Some(Device {
                id: ids.device(),
                bypassed: false,
                kind: DeviceKind::BuiltinSynth(params),
            }),
            clips: vec![Clip::Midi {
                id: ids.clip(),
                name,
                start: start_tick,
                length: total_len,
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
            }],
            automation: Vec::new(),
            color_index: color_idx,
            locked: false,
        }
    };

    let base_color = (project.tracks.len() % 8) as u8;
    let pad_params = SynthParams {
        waveform: 2, // triangle warmth
        detune_cents: 8.0,
        filter_cutoff_hz: 1_450.0,
        amp_attack_ms: 90.0,
        amp_release_ms: 280.0,
        gain_db: -6.0,
        ..SynthParams::default()
    };
    let bass_params = SynthParams {
        waveform: 3, // clean sub sine
        detune_cents: 0.0,
        filter_cutoff_hz: 900.0,
        amp_attack_ms: 12.0,
        amp_release_ms: 120.0,
        gain_db: -4.0,
        ..SynthParams::default()
    };
    let arp_params = SynthParams {
        waveform: 0,
        detune_cents: 4.0,
        filter_cutoff_hz: 2_100.0,
        amp_attack_ms: 6.0,
        amp_decay_ms: 160.0,
        amp_sustain: 0.35,
        amp_release_ms: 180.0,
        gain_db: -9.0,
        ..SynthParams::default()
    };

    let _label = preset.label();
    project.tracks.push(make_track("Warm Chords".into(), base_color, -6.0, pad_params, pad_notes, ids));
    project.tracks.push(make_track("Bass Line".into(), (base_color + 4) % 8, -4.0, bass_params, bass_notes, ids));
    project.tracks.push(make_track("Top Arp".into(), (base_color + 2) % 8, -8.0, arp_params, arp_notes, ids));
    3
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_chord_progression_creates_three_valid_midi_tracks() {
        let mut proj = Project::new_starter();
        let initial_tracks = proj.tracks.len();
        let mut ids = proj.next_id_gen();
        let added = insert_chord_progression(&mut proj, &mut ids, ChordMoodPreset::DMajorMelancholy, Tick::ZERO);
        assert_eq!(added, 3);
        assert_eq!(proj.tracks.len(), initial_tracks + 3);
        proj.validate().unwrap();
        let Clip::Midi { notes: pad, .. } = &proj.tracks[initial_tracks].clips[0] else { panic!() };
        let Clip::Midi { notes: bass, .. } = &proj.tracks[initial_tracks + 1].clips[0] else { panic!() };
        let Clip::Midi { notes: arp, .. } = &proj.tracks[initial_tracks + 2].clips[0] else { panic!() };
        assert_eq!(pad.len(), 16);
        assert_eq!(bass.len(), 4);
        assert_eq!(arp.len(), 32);
    }
}
