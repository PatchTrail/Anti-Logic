//! Atomic self-contained `.alo` project persistence (ZIP archive `PK\x03\x04` bundling
//! `manifest.json`, `project.json`, `assets/`, and future `neural_cache/` with zero stray files),
//! while remaining backwards-compatible with legacy v1 plain-JSON `.alo` files and `project.json` folders.

use daw_core::{AssetKind, AssetLocation, Project};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

pub const PROJECT_FILE: &str = "project.json";
pub const MANIFEST_FILE: &str = "manifest.json";
pub const RECOVERY_FILE: &str = "recovery.json";
pub const MAX_RECOVERY_BACKUPS: usize = 5;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecoveryEnvelope {
    pub recovery_version: u32,
    #[serde(default)]
    pub project_folder: Option<PathBuf>,
    #[serde(default)]
    pub alo_file: Option<PathBuf>,
    pub project: Project,
}
pub const ASSETS_DIR: &str = "assets";
pub const NEURAL_CACHE_DIR: &str = "neural_cache";
pub const ALO_EXT: &str = "alo";
pub const ALO_FORMAT_MAGIC: &str = "anti-logic-project";
pub const ALO_FORMAT_VERSION_V1: u32 = 1;
pub const ALO_FORMAT_VERSION: u32 = 2;

const ZIP_MAGIC: &[u8; 4] = b"PK\x03\x04";

#[derive(Debug, Clone)]
pub struct LoadedProject {
    pub project: Project,
    /// Active working directory holding unpacked `assets/` and `neural_cache/` (for v2 `.alo`,
    /// a private session temp directory; for legacy folders, the project folder itself).
    pub folder: PathBuf,
    pub alo_file: Option<PathBuf>,
    pub missing_assets: Vec<String>,
}

#[cfg(test)]
#[derive(Debug, Serialize, Deserialize)]
struct AloV1Envelope {
    format: String,
    format_version: u32,
    app_version: String,
    checksum_fnv64: String,
    project: serde_json::Value,
}

