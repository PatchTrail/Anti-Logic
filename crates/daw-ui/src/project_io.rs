//! Atomic project folder persistence (`project.json` + `assets/`), autosave recovery,
//! and bundled asset path resolution.

use daw_core::{AssetKind, AssetLocation, Project};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const PROJECT_FILE: &str = "project.json";
pub const RECOVERY_FILE: &str = "recovery.json";
pub const ASSETS_DIR: &str = "assets";

#[derive(Debug, Clone)]
pub struct LoadedProject {
    pub project: Project,
    pub folder: PathBuf,
    pub missing_assets: Vec<String>,
}

/// Write a file atomically: write temp file, fsync, then rename over target.
pub fn write_file_atomic(target: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = target
        .parent()
        .ok_or_else(|| format!("Target path has no parent directory: {}", target.display()))?;
    fs::create_dir_all(parent).map_err(|e| format!("Failed to create dir {}: {e}", parent.display()))?;

    let tmp_name = format!(
        ".{}.tmp.{}",
        target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("project"),
        std::process::id()
    );
    let tmp_path = parent.join(tmp_name);
    {
        let mut f =
            File::create(&tmp_path).map_err(|e| format!("Failed to create temp file: {e}"))?;
        f.write_all(bytes)
            .map_err(|e| format!("Failed to write temp file: {e}"))?;
        f.sync_all()
            .map_err(|e| format!("Failed to sync temp file: {e}"))?;
    }
    fs::rename(&tmp_path, target).map_err(|e| format!("Failed to rename temp file: {e}"))?;
    Ok(())
}

/// Save a project into a folder holding `project.json` and `assets/`.
pub fn save_project_folder(folder: &Path, project: &Project) -> Result<(), String> {
    project.validate()?;
    fs::create_dir_all(folder.join(ASSETS_DIR))
        .map_err(|e| format!("Failed to create assets dir: {e}"))?;
    let json = project
        .to_json()
        .map_err(|e| format!("Failed to serialize project: {e}"))?;
    write_file_atomic(&folder.join(PROJECT_FILE), json.as_bytes())?;
    // Remove stale recovery file after a clean explicit save.
    let recovery = folder.join(RECOVERY_FILE);
    if recovery.exists() {
        let _ = fs::remove_file(recovery);
    }
    Ok(())
}

/// Autosave to a separate recovery file without overwriting `project.json`.
pub fn autosave_recovery(folder: &Path, project: &Project) -> Result<PathBuf, String> {
    let json = project
        .to_json()
        .map_err(|e| format!("Failed to serialize autosave: {e}"))?;
    let path = folder.join(RECOVERY_FILE);
    write_file_atomic(&path, json.as_bytes())?;
    Ok(path)
}

pub fn default_autosave_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        PathBuf::from(xdg).join("anti-logic").join("autosave")
    } else if let Ok(home) = std::env::var("HOME") {
        PathBuf::from(home).join(".local/share/anti-logic/autosave")
    } else {
        std::env::temp_dir().join("anti-logic-autosave")
    }
}

pub fn bundled_data_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        let primary = PathBuf::from(&xdg).join("anti-logic").join("bundled");
        if primary.exists() {
            return primary;
        }
        PathBuf::from(xdg).join("takt").join("bundled")
    } else if let Ok(home) = std::env::var("HOME") {
        let primary = PathBuf::from(&home).join(".local/share/anti-logic/bundled");
        if primary.exists() {
            return primary;
        }
        PathBuf::from(home).join(".local/share/takt/bundled")
    } else {
        PathBuf::from("/usr/share/anti-logic/bundled")
    }
}

/// Resolve a bundled asset key (e.g. `generaluser-gs`, `drums/acoustic/00_kick.wav`)
/// to an existing path on disk if present.
pub fn resolve_bundled_key(key: &str) -> Option<PathBuf> {
    if let Some(rest) = key.strip_prefix("kit:") {
        if let Some(kits_root) = bundled_data_dir().parent().map(|p| p.join("kits")) {
            let candidate = kits_root.join(rest);
            if candidate.exists() {
                return Some(candidate);
            }
        }
        return None;
    }
    if key == "generaluser-gs" {
        let mut candidates = vec![
            bundled_data_dir().join("GeneralUser-GS.sf2"),
            PathBuf::from("assets/bundled/GeneralUser-GS.sf2"),
            PathBuf::from("/usr/share/soundfonts/GeneralUser-GS.sf2"),
        ];
        if let Ok(home) = std::env::var("HOME") {
            candidates.push(PathBuf::from(&home).join(".local/share/takt/bundled/GeneralUser-GS.sf2"));
        }
        return candidates.into_iter().find(|p| p.exists());
    }
    let candidates = [
        PathBuf::from("assets").join(key),
        bundled_data_dir().join(key),
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets")
            .join(key),
    ];
    candidates.into_iter().find(|p| p.exists())
}

