//! Unified main-thread handle for hosted CLAP and VST3 plugins.

use crate::host::{ClapHostedInstance, ClapParamInfo};
use crate::vst3_host_impl::Vst3HostedInstance;
use crate::x11_wrapper::EditorAction;
use daw_core::PluginFormat;

pub enum HostedPlugin {
    Clap(ClapHostedInstance),
    Vst3(Vst3HostedInstance),
}

impl HostedPlugin {
    pub fn format(&self) -> PluginFormat {
        match self {
            Self::Clap(_) => PluginFormat::Clap,
            Self::Vst3(_) => PluginFormat::Vst3,
        }
    }

    pub fn params(&mut self, max_count: usize) -> Vec<ClapParamInfo> {
        match self {
            Self::Clap(c) => c.params(max_count),
            Self::Vst3(v) => v.params(max_count),
        }
    }

    pub fn save_state(&mut self) -> Result<Vec<u8>, String> {
        match self {
            Self::Clap(c) => c.save_state(),
            Self::Vst3(v) => v.save_state(),
        }
    }

    pub fn open_editor_with_meta(&mut self, track_name: &str, accent_rgb: u32) -> Result<(), String> {
        match self {
            Self::Clap(c) => c.open_editor_with_meta(track_name, accent_rgb),
            Self::Vst3(v) => v.open_editor_with_meta(track_name, accent_rgb),
        }
    }

    pub fn poll_editor(&mut self) -> Vec<EditorAction> {
        match self {
            Self::Clap(c) => c.poll_editor(),
            Self::Vst3(v) => v.poll_editor(),
        }
    }

    pub fn close_editor(&mut self) {
        match self {
            Self::Clap(c) => c.close_editor(),
            Self::Vst3(v) => v.close_editor(),
        }
    }

    pub fn is_editor_open(&self) -> bool {
        match self {
            Self::Clap(c) => c.is_editor_open(),
            Self::Vst3(v) => v.is_editor_open(),
        }
    }
}
