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
    /// a persistent session directory under `sessions_root()`; for legacy folders, the project folder itself).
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

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
const MAX_MANIFEST_BYTES: u64 = 1 * 1024 * 1024;
// Safety limits shared by load AND save: `save_alo_file` refuses anything `load_alo_zip_v2` would reject,
// so a successful save can always be reopened.
const MAX_PROJECT_BYTES: u64 = 256 * 1024 * 1024;
const MAX_ASSET_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_TOTAL_EXTRACT_BYTES: u64 = 16 * 1024 * 1024 * 1024;
const MAX_ZIP_BOMB_RATIO: u64 = 100;
const ZIP_BOMB_MIN_BYTES: u64 = 1 * 1024 * 1024;

/// Incremental FNV-1a update used when streaming archive entries to disk.
fn fnv64_update(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

/// Deterministic 64-bit FNV-1a checksum formatted as 16 lowercase hex characters.
fn fnv64_hex(bytes: &[u8]) -> String {
    format!("{:016x}", fnv64_update(FNV_OFFSET, bytes))
}

fn read_zip_entry_limited<R: std::io::Read>(
    entry: &mut zip::read::ZipFile<'_, R>,
    max_bytes: u64,
    label: &str,
) -> Result<Vec<u8>, String> {
    if entry.size() > max_bytes {
        return Err(format!(
            ".alo entry '{label}' exceeds maximum allowed size ({} > {max_bytes} bytes)",
            entry.size()
        ));
    }
    let mut buf = Vec::new();
    entry
        .take(max_bytes + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("Failed to read '{label}': {e}"))?;
    if buf.len() as u64 > max_bytes {
        return Err(format!(
            ".alo entry '{label}' exceeds maximum allowed size ({max_bytes} bytes)"
        ));
    }
    Ok(buf)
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

/// Reject absolute paths or `..` traversal components inside project AND bundled asset paths.
fn validate_asset_paths(project: &Project) -> Result<(), String> {
    for asset in &project.assets {
        match &asset.location {
            AssetLocation::Project { path } => {
                if !is_safe_rel_path(path) {
                    return Err(format!("Unsafe asset path traversal rejected: '{path}'"));
                }
            }
            AssetLocation::Bundled { key } => {
                if !daw_core::is_safe_bundled_key(key) {
                    return Err(format!("Unsafe bundled asset key rejected: '{key}'"));
                }
            }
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

static SESSION_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Persistent home for session folders, next to the autosave folder. Not `/tmp`, so unsaved
/// recordings and imports referenced by `recovery.json` survive a reboot.
pub fn sessions_root() -> PathBuf {
    default_autosave_dir().with_file_name("anti-logic-sessions")
}

/// Default retention window for unreferenced persistent session directories (14 days).
pub const DEFAULT_SESSION_RETENTION: std::time::Duration = std::time::Duration::from_secs(14 * 86_400);

/// Collect all `project_folder` paths referenced by `recovery.json` and `recovery.bak.1..5`.
fn referenced_recovery_folders(autosave_dir: &Path) -> std::collections::BTreeSet<PathBuf> {
    let mut keep = std::collections::BTreeSet::new();
    let mut candidates = recovery_files(autosave_dir);
    for idx in 1..=MAX_RECOVERY_BACKUPS {
        candidates.push(autosave_dir.join(format!("recovery.bak.{idx}")));
    }
    for path in candidates {
        if let Ok(env) = load_recovery_envelope(&path)
            && let Some(folder) = env.project_folder
        {
            keep.insert(folder);
        }
    }
    keep
}

/// Remove unreferenced `anti-logic-session-*` directories older than `max_age` from `sessions_dir`.
/// Never removes `active_folder`, any folder referenced by `recovery.json` or `recovery.bak.1..5`,
/// or unrelated subdirectories. Returns the number of pruned directories.
pub fn prune_stale_session_dirs(
    sessions_dir: &Path,
    autosave_dir: &Path,
    active_folder: Option<&Path>,
    max_age: std::time::Duration,
) -> usize {
    let Ok(entries) = fs::read_dir(sessions_dir) else {
        return 0;
    };
    let keep = referenced_recovery_folders(autosave_dir);
    let now = std::time::SystemTime::now();
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let is_named = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("anti-logic-session-"));
        if !is_named {
            continue;
        }
        if active_folder.is_some_and(|a| a == path.as_path()) || keep.contains(&path) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let Ok(modified) = meta.modified() else {
            continue;
        };
        let Ok(age) = now.duration_since(modified) else {
            continue;
        };
        if age > max_age && fs::remove_dir_all(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Prune stale unreferenced session directories from the default persistent sessions root.
pub fn prune_default_stale_sessions(active_folder: Option<&Path>) -> usize {
    prune_stale_session_dirs(
        &sessions_root(),
        &default_autosave_dir(),
        active_folder,
        DEFAULT_SESSION_RETENTION,
    )
}

/// Return true if `path` is an internal Anti-Logic session directory (persistent under
/// `sessions_root()`, or a legacy/test `anti-logic-session-*` directory under `temp_dir()`).
pub fn is_session_dir(path: &Path) -> bool {
    let parent = path.parent();
    let is_named_session = path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with("anti-logic-session-"));
    if !is_named_session {
        return false;
    }
    parent == Some(sessions_root().as_path()) || parent == Some(std::env::temp_dir().as_path())
}

/// Create a unique runtime working directory inside `root` for unpacked `.alo` assets / neural cache.
fn create_session_dir_in(root: &Path, tag: &str) -> Result<PathBuf, String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    // Timestamp + monotonic sequence stop reused PIDs and same-tick calls from colliding.
    let seq = SESSION_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let id = format!(
        "anti-logic-session-{}-{}-{nanos}-{seq}",
        std::process::id(),
        fnv64_hex(tag.as_bytes())
    );
    let dir = root.join(id);
    fs::create_dir_all(dir.join(ASSETS_DIR))
        .map_err(|e| format!("Failed to create session dir: {e}"))?;
    Ok(dir)
}

/// Create a private runtime working directory for unpacked `.alo` assets / neural cache.
pub fn create_session_dir(tag: &str) -> Result<PathBuf, String> {
    // Tests must not write into the developer's real data directory.
    let root = if cfg!(test) {
        std::env::temp_dir()
    } else {
        sessions_root()
    };
    create_session_dir_in(&root, tag)
}

/// Parent directory of `path`, treating a bare filename (`Some("")`) as the current directory.
fn parent_or_cwd(path: &Path) -> &Path {
    match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    }
}

/// Write a file atomically: write temp file, fsync, then rename over target.
pub fn write_file_atomic(target: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = parent_or_cwd(target);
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
        // Store uncompressed PCM WAV/AIFF directly as well so valid silent takes never
        // deflate >100:1 and trip the archive zip-bomb ratio check on reload.
        "wav" | "aif" | "aiff" | "flac" | "mp3" | "m4a" | "aac" | "ogg" | "opus" | "zip" => {
            CompressionMethod::Stored
        }
        _ => CompressionMethod::Deflated,
    };
    SimpleFileOptions::default().compression_method(method)
}

/// Save a project atomically as a **single self-contained `.alo` v2 ZIP archive** holding
/// `manifest.json`, `project.json`, and all audio the project refers to, in `assets/` and `neural_cache/`.
/// Results that were undone stay in the working folder (for Redo) but are not saved.
/// Never creates stray folders or sidecar files next to the `.alo`.
pub fn save_alo_file(
    target_path: &Path,
    project: &Project,
    source_folder: Option<&Path>,
) -> Result<PathBuf, String> {
    project.validate()?;
    validate_asset_paths(project)?;
    let dest = ensure_alo_extension(target_path);
    let parent = parent_or_cwd(&dest);
    fs::create_dir_all(parent)
        .map_err(|e| format!("Failed to create destination folder: {e}"))?;

    // Compact JSON: pretty-printing puts every plugin-state byte on its own line (~6x larger).
    let project_bytes =
        serde_json::to_vec(project).map_err(|e| format!("Failed to serialize project JSON: {e}"))?;
    if project_bytes.len() as u64 > MAX_PROJECT_BYTES {
        return Err(format!(
            "Project data is too large to reopen safely ({} MB) — not saved. Remove a plugin with very large state and retry.",
            project_bytes.len() / (1024 * 1024)
        ));
    }
    let project_sum = fnv64_hex(&strip_json_ws(&project_bytes));

    // Gather referenced project-local assets from source_folder.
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
    }

    let mut total_bytes = 0u64;
    for (rel, full) in &to_embed {
        let size = fs::metadata(full).map(|m| m.len()).unwrap_or(0);
        total_bytes += size;
        if size > MAX_ASSET_BYTES || total_bytes > MAX_TOTAL_EXTRACT_BYTES {
            return Err(format!(
                "Audio is too large to reopen safely ('{rel}', {} MB) — not saved. Your recording is still at {}",
                size / (1024 * 1024),
                full.display()
            ));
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

/// Open a self-contained `.alo` v2 ZIP archive into a persistent session directory.
fn load_alo_zip_v2(path: &Path) -> Result<LoadedProject, String> {
    let file = File::open(path)
        .map_err(|e| format!("Failed to open {}: {e}", path.display()))?;
    let mut archive = ZipArchive::new(file)
        .map_err(|_| "Not a valid Anti-Logic (.alo) archive (corrupt ZIP structure)".to_string())?;

    let manifest_raw = {
        let mut entry = archive
            .by_name(MANIFEST_FILE)
            .map_err(|_| "Invalid .alo archive (missing manifest.json)".to_string())?;
        read_zip_entry_limited(&mut entry, MAX_MANIFEST_BYTES, MANIFEST_FILE)?
    };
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

    let project_raw = {
        let mut entry = archive
            .by_name(PROJECT_FILE)
            .map_err(|_| format!("Invalid .alo archive (missing {PROJECT_FILE})"))?;
        read_zip_entry_limited(&mut entry, MAX_PROJECT_BYTES, PROJECT_FILE)?
    };
    let actual_sum = fnv64_hex(&strip_json_ws(&project_raw));
    if !actual_sum.eq_ignore_ascii_case(&manifest.project_checksum_fnv64) {
        return Err("Project checksum mismatch — this .alo file may be corrupted or modified externally".to_string());
    }
    let mut project: Project = serde_json::from_slice(&project_raw)
        .map_err(|e| format!("Invalid project structure inside .alo archive: {e}"))?;
    validate_asset_paths(&project)?;
    project.validate()?;

    let entry_names: Vec<String> = archive.file_names().flatten().filter(|n| !n.ends_with('/')).map(|n| n.to_string()).collect();
    let places = extraction_paths(entry_names.iter().map(String::as_str));
    let session_dir = create_session_dir(&path.display().to_string())?;
    let extract_res = (|| -> Result<(), String> {
        let mut total_extracted: u64 = 0;
        let mut io_buf = vec![0u8; 64 * 1024];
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
            let declared_size = entry.size();
            let comp_size = entry.compressed_size();
            if declared_size > MAX_ASSET_BYTES {
                return Err(format!(
                    "Embedded asset '{name}' exceeds maximum size ({declared_size} > {MAX_ASSET_BYTES} bytes)"
                ));
            }
            // `.wav` is judged by its header below: silent takes really do compress ~1000:1, and older
            // versions stored them deflated.
            if declared_size > ZIP_BOMB_MIN_BYTES
                && !name.to_ascii_lowercase().ends_with(".wav")
                && (comp_size == 0 || declared_size / comp_size > MAX_ZIP_BOMB_RATIO)
            {
                return Err(format!(
                    "Embedded asset '{name}' rejected: suspicious compression ratio ({declared_size} bytes from {comp_size} compressed)"
                ));
            }
            let out_path = session_dir.join(places.get(&name).unwrap_or(&name));
            if let Some(p) = out_path.parent() {
                fs::create_dir_all(p)
                    .map_err(|e| format!("Failed to create extracted dir: {e}"))?;
            }
            let mut out_file = std::io::BufWriter::new(
                File::create(&out_path)
                    .map_err(|e| format!("Failed to write extracted asset '{name}': {e}"))?,
            );
            let mut entry_written: u64 = 0;
            let mut hash = FNV_OFFSET;
            let mut is_wav = false;
            loop {
                let n = entry
                    .read(&mut io_buf)
                    .map_err(|e| format!("Failed to extract '{name}': {e}"))?;
                if n == 0 {
                    break;
                }
                if entry_written == 0 {
                    is_wav = n >= 12 && &io_buf[..4] == b"RIFF" && &io_buf[8..12] == b"WAVE";
                }
                entry_written += n as u64;
                total_extracted += n as u64;
                if entry_written > MAX_ASSET_BYTES || total_extracted > MAX_TOTAL_EXTRACT_BYTES {
                    return Err(format!(
                        "Embedded asset '{name}' rejected: extracted data exceeds archive safety limit"
                    ));
                }
                if entry_written > ZIP_BOMB_MIN_BYTES
                    && !is_wav
                    && (comp_size == 0 || entry_written / comp_size > MAX_ZIP_BOMB_RATIO)
                {
                    return Err(format!(
                        "Embedded asset '{name}' rejected: suspicious compression ratio"
                    ));
                }
                hash = fnv64_update(hash, &io_buf[..n]);
                out_file
                    .write_all(&io_buf[..n])
                    .map_err(|e| format!("Failed to write extracted asset '{name}': {e}"))?;
            }
            out_file
                .flush()
                .map_err(|e| format!("Failed to flush extracted asset '{name}': {e}"))?;
            if let Some(expected) = manifest.embedded_assets.get(&name) {
                let got = format!("{hash:016x}");
                if !got.eq_ignore_ascii_case(expected) {
                    return Err(format!("Embedded asset '{name}' checksum mismatch — .alo archive may be corrupted"));
                }
            }
        }
        Ok(())
    })();
    if let Err(e) = extract_res {
        let _ = fs::remove_dir_all(&session_dir);
        return Err(e);
    }
    for asset in &mut project.assets {
        if let AssetLocation::Project { path } = &mut asset.location
            && let Some(place) = places.get(path)
        {
            path.clone_from(place);
        }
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
    clear_recovery(&folder.join(RECOVERY_FILE));
    clear_recovery(&own_recovery_file(folder));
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
    let path = own_recovery_file(autosave_dir);
    hold_recovery_lock(&path);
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

/// Recovery file of this running app. Every open window has its own.
pub fn own_recovery_file(dir: &Path) -> PathBuf {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let name = NAME.get_or_init(|| {
        let started = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        format!("recovery-{}-{started}.json", std::process::id())
    });
    dir.join(name)
}

/// Shows other windows that the app which writes `recovery` is still running. The system lets go of
/// the lock when the app ends, however that happens.
fn hold_recovery_lock(recovery: &Path) {
    static HELD: std::sync::Mutex<Vec<(PathBuf, File)>> = std::sync::Mutex::new(Vec::new());
    let path = recovery.with_extension("lock");
    let mut held = HELD.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if !held.iter().any(|(p, _)| *p == path)
        && let Ok(f) = File::create(&path)
        && f.try_lock().is_ok()
    {
        held.push((path, f));
    }
}

fn recovery_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let is_one = |n: &str| n == RECOVERY_FILE || (n.starts_with("recovery-") && n.ends_with(".json"));
    entries.flatten().filter(|e| e.file_name().to_str().is_some_and(is_one)).map(|e| e.path()).collect()
}

/// The newest song that was left behind by an app that is not running any more.
pub fn find_recovery_file(dir: &Path) -> Option<PathBuf> {
    let abandoned = |p: &PathBuf| match File::open(p.with_extension("lock")) {
        Ok(f) => f.try_lock().is_ok(),
        Err(_) => true, // written by version 3.0 or older
    };
    let age = |p: &PathBuf| fs::metadata(p).and_then(|m| m.modified()).ok();
    recovery_files(dir).into_iter().filter(abandoned).max_by_key(age)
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
    // Locks are left behind by apps that ended. One that is in use stays.
    let lock = path.with_extension("lock");
    if File::open(&lock).is_ok_and(|f| f.try_lock().is_ok()) {
        let _ = fs::remove_file(lock);
    }
}

fn autosave_dir_from(
    xdg_data_home: Option<&str>,
    home: Option<&str>,
    local_appdata: Option<&str>,
    appdata: Option<&str>,
    is_windows: bool,
    temp_dir: &Path,
) -> PathBuf {
    if is_windows {
        if let Some(dir) = local_appdata
            .filter(|s| !s.is_empty())
            .or_else(|| appdata.filter(|s| !s.is_empty()))
        {
            return PathBuf::from(dir).join("anti-logic").join("autosave");
        }
    } else {
        // Per XDG spec, ignore empty or relative XDG_DATA_HOME values.
        if let Some(xdg) = xdg_data_home.filter(|s| !s.is_empty() && Path::new(s).is_absolute()) {
            return PathBuf::from(xdg).join("anti-logic").join("autosave");
        }
        if let Some(h) = home.filter(|s| !s.is_empty()) {
            return PathBuf::from(h).join(".local/share/anti-logic/autosave");
        }
    }
    temp_dir.join("anti-logic-autosave")
}

pub fn default_autosave_dir() -> PathBuf {
    let xdg = std::env::var("XDG_DATA_HOME").ok();
    let home = std::env::var("HOME").ok();
    let local_appdata = std::env::var("LOCALAPPDATA").ok();
    let appdata = std::env::var("APPDATA").ok();
    autosave_dir_from(
        xdg.as_deref(),
        home.as_deref(),
        local_appdata.as_deref(),
        appdata.as_deref(),
        cfg!(windows),
        &std::env::temp_dir(),
    )
}

/// Canonical writable app data directory (`anti-logic/kits`) with legacy `takt/kits` read fallback.
pub fn user_kits_root() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var("LOCALAPPDATA")
            .ok()
            .or_else(|| std::env::var("APPDATA").ok())
            .filter(|s| !s.is_empty())
            .map(|d| PathBuf::from(d).join("anti-logic").join("kits"))
    }
    #[cfg(not(windows))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
            && !xdg.is_empty()
            && Path::new(&xdg).is_absolute()
        {
            return Some(PathBuf::from(xdg).join("anti-logic").join("kits"));
        }
        std::env::var("HOME")
            .ok()
            .filter(|h| !h.is_empty())
            .map(|h| PathBuf::from(h).join(".local/share/anti-logic/kits"))
    }
}

pub fn bundled_data_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(base) = std::env::var("LOCALAPPDATA")
            .ok()
            .or_else(|| std::env::var("APPDATA").ok())
            .filter(|s| !s.is_empty())
        {
            return PathBuf::from(base).join("anti-logic").join("bundled");
        }
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("bundled")))
            .unwrap_or_else(|| PathBuf::from("bundled"))
    }
    #[cfg(not(windows))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
            && !xdg.is_empty()
            && Path::new(&xdg).is_absolute()
        {
            let primary = PathBuf::from(&xdg).join("anti-logic").join("bundled");
            if primary.exists() {
                return primary;
            }
            let legacy = PathBuf::from(xdg).join("takt").join("bundled");
            if legacy.exists() {
                return legacy;
            }
            return primary;
        }
        if let Ok(home) = std::env::var("HOME")
            && !home.is_empty()
        {
            let primary = PathBuf::from(&home).join(".local/share/anti-logic/bundled");
            if primary.exists() {
                return primary;
            }
            let legacy = PathBuf::from(&home).join(".local/share/takt/bundled");
            if legacy.exists() {
                return legacy;
            }
            return primary;
        }
        PathBuf::from("/usr/share/anti-logic/bundled")
    }
}