pub fn resolve_asset_path(folder: &Path, loc: &AssetLocation) -> Option<PathBuf> {
    match loc {
        AssetLocation::Bundled { key } => resolve_bundled_key(key),
        AssetLocation::Project { path } => {
            let full = folder.join(path);
            if full.exists() { Some(full) } else { None }
        }
    }
}

/// Load a project folder, validate invariants, and report any missing assets without failing
/// so the user keeps all track/device settings intact (missing tracks simply stay silent).
pub fn load_project_folder(folder: &Path) -> Result<LoadedProject, String> {
    let json_path = folder.join(PROJECT_FILE);
    let raw = fs::read_to_string(&json_path)
        .map_err(|e| format!("Failed to read {}: {e}", json_path.display()))?;
    let project = Project::from_json(&raw)?;
    let mut missing_assets = Vec::new();
    for asset in &project.assets {
        if resolve_asset_path(folder, &asset.location).is_none() {
            let label = match (&asset.location, &asset.kind) {
                (AssetLocation::Bundled { key }, AssetKind::SoundFont) => {
                    format!("Bundled SoundFont '{key}'")
                }
                (AssetLocation::Bundled { key }, AssetKind::Audio { .. }) => {
                    format!("Bundled audio '{key}'")
                }
                (AssetLocation::Project { path }, _) => format!("Project asset '{path}'"),
            };
            missing_assets.push(label);
        }
    }
    Ok(LoadedProject {
        project,
        folder: folder.to_path_buf(),
        missing_assets,
    })
}

/// Copy an external audio or SoundFont file into `<project_folder>/assets/` with a unique filename,
/// returning its relative `assets/<name>` path.
pub fn copy_asset_into_project(folder: &Path, source: &Path) -> Result<String, String> {
    let assets_dir = folder.join(ASSETS_DIR);
    fs::create_dir_all(&assets_dir)
        .map_err(|e| format!("Failed to create assets dir: {e}"))?;
    let file_name = source
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| "Invalid source filename".to_string())?;
    let stem = source
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("asset");
    let ext = source
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("");

    let mut dest_name = file_name.to_string();
    let mut counter = 1u32;
    while assets_dir.join(&dest_name).exists() {
        dest_name = if ext.is_empty() {
            format!("{stem}_{counter}")
        } else {
            format!("{stem}_{counter}.{ext}")
        };
        counter += 1;
    }
    fs::copy(source, assets_dir.join(&dest_name))
        .map_err(|e| format!("Failed to copy {} into project: {e}", source.display()))?;
    Ok(format!("{ASSETS_DIR}/{dest_name}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use daw_core::{Asset, AssetId};

    #[test]
    fn atomic_save_load_and_missing_asset_report() {
        let dir = std::env::temp_dir().join(format!("takt_pio_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut proj = Project::new_starter();
        proj.name = "Atomic Test".into();
        proj.assets.push(Asset {
            id: AssetId(42),
            location: AssetLocation::Project {
                path: "assets/does_not_exist.wav".into(),
            },
            kind: AssetKind::Audio {
                sample_rate: 48_000,
                frames: 1000,
            },
        });
        save_project_folder(&dir, &proj).unwrap();
        let rec = autosave_recovery(&dir, &proj).unwrap();
        assert!(rec.exists());

        let loaded = load_project_folder(&dir).unwrap();
        assert_eq!(loaded.project.name, "Atomic Test");
        assert_eq!(loaded.missing_assets.len(), 1);
        assert!(loaded.missing_assets[0].contains("does_not_exist.wav"));

        save_project_folder(&dir, &proj).unwrap();
        assert!(!rec.exists(), "explicit save clears recovery file");
        let _ = fs::remove_dir_all(&dir);
    }
}
