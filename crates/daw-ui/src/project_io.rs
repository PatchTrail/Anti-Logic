//! Atomic project persistence supporting both validated single-file `.alo` projects
//! (magic header, format version, FNV-64 integrity checksum, path-traversal guards)
//! and legacy `project.json` project folders, plus autosave recovery and bundled asset lookup.

use daw_core::{AssetKind, AssetLocation, Project};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Component, Path, PathBuf};

pub const PROJECT_FILE: &str = "project.json";
pub const RECOVERY_FILE: &str = "recovery.json";
pub const ASSETS_DIR: &str = "assets";
pub const ALO_EXT: &str = "alo";
pub const ALO_FORMAT_MAGIC: &str = "anti-logic-project";
pub const ALO_FORMAT_VERSION: u32 = 1;

#[derive(Debug, Clone)]
pub struct LoadedProject {
    pub project: Project,
    pub folder: PathBuf,
    pub alo_file: Option<PathBuf>,
    pub missing_assets: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct AloEnvelope {
    format: String,
    format_version: u32,
    app_version: String,
    checksum_fnv64: String,
    project: serde_json::Value,
}

#[derive(Debug, Deserialize)]
struct AloEnvelopeRaw {
    format: Option<String>,
    format_version: Option<u32>,
    checksum_fnv64: Option<String>,
}

/// Deterministic 64-bit FNV-1a checksum formatted as 16 lowercase hex characters.
fn fnv64_hex(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Reject absolute paths or `..` traversal components inside relative project asset paths.
fn validate_asset_paths(project: &Project) -> Result<(), String> {
    for asset in &project.assets {
        if let AssetLocation::Project { path } = &asset.location {
            let p = Path::new(path);
            if p.is_absolute() {
                return Err(format!("Unsafe absolute asset path rejected: '{path}'"));
            }
            for comp in p.components() {
                if matches!(comp, Component::ParentDir | Component::RootDir | Component::Prefix(_)) {
                    return Err(format!("Unsafe asset path traversal rejected: '{path}'"));
                }
            }
        }
    }
    Ok(())
}

/// Ensure a path ends with `.alo` (preserving existing extension case-insensitively).
pub fn ensure_alo_extension(path: &Path) -> PathBuf {
    let is_alo = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(ALO_EXT));
    if is_alo {
        path.to_path_buf()
    } else {
        let mut s = path.as_os_str().to_os_string();
        s.push(".alo");
        PathBuf::from(s)
    }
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

/// Return `bytes` with ASCII JSON whitespace removed outside quoted string literals.
fn strip_json_ws(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut in_str = false;
    let mut escaped = false;
    for &b in bytes {
        if in_str {
            out.push(b);
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_str = false;
            }
        } else if b == b'"' {
            in_str = true;
            out.push(b);
        } else if !matches!(b, b' ' | b'\n' | b'\r' | b'\t') {
            out.push(b);
        }
    }
    out
}

/// Extract the exact raw UTF-8 slice for a top-level JSON object field without re-parsing floats.
fn extract_top_level_json_field<'a>(bytes: &'a [u8], field: &str) -> Option<&'a [u8]> {
    let mut i = 0usize;
    let n = bytes.len();
    let skip_ws = |idx: &mut usize| {
        while *idx < n && matches!(bytes[*idx], b' ' | b'\n' | b'\r' | b'\t') {
            *idx += 1;
        }
    };
    let scan_string = |idx: &mut usize| -> Option<&'a [u8]> {
        if *idx >= n || bytes[*idx] != b'"' {
            return None;
        }
        let start = *idx + 1;
        *idx += 1;
        while *idx < n {
            let b = bytes[*idx];
            if b == b'\\' {
                *idx += 2;
            } else if b == b'"' {
                let end = *idx;
                *idx += 1;
                return Some(&bytes[start..end]);
            } else {
                *idx += 1;
            }
        }
        None
    };
    let scan_value = |idx: &mut usize| -> Option<&'a [u8]> {
        skip_ws(idx);
        let start = *idx;
        if *idx >= n {
            return None;
        }
        match bytes[*idx] {
            b'"' => {
                scan_string(idx)?;
                Some(&bytes[start..*idx])
            }
            b'{' | b'[' => {
                let mut depth = 0i32;
                let mut in_str = false;
                let mut escaped = false;
                while *idx < n {
                    let b = bytes[*idx];
                    *idx += 1;
                    if in_str {
                        if escaped {
                            escaped = false;
                        } else if b == b'\\' {
                            escaped = true;
                        } else if b == b'"' {
                            in_str = false;
                        }
                    } else {
                        match b {
                            b'"' => in_str = true,
                            b'{' | b'[' => depth += 1,
                            b'}' | b']' => {
                                depth -= 1;
                                if depth == 0 {
                                    return Some(&bytes[start..*idx]);
                                }
                            }
                            _ => {}
                        }
                    }
                }
                None
            }
            _ => {
                while *idx < n && !matches!(bytes[*idx], b',' | b'}' | b']' | b' ' | b'\n' | b'\r' | b'\t') {
                    *idx += 1;
                }
                Some(&bytes[start..*idx])
            }
        }
    };

    skip_ws(&mut i);
    if i >= n || bytes[i] != b'{' {
        return None;
    }
    i += 1;
    loop {
        skip_ws(&mut i);
        if i >= n || bytes[i] == b'}' {
            return None;
        }
        let key = scan_string(&mut i)?;
        skip_ws(&mut i);
        if i >= n || bytes[i] != b':' {
            return None;
        }
        i += 1;
        let val = scan_value(&mut i)?;
        if key == field.as_bytes() {
            return Some(val);
        }
        skip_ws(&mut i);
        if i < n && bytes[i] == b',' {
            i += 1;
        }
    }
}

