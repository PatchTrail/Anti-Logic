//! Optional user-supplied Neural Models Folder scanner.
//! Anti-Logic never commits or bundles pretrained neural weights in git; users may point
//! **Settings -> Models Folder** at a local directory containing `model.json` manifests or `.onnx`/`.nam` files.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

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
                    out.push(InstalledModel {
                        manifest: mf,
                        file_path: weight_path,
                        size_bytes,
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
    fn scan_models_dir_reads_manifest() {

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
