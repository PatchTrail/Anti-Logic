//! Optional user-supplied Neural Models Folder scanner and compatibility catalog.
//! Anti-Logic never commits or bundles pretrained neural weights in git; users may point
//! **Settings -> Models Folder** at a local directory containing `model.json` manifests or `.onnx`/`.nam` files.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy)]
pub struct CompatibleModelInfo {
    #[allow(dead_code)]
    pub id: &'static str,
    pub name: &'static str,
    pub task: &'static str,
    pub backend: &'static str,
    pub license: &'static str,
    pub status: &'static str,
    pub notes: &'static str,
}

/// Curated open-source neural audio models verified for compatibility & licensing.
/// Zero weights are shipped inside the repository.
pub const COMPATIBLE_MODELS: &[CompatibleModelInfo] = &[
    CompatibleModelInfo {
        id: "demucs-htdemucs",
        name: "Demucs (htdemucs / htdemucs_ft / htdemucs_6s)",
        task: "Music Stem Separation (vocals, drums, bass, other / 6-stem)",
        backend: "CPU / Optional GPU (ONNX / Python worker)",
        license: "MIT repo (research weights caveat)",
        status: "Target #1 (Stem Split)",
        notes: "Primary music-splitting family. Isolated stems cache inside .alo v2 neural_cache/ for GPU-free playback.",
    },
    CompatibleModelInfo {
        id: "basic-pitch",
        name: "Basic Pitch (spotify/basic-pitch)",
        task: "Polyphonic Audio-to-MIDI",
        backend: "CPU / Optional GPU (ONNX)",
        license: "Apache-2.0 (code + shipped weights)",
        status: "Target #2 (Audio->MIDI)",
        notes: "Polyphonic upgrade alongside the built-in zero-download YIN monophonic Hum-to-MIDI extractor.",
    },
    CompatibleModelInfo {
        id: "fcpe-int8",
        name: "FCPE INT8 (CNChTu/FCPE)",
        task: "Vocal Pitch Tracking (~11 MB)",
        backend: "CPU INT8 (ONNX)",
        license: "MIT",
        status: "Target #3 (PitchDetector)",
        notes: "Best permissive lightweight CPU neural tracker behind daw_engine::PitchDetector.",
    },
    CompatibleModelInfo {
        id: "crepe",
        name: "CREPE (marl/crepe)",
        task: "High-accuracy Vocal Pitch Tracking",
        backend: "Optional GPU",
        license: "MIT",
        status: "Compatible (Optional)",
        notes: "Clean MIT option for offline/cached pitch extraction on systems with a GPU.",
    },
    CompatibleModelInfo {
        id: "rmvpe",
        name: "RMVPE (Dream-High/RMVPE)",
        task: "Robust Vocal Pitch Extraction",
        backend: "Optional GPU",
        license: "Apache-2.0 code (academic research weights caveat)",
        status: "Compatible (Optional)",
        notes: "Strong noise robustness; verify weights licensing before any redistribution.",
    },
    CompatibleModelInfo {
        id: "nam",
        name: "Neural Amp Modeler (NAM)",
        task: "Guitar / Bass Amp & Cabinet Modeling",
        backend: "CPU (.nam weights)",
        license: "MIT",
        status: "Compatible (Optional)",
        notes: "Drop-in .nam captures for guitar tracks.",
    },
    CompatibleModelInfo {
        id: "swiftf0",
        name: "SwiftF0 (lars76/swift-f0)",
        task: "Fast Pitch Tracking",
        backend: "CPU",
        license: "MIT code (non-commercial training-data caveat)",
        status: "Not Default (Caveat)",
        notes: "Excluded as default because part of its training dataset forbids commercial use.",
    },
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelManifest {
    pub id: String,
    pub name: String,
    pub task: String,
    #[serde(default)]
    pub backend: String,
    pub file: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub notes: String,
}

#[derive(Debug, Clone)]
pub struct InstalledModel {
    pub manifest: ModelManifest,
    pub file_path: PathBuf,
    pub size_bytes: u64,
    pub checksum_fnv64: String,
}

fn fnv64_hex(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Scan an optional user-specified Models Folder for `model.json` manifests and raw `.onnx`/`.nam` files.
pub fn scan_models_dir(dir: &Path) -> Vec<InstalledModel> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let mf_path = path.join("model.json");
            if mf_path.is_file()
                && let Ok(raw) = std::fs::read_to_string(&mf_path)
                && let Ok(mf) = serde_json::from_str::<ModelManifest>(&raw)
            {
                if !daw_core::is_safe_bundled_key(&mf.file) {
                    continue; // must stay inside the model's own folder
                }
                let weight_path = path.join(&mf.file);
                if weight_path.is_file() {
                    let meta = std::fs::metadata(&weight_path).ok();
                    let size_bytes = meta.map(|m| m.len()).unwrap_or(0);
                    let checksum_fnv64 = if size_bytes <= 64 * 1024 * 1024 {
                        std::fs::read(&weight_path)
                            .map(|b| fnv64_hex(&b))
                            .unwrap_or_default()
                    } else {
                        "large-file".to_string()
                    };
                    out.push(InstalledModel {
                        manifest: mf,
                        file_path: weight_path,
                        size_bytes,
                        checksum_fnv64,
                    });
                }
            }
        } else if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            let ext_l = ext.to_ascii_lowercase();
            if matches!(ext_l.as_str(), "onnx" | "nam") {
                let stem = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "model".into());
                let size_bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                let checksum_fnv64 = if size_bytes <= 64 * 1024 * 1024 {
                    std::fs::read(&path)
                        .map(|b| fnv64_hex(&b))
                        .unwrap_or_default()
                } else {
                    "large-file".to_string()
                };
                out.push(InstalledModel {
                    manifest: ModelManifest {
                        id: stem.clone(),
                        name: stem,
                        task: if ext_l == "nam" {
                            "Amp Model".into()
                        } else {
                            "ONNX Model".into()
                        },
                        backend: ext_l.to_uppercase(),
                        file: path
                            .file_name()
                            .map(|s| s.to_string_lossy().to_string())
                            .unwrap_or_default(),
                        sha256: String::new(),
                        license: "User-provided".into(),
                        notes: String::new(),
                    },
                    file_path: path,
                    size_bytes,
                    checksum_fnv64,
                });
            }
        }
    }
    out.sort_by(|a, b| a.manifest.name.cmp(&b.manifest.name));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_models_dir_reads_manifest_and_catalog_lists_demucs_and_fcpe() {
        assert!(COMPATIBLE_MODELS.iter().any(|m| m.id == "demucs-htdemucs"));
        assert!(COMPATIBLE_MODELS.iter().any(|m| m.id == "basic-pitch"));
        assert!(COMPATIBLE_MODELS.iter().any(|m| m.id == "fcpe-int8"));

        let tmp = tempfile::tempdir().unwrap();
        let pack = tmp.path().join("fcpe");
        std::fs::create_dir_all(&pack).unwrap();
        std::fs::write(pack.join("fcpe_int8.onnx"), b"fake-weights-123").unwrap();
        std::fs::write(
            pack.join("model.json"),
            r#"{"id":"fcpe-int8","name":"FCPE INT8","task":"pitch","file":"fcpe_int8.onnx","license":"MIT"}"#,
        )
        .unwrap();
        std::fs::write(tmp.path().join("vintage.nam"), b"nam-data").unwrap();

        let found = scan_models_dir(tmp.path());
        assert_eq!(found.len(), 2);
        assert!(found.iter().any(|m| m.manifest.id == "fcpe-int8" && m.size_bytes == 16));
        assert!(found.iter().any(|m| m.manifest.id == "vintage" && m.manifest.backend == "NAM"));
    }
}
