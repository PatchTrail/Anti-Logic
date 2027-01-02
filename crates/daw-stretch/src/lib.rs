//! Changes the speed and pitch of finished audio independently of each other, with Signalsmith
//! Stretch (MIT, in `vendor/`).

unsafe extern "C" {
    fn daw_stretch_run(
        in_l: *const f32,
        in_r: *const f32,
        in_frames: i32,
        out_l: *mut f32,
        out_r: *mut f32,
        out_frames: i32,
        sample_rate: f32,
        semitones: f32,
    ) -> i32;
}

/// Fit `left`/`right` into `out_frames` frames, moved by `semitones`.
pub fn stretch(
    left: &[f32],
    right: &[f32],
    sample_rate: u32,
    out_frames: usize,
    semitones: f32,
) -> Result<(Vec<f32>, Vec<f32>), String> {
    let frames = left.len().min(right.len());
    // Silence after the end lets even very short clips through, and lets the last sounds ring out.
    let pad = sample_rate as usize / 2;
    let padded = |x: &[f32]| -> Vec<f32> {
        x[..frames].iter().map(|v| if v.is_finite() { *v } else { 0.0 }).chain(std::iter::repeat_n(0.0, pad)).collect()
    };
    if frames == 0 || out_frames == 0 {
        return Err("the clip is empty".into());
    }
    let (in_l, in_r) = (padded(left), padded(right));
    let total = out_frames + (pad as f64 * out_frames as f64 / frames as f64).round() as usize;
    let (Ok(in_n), Ok(out_n)) = (i32::try_from(in_l.len()), i32::try_from(total)) else {
        return Err("the clip is too long".into());
    };
    let (mut out_l, mut out_r) = (vec![0.0f32; total], vec![0.0f32; total]);
    // SAFETY: every buffer holds exactly the number of frames passed along with it.
    let ok = unsafe {
        daw_stretch_run(
            in_l.as_ptr(),
            in_r.as_ptr(),
            in_n,
            out_l.as_mut_ptr(),
            out_r.as_mut_ptr(),
            out_n,
            sample_rate as f32,
            semitones,
        )
    };
    if ok != 1 {
        return Err("the speed or pitch could not be changed".into());
    }
    for o in [&mut out_l, &mut out_r] {
        o.truncate(out_frames);
        o.iter_mut().filter(|v| !v.is_finite()).for_each(|v| *v = 0.0);
    }
    Ok((out_l, out_r))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: usize = 48_000;

    fn tone(hz: f32, secs: f32) -> Vec<f32> {
        (0..(SR as f32 * secs) as usize).map(|i| 0.5 * (i as f32 * hz * std::f32::consts::TAU / SR as f32).sin()).collect()
    }

    /// Strength of one frequency in the middle of `x`.
    fn level(x: &[f32], hz: f32) -> f32 {
        let mid = &x[x.len() / 4..x.len() * 3 / 4];
        let (mut s, mut c) = (0.0, 0.0);
        for (i, v) in mid.iter().enumerate() {
            let a = i as f32 * hz * std::f32::consts::TAU / SR as f32;
            s += v * a.sin();
            c += v * a.cos();
        }
        2.0 * (s * s + c * c).sqrt() / mid.len() as f32
    }

    #[test]
    fn speed_keeps_the_pitch_and_pitch_keeps_the_length() {
        let x = tone(440.0, 2.0);
        for frames in [SR, SR * 3] {
            let (l, r) = stretch(&x, &x, SR as u32, frames, 0.0).unwrap();
            assert_eq!((l.len(), r.len()), (frames, frames));
            assert!(level(&l, 440.0) > 0.4, "{frames}: {}", level(&l, 440.0));
        }
        let (l, _) = stretch(&x, &x, SR as u32, x.len(), 12.0).unwrap();
        assert_eq!(l.len(), x.len());
        assert!(level(&l, 880.0) > 10.0 * level(&l, 440.0));
    }

    #[test]
    fn a_hit_lands_at_its_new_time_and_short_clips_work() {
        let mut x = vec![0.0f32; SR * 2];
        for i in 0..400 {
            x[SR + i] = 0.8 * (1.0 - i as f32 / 400.0) * if i % 40 < 20 { 1.0 } else { -1.0 };
        }
        let (l, _) = stretch(&x, &x, SR as u32, SR * 3, 0.0).unwrap();
        let peak = (0..l.len()).max_by(|a, b| l[*a].abs().total_cmp(&l[*b].abs())).unwrap();
        assert!(peak.abs_diff(SR * 3 / 2) < SR / 40, "hit at {peak}");
        assert_eq!(stretch(&x[..300], &x[..300], SR as u32, 450, 0.0).unwrap().0.len(), 450);
        assert!(stretch(&[], &[], SR as u32, 10, 0.0).is_err());
    }
}
