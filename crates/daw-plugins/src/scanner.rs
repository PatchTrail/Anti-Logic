//! CLAP, VST3, and LV2 plugin discovery and out-of-process scanning via `daw-scan`.
//! Scans `~/.clap`, `/usr/lib/clap`, `CLAP_PATH`, `~/.vst3`, `/usr/lib/vst3`, `VST3_PATH`,
//! `~/.lv2`, `/usr/lib/lv2`, `/usr/local/lib/lv2`, and `LV2_PATH`.

use clack_host::entry::PluginEntry;
use daw_core::PluginFormat;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScannedPlugin {
    pub id: String,
    #[serde(default)]
    pub format: PluginFormat,
    pub name: String,
    pub vendor: String,
    pub version: String,
    pub path: PathBuf,
    pub is_instrument: bool,
    pub features: Vec<String>,
}

/// Default CLAP search directories:
/// - Unix: `~/.clap`, `/usr/lib/clap`, `/usr/local/lib/clap`, `CLAP_PATH`
/// - Windows: `%COMMONPROGRAMFILES%\CLAP`, `%LOCALAPPDATA%\Programs\Common\CLAP`, `CLAP_PATH`
pub fn clap_search_paths() -> Vec<PathBuf> {
    let mut dirs = BTreeSet::new();
    #[cfg(unix)]
    {
        if let Ok(home) = std::env::var("HOME") {
            dirs.insert(PathBuf::from(home).join(".clap"));
        }
        dirs.insert(PathBuf::from("/usr/lib/clap"));
        dirs.insert(PathBuf::from("/usr/local/lib/clap"));
    }
    #[cfg(windows)]
    {
        if let Ok(cf) = std::env::var("COMMONPROGRAMFILES") {
            dirs.insert(PathBuf::from(cf).join("CLAP"));
        }
        if let Ok(la) = std::env::var("LOCALAPPDATA") {
            dirs.insert(PathBuf::from(la).join("Programs").join("Common").join("CLAP"));
        }
    }
    if let Ok(extra) = std::env::var("CLAP_PATH") {
        let sep = if cfg!(windows) { ';' } else { ':' };
        for part in extra.split(sep).filter(|s| !s.is_empty()) {
            dirs.insert(PathBuf::from(part));
        }
    }
    dirs.into_iter().collect()
}

/// Default VST3 search directories:
/// - Unix: `~/.vst3`, `/usr/lib/vst3`, `/usr/local/lib/vst3`, `VST3_PATH`
/// - Windows: `%COMMONPROGRAMFILES%\VST3`, `%LOCALAPPDATA%\Programs\Common\VST3`, `VST3_PATH`
pub fn vst3_search_paths() -> Vec<PathBuf> {
    let mut dirs = BTreeSet::new();
    #[cfg(unix)]
    {
        if let Ok(home) = std::env::var("HOME") {
            dirs.insert(PathBuf::from(home).join(".vst3"));
        }
        dirs.insert(PathBuf::from("/usr/lib/vst3"));
        dirs.insert(PathBuf::from("/usr/local/lib/vst3"));
    }
    #[cfg(windows)]
    {
        if let Ok(cf) = std::env::var("COMMONPROGRAMFILES") {
            dirs.insert(PathBuf::from(cf).join("VST3"));
        }
        if let Ok(la) = std::env::var("LOCALAPPDATA") {
            dirs.insert(PathBuf::from(la).join("Programs").join("Common").join("VST3"));
        }
    }
    if let Ok(extra) = std::env::var("VST3_PATH") {
        let sep = if cfg!(windows) { ';' } else { ':' };
        for part in extra.split(sep).filter(|s| !s.is_empty()) {
            dirs.insert(PathBuf::from(part));
        }
    }
    dirs.into_iter().collect()
}