/// Serialize a validated project into an `.alo` envelope whose checksum covers the exact
/// emitted raw JSON bytes of the `project` field (immune to float re-parse rounding drift).
pub fn encode_alo_bytes(project: &Project) -> Result<Vec<u8>, String> {
    project.validate()?;
    validate_asset_paths(project)?;
    let val = serde_json::to_value(project)
        .map_err(|e| format!("Failed to encode project JSON: {e}"))?;
    let placeholder = "0000000000000000".to_string();
    let env = AloEnvelope {
        format: ALO_FORMAT_MAGIC.to_string(),
        format_version: ALO_FORMAT_VERSION,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        checksum_fnv64: placeholder.clone(),
        project: val,
    };
    let mut bytes = serde_json::to_vec_pretty(&env)
        .map_err(|e| format!("Failed to serialize .alo file: {e}"))?;
    let proj_slice = extract_top_level_json_field(&bytes, "project")
        .ok_or_else(|| "Internal error: missing project field in encoded .alo".to_string())?;
    let checksum = fnv64_hex(&strip_json_ws(proj_slice));
    // Replace the 16-hex placeholder in place (outside `project`, identical byte length).
    let needle = format!("\"checksum_fnv64\": \"{placeholder}\"");
    let replacement = format!("\"checksum_fnv64\": \"{checksum}\"");
    if let Some(pos) = bytes.windows(needle.len()).position(|w| w == needle.as_bytes()) {
        bytes[pos..pos + needle.len()].copy_from_slice(replacement.as_bytes());
    }
    Ok(bytes)
}

