//! Isolated out-of-process CLAP, VST3 & LV2 plugin scanner (`daw-scan`).
//! Prints a JSON array of `daw_plugins::ScannedPlugin` descriptors to stdout.

use daw_plugins::scanner;
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args[0] == "--all" {
        let mut bundles = scanner::discover_clap_bundles(&scanner::clap_search_paths());
        bundles.extend(scanner::discover_vst3_bundles(&scanner::vst3_search_paths()));
        bundles.extend(scanner::discover_lv2_bundles(&scanner::lv2_search_paths()));
        let mut all = Vec::new();
        for b in bundles {
            if let Ok(mut list) = scanner::scan_bundle_in_process(&b) {
                all.append(&mut list);
            }
        }
        println!("{}", serde_json::to_string_pretty(&all).unwrap_or_else(|_| "[]".into()));
        return;
    }

    let path = PathBuf::from(&args[0]);
    match scanner::scan_bundle_in_process(&path) {
        Ok(list) => {
            println!("{}", serde_json::to_string(&list).unwrap_or_else(|_| "[]".into()));
        }
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}