/// Default LV2 search directories:
/// - Unix: `~/.lv2`, `/usr/lib/lv2`, `/usr/local/lib/lv2`, `LV2_PATH`
/// - Windows: `%COMMONPROGRAMFILES%\LV2`, `%LOCALAPPDATA%\Programs\Common\LV2`, `LV2_PATH`
pub fn lv2_search_paths() -> Vec<PathBuf> {
    let mut dirs = BTreeSet::new();
    #[cfg(unix)]
    {
        if let Ok(home) = std::env::var("HOME") {
            dirs.insert(PathBuf::from(home).join(".lv2"));
        }
        dirs.insert(PathBuf::from("/usr/lib/lv2"));
        dirs.insert(PathBuf::from("/usr/local/lib/lv2"));
    }
    #[cfg(windows)]
    {
        if let Ok(cf) = std::env::var("COMMONPROGRAMFILES") {
            dirs.insert(PathBuf::from(cf).join("LV2"));
        }
        if let Ok(la) = std::env::var("LOCALAPPDATA") {
            dirs.insert(PathBuf::from(la).join("Programs").join("Common").join("LV2"));
        }
    }
    if let Ok(extra) = std::env::var("LV2_PATH") {
        let sep = if cfg!(windows) { ';' } else { ':' };
        for part in extra.split(sep).filter(|s| !s.is_empty()) {
            dirs.insert(PathBuf::from(part));
        }
    }
    dirs.into_iter().collect()
}

/// Recursively collect `.clap` bundle files under the configured search paths.
pub fn discover_clap_bundles(paths: &[PathBuf]) -> Vec<PathBuf> {
    discover_by_ext(paths, "clap")
}

/// Recursively collect `.vst3` bundle directories under the configured search paths.
pub fn discover_vst3_bundles(paths: &[PathBuf]) -> Vec<PathBuf> {
    discover_by_ext(paths, "vst3")
}

/// Collect `.lv2` bundle directories containing `manifest.ttl` under the configured search paths.
pub fn discover_lv2_bundles(paths: &[PathBuf]) -> Vec<PathBuf> {
    let raw = discover_by_ext(paths, "lv2");
    raw.into_iter()
        .filter(|p| p.is_dir() && p.join("manifest.ttl").is_file())
        .collect()
}

fn discover_by_ext(paths: &[PathBuf], ext: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in paths {
        walk_dir(root, ext, &mut out, &mut std::collections::HashSet::new());
    }
    out.sort();
    out.dedup();
    out
}

fn walk_dir(dir: &Path, ext: &str, out: &mut Vec<PathBuf>, seen: &mut std::collections::HashSet<PathBuf>) {
    // Symlinked folders are followed once each, so a link cycle cannot recurse forever.
    if !std::fs::canonicalize(dir).is_ok_and(|real| seen.insert(real)) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)) {
            out.push(path);
        } else if path.is_dir() {
            walk_dir(&path, ext, out, seen);
        }
    }
}

/// Load and inspect a single `.clap`, `.vst3`, or `.lv2` bundle in the current process.
/// Intended to be invoked inside the isolated `daw-scan` executable.
pub fn scan_bundle_in_process(path: &Path) -> Result<Vec<ScannedPlugin>, String> {
    match path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("vst3") => return scan_vst3_bundle_in_process(path),
        Some("lv2") => return crate::lv2_host_impl::scan_lv2_bundle_in_process(path),
        _ => {}
    }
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
            format: PluginFormat::Clap,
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

fn scan_vst3_bundle_in_process(path: &Path) -> Result<Vec<ScannedPlugin>, String> {
    let info = vst3_host::discovery::get_plugin_info(path)
        .map_err(|e| format!("Failed to inspect VST3 {}: {e}", path.display()))?;
    let cat_lower = info.category.to_lowercase();
    let is_instrument = cat_lower.contains("instrument") || cat_lower.contains("synth");
    let features: Vec<String> = info
        .category
        .split('|')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let first = ScannedPlugin {
        id: format!("vst3:{}", info.uid),
        format: PluginFormat::Vst3,
        name: info.name,
        vendor: info.vendor,
        version: info.version,
        path: path.to_path_buf(),
        is_instrument,
        features,
    };
    // Some files hold a whole collection of plugins.
    let classes = vst3_host::discovery::list_plugin_classes(path).map(|f| f.classes).unwrap_or_default();
    let others: Vec<_> = classes
        .into_iter()
        .filter(|c| c.category == "Audio Module Class" && !c.class_id.eq_ignore_ascii_case(&info.uid))
        .map(|c| ScannedPlugin {
            id: format!("vst3:{}", c.class_id),
            format: PluginFormat::Vst3,
            name: c.name,
            vendor: if c.vendor.is_empty() { first.vendor.clone() } else { c.vendor },
            version: c.version,
            path: path.to_path_buf(),
            is_instrument: c.sub_categories.iter().any(|s| s == "Instrument" || s == "Synth"),
            features: c.sub_categories,
        })
        .collect();
    Ok(std::iter::once(first).chain(others).collect())
}