/// Parse and strictly validate `.alo` bytes against magic header, version, raw-byte checksum,
/// asset path safety, and project invariants.
pub fn decode_alo_bytes(bytes: &[u8]) -> Result<Project, String> {
    let raw: AloEnvelopeRaw = serde_json::from_slice(bytes)
        .map_err(|_| "Not a valid Anti-Logic (.alo) project file (corrupt or non-JSON data)".to_string())?;
    if raw.format.as_deref() != Some(ALO_FORMAT_MAGIC) {
        return Err("Not a valid Anti-Logic (.alo) project file (missing format header)".to_string());
    }
    let version = raw
        .format_version
        .ok_or_else(|| "Invalid .alo project file (missing format_version)".to_string())?;
    if version == 0 || version > ALO_FORMAT_VERSION {
        return Err(format!(
            "Unsupported .alo format version {version} (this build supports v{ALO_FORMAT_VERSION})"
        ));
    }
    let expected_sum = raw
        .checksum_fnv64
        .ok_or_else(|| "Invalid .alo project file (missing checksum)".to_string())?;
    let proj_slice = extract_top_level_json_field(bytes, "project")
        .ok_or_else(|| "Invalid .alo project file (missing project payload)".to_string())?;
    let actual_sum = fnv64_hex(&strip_json_ws(proj_slice));
    if !actual_sum.eq_ignore_ascii_case(&expected_sum) {
        return Err("Project checksum mismatch — this .alo file may be corrupted or modified externally".to_string());
    }
    let project: Project = serde_json::from_slice(proj_slice)
        .map_err(|e| format!("Invalid project structure inside .alo file: {e}"))?;
    validate_asset_paths(&project)?;
    project.validate()?;
    Ok(project)
}

/// Save a project atomically to an `.alo` file. When migrating from a legacy/different source folder,
/// any referenced project-local assets are copied into `<alo_parent>/assets/` so links never break.
pub fn save_alo_file(
    target_path: &Path,
    project: &Project,
    source_folder: Option<&Path>,
) -> Result<PathBuf, String> {
    let dest = ensure_alo_extension(target_path);
    let dest_dir = dest
        .parent()
        .ok_or_else(|| format!("Invalid destination path: {}", dest.display()))?;
    fs::create_dir_all(dest_dir)
        .map_err(|e| format!("Failed to create destination folder: {e}"))?;

    if let Some(src_dir) = source_folder
        && src_dir != dest_dir
    {
        for asset in &project.assets {
            if let AssetLocation::Project { path } = &asset.location {
                let src_asset = src_dir.join(path);
                let dst_asset = dest_dir.join(path);
                if src_asset.exists() && !dst_asset.exists() {
                    if let Some(p) = dst_asset.parent() {
                        fs::create_dir_all(p)
                            .map_err(|e| format!("Failed to create asset dir: {e}"))?;
                    }
                    fs::copy(&src_asset, &dst_asset)
                        .map_err(|e| format!("Failed to copy asset '{path}': {e}"))?;
                }
            }
        }
    }

    let bytes = encode_alo_bytes(project)?;
    write_file_atomic(&dest, &bytes)?;

    let recovery = dest_dir.join(RECOVERY_FILE);
    if recovery.exists() {
        let _ = fs::remove_file(recovery);
    }
    Ok(dest)
}

/// Save a project into a legacy folder holding `project.json` and `assets/`.
pub fn save_project_folder(folder: &Path, project: &Project) -> Result<(), String> {
    project.validate()?;
    validate_asset_paths(project)?;
    fs::create_dir_all(folder.join(ASSETS_DIR))
        .map_err(|e| format!("Failed to create assets dir: {e}"))?;
    let json = project
        .to_json()
        .map_err(|e| format!("Failed to serialize project: {e}"))?;
    write_file_atomic(&folder.join(PROJECT_FILE), json.as_bytes())?;
    let recovery = folder.join(RECOVERY_FILE);
    if recovery.exists() {
        let _ = fs::remove_file(recovery);
    }
    Ok(())
}

/// Autosave to a separate recovery file without overwriting the explicit project file.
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

/// Resolve a bundled asset key (e.g. `generaluser-gs`, `drums/acoustic/00_kick.wav`, `kit:lofi/...`)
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

fn collect_missing_assets(folder: &Path, project: &Project) -> Vec<String> {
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
    missing_assets
}

/// Load a single-file `.alo` project and report any missing assets without aborting.
pub fn load_alo_file(path: &Path) -> Result<LoadedProject, String> {
    let raw = fs::read(path)
        .map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
    let project = decode_alo_bytes(&raw)?;
    let folder = path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    let missing_assets = collect_missing_assets(&folder, &project);
    Ok(LoadedProject {
        project,
        folder,
        alo_file: Some(path.to_path_buf()),
        missing_assets,
    })
}

