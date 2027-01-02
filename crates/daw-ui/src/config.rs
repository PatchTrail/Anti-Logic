//! Persistent user preferences, custom paths, and saved workspace layouts.
//! Checks `anti-logic-portable.json` next to the binary first (USB/portable mode),
//! otherwise uses `$XDG_CONFIG_HOME/anti-logic/config.json` (Linux) or `%APPDATA%\anti-logic\config.json` (Windows).

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SavedLayout {
    pub name: String,
    pub inspector_open: bool,
    pub drawer_open: bool,
    pub inspector_w: f32,
    pub drawer_ratio: f32,
    #[serde(default)]
    pub keys_strip_open: bool,
    #[serde(default)]
    pub looper_open: bool,
}

pub const MAX_RECENT_PROJECTS: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ThemePreset {
    #[default]
    LogicGraphite,
    MidnightOled,
    WarmAnalog,
    /// The colours in `theme.json`.
    Custom,
}

impl ThemePreset {
    pub const ALL: &'static [Self] = &[
        Self::LogicGraphite,
        Self::MidnightOled,
        Self::WarmAnalog,
        Self::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::LogicGraphite => "Logic Graphite",
            Self::MidnightOled => "Midnight OLED",
            Self::WarmAnalog => "Warm Analog",
            Self::Custom => "My Own (theme.json)",
        }
    }
}

impl std::fmt::Display for ThemePreset {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum StartupProjectMode {
    #[default]
    Demo,
    Blank,
}

impl StartupProjectMode {
    pub const ALL: &'static [Self] = &[Self::Demo, Self::Blank];

    pub fn label(self) -> &'static str {
        match self {
            Self::Demo => "Demo Song (Back Again)",
            Self::Blank => "Blank Project",
        }
    }
}

impl std::fmt::Display for StartupProjectMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

/// What takes the voice out of a song. Demucs then splits the music into instruments.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum VoiceModel {
    #[default]
    Kim,
    Viperx,
    Fast,
}

impl VoiceModel {
    pub const ALL: &'static [Self] = &[Self::Kim, Self::Viperx, Self::Fast];

    /// Its name for the worker and the AI Bridge.
    pub fn key(self) -> &'static str {
        match self {
            Self::Kim => "kim",
            Self::Viperx => "viperx",
            Self::Fast => "demucs",
        }
    }
}

impl std::fmt::Display for VoiceModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Kim => "Kim (standard)",
            Self::Viperx => "Viperx (alternate)",
            Self::Fast => "Demucs (fast)",
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub sample_rate: u32,
    pub buffer_size: u32,
    /// ASIO driver to play through on Windows; the normal Windows sound without one.
    pub asio_driver: Option<String>,
    /// Set while the driver starts. Still set at the next start, it took the app down with it.
    pub asio_starting: bool,
    pub theme_preset: ThemePreset,
    pub startup_mode: StartupProjectMode,
    pub custom_clap_paths: Vec<PathBuf>,
    pub custom_vst3_paths: Vec<PathBuf>,
    pub custom_lv2_paths: Vec<PathBuf>,
    pub neural_models_dir: Option<PathBuf>,
    pub neural_worker_cmd: Option<PathBuf>,
    pub voice_model: VoiceModel,
    /// Connect MIDI keyboards and controllers by themselves.
    pub midi_input: bool,
    pub export_dir: Option<PathBuf>,
    pub preferred_input_device: Option<String>,
    pub mic_input_gain_db: f32,
    pub mic_latency_offset_ms: f32,
    pub onboarding_complete: bool,
    pub drum_split_numpad_banks: bool,
    pub agent_bridge_enabled: bool,
    pub agent_bridge_port: u16,
    pub agent_bridge_token: String,
    pub keys_strip_open: bool,
    pub looper_open: bool,
    pub default_looper_bars: u8,
    pub default_quantize_idx: usize,
    pub recent_projects: Vec<PathBuf>,
    pub saved_layouts: Vec<SavedLayout>,
}