#[derive(Debug, Deserialize)]
struct AloV1EnvelopeRaw {
    format: Option<String>,
    format_version: Option<u32>,
    checksum_fnv64: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct AloV2Manifest {
    format: String,
    format_version: u32,
    app_version: String,
    project_checksum_fnv64: String,
    #[serde(default)]
    embedded_assets: BTreeMap<String, String>,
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

/// Reject absolute paths, drive prefixes, backslashes, or `..` traversal components.
fn is_safe_rel_path(path: &str) -> bool {
    if path.is_empty() || path.contains('\\') || path.contains('\0') {
        return false;
    }
    let p = Path::new(path);
    if p.is_absolute() {
        return false;
    }
    for comp in p.components() {
        if matches!(comp, Component::ParentDir | Component::RootDir | Component::Prefix(_)) {
            return false;
        }
    }
    true
}

/// Reject absolute paths or `..` traversal components inside relative project asset paths.
fn validate_asset_paths(project: &Project) -> Result<(), String> {
    for asset in &project.assets {
        if let AssetLocation::Project { path } = &asset.location
            && !is_safe_rel_path(path)
        {
            return Err(format!("Unsafe asset path traversal rejected: '{path}'"));
        }
    }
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

/// Create a private runtime working directory for unpacked `.alo` assets / neural cache.
pub fn create_session_dir(tag: &str) -> Result<PathBuf, String> {
    let id = format!(
        "anti-logic-session-{}-{}",
        std::process::id(),
        fnv64_hex(tag.as_bytes())
    );
    let dir = std::env::temp_dir().join(id);
    fs::create_dir_all(dir.join(ASSETS_DIR))
        .map_err(|e| format!("Failed to create session dir: {e}"))?;
    Ok(dir)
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

/// Pick compression mode for an embedded archive entry (already-compressed media is stored directly).
fn zip_options_for(rel_path: &str) -> SimpleFileOptions {
    let ext = Path::new(rel_path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let method = match ext.as_str() {
        "flac" | "mp3" | "m4a" | "aac" | "ogg" | "opus" | "zip" => CompressionMethod::Stored,
        _ => CompressionMethod::Deflated,
    };
    SimpleFileOptions::default().compression_method(method)
}

fn collect_files_recursive(root: &Path, prefix: &str, out: &mut Vec<(String, PathBuf)>) {
    let dir = root.join(prefix);
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let rel = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        if path.is_dir() {
            collect_files_recursive(root, &rel, out);
        } else if path.is_file() && is_safe_rel_path(&rel) {
            out.push((rel, path));
        }
    }
}

/// Save a project atomically as a **single self-contained `.alo` v2 ZIP archive** holding
/// `manifest.json`, `project.json`, all referenced `assets/`, and any `neural_cache/` files.
/// Never creates stray folders or sidecar files next to the `.alo`.
pub fn save_alo_file(
    target_path: &Path,
    project: &Project,
    source_folder: Option<&Path>,
) -> Result<PathBuf, String> {
    project.validate()?;
    validate_asset_paths(project)?;
    let dest = ensure_alo_extension(target_path);
    let parent = dest
        .parent()
        .ok_or_else(|| format!("Invalid destination path: {}", dest.display()))?;
    fs::create_dir_all(parent)
        .map_err(|e| format!("Failed to create destination folder: {e}"))?;

    let project_bytes = serde_json::to_vec_pretty(project)
        .map_err(|e| format!("Failed to serialize project JSON: {e}"))?;
    let project_sum = fnv64_hex(&strip_json_ws(&project_bytes));

    // Gather referenced project-local assets + any neural_cache/ renders from source_folder.
    let mut to_embed: BTreeMap<String, PathBuf> = BTreeMap::new();
    if let Some(src_dir) = source_folder {
        for asset in &project.assets {
            if let AssetLocation::Project { path } = &asset.location {
                let full = src_dir.join(path);
                if full.is_file() {
                    to_embed.insert(path.clone(), full);
                }
            }
        }
        let mut cache_files = Vec::new();
        collect_files_recursive(src_dir, NEURAL_CACHE_DIR, &mut cache_files);
        for (rel, full) in cache_files {
            to_embed.insert(rel, full);
        }
    }

    let tmp_name = format!(
        ".{}.tmp.{}",
        dest.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("project.alo"),
        std::process::id()
    );
    let tmp_path = parent.join(tmp_name);

    let write_res = (|| -> Result<(), String> {
        let file = File::create(&tmp_path)
            .map_err(|e| format!("Failed to create temp .alo archive: {e}"))?;
        let mut zip = ZipWriter::new(file);
        let mut embedded_checksums = BTreeMap::new();

        // Embed assets & neural cache first so we record exact checksums in manifest.json.
        for (rel, full) in &to_embed {
            let data = fs::read(full)
                .map_err(|e| format!("Failed to read asset '{rel}' for embedding: {e}"))?;
            embedded_checksums.insert(rel.clone(), fnv64_hex(&data));
            zip.start_file(rel, zip_options_for(rel))
                .map_err(|e| format!("Failed to start zip entry '{rel}': {e}"))?;
            zip.write_all(&data)
                .map_err(|e| format!("Failed to write zip entry '{rel}': {e}"))?;
        }

        zip.start_file(
            PROJECT_FILE,
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
        )
        .map_err(|e| format!("Failed to write {PROJECT_FILE}: {e}"))?;
        zip.write_all(&project_bytes)
            .map_err(|e| format!("Failed to write {PROJECT_FILE} bytes: {e}"))?;

        let manifest = AloV2Manifest {
            format: ALO_FORMAT_MAGIC.to_string(),
            format_version: ALO_FORMAT_VERSION,
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            project_checksum_fnv64: project_sum,
            embedded_assets: embedded_checksums,
        };
        let manifest_bytes = serde_json::to_vec_pretty(&manifest)
            .map_err(|e| format!("Failed to serialize manifest: {e}"))?;
        zip.start_file(
            MANIFEST_FILE,
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
        )
        .map_err(|e| format!("Failed to write {MANIFEST_FILE}: {e}"))?;
        zip.write_all(&manifest_bytes)
            .map_err(|e| format!("Failed to write {MANIFEST_FILE} bytes: {e}"))?;

        let f = zip
            .finish()
            .map_err(|e| format!("Failed to finalize .alo archive: {e}"))?;
        f.sync_all()
            .map_err(|e| format!("Failed to sync .alo archive: {e}"))?;
        Ok(())
    })();

    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }
    fs::rename(&tmp_path, &dest)
        .map_err(|e| format!("Failed to move .alo archive into place: {e}"))?;
    Ok(dest)
}

/// Legacy v1 plain-JSON `.alo` decoder (kept strictly for backwards compatibility on open).
pub fn decode_alo_v1_bytes(bytes: &[u8]) -> Result<Project, String> {
    let raw: AloV1EnvelopeRaw = serde_json::from_slice(bytes)
        .map_err(|_| "Not a valid Anti-Logic (.alo) project file (corrupt or non-JSON data)".to_string())?;
    if raw.format.as_deref() != Some(ALO_FORMAT_MAGIC) {
        return Err("Not a valid Anti-Logic (.alo) project file (missing format header)".to_string());
    }
    let version = raw
        .format_version
        .ok_or_else(|| "Invalid .alo project file (missing format_version)".to_string())?;
    if version != ALO_FORMAT_VERSION_V1 {
        return Err(format!(
            "Unsupported .alo format version {version} (this build supports v1 JSON and v{ALO_FORMAT_VERSION} self-contained)"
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

/// Helper used by tests and legacy tools to encode v1 plain-JSON `.alo` bytes.
#[cfg(test)]
fn encode_alo_v1_bytes(project: &Project) -> Result<Vec<u8>, String> {
    project.validate()?;
    validate_asset_paths(project)?;
    let val = serde_json::to_value(project)
        .map_err(|e| format!("Failed to encode project JSON: {e}"))?;
    let placeholder = "0000000000000000".to_string();
    let env = AloV1Envelope {
        format: ALO_FORMAT_MAGIC.to_string(),
        format_version: ALO_FORMAT_VERSION_V1,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        checksum_fnv64: placeholder.clone(),
        project: val,
    };
    let mut bytes = serde_json::to_vec_pretty(&env)
        .map_err(|e| format!("Failed to serialize v1 .alo file: {e}"))?;
    let proj_slice = extract_top_level_json_field(&bytes, "project")
        .ok_or_else(|| "Internal error: missing project field".to_string())?;
    let checksum = fnv64_hex(&strip_json_ws(proj_slice));
    let needle = format!("\"checksum_fnv64\": \"{placeholder}\"");
    let replacement = format!("\"checksum_fnv64\": \"{checksum}\"");
    if let Some(pos) = bytes.windows(needle.len()).position(|w| w == needle.as_bytes()) {
        bytes[pos..pos + needle.len()].copy_from_slice(replacement.as_bytes());
    }
    Ok(bytes)
}

/// Open a self-contained `.alo` v2 ZIP archive into a private session temp directory.
fn load_alo_zip_v2(path: &Path) -> Result<LoadedProject, String> {
    let file = File::open(path)
        .map_err(|e| format!("Failed to open {}: {e}", path.display()))?;
    let mut archive = ZipArchive::new(file)
        .map_err(|_| "Not a valid Anti-Logic (.alo) archive (corrupt ZIP structure)".to_string())?;

    let mut manifest_raw = Vec::new();
    archive
        .by_name(MANIFEST_FILE)
        .map_err(|_| "Invalid .alo archive (missing manifest.json)".to_string())?
        .read_to_end(&mut manifest_raw)
        .map_err(|e| format!("Failed to read {MANIFEST_FILE}: {e}"))?;
    let manifest: AloV2Manifest = serde_json::from_slice(&manifest_raw)
        .map_err(|_| "Invalid .alo archive (corrupt manifest.json)".to_string())?;
    if manifest.format != ALO_FORMAT_MAGIC {
        return Err("Not a valid Anti-Logic (.alo) project file (bad format header)".to_string());
    }
    if manifest.format_version == 0 || manifest.format_version > ALO_FORMAT_VERSION {
        return Err(format!(
            "Unsupported .alo format version {} (this build supports up to v{ALO_FORMAT_VERSION})",
            manifest.format_version
        ));
    }

    let mut project_raw = Vec::new();
    archive
        .by_name(PROJECT_FILE)
        .map_err(|_| format!("Invalid .alo archive (missing {PROJECT_FILE})"))?
        .read_to_end(&mut project_raw)
        .map_err(|e| format!("Failed to read {PROJECT_FILE}: {e}"))?;
    let actual_sum = fnv64_hex(&strip_json_ws(&project_raw));
    if !actual_sum.eq_ignore_ascii_case(&manifest.project_checksum_fnv64) {
        return Err("Project checksum mismatch — this .alo file may be corrupted or modified externally".to_string());
    }
    let project: Project = serde_json::from_slice(&project_raw)
        .map_err(|e| format!("Invalid project structure inside .alo archive: {e}"))?;
    validate_asset_paths(&project)?;
    project.validate()?;

    let session_dir = create_session_dir(&path.display().to_string())?;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("Failed to inspect .alo archive entry: {e}"))?;
        let name = entry
            .name()
            .map_err(|e| format!("Invalid .alo archive entry name: {e}"))?
            .to_string();
        if name == MANIFEST_FILE || name == PROJECT_FILE || entry.is_dir() {
            continue;
        }
        if !is_safe_rel_path(&name) {
            return Err(format!("Unsafe path inside .alo archive rejected: '{name}'"));
        }
        let mut buf = Vec::new();
        entry
            .read_to_end(&mut buf)
            .map_err(|e| format!("Failed to extract '{name}': {e}"))?;
        if let Some(expected) = manifest.embedded_assets.get(&name) {
            let got = fnv64_hex(&buf);
            if !got.eq_ignore_ascii_case(expected) {
                return Err(format!("Embedded asset '{name}' checksum mismatch — .alo archive may be corrupted"));
            }
        }
        let out_path = session_dir.join(&name);
        if let Some(p) = out_path.parent() {
            fs::create_dir_all(p)
                .map_err(|e| format!("Failed to create extracted dir: {e}"))?;
        }
        fs::write(&out_path, &buf)
            .map_err(|e| format!("Failed to write extracted asset '{name}': {e}"))?;
    }

    let missing_assets = collect_missing_assets(&session_dir, &project);
    Ok(LoadedProject {
        project,
        folder: session_dir,
        alo_file: Some(path.to_path_buf()),
        missing_assets,
    })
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

/// Autosave to a separate recovery file (always inside Anti-Logic's internal data dir for `.alo`
/// so no stray recovery files appear next to the user's self-contained `.alo` file).
#[cfg(test)]
pub fn autosave_recovery(folder: &Path, project: &Project) -> Result<PathBuf, String> {
    autosave_recovery_with_context(folder, project, None, None)
}

/// Autosave a recovery snapshot preserving the active asset working folder and `.alo` path.
pub fn autosave_recovery_with_context(
    autosave_dir: &Path,
    project: &Project,
    project_folder: Option<&Path>,
    alo_file: Option<&Path>,
) -> Result<PathBuf, String> {
    fs::create_dir_all(autosave_dir)
        .map_err(|e| format!("Failed to create autosave dir: {e}"))?;
    let env = RecoveryEnvelope {
        recovery_version: 1,
        project_folder: project_folder.map(Path::to_path_buf),
        alo_file: alo_file.map(Path::to_path_buf),
        project: project.clone(),
    };
    let json = serde_json::to_string_pretty(&env)
        .map_err(|e| format!("Failed to serialize autosave: {e}"))?;
    let path = autosave_dir.join(RECOVERY_FILE);
    // Keep up to MAX_RECOVERY_BACKUPS rolling snapshots (`recovery.bak.1`..`recovery.bak.5`).
    if path.is_file() {
        for idx in (1..MAX_RECOVERY_BACKUPS).rev() {
            let src = autosave_dir.join(format!("recovery.bak.{idx}"));
            let dst = autosave_dir.join(format!("recovery.bak.{}", idx + 1));
            if src.is_file() {
                let _ = fs::rename(&src, &dst);
            }
        }
        let _ = fs::copy(&path, autosave_dir.join("recovery.bak.1"));
    }
    write_file_atomic(&path, json.as_bytes())?;
    Ok(path)
}

/// Return the path to an existing `recovery.json` inside `dir`, if present.
pub fn find_recovery_file(dir: &Path) -> Option<PathBuf> {
    let p = dir.join(RECOVERY_FILE);
    p.is_file().then_some(p)
}

/// Load a recovery envelope (supports both v1 envelopes with folder context and bare legacy `Project` JSON).
pub fn load_recovery_envelope(path: &Path) -> Result<RecoveryEnvelope, String> {
    let raw = fs::read_to_string(path).map_err(|e| format!("Failed to read recovery file: {e}"))?;
    if let Ok(env) = serde_json::from_str::<RecoveryEnvelope>(&raw) {
        env.project.validate()?;
        validate_asset_paths(&env.project)?;
        return Ok(env);
    }
    let project = Project::from_json(&raw)?;
    validate_asset_paths(&project)?;
    Ok(RecoveryEnvelope {
        recovery_version: 0,
        project_folder: None,
        alo_file: None,
        project,
    })
}

/// Load and validate a previously autosaved `recovery.json` snapshot.
#[cfg(test)]
pub fn load_recovery(path: &Path) -> Result<Project, String> {
    load_recovery_envelope(path).map(|e| e.project)
}

/// Remove a `recovery.json` file (after recovering, discarding, or saving explicitly).
pub fn clear_recovery(path: &Path) {
    if path.exists() {
        let _ = fs::remove_file(path);
    }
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

/// Load an `.alo` file, automatically supporting both v2 self-contained ZIP archives
/// and legacy v1 plain-JSON `.alo` files.
pub fn load_alo_file(path: &Path) -> Result<LoadedProject, String> {
    let mut f = File::open(path)
        .map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
    let mut head = [0u8; 4];
    let n = f
        .read(&mut head)
        .map_err(|e| format!("Failed to inspect {}: {e}", path.display()))?;
    if n >= 4 && &head == ZIP_MAGIC {
        return load_alo_zip_v2(path);
    }
    let raw = fs::read(path)
        .map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
    let project = decode_alo_v1_bytes(&raw)?;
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

/// Open a self-contained `.alo` v2 archive, legacy v1 `.alo`, legacy `project.json`, or folder.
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
        load_alo_file(path)
    }
}

/// Copy an external audio or SoundFont file into `<working_dir>/assets/` with a unique filename,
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
    fn alo_v2_self_contained_embeds_assets_and_neural_cache_with_zero_stray_files() {
        let src_dir = tempfile::tempdir().unwrap();
        let out_dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(src_dir.path().join("assets")).unwrap();
        fs::create_dir_all(src_dir.path().join("neural_cache")).unwrap();
        fs::write(src_dir.path().join("assets/vocal.wav"), b"FAKE_WAV_BYTES_123").unwrap();
        fs::write(src_dir.path().join("neural_cache/tuned_vox.flac"), b"FAKE_FLAC_CACHE").unwrap();

        let mut proj = Project::new_starter();
        proj.name = "Portable Song".into();
        proj.master.effects.push(daw_core::Device {
            id: daw_core::DeviceId(999),
            bypassed: false,
            kind: daw_core::DeviceKind::BuiltinEffect(daw_core::EffectParams::Reverb {
                room_size: 0.82,
                damping: 0.46,
                mix: 0.28,
            }),
        });
        proj.assets.push(Asset {
            id: AssetId(77),
            location: AssetLocation::Project {
                path: "assets/vocal.wav".into(),
            },
            kind: AssetKind::Audio {
                sample_rate: 48_000,
                frames: 4,
            },
        });

        let saved_path = save_alo_file(&out_dir.path().join("Portable"), &proj, Some(src_dir.path())).unwrap();
        assert_eq!(saved_path.extension().and_then(|e| e.to_str()), Some("alo"));
        // Verify ZERO stray sidecar folders or files exist next to the `.alo`.
        let entries: Vec<_> = fs::read_dir(out_dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(entries.len(), 1);

        // Delete the original source folder completely — `.alo` must still load everything!
        let loaded = load_project_any(&saved_path).unwrap();
        assert_eq!(loaded.project.name, "Portable Song");
        assert!(loaded.missing_assets.is_empty());
        assert_eq!(
            fs::read(loaded.folder.join("assets/vocal.wav")).unwrap(),
            b"FAKE_WAV_BYTES_123"
        );
        assert_eq!(
            fs::read(loaded.folder.join("neural_cache/tuned_vox.flac")).unwrap(),
            b"FAKE_FLAC_CACHE"
        );
        let _ = fs::remove_dir_all(&loaded.folder);
    }

    #[test]
    fn alo_v1_backwards_compat_and_strict_validation() {
        let tmp = tempfile::tempdir().unwrap();
        let mut proj = Project::new_starter();
        proj.name = "Plastic Pier Test".into();
        proj.master.effects.push(daw_core::Device {
            id: daw_core::DeviceId(999),
            bypassed: false,
            kind: daw_core::DeviceKind::BuiltinEffect(daw_core::EffectParams::Reverb {
                room_size: 0.82,
                damping: 0.46,
                mix: 0.28,
            }),
        });
        let v1_bytes = encode_alo_v1_bytes(&proj).unwrap();
        let v1_path = tmp.path().join("legacy_v1.alo");
        fs::write(&v1_path, &v1_bytes).unwrap();
        let loaded = load_alo_file(&v1_path).unwrap();
        assert_eq!(loaded.project.name, "Plastic Pier Test");

        // Random renamed JSON must be rejected
        let fake = tmp.path().join("fake.alo");
        fs::write(&fake, r#"{"hello":"world"}"#).unwrap();
        assert!(load_alo_file(&fake).unwrap_err().contains("missing format header"));

        // Tampered v1 payload fails checksum check
        let mut raw_text = String::from_utf8(v1_bytes).unwrap();
        raw_text = raw_text.replace("Plastic Pier Test", "Hacked Name!!!!!!");
        let bad = tmp.path().join("tampered.alo");
        fs::write(&bad, raw_text).unwrap();
        assert!(load_alo_file(&bad).unwrap_err().contains("checksum mismatch"));

        // Path traversal inside asset location is rejected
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
        assert!(save_alo_file(&tmp.path().join("bad.alo"), &bad_proj, None).unwrap_err().contains("traversal"));
    }

    #[test]
    fn recovery_file_found_loaded_and_discarded() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(find_recovery_file(tmp.path()).is_none());

        let mut proj = Project::new_starter();
        proj.name = "Unsaved Work".into();
        let rec = autosave_recovery(tmp.path(), &proj).unwrap();
        assert_eq!(find_recovery_file(tmp.path()).as_deref(), Some(rec.as_path()));

        let loaded = load_recovery(&rec).unwrap();
        assert_eq!(loaded.name, "Unsaved Work");

        clear_recovery(&rec);
        assert!(find_recovery_file(tmp.path()).is_none());
    }

    #[test]
    fn rolling_autosave_keeps_last_five_backups() {
        let tmp = tempfile::tempdir().unwrap();
        let mut proj = Project::new_starter();
        for i in 1..=7u32 {
            proj.name = format!("Draft {i}");
            autosave_recovery(tmp.path(), &proj).unwrap();
        }
        let cur = load_recovery(&tmp.path().join(RECOVERY_FILE)).unwrap();
        assert_eq!(cur.name, "Draft 7");
        assert_eq!(load_recovery(&tmp.path().join("recovery.bak.1")).unwrap().name, "Draft 6");
        assert_eq!(load_recovery(&tmp.path().join("recovery.bak.5")).unwrap().name, "Draft 2");
        assert!(!tmp.path().join("recovery.bak.6").exists());
    }

    #[test]
    fn recovery_envelope_restores_folder_and_alo_path() {
        let tmp = tempfile::tempdir().unwrap();
        let asset_dir = tmp.path().join("session");
        let alo_file = tmp.path().join("song.alo");
        let mut proj = Project::new_starter();
        proj.name = "Recovered Song".into();
        let rec = autosave_recovery_with_context(
            tmp.path(),
            &proj,
            Some(&asset_dir),
            Some(&alo_file),
        )
        .unwrap();
        let env = load_recovery_envelope(&rec).unwrap();
        assert_eq!(env.project.name, "Recovered Song");
        assert_eq!(env.project_folder.as_deref(), Some(asset_dir.as_path()));
        assert_eq!(env.alo_file.as_deref(), Some(alo_file.as_path()));
        // Legacy bare JSON recovery still loads cleanly
        fs::write(&rec, proj.to_json().unwrap()).unwrap();
        let legacy = load_recovery_envelope(&rec).unwrap();
        assert_eq!(legacy.project.name, "Recovered Song");
        assert!(legacy.project_folder.is_none());
    }
}
