//! Free plugins that can be installed with one click. They are downloaded from their makers' own
//! release pages, never shipped with Anti-Logic, and go into the user's own plugin folder.

use crate::ai_task::{self, TaskDone, TaskState, TaskTarget};
use crate::*;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::process::Command;

pub(crate) struct FreePlugin {
    pub(crate) id: &'static str,
    pub(crate) name: &'static str,
    pub(crate) about: &'static str,
    pub(crate) megabytes: u32,
    url: &'static str,
    sha256: &'static str,
    /// Folder inside the download, and the plugin files in it.
    folder: &'static str,
    files: &'static [&'static str],
    /// A folder with sounds the plugin needs, if any.
    sounds: Option<&'static str>,
}

#[cfg(not(windows))]
pub(crate) const FREE_PLUGINS: &[FreePlugin] = &[
    FreePlugin {
        id: "dexed",
        name: "Dexed",
        about: "Instrument: electric pianos, bells and basses of the 80s",
        megabytes: 10,
        url: "https://github.com/asb2m10/dexed/releases/download/v1.1.1/Dexed-1.1.1-lnx.zip",
        sha256: "54127bb66a88e5dff23001d2c4141b47da233f71290b02be070e3f7326cb7ba6",
        folder: "",
        files: &["Dexed.clap"],
        sounds: None,
    },
    FreePlugin {
        id: "dragonfly",
        name: "Dragonfly Reverb",
        about: "Effect: makes a track sound like it is in a room or hall",
        megabytes: 2,
        url: "https://github.com/michaelwillis/dragonfly-reverb/releases/download/3.2.10/dragonfly-reverb-3.2.10-linux-x86_64.tar.xz",
        sha256: "59f1593120de82e31dd194e2ab1536af14fec2b3ec6ec45abf6d9c8ac02ef430",
        folder: "dragonfly-reverb-3.2.10",
        files: DRAGONFLY,
        sounds: None,
    },
    FreePlugin {
        id: "surge",
        name: "Surge XT",
        about: "Instrument: a big synthesizer with thousands of sounds",
        megabytes: 350,
        url: "https://github.com/surge-synthesizer/releases-xt/releases/download/1.3.4/surge-xt-linux-x86_64-1.3.4.tar.gz",
        sha256: "fdd578eea384f5ec1b40cd26936b213dc75438a18a787b21227f941d2a680ecd",
        folder: "lib/clap",
        files: SURGE,
        sounds: Some("share/surge-xt"),
    },
];

#[cfg(windows)]
pub(crate) const FREE_PLUGINS: &[FreePlugin] = &[
    FreePlugin {
        id: "dexed",
        name: "Dexed",
        about: "Instrument: electric pianos, bells and basses of the 80s",
        megabytes: 12,
        url: "https://github.com/asb2m10/dexed/releases/download/v1.1.1/Dexed-1.1.1-win.zip",
        sha256: "567eabcfd15674aaae51ca8cbe30b003c6562aeb18ee5bef1f86249cbb3e319c",
        folder: "",
        files: &["Dexed.clap"],
        sounds: None,
    },
    FreePlugin {
        id: "dragonfly",
        name: "Dragonfly Reverb",
        about: "Effect: makes a track sound like it is in a room or hall",
        megabytes: 22,
        url: "https://github.com/michaelwillis/dragonfly-reverb/releases/download/3.2.10/dragonfly-reverb-3.2.10-win64.zip",
        sha256: "ca5f35f9dcd9a33f06490d3c92f04061a1a798cb81257d5ca5851bdda0824c66",
        folder: "dragonfly-reverb-3.2.10",
        files: DRAGONFLY,
        sounds: None,
    },
    FreePlugin {
        id: "surge",
        name: "Surge XT",
        about: "Instrument: a big synthesizer with thousands of sounds",
        megabytes: 302,
        url: "https://github.com/surge-synthesizer/releases-xt/releases/download/1.3.4/surge-xt-win64-1.3.4-portable-install.zip",
        sha256: "a5f2376702ad218c0382640ed0c7b9ebb222ba2410a210879899c0f726859d8e",
        folder: "Surge Synth Team",
        files: SURGE,
        sounds: Some("Surge Synth Team/SurgeXTData"),
    },
];

const DRAGONFLY: &[&str] = &[
    "DragonflyEarlyReflections.clap",
    "DragonflyHallReverb.clap",
    "DragonflyPlateReverb.clap",
    "DragonflyRoomReverb.clap",
];
const SURGE: &[&str] = &["Surge XT.clap", "Surge XT Effects.clap"];

impl FreePlugin {
    pub(crate) fn is_installed(&self, scanned: &[daw_plugins::ScannedPlugin]) -> bool {
        let first = self.name.split(' ').next().unwrap_or(self.name);
        scanned.iter().any(|p| p.name.starts_with(first))
    }
}

/// The user's own folder for CLAP plugins (no administrator needed) and the one for Surge's sounds.
fn target_dirs() -> Result<(PathBuf, PathBuf), String> {
    if cfg!(windows) {
        let base = std::env::var_os("LOCALAPPDATA").ok_or("The user folder was not found")?;
        let clap = PathBuf::from(base).join("Programs").join("Common").join("CLAP");
        let sounds = clap.join("SurgeXTData"); // Surge looks next to itself
        Ok((clap, sounds))
    } else {
        let home = PathBuf::from(std::env::var_os("HOME").ok_or("The home folder was not found")?);
        Ok((home.join(".clap"), home.join(".local/share/surge-xt")))
    }
}