impl AppConfig {
    /// Record a project path (`.alo` file or legacy folder) at the front of `recent_projects`.
    pub fn push_recent(&mut self, path: PathBuf) {
        self.recent_projects.retain(|p| p != &path);
        self.recent_projects.insert(0, path);
        self.recent_projects.truncate(MAX_RECENT_PROJECTS);
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
            buffer_size: 128,
            asio_driver: None,
            asio_starting: false,
            theme_preset: ThemePreset::LogicGraphite,
            startup_mode: StartupProjectMode::Demo,
            custom_clap_paths: Vec::new(),
            custom_vst3_paths: Vec::new(),
            custom_lv2_paths: Vec::new(),
            neural_models_dir: None,
            neural_worker_cmd: None,
            export_dir: None,
            preferred_input_device: None,
            mic_input_gain_db: 0.0,
            mic_latency_offset_ms: 0.0,
            onboarding_complete: false,
            drum_split_numpad_banks: false,
            agent_bridge_enabled: false,
            agent_bridge_port: 47890,
            agent_bridge_token: String::new(),
            keys_strip_open: true,
            looper_open: false,
            default_looper_bars: 4,
            default_quantize_idx: 0,
            recent_projects: Vec::new(),
            voice_model: VoiceModel::default(),
            midi_input: true,
            saved_layouts: Vec::new(),
        }
    }
}

/// Generate a 128-bit random hex token using std's OS-seeded `RandomState` (zero extra deps).
pub fn generate_agent_token() -> String {
    use std::hash::{BuildHasher, Hasher};
    let s1 = std::collections::hash_map::RandomState::new().build_hasher().finish();
    let s2 = std::collections::hash_map::RandomState::new().build_hasher().finish();
    format!("{s1:016x}{s2:016x}")
}

pub fn config_path() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let portable = dir.join("anti-logic-portable.json");
        if portable.exists() {
            return Some(portable);
        }
    }
    #[cfg(windows)]
    {
        std::env::var("APPDATA")
            .ok()
            .map(|a| PathBuf::from(a).join("anti-logic").join("config.json"))
    }
    #[cfg(not(windows))]
    {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
            && !xdg.is_empty()
        {
            return Some(PathBuf::from(xdg).join("anti-logic").join("config.json"));
        }
        std::env::var("HOME")
            .ok()
            .map(|h| PathBuf::from(h).join(".config").join("anti-logic").join("config.json"))
    }
}

pub fn load_config() -> AppConfig {
    config_path()
        .and_then(|p| load_config_from(&p).ok())
        .unwrap_or_default()
}

pub fn load_config_from(path: &Path) -> Result<AppConfig, String> {
    let raw = std::fs::read_to_string(path).map_err(|e| format!("read config failed: {e}"))?;
    if let Ok(cfg) = serde_json::from_str(&raw) {
        return Ok(cfg);
    }
    // One setting this version cannot read (e.g. written by a newer one) must not reset all others.
    let saved: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(&raw).map_err(|e| format!("parse config failed: {e}"))?;
    let readable = saved
        .into_iter()
        .filter(|(k, v)| {
            let single = serde_json::Map::from_iter([(k.clone(), v.clone())]);
            serde_json::from_value::<AppConfig>(single.into()).is_ok()
        })
        .collect::<serde_json::Map<_, _>>();
    serde_json::from_value(readable.into()).map_err(|e| format!("parse config failed: {e}"))
}

pub fn save_config(cfg: &AppConfig) -> Result<PathBuf, String> {
    let path = config_path().ok_or_else(|| "Could not determine config directory".to_string())?;
    save_config_to(cfg, &path)?;
    Ok(path)
}

pub fn save_config_to(cfg: &AppConfig, path: &Path) -> Result<(), String> {
    let json = serde_json::to_string_pretty(cfg).map_err(|e| format!("serialize config failed: {e}"))?;
    crate::project_io::write_file_atomic(path, json.as_bytes())
}

/// Path for the cached CLAP/VST3/LV2 plugin registry so startup can immediately hydrate
/// external plugins inside opened `.alo` projects without waiting for a manual rescan.
pub fn plugin_cache_path() -> Option<PathBuf> {
    let cfg = config_path()?;
    if cfg.file_name().and_then(|s| s.to_str()) == Some("anti-logic-portable.json") {
        return Some(cfg.with_file_name("anti-logic-plugins.json"));
    }
    Some(cfg.with_file_name("plugins.json"))
}

pub fn load_plugin_cache() -> Vec<daw_plugins::ScannedPlugin> {
    plugin_cache_path()
        .and_then(|p| load_plugin_cache_from(&p).ok())
        .unwrap_or_default()
}