/// Run `daw-scan` on one bundle, killing it if the plugin hangs while loading.
fn run_scanner(scanner_bin: &Path, bundle: &Path) -> std::io::Result<std::process::Output> {
    use std::io::Read;
    const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
    let mut cmd = Command::new(scanner_bin);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000); // no black window
    let mut child = cmd
        .arg(bundle)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let pipe = child.stdout.take();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut p) = pipe {
            let _ = p.read_to_end(&mut buf);
        }
        let _ = tx.send(buf);
    });
    let started = std::time::Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() > TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "plugin hung while loading"));
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    let stdout = rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap_or_default();
    Ok(std::process::Output { status, stdout, stderr: Vec::new() })
}

/// The scanner prints its JSON as the last line; plugins may print their own text before it.
fn parse_scan_output(stdout: &[u8]) -> Result<Vec<ScannedPlugin>, serde_json::Error> {
    serde_json::from_slice(stdout).or_else(|err| {
        stdout
            .split(|&b| b == b'\n')
            .rev()
            .find(|l| l.starts_with(b"["))
            .and_then(|l| serde_json::from_slice(l).ok())
            .ok_or(err)
    })
}

fn file_name(bundle: &Path) -> std::borrow::Cow<'_, str> {
    bundle.file_name().unwrap_or_default().to_string_lossy()
}

/// Scan every discovered `.clap`, `.vst3`, and `.lv2` bundle in isolated `daw-scan` child processes.
pub fn scan_all_out_of_process(scanner_bin: &Path) -> (Vec<ScannedPlugin>, Vec<String>) {
    scan_all_out_of_process_with_paths(scanner_bin, &[], &[], &[])
}

/// Scan default plus user-configured CLAP, VST3, and LV2 search directories via `daw-scan`.
pub fn scan_all_out_of_process_with_paths(
    scanner_bin: &Path,
    extra_clap_dirs: &[PathBuf],
    extra_vst3_dirs: &[PathBuf],
    extra_lv2_dirs: &[PathBuf],
) -> (Vec<ScannedPlugin>, Vec<String>) {
    let mut clap_dirs = clap_search_paths();
    clap_dirs.extend(extra_clap_dirs.iter().cloned());
    let mut vst3_dirs = vst3_search_paths();
    vst3_dirs.extend(extra_vst3_dirs.iter().cloned());
    let mut lv2_dirs = lv2_search_paths();
    lv2_dirs.extend(extra_lv2_dirs.iter().cloned());
    let mut bundles = discover_clap_bundles(&clap_dirs);
    bundles.extend(discover_vst3_bundles(&vst3_dirs));
    bundles.extend(discover_lv2_bundles(&lv2_dirs));
    bundles.sort();
    bundles.dedup();
    let mut found = Vec::new();
    let mut failures = Vec::new();

    for bundle in bundles {
        match run_scanner(scanner_bin, &bundle) {
            Ok(out) if out.status.success() => {
                match parse_scan_output(&out.stdout) {
                    Ok(mut list) => found.append(&mut list),
                    Err(e) => failures.push(format!("{} (bad answer: {e})", file_name(&bundle))),
                }
            }
            Ok(out) => {
                // 1 is the scanner's own "cannot load this"; anything else is the plugin crashing.
                let why = if out.status.code() == Some(1) { "does not load" } else { "crashes" };
                failures.push(format!("{} ({why})", file_name(&bundle)));
            }
            Err(e) => {
                failures.push(format!("{} ({e})", file_name(&bundle)));
            }
        }
    }
    found.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.format.label().cmp(b.format.label()))
    });
    (found, failures)
}

/// Locate the sibling `daw-scan` (`daw-scan.exe` on Windows) executable next to the running DAW binary.
pub fn locate_scanner_binary() -> Option<PathBuf> {
    let bin_name = if cfg!(windows) { "daw-scan.exe" } else { "daw-scan" };
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join(bin_name);
        if sibling.exists() {
            return Some(sibling);
        }
        let parent_sibling = dir.parent().map(|p| p.join(bin_name));
        if let Some(p) = parent_sibling
            && p.exists()
        {
            return Some(p);
        }
    }
    None
}