/// Load a legacy project folder holding `project.json`.
pub fn load_project_folder(folder: &Path) -> Result<LoadedProject, String> {
    let json_path = folder.join(PROJECT_FILE);
    let raw = fs::read_to_string(&json_path)
        .map_err(|e| format!("Failed to read {}: {e}", json_path.display()))?;
    let project = Project::from_json(&raw)?;
    validate_asset_paths(&project)?;
    let missing_assets = collect_missing_assets(folder, &project);
    Ok(LoadedProject {
        project,
        folder: folder.to_path_buf(),
        alo_file: None,
        missing_assets,
    })
}

/// Open either an `.alo` project file, a legacy `project.json` file, or a legacy project folder.
pub fn load_project_any(path: &Path) -> Result<LoadedProject, String> {
    if path.is_dir() {
        return load_project_folder(path);
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == ALO_EXT {
        load_alo_file(path)
    } else if path.file_name().and_then(|n| n.to_str()) == Some(PROJECT_FILE) {
        load_project_folder(path.parent().unwrap_or_else(|| Path::new(".")))
    } else {
        // Attempt strict `.alo` validation even if renamed, so random JSON files are cleanly rejected.
        load_alo_file(path)
    }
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

    #[test]
    fn alo_roundtrip_and_strict_validation() {
        let tmp = tempfile::tempdir().unwrap();
        let mut proj = Project::new_starter();
        proj.name = "Plastic Pier Test".into();
        // Regression guard: `0.46_f32` triggered a 1-ULP re-parse mismatch under `serde_json` (`zmij`).
        proj.master.effects.push(daw_core::Device {
            id: daw_core::DeviceId(999),
            bypassed: false,
            kind: daw_core::DeviceKind::BuiltinEffect(daw_core::EffectParams::Reverb {
                room_size: 0.82,
                damping: 0.46,
                mix: 0.28,
            }),
        });

        // Saves cleanly with auto `.alo` extension and opens via `load_project_any`
        let target = tmp.path().join("MySong");
        let saved_path = save_alo_file(&target, &proj, None).unwrap();
        assert_eq!(saved_path.extension().and_then(|e| e.to_str()), Some("alo"));
        let loaded = load_project_any(&saved_path).unwrap();
        assert_eq!(loaded.project.name, "Plastic Pier Test");
        assert_eq!(loaded.alo_file.as_deref(), Some(saved_path.as_path()));

        // Random renamed JSON must be rejected
        let fake = tmp.path().join("fake.alo");
        fs::write(&fake, r#"{"hello":"world"}"#).unwrap();
        assert!(load_alo_file(&fake).unwrap_err().contains("missing format header"));

        // Tampered payload fails checksum check
        let mut raw_text = fs::read_to_string(&saved_path).unwrap();
        raw_text = raw_text.replace("Plastic Pier Test", "Hacked Name!!!!!!");
        let bad = tmp.path().join("tampered.alo");
        fs::write(&bad, raw_text).unwrap();
        assert!(load_alo_file(&bad).unwrap_err().contains("checksum mismatch"));

        // Unsupported version fails cleanly
        let future = serde_json::json!({
            "format": ALO_FORMAT_MAGIC,
            "format_version": 99,
            "app_version": "9.0.0",
            "checksum_fnv64": "0000000000000000",
            "project": {}
        });
        let future_path = tmp.path().join("future.alo");
        fs::write(&future_path, future.to_string()).unwrap();
        assert!(load_alo_file(&future_path).unwrap_err().contains("Unsupported .alo format version"));

        // Path traversal inside asset location is rejected on save and load
        let mut bad_proj = Project::new_starter();
        bad_proj.assets.push(Asset {
            id: AssetId(7),
            location: AssetLocation::Project {
                path: "../secret.wav".into(),
            },
            kind: AssetKind::Audio {
                sample_rate: 48_000,
                frames: 10,
            },
        });
        assert!(encode_alo_bytes(&bad_proj).unwrap_err().contains("traversal"));
    }
}
