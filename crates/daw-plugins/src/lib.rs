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
