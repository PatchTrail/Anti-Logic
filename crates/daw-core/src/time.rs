use serde::{Deserialize, Serialize};
use std::ops::{Add, Sub};

/// Musical ticks per quarter note (PPQN).
pub const TICKS_PER_QUARTER: i64 = 960;

/// Integer musical position at 960 ticks per quarter note.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Tick(pub i64);

impl Tick {
    pub const ZERO: Tick = Tick(0);

    pub const fn from_beats(beats: i64) -> Self {
        Self(beats * TICKS_PER_QUARTER)
    }

    pub const fn from_bars(bars: i64, beats_per_bar: u8) -> Self {
        Self(bars * beats_per_bar as i64 * TICKS_PER_QUARTER)
    }

    pub fn as_beats_f64(self) -> f64 {
        self.0 as f64 / TICKS_PER_QUARTER as f64
    }

    pub fn from_beats_f64(beats: f64) -> Self {
        Self((beats * TICKS_PER_QUARTER as f64).round() as i64)
    }

    /// Format as `bar.beat.tick` (1-indexed bars & beats, 0..959 ticks).
    pub fn format_bbt(self, time_sig: (u8, u8)) -> String {
        let num = time_sig.0.max(1) as i64;
        let den = time_sig.1.max(1) as i64;
        let ticks_per_beat = ((TICKS_PER_QUARTER * 4) / den).max(1);
        let ticks_per_bar = (ticks_per_beat * num).max(1);
        let t = self.0.max(0);
        let bar = t / ticks_per_bar + 1;
        let rem = t % ticks_per_bar;
        let beat = rem / ticks_per_beat + 1;
        let tick = rem % ticks_per_beat;
        format!("{bar}.{beat}.{tick:03}")
    }
}

/// Exact ticks per bar for any time signature (handles `/4`, `/8`, `/2`, etc. cleanly).
pub fn ticks_per_bar(time_sig: (u8, u8)) -> i64 {
    let num = time_sig.0.max(1) as i64;
    let den = time_sig.1.max(1) as i64;
    (((TICKS_PER_QUARTER * 4) / den).max(1) * num).max(1)
}

impl Add for Tick {
    type Output = Tick;
    fn add(self, rhs: Tick) -> Tick {
        Tick(self.0 + rhs.0)
    }
}

impl Sub for Tick {
    type Output = Tick;
    fn sub(self, rhs: Tick) -> Tick {
        Tick(self.0 - rhs.0)
    }
}

/// A tempo change anchored at an exact tick.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TempoEvent {
    pub tick: Tick,
    pub bpm: f64,
}