/// Parse `project.json` directly from an in-memory `.alo` v2 archive (used for the built-in demo).
pub fn load_alo_project_from_bytes(bytes: &[u8]) -> Result<Project, String> {
    let cursor = std::io::Cursor::new(bytes);
    let mut zip = zip::ZipArchive::new(cursor).map_err(|e| format!("Invalid demo .alo archive: {e}"))?;
    let proj_raw = {
        let mut entry = zip
            .by_name("project.json")
            .map_err(|e| format!("Missing project.json in demo archive: {e}"))?;
        read_zip_entry_limited(&mut entry, MAX_PROJECT_BYTES, "project.json")?
    };
    let project: Project =
        serde_json::from_slice(&proj_raw).map_err(|e| format!("Corrupt demo project.json: {e}"))?;
    validate_asset_paths(&project)?;
    project.validate()?;
    Ok(project)
}

/// Resolve a bundled asset key (e.g. `generaluser-gs`, `drums/acoustic/00_kick.wav`, `kit:lofi/...`)
/// to an existing path on disk if present. Rejects any path-traversal component.
pub fn resolve_bundled_key(key: &str) -> Option<PathBuf> {
    if !daw_core::is_safe_bundled_key(key) {
        return None;
    }
    if let Some(rest) = key.strip_prefix("kit:") {
        if let Some(kits_root) = user_kits_root() {
            let candidate = kits_root.join(rest);
            if candidate.exists() {
                return Some(candidate);
            }
        }
        if let Some(legacy_root) = bundled_data_dir().parent().map(|p| p.join("kits")) {
            let candidate = legacy_root.join(rest);
            if candidate.exists() {
                return Some(candidate);
            }
        }
        return crate::kit_library::find_sample(key);
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    if key == "generaluser-gs" {
        let mut candidates = Vec::new();
        if let Some(dir) = &exe_dir {
            candidates.push(dir.join("assets").join("bundled").join("GeneralUser-GS.sf2"));
            candidates.push(dir.join("bundled").join("GeneralUser-GS.sf2"));
        }
        candidates.push(bundled_data_dir().join("GeneralUser-GS.sf2"));
        candidates.push(PathBuf::from("assets/bundled/GeneralUser-GS.sf2"));
        candidates.push(PathBuf::from("/usr/share/soundfonts/GeneralUser-GS.sf2"));
        if let Ok(home) = std::env::var("HOME") {
            candidates.push(PathBuf::from(&home).join(".local/share/takt/bundled/GeneralUser-GS.sf2"));
        }
        return candidates.into_iter().find(|p| p.exists());
    }
    let mut candidates = Vec::new();
    if let Some(dir) = &exe_dir {
        candidates.push(dir.join("assets").join(key));
        candidates.push(dir.join("bundled").join(key));
    }
    candidates.push(PathBuf::from("assets").join(key));
    candidates.push(bundled_data_dir().join(key));
    candidates.push(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets")
            .join(key),
    );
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

fn copy_v1_assets_into_session(parent: &Path, alo: &Path, project: &Project) -> Result<PathBuf, String> {
    let session = create_session_dir(&alo.display().to_string())?;
    for asset in &project.assets {
        let AssetLocation::Project { path: rel } = &asset.location else {
            continue;
        };
        let (src, dst) = (parent.join(rel), session.join(rel));
        if !src.is_file() {
            continue;
        }
        let copied = dst
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| fs::copy(&src, &dst).map(|_| ()));
        if let Err(e) = copied {
            let _ = fs::remove_dir_all(&session);
            return Err(format!("Failed to copy '{rel}': {e}"));
        }
    }
    Ok(session)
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
    // Work in a private session dir like v2 does, so recordings and stems never land next to the
    // user's file and a later save cannot sweep up unrelated folders. Falls back to the old behaviour.
    let parent = parent_or_cwd(path);
    let folder = copy_v1_assets_into_session(parent, path, &project).unwrap_or_else(|_| parent.to_path_buf());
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
    let mut loaded = load_project_any_raw(path)?;
    // Every save captures plugin state first, so a stored state supersedes older per-knob values
    // (replaying those would overwrite presets and edits made in the plugin's own window).
    for dev in loaded.project.devices_mut() {
        if let daw_core::DeviceKind::Clap { state, param_values, .. } = &mut dev.kind
            && !state.is_empty()
        {
            param_values.clear();
        }
    }
    Ok(loaded)
}

fn load_project_any_raw(path: &Path) -> Result<LoadedProject, String> {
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

/// A name that every system accepts as a file name.
fn safe_file_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c })
        .collect();
    let clean = clean.trim_end_matches(['.', ' ']);
    let stem = clean.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let device = ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit()));
    if clean.is_empty() || device { format!("_{clean}") } else { clean.to_string() }
}