pub fn load_plugin_cache_from(path: &Path) -> Result<Vec<daw_plugins::ScannedPlugin>, String> {
    let raw = std::fs::read_to_string(path).map_err(|e| format!("read plugin cache failed: {e}"))?;
    serde_json::from_str(&raw).map_err(|e| format!("parse plugin cache failed: {e}"))
}

pub fn save_plugin_cache(plugins: &[daw_plugins::ScannedPlugin]) -> Result<PathBuf, String> {
    let path = plugin_cache_path().ok_or_else(|| "Could not determine plugin cache path".to_string())?;
    save_plugin_cache_to(plugins, &path)?;
    Ok(path)
}

pub fn save_plugin_cache_to(plugins: &[daw_plugins::ScannedPlugin], path: &Path) -> Result<(), String> {
    let json = serde_json::to_string(plugins).map_err(|e| format!("serialize plugin cache failed: {e}"))?;
    crate::project_io::write_file_atomic(path, json.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_unreadable_setting_keeps_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        std::fs::write(&path, r#"{"sample_rate":96000,"theme_preset":"FromTheFuture","buffer_size":256}"#).unwrap();
        let cfg = load_config_from(&path).unwrap();
        assert_eq!((cfg.sample_rate, cfg.buffer_size), (96_000, 256));
        assert_eq!(cfg.theme_preset, ThemePreset::default());
    }

    #[test]
    fn config_roundtrips_and_tolerates_missing_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let cfg = AppConfig {
            sample_rate: 44_100,
            buffer_size: 256,
            startup_mode: StartupProjectMode::Blank,
            custom_clap_paths: vec![PathBuf::from("/opt/my-clap")],
            onboarding_complete: true,
            saved_layouts: vec![SavedLayout {
                name: "Beatmaking".into(),
                inspector_open: true,
                drawer_open: true,
                inspector_w: 260.0,
                drawer_ratio: 0.55,
                keys_strip_open: true,
                looper_open: true,
            }],
            ..Default::default()
        };
        save_config_to(&cfg, &path).unwrap();
        let loaded = load_config_from(&path).unwrap();
        assert_eq!(loaded.sample_rate, 44_100);
        assert_eq!(loaded.buffer_size, 256);
        assert_eq!(loaded.startup_mode, StartupProjectMode::Blank);
        assert_eq!(loaded.saved_layouts.len(), 1);
        assert!(loaded.onboarding_complete);

        // Partial legacy JSON falls back safely to defaults for new fields.
        let minimal = dir.path().join("minimal.json");
        std::fs::write(&minimal, r#"{"sample_rate": 96000}"#).unwrap();
        let loaded_min = load_config_from(&minimal).unwrap();
        assert_eq!(loaded_min.sample_rate, 96_000);
        assert_eq!(loaded_min.buffer_size, 128);
        assert_eq!(loaded_min.startup_mode, StartupProjectMode::Demo);
        assert!(!loaded_min.onboarding_complete);

        let mut rec_cfg = AppConfig::default();
        for i in 0..13 {
            rec_cfg.push_recent(PathBuf::from(format!("/songs/song_{i}.alo")));
        }
        assert_eq!(rec_cfg.recent_projects.len(), MAX_RECENT_PROJECTS);
        assert_eq!(rec_cfg.recent_projects[0], PathBuf::from("/songs/song_12.alo"));
        rec_cfg.push_recent(PathBuf::from("/songs/song_10.alo"));
        assert_eq!(rec_cfg.recent_projects[0], PathBuf::from("/songs/song_10.alo"));
        assert_eq!(rec_cfg.recent_projects.len(), MAX_RECENT_PROJECTS);
    }

    #[test]
    fn plugin_cache_roundtrips_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("plugins.json");
        let list = vec![daw_plugins::ScannedPlugin {
            id: "org.test.synth".into(),
            format: daw_core::PluginFormat::Clap,
            name: "Test Synth".into(),
            vendor: "Test".into(),
            version: "1.0".into(),
            path: PathBuf::from("/usr/lib/clap/test.clap"),
            is_instrument: true,
            features: vec!["instrument".into()],
        }];
        save_plugin_cache_to(&list, &path).unwrap();
        let loaded = load_plugin_cache_from(&path).unwrap();
        assert_eq!(loaded, list);
    }
}
