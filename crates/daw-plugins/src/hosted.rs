//! Unified main-thread handle for hosted CLAP, VST3, and LV2 plugins.

use crate::EditorAction;
use crate::host::{ClapHostedInstance, ClapParamInfo};
use crate::lv2_host_impl::Lv2HostedInstance;
use crate::vst3_host_impl::Vst3HostedInstance;
use daw_core::PluginFormat;
use daw_engine::ExternalAudioProcessor;

pub enum HostedPlugin {
    Clap(ClapHostedInstance),
    Vst3(Vst3HostedInstance),
    Lv2(Lv2HostedInstance),
}

impl HostedPlugin {
    pub fn format(&self) -> PluginFormat {
        match self {
            Self::Clap(_) => PluginFormat::Clap,
            Self::Vst3(_) => PluginFormat::Vst3,
            Self::Lv2(_) => PluginFormat::Lv2,
        }
    }

    pub fn params(&mut self, max_count: usize) -> Vec<ClapParamInfo> {
        match self {
            Self::Clap(c) => c.params(max_count),
            Self::Vst3(v) => v.params(max_count),
            Self::Lv2(l) => l.params(max_count),
        }
    }

    /// The plugin's latency, when it changed since the last time this was asked.
    pub fn latency_change(&mut self) -> Option<u32> {
        match self {
            Self::Clap(c) => c.latency_change(),
            Self::Vst3(v) => v.latency_change(),
            Self::Lv2(l) => l.latency_change(),
        }
    }

    /// Once after the plugin asked to be switched off and on.
    pub fn take_restart_request(&mut self) -> bool {
        if let Self::Clap(c) = self { c.take_restart_request() } else { false }
    }

    /// Switch the plugin off and on. `None` while its old processor still exists.
    pub fn reactivate(&mut self, sample_rate: u32) -> Option<Result<Box<dyn ExternalAudioProcessor>, String>> {
        match self {
            Self::Clap(c) => Some(c.reactivate(sample_rate)?.map(|p| Box::new(p) as _)),
            Self::Vst3(_) | Self::Lv2(_) => Some(Err("cannot be restarted".into())),
        }
    }

    pub fn save_state(&mut self) -> Result<Vec<u8>, String> {
        match self {
            Self::Clap(c) => c.save_state(),
            Self::Vst3(v) => v.save_state(),
            Self::Lv2(l) => l.save_state(),
        }
    }

    pub fn open_editor_with_meta(&mut self, track_name: &str, accent_rgb: u32) -> Result<(), String> {
        match self {
            Self::Clap(c) => c.open_editor_with_meta(track_name, accent_rgb),
            Self::Vst3(v) => v.open_editor_with_meta(track_name, accent_rgb),
            Self::Lv2(l) => l.open_editor_with_meta(track_name, accent_rgb),
        }
    }

    pub fn poll_editor(&mut self) -> Vec<EditorAction> {
        match self {
            Self::Clap(c) => c.poll_editor(),
            Self::Vst3(v) => v.poll_editor(),
            Self::Lv2(l) => l.poll_editor(),
        }
    }

    pub fn close_editor(&mut self) {
        match self {
            Self::Clap(c) => c.close_editor(),
            Self::Vst3(v) => v.close_editor(),
            Self::Lv2(l) => l.close_editor(),
        }
    }

    pub fn is_editor_open(&self) -> bool {
        match self {
            Self::Clap(c) => c.is_editor_open(),
            Self::Vst3(v) => v.is_editor_open(),
            Self::Lv2(l) => l.is_editor_open(),
        }
    }
}