impl TempoEvent {
    pub fn new(tick: Tick, bpm: f64) -> Self {
        let safe_bpm = if bpm.is_finite() { bpm } else { 120.0 };
        Self {
            tick,
            bpm: safe_bpm.clamp(20.0, 400.0),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct TempoSegment {
    start_tick: i64,
    start_seconds: f64,
    bpm: f64,
    seconds_per_tick: f64,
}

/// Immutable, drift-free tempo map converting ticks <-> samples by integrating from
/// the start of each tempo segment rather than accumulating step deltas.
#[derive(Debug, Clone)]
pub struct TempoMap {
    segments: Vec<TempoSegment>,
}

impl TempoMap {
    pub fn from_events(events: &[TempoEvent]) -> Self {
        let mut sorted: Vec<TempoEvent> = events.to_vec();
        if sorted.is_empty() {
            sorted.push(TempoEvent::new(Tick::ZERO, 120.0));
        }
        sorted.sort_by_key(|e| e.tick);
        // Ensure a segment starts at tick 0.
        if sorted[0].tick.0 > 0 {
            let first_bpm = sorted[0].bpm;
            sorted.insert(0, TempoEvent::new(Tick::ZERO, first_bpm));
        }
        // Deduplicate same-tick events (last wins).
        let mut dedup: Vec<TempoEvent> = Vec::with_capacity(sorted.len());
        for ev in sorted {
            let ev = TempoEvent::new(Tick(ev.tick.0.max(0)), ev.bpm);
            if let Some(last) = dedup.last_mut()
                && last.tick == ev.tick
            {
                *last = ev;
                continue;
            }
            dedup.push(ev);
        }

        let mut segments: Vec<TempoSegment> = Vec::with_capacity(dedup.len());
        let mut accum_sec = 0.0f64;
        for (i, ev) in dedup.iter().enumerate() {
            if i > 0 {
                let prev = &segments[i - 1];
                let dt = (ev.tick.0 - prev.start_tick) as f64;
                accum_sec = prev.start_seconds + dt * prev.seconds_per_tick;
            }
            let spt = 60.0 / (ev.bpm * TICKS_PER_QUARTER as f64);
            segments.push(TempoSegment {
                start_tick: ev.tick.0,
                start_seconds: accum_sec,
                bpm: ev.bpm,
                seconds_per_tick: spt,
            });
        }
        Self { segments }
    }

    pub fn initial_bpm(&self) -> f64 {
        self.segments[0].bpm
    }

    pub fn bpm_at_tick(&self, tick: Tick) -> f64 {
        self.segment_for_tick(tick.0).bpm
    }

    fn segment_for_tick(&self, tick: i64) -> &TempoSegment {
        let idx = self
            .segments
            .partition_point(|s| s.start_tick <= tick)
            .saturating_sub(1);
        &self.segments[idx]
    }

    /// Convert a musical tick to exact seconds from project start.
    pub fn tick_to_seconds(&self, tick: Tick) -> f64 {
        if tick.0 <= 0 {
            return 0.0;
        }
        let seg = self.segment_for_tick(tick.0);
        seg.start_seconds + (tick.0 - seg.start_tick) as f64 * seg.seconds_per_tick
    }

    /// Convert a musical tick to sample index at `sample_rate`, rounded to nearest frame.
    pub fn tick_to_samples(&self, tick: Tick, sample_rate: u32) -> u64 {
        let sec = self.tick_to_seconds(tick);
        (sec * sample_rate as f64).round().max(0.0) as u64
    }

    /// Convert a sample position back to the enclosing musical tick (floored).
    pub fn samples_to_tick(&self, samples: u64, sample_rate: u32) -> Tick {
        let sec = samples as f64 / sample_rate.max(1) as f64;
        self.seconds_to_tick(sec)
    }

    /// Convert seconds from project start to the enclosing musical tick (floored).
    pub fn seconds_to_tick(&self, seconds: f64) -> Tick {
        if !seconds.is_finite() || seconds <= 0.0 {
            return Tick::ZERO;
        }
        let idx = self
            .segments
            .partition_point(|s| s.start_seconds <= seconds)
            .saturating_sub(1);
        let seg = &self.segments[idx];
        let dt = (seconds - seg.start_seconds) / seg.seconds_per_tick;
        // Tiny epsilon avoids under-flooring exact tick boundaries from f64 division rounding.
        Tick(seg.start_tick + (dt + 1e-9).floor() as i64)
    }

    /// Convert a fractional sample offset to fractional tick (for sub-sample automation / playhead).
    pub fn samples_to_tick_f64(&self, samples: f64, sample_rate: u32) -> f64 {
        if samples <= 0.0 {
            return 0.0;
        }
        let sec = samples / sample_rate.max(1) as f64;
        let idx = self
            .segments
            .partition_point(|s| s.start_seconds <= sec)
            .saturating_sub(1);
        let seg = &self.segments[idx];
        seg.start_tick as f64 + (sec - seg.start_seconds) / seg.seconds_per_tick
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_tempo_conversion_exact() {
        let map = TempoMap::from_events(&[TempoEvent::new(Tick::ZERO, 120.0)]);
        // 120 BPM = 2 beats/sec = 24,000 samples/beat at 48 kHz.
        assert_eq!(map.tick_to_samples(Tick::from_beats(0), 48_000), 0);
        assert_eq!(map.tick_to_samples(Tick::from_beats(1), 48_000), 24_000);
        assert_eq!(map.tick_to_samples(Tick::from_beats(4), 48_000), 96_000);
        assert_eq!(map.samples_to_tick(96_000, 48_000), Tick::from_beats(4));
    }

    #[test]
    fn tempo_change_segment_anchored_no_drift() {
        // Bar 1 (beats 0..4) at 120 BPM -> 2.0 s = 96,000 samples.
        // Bar 2 (beats 4..8) at 60 BPM  -> 4.0 s = 192,000 samples (total 288,000).
        // Bar 3 (beats 8..12) at 240 BPM -> 1.0 s = 48,000 samples (total 336,000).
        let map = TempoMap::from_events(&[
            TempoEvent::new(Tick::from_beats(0), 120.0),
            TempoEvent::new(Tick::from_beats(4), 60.0),
            TempoEvent::new(Tick::from_beats(8), 240.0),
        ]);
        assert_eq!(map.tick_to_samples(Tick::from_beats(4), 48_000), 96_000);
        assert_eq!(map.tick_to_samples(Tick::from_beats(8), 48_000), 288_000);
        assert_eq!(map.tick_to_samples(Tick::from_beats(12), 48_000), 336_000);
        assert_eq!(map.samples_to_tick(288_000, 48_000), Tick::from_beats(8));
        assert_eq!(map.samples_to_tick(312_000, 48_000), Tick::from_beats(10));
        assert_eq!(map.bpm_at_tick(Tick::from_beats(3)), 120.0);
        assert_eq!(map.bpm_at_tick(Tick::from_beats(4)), 60.0);
        assert_eq!(map.bpm_at_tick(Tick::from_beats(9)), 240.0);
    }

    #[test]
    fn roundtrip_across_1000_bars() {
        let map = TempoMap::from_events(&[
            TempoEvent::new(Tick::from_beats(0), 127.5),
            TempoEvent::new(Tick::from_beats(256), 93.33),
            TempoEvent::new(Tick::from_beats(1024), 144.0),
        ]);
        for beat in [0, 1, 255, 256, 257, 1023, 1024, 2048, 4000] {
            let t = Tick::from_beats(beat);
            let s = map.tick_to_samples(t, 48_000);
            let back = map.samples_to_tick(s, 48_000);
            assert!((back.0 - t.0).abs() <= 1, "beat {beat}: {t:?} -> {s} -> {back:?}");
        }
    }

    #[test]
    fn bbt_formatting() {
        assert_eq!(Tick::ZERO.format_bbt((4, 4)), "1.1.000");
        assert_eq!(Tick::from_beats(5).format_bbt((4, 4)), "2.2.000");
        assert_eq!(Tick(960 + 240).format_bbt((4, 4)), "1.2.240");
    }

    #[test]
    fn tempo_event_sanitizes_non_finite_and_samples_to_tick_floors() {
        let ev = TempoEvent::new(Tick::ZERO, f64::NAN);
        assert_eq!(ev.bpm, 120.0);
        let tm = TempoMap::from_events(&[ev]);
        // 25 samples per tick at 120 BPM / 48 kHz -> sample 24 is 0.96 ticks (must floor to 0)
        assert_eq!(tm.samples_to_tick(24, 48_000), Tick(0));
        assert_eq!(tm.samples_to_tick(25, 48_000), Tick(1));
    }
}