fn install(p: &FreePlugin, state: &TaskState) -> Result<(), String> {
    let (clap_dir, sounds_dir) = target_dirs()?;
    // Same disk as the target, so finished files only have to be moved.
    let work = clap_dir.join(format!(".anti-logic-download-{}", std::process::id()));
    std::fs::create_dir_all(&work).map_err(|e| format!("Could not create {}: {e}", work.display()))?;
    let res = install_in(p, state, &work, &clap_dir, &sounds_dir);
    let _ = std::fs::remove_dir_all(&work);
    res
}

fn install_in(p: &FreePlugin, state: &TaskState, work: &Path, clap_dir: &Path, sounds_dir: &Path) -> Result<(), String> {
    let archive = work.join("download");
    download(p, state, &archive)?;

    state.set(0.86, "Checking the download");
    check_download(&archive, p.sha256)?;

    state.set(0.9, "Unpacking");
    let unpacked = work.join("unpacked");
    std::fs::create_dir_all(&unpacked).map_err(|e| e.to_string())?;
    if p.url.ends_with(".zip") {
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&archive).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        zip.extract(&unpacked).map_err(|e| format!("Could not unpack: {e}"))?;
    } else {
        ai_task::run_command(Command::new("tar").arg("-xf").arg(&archive).arg("-C").arg(&unpacked), state, 0.9, 0.98)?;
    }
    if state.is_cancelled() {
        return Err(ai_task::CANCELLED.into());
    }

    state.set(0.98, "Installing");
    // What is already there stays as it is.
    if let Some(sounds) = p.sounds
        && !sounds_dir.exists()
    {
        move_into_place(&unpacked.join(sounds), sounds_dir)?;
    }
    for name in p.files {
        let to = clap_dir.join(name);
        if !to.exists() {
            move_into_place(&unpacked.join(p.folder).join(name), &to)?;
        }
    }
    Ok(())
}

/// Also works when the target is on another disk, and never leaves half a copy under the final name.
fn move_into_place(from: &Path, to: &Path) -> Result<(), String> {
    fn copy_all(from: &Path, to: &Path) -> std::io::Result<()> {
        if from.is_dir() {
            std::fs::create_dir_all(to)?;
            for entry in std::fs::read_dir(from)? {
                let entry = entry?;
                copy_all(&entry.path(), &to.join(entry.file_name()))?;
            }
            return Ok(());
        }
        std::fs::copy(from, to).map(|_| ())
    }
    let fail = |e: std::io::Error| format!("Could not write {}: {e}", to.display());
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(fail)?;
    }
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    let mut part = to.as_os_str().to_owned();
    part.push(format!(".part-{}", std::process::id()));
    let part = PathBuf::from(part);
    copy_all(from, &part).and_then(|()| std::fs::rename(&part, to)).map_err(|e| {
        let _ = if part.is_dir() { std::fs::remove_dir_all(&part) } else { std::fs::remove_file(&part) };
        fail(e)
    })
}

pub(crate) fn check_download(file: &Path, sha256: &str) -> Result<(), String> {
    let mut file = std::fs::File::open(file).map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    std::io::copy(&mut file, &mut hash).map_err(|e| e.to_string())?;
    if hash.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>() != sha256 {
        return Err("the download is damaged or was changed. Please try again".into());
    }
    Ok(())
}

/// Download `url` into the file `to`.
pub(crate) fn run_curl(url: &str, state: &TaskState, to: &Path) -> Result<(), String> {
    let mut cmd = Command::new("curl");
    cmd.args(["--fail", "--silent", "--show-error", "--location", "--proto", "=https", "--connect-timeout", "20"]);
    cmd.args(["--speed-limit", "1000", "--speed-time", "60", "--output"]).arg(to).arg(url);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // no black window
    }
    ai_task::run_command(&mut cmd, state, 0.0, 0.85).map(|_| ()).map_err(|e| {
        if e == ai_task::CANCELLED || e.starts_with("Could not start") {
            return e;
        }
        eprintln!("[download] {e}");
        "the download did not work. Check your internet connection and try again".into()
    })
}

fn download(p: &FreePlugin, state: &TaskState, to: &Path) -> Result<(), String> {
    let done = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !done.load(std::sync::atomic::Ordering::Relaxed) {
                let mb = std::fs::metadata(to).map_or(0.0, |m| m.len() as f32 / 1e6);
                let part = (mb / p.megabytes as f32).min(1.0);
                state.set(0.01 + 0.84 * part, &format!("Downloading {mb:.0} of {} MB", p.megabytes));
                std::thread::sleep(Duration::from_millis(200));
            }
        });
        let res = run_curl(p.url, state, to);
        done.store(true, std::sync::atomic::Ordering::Relaxed);
        res
    })
}

impl TaktApp {
    pub(crate) fn install_free_plugin(&mut self, id: &str) -> Result<(), String> {
        let p = FREE_PLUGINS.iter().find(|p| p.id == id).ok_or("There is no free plugin with this id")?;
        if p.is_installed(&self.scanned_plugins) {
            return Err(format!("{} is already installed", p.name));
        }
        self.start_ai_task(format!("Installing {}", p.name), TaskTarget::Install, move |state| {
            install(p, state).map(|()| TaskDone::PluginInstalled(p.name))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_already_there_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("a/b/to"));
        std::fs::create_dir_all(from.join("sub")).unwrap();
        std::fs::write(from.join("sub/x"), b"new").unwrap();
        move_into_place(&from, &to).unwrap();
        assert_eq!(std::fs::read(to.join("sub/x")).unwrap(), b"new");
        assert!(!from.exists());
        assert!(move_into_place(&dir.path().join("missing"), &dir.path().join("c")).is_err());
        assert!(!dir.path().join("c").exists());
    }

    #[test]
    fn list_is_complete() {
        for p in FREE_PLUGINS {
            assert!(p.url.starts_with("https://github.com/") && p.sha256.len() == 64 && !p.files.is_empty());
        }
    }
}
