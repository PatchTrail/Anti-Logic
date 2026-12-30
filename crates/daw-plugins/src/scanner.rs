//! CLAP plugin discovery and out-of-process scanning via `daw-scan`.
//! Scans `~/.clap`, `/usr/lib/clap`, and `CLAP_PATH` with no DRM or allowlist added.

use clack_host::entry::PluginEntry;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScannedPlugin {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub version: String,
    pub path: PathBuf,
    pub is_instrument: bool,
    pub features: Vec<String>,
}

/// Default CLAP search directories: `~/.clap`, `/usr/lib/clap`, and colon-separated `CLAP_PATH`.
pub fn clap_search_paths() -> Vec<PathBuf> {
    let mut dirs = BTreeSet::new();
    if let Ok(home) = std::env::var("HOME") {
        dirs.insert(PathBuf::from(home).join(".clap"));
    }
    dirs.insert(PathBuf::from("/usr/lib/clap"));
    if let Ok(extra) = std::env::var("CLAP_PATH") {
        for part in extra.split(':').filter(|s| !s.is_empty()) {
            dirs.insert(PathBuf::from(part));
        }
    }
    dirs.into_iter().collect()
}

/// Recursively collect `.clap` bundle files under the configured search paths.
pub fn discover_clap_bundles(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in paths {
        walk_dir(root, &mut out);
    }
    out.sort();
    out.dedup();
    out
}

fn walk_dir(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.extension().and_then(|e| e.to_str()) == Some("clap") {
                out.push(path);
            } else {
                walk_dir(&path, out);
            }
        } else if path.extension().and_then(|e| e.to_str()) == Some("clap") {
            out.push(path);
        }
    }
}

/// Load and inspect a single `.clap` bundle in the current process.
/// Intended to be invoked inside the isolated `daw-scan` executable.
pub fn scan_bundle_in_process(path: &Path) -> Result<Vec<ScannedPlugin>, String> {
    let entry = unsafe { PluginEntry::load(path) }
        .map_err(|e| format!("Failed to load {}: {e}", path.display()))?;
    let factory = entry
        .get_plugin_factory()
        .ok_or_else(|| format!("Bundle {} has no plugin factory", path.display()))?;

    let mut plugins = Vec::new();
    for desc in factory.plugin_descriptors() {
        let Some(id_c) = desc.id() else {
            continue;
        };
        let id = id_c.to_string_lossy().into_owned();
        let name = desc
            .name()
            .and_then(|s| s.to_str().ok())
            .unwrap_or(&id)
            .to_string();
        let vendor = desc
            .vendor()
            .and_then(|s| s.to_str().ok())
            .unwrap_or("")
            .to_string();
        let version = desc
            .version()
            .and_then(|s| s.to_str().ok())
            .unwrap_or("")
            .to_string();
        let features: Vec<String> = desc
            .features()
            .filter_map(|f| f.to_str().ok().map(String::from))
            .collect();
        let is_instrument = features.iter().any(|f| f == "instrument");
        plugins.push(ScannedPlugin {
            id,
            name,
            vendor,
            version,
            path: path.to_path_buf(),
            is_instrument,
            features,
        });
    }
    Ok(plugins)
}

/// Scan every discovered `.clap` bundle by spawning `scanner_bin <bundle>` in a separate
/// child process so a crashing or buggy plugin never takes down the DAW.
pub fn scan_all_out_of_process(scanner_bin: &Path) -> (Vec<ScannedPlugin>, Vec<String>) {
    let bundles = discover_clap_bundles(&clap_search_paths());
    let mut found = Vec::new();
    let mut failures = Vec::new();

    for bundle in bundles {
        match Command::new(scanner_bin)
            .arg(&bundle)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        {
            Ok(out) if out.status.success() => {
                match serde_json::from_slice::<Vec<ScannedPlugin>>(&out.stdout) {
                    Ok(mut list) => found.append(&mut list),
                    Err(e) => failures.push(format!("{}: bad JSON ({e})", bundle.display())),
                }
            }
            Ok(out) => {
                failures.push(format!(
                    "{}: scanner exited with {}",
                    bundle.display(),
                    out.status
                ));
            }
            Err(e) => {
                failures.push(format!("{}: failed to spawn scanner ({e})", bundle.display()));
            }
        }
    }
    found.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    (found, failures)
}

/// Locate the sibling `daw-scan` executable next to the running DAW binary.
pub fn locate_scanner_binary() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join("daw-scan");
        if sibling.exists() {
            return Some(sibling);
        }
        let parent_sibling = dir.parent().map(|p| p.join("daw-scan"));
        if let Some(p) = parent_sibling
            && p.exists()
        {
            return Some(p);
        }
    }
    None
}
