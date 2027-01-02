//! Plugin hosting (CLAP, VST3 & LV2), out-of-process discovery, state persistence, parameter modulation,
//! latency reporting (PDC), and shared X11/XWayland floating wrapper windows.

pub mod host;
pub mod hosted;
pub mod lv2_host_impl;
pub mod scanner;
pub mod vst3_host_impl;
#[cfg(windows)]
mod win32_window;
#[cfg(unix)]
pub mod x11_wrapper;

/// User action triggered from Anti-Logic's floating plugin wrapper header bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorAction {
    Closed,
    SaveState,
    ShowControls,
    /// The plugin reported a change made in its own window.
    StateDirty,
}

pub use host::*;
pub use hosted::*;
pub use lv2_host_impl::*;
pub use scanner::*;
pub use vst3_host_impl::*;
#[cfg(unix)]
pub use x11_wrapper::*;

#[cfg(windows)]
fn window_title(plugin: &str, track: &str) -> String {
    match track.trim() {
        "" => format!("{plugin} - Anti-Logic"),
        track => format!("{plugin} ({track}) - Anti-Logic"),
    }
}

/// Copy the sound into a plugin's input. `r` is `None` when the plugin is mono: it gets both sides mixed.
fn to_plugin(left: &[f32], right: &[f32], l: &mut [f32], r: Option<&mut [f32]>) {
    match r {
        Some(r) => {
            l.copy_from_slice(left);
            r.copy_from_slice(right);
        }
        None => l.iter_mut().zip(left.iter().zip(right)).for_each(|(o, (a, b))| *o = 0.5 * (a + b)),
    }
}

/// Take a plugin's output: an instrument adds its sound, an effect replaces it.
fn from_plugin(l: &[f32], r: &[f32], left: &mut [f32], right: &mut [f32], add: bool) {
    if add {
        left.iter_mut().zip(l).for_each(|(o, x)| *o += x);
        right.iter_mut().zip(r).for_each(|(o, x)| *o += x);
    } else {
        left.copy_from_slice(l);
        right.copy_from_slice(r);
    }
}

#[cfg(test)]
mod channel_tests {
    #[test]
    fn mono_plugins_hear_and_fill_both_sides() {
        let (mut left, mut right, mut buf) = ([1.0, 0.0], [0.0, 1.0], [9.0; 2]);
        super::to_plugin(&left, &right, &mut buf, None);
        assert_eq!(buf, [0.5, 0.5]);
        super::from_plugin(&buf, &buf, &mut left, &mut right, false);
        assert_eq!((left, right), ([0.5; 2], [0.5; 2]));
        super::from_plugin(&buf, &buf, &mut left, &mut right, true);
        assert_eq!((left, right), ([1.0; 2], [1.0; 2]));
    }
}
