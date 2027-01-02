//! Isolated out-of-process CLAP, VST3 & LV2 plugin scanner (`daw-scan`).
//! Prints a JSON array of `daw_plugins::ScannedPlugin` descriptors to stdout.

use daw_plugins::scanner;
use std::path::PathBuf;

fn main() {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if args.is_empty() || args[0] == "--all" {
        // One child process per bundle, so a crashing plugin only loses its own entry.
        let all = match std::env::current_exe() {
            Ok(exe) => {
                let (all, failures) = scanner::scan_all_out_of_process(&exe);
                failures.iter().for_each(|f| eprintln!("{f}"));
                all
            }
            Err(e) => {
                eprintln!("cannot locate daw-scan: {e}");
                std::process::exit(1);
            }
        };
        println!("{}", serde_json::to_string_pretty(&all).unwrap_or_else(|_| "[]".into()));
        return;
    }

    let path = PathBuf::from(&args[0]);
    match scanner::scan_bundle_in_process(&path) {
        Ok(list) => {
            // Start on a fresh line: plugin code may have printed without a newline.
            println!("\n{}", serde_json::to_string(&list).unwrap_or_else(|_| "[]".into()));
        }
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}