/// Where the files of an archive go: under their own path, unless a system would not accept it or
/// take two of them for the same file.
fn extraction_paths<'a>(names: impl Iterator<Item = &'a str>) -> BTreeMap<String, String> {
    let mut used = std::collections::BTreeSet::new();
    let mut paths = BTreeMap::new();
    for name in names {
        let safe: Vec<String> = name.split('/').map(safe_file_name).collect();
        let safe = safe.join("/");
        let mut path = safe.clone();
        let mut n = 2;
        while !used.insert(path.to_lowercase()) {
            let (dir, file) = safe.rsplit_once('/').unwrap_or(("", &safe));
            path = if dir.is_empty() { format!("{n}_{file}") } else { format!("{dir}/{n}_{file}") };
            n += 1;
        }
        paths.insert(name.to_string(), path);
    }
    paths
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

    let (file_name, stem) = (safe_file_name(file_name), safe_file_name(stem));
    let taken: Vec<String> = fs::read_dir(&assets_dir)
        .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().to_lowercase()).collect())
        .unwrap_or_default();
    let mut dest_name = file_name;
    let mut counter = 1u32;
    while taken.contains(&dest_name.to_lowercase()) {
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
        fs::write(src_dir.path().join("neural_cache/undone.wav"), b"NOT_IN_THE_PROJECT").unwrap();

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

        proj.assets.push(Asset {
            id: AssetId(78),
            location: AssetLocation::Project { path: "neural_cache/tuned_vox.flac".into() },
            kind: AssetKind::Audio { sample_rate: 48_000, frames: 4 },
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
        assert!(!loaded.folder.join("neural_cache/undone.wav").exists());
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
    fn session_dirs_are_unique_and_kept_beside_autosave() {
        assert_eq!(sessions_root().parent(), default_autosave_dir().parent());
        assert_ne!(sessions_root(), default_autosave_dir());
        let a = create_session_dir("unsaved").unwrap();
        let b = create_session_dir("unsaved").unwrap();
        assert_ne!(a, b, "a new session must never reuse an older folder");
        assert!(is_session_dir(&a));
        assert!(is_session_dir(&b));
        assert!(is_session_dir(&sessions_root().join("anti-logic-session-123-abc-1-0")));
        assert!(!is_session_dir(&sessions_root().join("unrelated-dir")));
        assert!(!is_session_dir(Path::new("/tmp/my-legacy-song")));
        let _ = fs::remove_dir_all(a);
        let _ = fs::remove_dir_all(b);
    }

    #[test]
    fn autosave_and_sessions_root_paths_handle_all_env_branches() {
        let tmp = Path::new("/fallback-tmp");
        // Valid absolute XDG_DATA_HOME takes precedence on Unix.
        let xdg = autosave_dir_from(Some("/xdg/data"), Some("/home/u"), None, None, false, tmp);
        assert_eq!(xdg, PathBuf::from("/xdg/data/anti-logic/autosave"));
        assert_eq!(
            xdg.with_file_name("anti-logic-sessions"),
            PathBuf::from("/xdg/data/anti-logic/anti-logic-sessions")
        );
        // Empty or relative XDG_DATA_HOME falls back to HOME.
        let empty_xdg = autosave_dir_from(Some(""), Some("/home/u"), None, None, false, tmp);
        assert_eq!(empty_xdg, PathBuf::from("/home/u/.local/share/anti-logic/autosave"));
        let rel_xdg = autosave_dir_from(Some("rel/data"), Some("/home/u"), None, None, false, tmp);
        assert_eq!(rel_xdg, PathBuf::from("/home/u/.local/share/anti-logic/autosave"));
        // Missing both XDG_DATA_HOME and HOME uses temp_dir without creating /tmp/sessions.
        let fb = autosave_dir_from(Some(""), Some(""), None, None, false, tmp);
        assert_eq!(fb, PathBuf::from("/fallback-tmp/anti-logic-autosave"));
        assert_eq!(
            fb.with_file_name("anti-logic-sessions"),
            PathBuf::from("/fallback-tmp/anti-logic-sessions")
        );
        // Windows prefers LOCALAPPDATA, falls back to APPDATA (skipping empty LOCALAPPDATA).
        let win_local = autosave_dir_from(None, None, Some("C:/Local"), Some("C:/Roaming"), true, tmp);
        assert_eq!(win_local, PathBuf::from("C:/Local").join("anti-logic").join("autosave"));
        let win_roam = autosave_dir_from(None, None, Some(""), Some("C:/Roaming"), true, tmp);
        assert_eq!(win_roam, PathBuf::from("C:/Roaming").join("anti-logic").join("autosave"));
        let win_fb = autosave_dir_from(None, None, Some(""), None, true, tmp);
        assert_eq!(win_fb, PathBuf::from("/fallback-tmp/anti-logic-autosave"));
    }

    #[test]
    fn recovery_roundtrips_persistent_session_assets_and_neural_cache_into_alo_v2() {
        let tmp = tempfile::tempdir().unwrap();
        let fake_data = tmp.path().join("xdg-data/anti-logic");
        let fake_sessions_root = fake_data.join("anti-logic-sessions");
        let fake_autosave = fake_data.join("autosave");

        let session_dir = create_session_dir_in(&fake_sessions_root, "unsaved").unwrap();
        assert!(session_dir.starts_with(&fake_sessions_root));
        assert!(session_dir.join(ASSETS_DIR).is_dir());

        // Write a mic take WAV and a neural_cache stem WAV inside the persistent session dir.
        let n = 4_800usize;
        let samples: Vec<f32> = (0..n)
            .map(|i| (std::f32::consts::TAU * 440.0 * i as f32 / 48_000.0).sin() * 0.25)
            .collect();
        let mic_wav = session_dir.join("assets/mic-take-1.wav");
        crate::audio_files::write_stereo_wav_f32(&mic_wav, &samples, &samples, 48_000).unwrap();
        let stem_dir = session_dir.join("neural_cache/stems_test");
        fs::create_dir_all(&stem_dir).unwrap();
        let stem_wav = stem_dir.join("vocals.wav");
        crate::audio_files::write_stereo_wav_f32(&stem_wav, &samples, &samples, 48_000).unwrap();

        let mut proj = Project::new_starter();
        proj.name = "Reboot Safe".into();
        let mut ids = proj.next_id_gen();
        for rel in ["assets/mic-take-1.wav", "neural_cache/stems_test/vocals.wav"] {
            proj.assets.push(Asset {
                id: ids.asset(),
                location: AssetLocation::Project { path: rel.into() },
                kind: AssetKind::Audio {
                    sample_rate: 48_000,
                    frames: n as u64,
                },
            });
        }

        // Autosave recovery envelope referencing the persistent session folder.
        let rec = autosave_recovery_with_context(&fake_autosave, &proj, Some(&session_dir), None).unwrap();
        let env = load_recovery_envelope(&rec).unwrap();
        assert_eq!(env.project_folder.as_deref(), Some(session_dir.as_path()));
        let rec_folder = env.project_folder.unwrap();
        for asset in &env.project.assets {
            let resolved = resolve_asset_path(&rec_folder, &asset.location).unwrap();
            let dec = crate::audio_files::decode_audio_file(&resolved, 48_000).unwrap();
            assert_eq!(dec.buffer.len(), n);
        }

        // Pack into a self-contained `.alo` v2 archive, delete the session folder, and reopen cleanly.
        let alo_out = tmp.path().join("export/RebootSafe.alo");
        let saved = save_alo_file(&alo_out, &env.project, Some(&rec_folder)).unwrap();
        fs::remove_dir_all(&rec_folder).unwrap();
        let reopened = load_project_any(&saved).unwrap();
        assert!(reopened.missing_assets.is_empty());
        assert_eq!(reopened.project.name, "Reboot Safe");
        for asset in &reopened.project.assets {
            let resolved = resolve_asset_path(&reopened.folder, &asset.location).unwrap();
            let dec = crate::audio_files::decode_audio_file(&resolved, 48_000).unwrap();
            assert_eq!(dec.buffer.len(), n);
        }
        let _ = fs::remove_dir_all(&reopened.folder);
    }

    #[test]
    fn corrupt_alo_v2_extraction_cleans_up_session_dir() {
        let src_dir = tempfile::tempdir().unwrap();
        let out_dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(src_dir.path().join(ASSETS_DIR)).unwrap();
        fs::write(src_dir.path().join("assets/good.wav"), b"ORIGINAL_BYTES").unwrap();

        let mut proj = Project::new_starter();
        proj.assets.push(Asset {
            id: AssetId(9),
            location: AssetLocation::Project {
                path: "assets/good.wav".into(),
            },
            kind: AssetKind::Audio {
                sample_rate: 48_000,
                frames: 4,
            },
        });
        let saved = save_alo_file(&out_dir.path().join("Corrupt.alo"), &proj, Some(src_dir.path())).unwrap();
        // Rebuild the archive with a tampered embedded asset while keeping the original manifest checksum.
        let orig_bytes = fs::read(&saved).unwrap();
        let mut reader = ZipArchive::new(std::io::Cursor::new(orig_bytes)).unwrap();
        let tampered_path = out_dir.path().join("Tampered.alo");
        {
            let file = File::create(&tampered_path).unwrap();
            let mut writer = ZipWriter::new(file);
            for i in 0..reader.len() {
                let mut e = reader.by_index(i).unwrap();
                let name = e.name().unwrap().to_string();
                let mut data = Vec::new();
                e.read_to_end(&mut data).unwrap();
                if name == "assets/good.wav" {
                    data = b"TAMPERED_BYTES".to_vec();
                }
                writer.start_file(name, SimpleFileOptions::default()).unwrap();
                writer.write_all(&data).unwrap();
            }
            writer.finish().unwrap();
        }

        let session_prefix = format!(
            "anti-logic-session-{}-{}-",
            std::process::id(),
            fnv64_hex(tampered_path.display().to_string().as_bytes())
        );
        let before: std::collections::BTreeSet<_> = fs::read_dir(std::env::temp_dir())
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .filter(|n| n.to_string_lossy().starts_with(&session_prefix))
            .collect();
        let err = load_project_any(&tampered_path).unwrap_err();
        assert!(err.contains("checksum mismatch"), "unexpected error: {err}");
        let after: std::collections::BTreeSet<_> = fs::read_dir(std::env::temp_dir())
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .filter(|n| n.to_string_lossy().starts_with(&session_prefix))
            .collect();
        assert_eq!(after, before, "failed extraction must remove its partial session directory");
    }

    #[test]
    fn prune_stale_session_dirs_keeps_active_recovery_and_fresh_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let sessions = tmp.path().join("anti-logic-sessions");
        let autosave = tmp.path().join("autosave");
        fs::create_dir_all(&sessions).unwrap();
        fs::create_dir_all(&autosave).unwrap();

        let mk = |name: &str| {
            let p = sessions.join(name);
            fs::create_dir_all(p.join(ASSETS_DIR)).unwrap();
            p
        };
        let keep_active = mk("anti-logic-session-1-active");
        let keep_rec = mk("anti-logic-session-2-rec");
        let keep_bak = mk("anti-logic-session-3-bak");
        let prune_me = mk("anti-logic-session-4-stale");
        let keep_unrelated = mk("user-custom-folder");

        let proj = Project::new_starter();
        // Save bak first, then main recovery, so recovery.bak.1 holds keep_bak and recovery.json holds keep_rec.
        autosave_recovery_with_context(&autosave, &proj, Some(&keep_bak), None).unwrap();
        autosave_recovery_with_context(&autosave, &proj, Some(&keep_rec), None).unwrap();

        // Using Duration::ZERO treats every dir as older than max_age so retention rules are tested deterministically.
        std::thread::sleep(std::time::Duration::from_millis(15));
        let removed = prune_stale_session_dirs(
            &sessions,
            &autosave,
            Some(&keep_active),
            std::time::Duration::from_millis(1),
        );
        assert_eq!(removed, 1);
        assert!(keep_active.exists());
        assert!(keep_rec.exists());
        assert!(keep_bak.exists());
        assert!(keep_unrelated.exists());
        assert!(!prune_me.exists());

        // A long retention window keeps freshly created unreferenced dirs intact.
        let fresh = mk("anti-logic-session-5-fresh");
        let removed_fresh = prune_stale_session_dirs(
            &sessions,
            &autosave,
            None,
            std::time::Duration::from_secs(3600),
        );
        assert_eq!(removed_fresh, 0);
        assert!(fresh.exists());
    }

    #[test]
    fn recovery_file_found_loaded_and_discarded() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(find_recovery_file(tmp.path()).is_none());

        let mut proj = Project::new_starter();
        proj.name = "Unsaved Work".into();
        let rec = autosave_recovery(tmp.path(), &proj).unwrap();
        assert!(find_recovery_file(tmp.path()).is_none(), "the app that wrote it is still open");
        assert_eq!(rec, own_recovery_file(tmp.path()));
        let crashed = tmp.path().join("recovery-1-1.json");
        fs::copy(&rec, &crashed).unwrap();
        assert_eq!(find_recovery_file(tmp.path()).as_deref(), Some(crashed.as_path()));
        fs::write(crashed.with_extension("lock"), b"").unwrap();
        assert_eq!(find_recovery_file(tmp.path()).as_deref(), Some(crashed.as_path()));
        clear_recovery(&crashed);
        assert!(!crashed.with_extension("lock").exists());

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
        let cur = load_recovery(&own_recovery_file(tmp.path())).unwrap();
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

    #[test]
    fn bundled_demo_alo_validates_with_only_bundled_assets() {
        const DEMO: &[u8] = include_bytes!("../../../examples/Back-Again.alo");
        let proj = load_alo_project_from_bytes(DEMO).unwrap();
        assert_eq!(proj.name, "Back Again");
        assert_eq!(proj.tracks.len(), 6);
        assert!(
            proj.assets
                .iter()
                .all(|a| matches!(a.location, AssetLocation::Bundled { .. })),
            "demo .alo must only reference bundled assets"
        );
    }

    #[test]
    fn robot_intro_tour_alo_validates_with_only_bundled_assets() {
        const TOUR: &[u8] = include_bytes!("../../../examples/Robot-Intro.alo");
        let proj = load_alo_project_from_bytes(TOUR).unwrap();
        assert_eq!(proj.name, "Robot Intro");
        assert_eq!(proj.tracks.len(), 4);
        assert!(!proj.loop_enabled);
        assert!(
            proj.assets
                .iter()
                .all(|a| matches!(a.location, AssetLocation::Bundled { .. })),
            "tour .alo must only reference bundled assets"
        );
    }

    #[test]
    fn rejects_bundled_key_traversal_and_zip_bomb() {
        assert!(resolve_bundled_key("kit:../../../../../../etc/hostname").is_none());
        assert!(resolve_bundled_key("../../../../../../etc/hostname").is_none());

        let dir = tempfile::tempdir().unwrap();
        let seed = Project::new_starter();
        let seed_dir = dir.path().join("seed");
        save_project_folder(&seed_dir, &seed).unwrap();
        let seed_alo = dir.path().join("seed.alo");
        save_alo_file(&seed_alo, &seed, Some(&seed_dir)).unwrap();
        let orig_manifest = {
            let mut z = zip::ZipArchive::new(File::open(&seed_alo).unwrap()).unwrap();
            let mut s = String::new();
            z.by_name(MANIFEST_FILE).unwrap().read_to_string(&mut s).unwrap();
            s
        };
        let bomb_path = dir.path().join("bomb.alo");
        let mut zw = zip::ZipWriter::new(File::create(&bomb_path).unwrap());
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        zw.start_file(MANIFEST_FILE, opts).unwrap();
        zw.write_all(orig_manifest.as_bytes()).unwrap();
        zw.start_file(PROJECT_FILE, opts).unwrap();
        zw.write_all(&serde_json::to_vec(&seed).unwrap()).unwrap();
        zw.start_file("assets/zeros_20mb.wav", opts).unwrap();
        let chunk = vec![0u8; 1024 * 1024];
        for _ in 0..20 {
            zw.write_all(&chunk).unwrap();
        }
        zw.finish().unwrap();
        let err = load_project_any(&bomb_path).expect_err("20MB zero zip bomb must be rejected");
        assert!(err.contains("ratio") || err.contains("limit"), "unexpected err: {err}");
    }

    #[test]
    fn opens_older_songs_with_compressed_silent_recordings() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        fs::create_dir_all(src.join(ASSETS_DIR)).unwrap();
        let silence = vec![0.0f32; 400_000];
        crate::audio_files::write_stereo_wav_f32(&src.join("assets/take.wav"), &silence, &silence, 48_000).unwrap();
        let mut proj = Project::new_starter();
        proj.assets.push(Asset {
            id: AssetId(999),
            location: AssetLocation::Project { path: "assets/take.wav".into() },
            kind: daw_core::AssetKind::Audio { sample_rate: 48_000, frames: 400_000 },
        });
        let new = dir.path().join("new.alo");
        save_alo_file(&new, &proj, Some(&src)).unwrap();
        // Re-pack with every entry deflated, as older versions did.
        let old = dir.path().join("old.alo");
        let mut zin = zip::ZipArchive::new(File::open(&new).unwrap()).unwrap();
        let mut zout = zip::ZipWriter::new(File::create(&old).unwrap());
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for i in 0..zin.len() {
            let mut e = zin.by_index(i).unwrap();
            zout.start_file(e.name().unwrap().to_string(), opts).unwrap();
            std::io::copy(&mut e, &mut zout).unwrap();
        }
        zout.finish().unwrap();
        let loaded = load_project_any(&old).expect("compressed silent take must open");
        assert!(loaded.folder.join("assets/take.wav").is_file());
        let _ = fs::remove_dir_all(&loaded.folder);
    }

    #[test]
    fn silent_wav_roundtrips_without_zip_bomb_error() {
        let dir = tempfile::tempdir().unwrap();
        let src_dir = dir.path().join("src");
        let assets_dir = src_dir.join(ASSETS_DIR);
        fs::create_dir_all(&assets_dir).unwrap();
        // 2 MiB silent WAV payload (would deflate >900:1 if compressed).
        let silent_wav = vec![0u8; 2 * 1024 * 1024];
        fs::write(assets_dir.join("silent.wav"), &silent_wav).unwrap();

        let mut proj = Project::new_starter();
        proj.assets.push(Asset {
            id: AssetId(999),
            location: AssetLocation::Project { path: "assets/silent.wav".into() },
            kind: daw_core::AssetKind::Audio { sample_rate: 48_000, frames: 262_144 },
        });
        let alo_path = dir.path().join("silent.alo");
        save_alo_file(&alo_path, &proj, Some(&src_dir)).expect("save silent wav .alo");
        let loaded = load_project_any(&alo_path).expect("reload silent wav .alo must succeed");
        let restored = loaded.folder.join("assets/silent.wav");
        assert_eq!(fs::read(&restored).unwrap().len(), silent_wav.len());
        let _ = fs::remove_dir_all(&loaded.folder);
    }

    #[test]
    fn file_names_work_on_every_system() {
        for (from, to) in [("What?.wav", "What_.wav"), ("a\\b.wav", "a_b.wav"), ("con.wav", "_con.wav"), ("Kick.", "Kick"), ("Ok 1.wav", "Ok 1.wav")] {
            assert_eq!(safe_file_name(from), to);
        }
        let tmp = tempfile::tempdir().unwrap();
        let (one, two) = (tmp.path().join("Kick.wav"), tmp.path().join("in"));
        fs::create_dir_all(&two).unwrap();
        fs::write(&one, b"1").unwrap();
        fs::write(two.join("kick.wav"), b"2").unwrap();
        let song = tmp.path().join("song");
        assert_eq!(copy_asset_into_project(&song, &one).unwrap(), "assets/Kick.wav");
        assert_eq!(copy_asset_into_project(&song, &two.join("kick.wav")).unwrap(), "assets/kick_1.wav");

        // A song from Linux with names that Windows does not accept.
        let mut p = Project::new_starter();
        for (i, path) in ["assets/Why?.wav", "assets/A.wav", "assets/a.wav"].iter().enumerate() {
            fs::write(song.join(path), [i as u8; 3]).unwrap();
            p.assets.push(Asset {
                id: AssetId(700 + i as u64),
                location: AssetLocation::Project { path: path.to_string() },
                kind: AssetKind::Audio { sample_rate: 48_000, frames: 1 },
            });
        }
        let saved = save_alo_file(&tmp.path().join("s.alo"), &p, Some(&song)).unwrap();
        let back = load_alo_file(&saved).unwrap();
        for i in 0..3u64 {
            let a = back.project.assets.iter().find(|a| a.id == AssetId(700 + i)).unwrap();
            let file = resolve_asset_path(&back.folder, &a.location).unwrap();
            assert!(!file.to_string_lossy().contains('?'));
            assert_eq!(fs::read(file).unwrap(), [i as u8; 3]);
        }
        let _ = fs::remove_dir_all(&back.folder);
    }
}
