<p align="center">
  <img src="assets/branding/anti-logic-256.png" width="160" alt="Anti-Logic logo" />
</p>

# Anti-Logic

A free music-making app (DAW) for Linux, written in Rust — **formerly Takt DAW**. It gives you a dark, single-window studio inspired by Logic Pro. Open it and press **Space** to hear the demo song right away.

## What's new (v3.1.0)

- **Cleaner sound:** VST3 plugins crackled because they were given work in the wrong sizes; that is fixed. Stopping, jumping, looping and muting no longer click, notes no longer hang, and quiet reverb tails no longer use extra power.
- **Everything in time:** Tracks with plugins or Vocal Tune, the metronome, automation and new recordings now line up with what you hear. Loops have no gap.
- **Plugins work better:** All plugin settings are saved with the song. Plugin knobs can be undone. Synced delays follow tempo changes. If a plugin is missing or does not start, Anti-Logic names it and says why.
- **Free plugins with one click:** **Plugins > Get Free Plugins** installs Dexed, Dragonfly Reverb or Surge XT for you.
- **Chords into notes:** **Turn into Notes (several at once)** writes down the notes of a recording, chords included, without extra software.
- **Recording keeps everything:** Closing or opening a song while recording keeps the take. Notes recorded with Cycle on land where you played them. The pitch wheel is recorded too, and kept in MIDI files.
- **Complete exports:** Exports wait for the reverb to fade out, include every repeat, and start at bar 1. Missing plugins or sounds are named, not left out quietly.
- **Safer songs:** Every open window has its own recovery copy. Songs with extra or your own drum kits play on other computers.
- **Easier to read:** Larger text and plain words everywhere. Themes now change every colour, and you can make your own.
- **Windows:** No more black windows when scanning or exporting, support for audio devices with many channels, and recording goes on when the window is minimised.
- **AI Bridge:** It can now add, copy and remove tracks, clips and effects, edit clips, and draw automation.

Your older songs still open.

### New in v3.0.1

- **ASIO® on Windows:** Choose your audio interface's own driver in **Prefs > Audio & Theme > Sound Output** for a shorter delay when you play live. If a driver does not start, Windows sound is used instead.
- **Record arming:** The red dot on a track makes it record and play from your MIDI keyboard, even when another track is selected.
- **Typing can be switched off:** With **Typing** off, the computer keyboard no longer plays or records notes.
- **Windows plugins:** Fixes for VST3 plugins that did not load because of their path, for plugin windows, and for VST3 files that contain several plugins.
- **Windows sound:** The sound thread now asks Windows for priority, which should reduce crackling.
- **Windows download:** There is now only the installer, no portable ZIP.
- **New license:** Anti-Logic is now under the GNU GPL, version 3 or later. Versions up to 3.0.0 stay available under MIT.

### New in v3.0.0

- **Safer audio export with progress and Cancel:** Exporting now shows a progress card with estimated time left and a **Cancel** button. If you cancel or something goes wrong, your earlier file is never damaged.
- **More audio import formats:** You can now import **WAV**, **FLAC**, **MP3**, **M4A/AAC**, and **OGG** files.
- **Clean Vocal (offline, no GPU needed):** Right-click an audio clip, or use the **Instrument & FX** panel, to remove background noise. Choose **Light**, **Normal**, or **Strong**, and compare with **Hear Before** / **Hear After**. **Add Vocal Polish** adds a low-cut filter, EQ, and compressor in one click.
- **Split vocals and instruments:** Split an audio clip into **Vocals / Music** or **Vocals / Drums / Bass / Other**. Run the one-time install in **Prefs > Advanced / AI** (about 4 GB). It uses your graphics card (GPU) when possible and falls back to your CPU. The split audio is saved inside your `.alo` project file, so others can play it without installing anything.
- **Share songs that play everywhere:** **File > Save Copy for Sharing** adds a recording of every track that uses plugins. People without those plugins hear the song as you made it.
- **Freeze:** Play a heavy track from a recording of itself to save processing power. Editing the track unfreezes it.
- **SoundFont drum kits play as drums:** SoundFont (`.sf2`) drum kits in bank 128 now trigger drum sounds instead of piano notes.
- **Mixer:** See every track side by side, with groups, shared reverb and delay, and a level meter for each track.
- **Starting points:** Begin with a beat that already plays, a voice recording or an empty song instead of a blank page.
- **Uses your processor:** Heavy songs and exports are spread over several cores, and the app tells you when the computer cannot keep up.
- **Takes:** Record a part several times in a loop, then pick the best take for each moment.
- **Loudness meter:** Shows how loud your song is next to Spotify and YouTube, in LUFS and in plain words.
- **MIDI keyboards:** Plug in a MIDI keyboard or controller and play the selected track right away, with velocity, sustain pedal and pitch bend, and record it all.
- **Crossfades, Speed & Pitch:** Blend one audio clip into the next, and change a clip's speed or pitch without changing the other. **Fit to Bars** makes loops line up. Uses Signalsmith Stretch (MIT); the original recording is always kept.
- **Vocal Tune:** New pitch correction (`+Tune`) that runs on the processor, keeps the character of the voice, and goes from **Natural** to **Robot**. Songs made with the older Pitch Correct keep their sound.
- **Pitch Correct stays in time:** The built-in **Pitch Correct** effect of earlier songs now delays its dry signal and reports its latency, so vocals stay locked with your other tracks.
- **Plugin window changes are tracked:** Changes you make inside **VST3** and **LV2** plugin windows now trigger the unsaved-changes prompt before you close or switch projects.

## What it can do

- **Arrange and mix:** Open straight into the **Back Again** demo song (or pick a blank project in **Prefs**). Use the timeline, overview minimap, **Fit** button, **Follow** mode, **Duplicate Track** (`Ctrl+D`), **Track Lock** (`Alt+L`), Mute, Solo, Volume, Pan, and Undo/Redo. A 6-step **Guided Tour** (`Robot Intro`) walks you through the basics.
- **Record and loop:** Use three looping tools: the yellow **Cycle** bar (repeats part of the song), **Looper** overdub (`R`), and per-clip loops (`Ctrl+L`). Record live from a microphone with input gain (`-12` to `+18 dB`), **Monitor**, and latency offset. Play notes on your computer keyboard with the **Typing** strip, mute Tracks 1–9 with `F1–F9`, and keep time with the metronome (**Click**).
- **Play built-in instruments and drums:** Create tracks with a subtractive synth, a **SoundFont** (`.sf2`) player (including bank 128 drum kits), or the **Dual-Bank Drums** sampler. Each drum track keeps **Bank A** and **Bank B** (32 pads) loaded at once, with 6 built-in kits plus custom `kit.json` folders. Press `9` to flip banks, hold `Shift` in **Instrument & FX** to peek at the other bank, or click pads with **Rec** on to record live beats.
- **Edit MIDI and audio:** Draw and edit notes in the **Piano Roll** with multi-note selection (`Shift + Drag`), quick mute (`Alt + Drag`), **Solo Sel** (`Ctrl+I`), and drum pad names. Edit audio clips in the waveform view (trim, slip, Clip Gain, non-destructive Reverse, Normalize to `-1.0 dBFS`, **Preview Clip**). Draw track or clip automation (`Linear`, `Step`, `EaseIn`, `EaseOut`, and fade presets). Turn a recording into notes: **Turn Melody into Notes** for humming or a single line, **Turn into Notes (several at once)** for chords.
- **Add effects and clean vocals:** Use the built-in effects (**Filter**, **3-Band EQ**, **Compressor**, **Delay**, **Reverb**, **Drive**, and **Vocal Tune**) on tracks or the **Master** bus. Remove voice noise with **Clean Vocal**, polish voices with **Add Vocal Polish**, or split vocals and instruments after the optional one-time download.
- **Load third-party plugins:** Get good free ones with one click (**Plugins > Get Free Plugins**). Scan and load **CLAP**, **VST3**, and **LV2** instruments and effects without freezing the app. Tweak controls in the built-in dark panel, or open native plugin windows on Linux (**Pop-out UI**). Plugin metadata is cached so projects reopen with live plugins right away.
- **Save portable projects and export:** Projects save as a single self-contained `.alo` v2 ZIP file with bundled audio, cleaned/split audio, and checksums (older `.alo` files and folders still open). Import **WAV**, **FLAC**, **MP3**, **M4A/AAC**, **OGG**, and **MIDI** (`.mid`). Export to **WAV**, **MP3**, **AAC** (`.m4a`/`.aac`), **FLAC**, **MIDI**, or individual track stems (**WAV**). MP3, AAC, and FLAC export need `ffmpeg` on your `PATH`.
- **Customize and automate:** Switch between 3 dark themes (**Logic Graphite**, **Midnight OLED**, **Warm Analog**), save panel layouts, rebind hotkeys in **Prefs > Hotkeys**, and open the in-app manual (`?`). An optional local **AI Bridge** (`127.0.0.1`, off by default, Bearer token, Undo-safe) lets local scripts inspect and edit a live project.

> **Platform note:** Anti-Logic is built and tested on Linux. Windows support is experimental.

## Screenshots

![Timeline and drum editor](docs/images/timeline-and-drums.png)
![Mixer](docs/images/mixer.png)
![Plugin browser](docs/images/plugins-browser.png)

## Recommended Free Plugins *(Optional — Not Bundled)*

Anti-Logic already includes 6 drum kits, built-in synths/FX, and SoundFont support. You can install third-party plugins separately and scan them from **Plugins**:

- **[Surge XT](https://surge-synthesizer.github.io/)** — hybrid synthesizer and effects (`CLAP` / `VST3` / `LV2`)
- **[Dexed](https://asb2m10.github.io/dexed/)** — classic DX7-style FM synthesizer (`CLAP` / `VST3`)
- **[Dragonfly Reverb](https://michaelwillis.github.io/dragonfly-reverb/)** — hall, plate, room, and early-reflection reverbs (`CLAP` / `VST3` / `LV2`)
- **[LSP Plugins](https://lsp-plug.in/)** — EQs, compressors, limiters, delays, and analyzers (`LV2` / `CLAP` / `VST3`, mainly Linux)

## Quick Install (Linux)

```bash
git clone https://github.com/PatchTrail/Anti-Logic.git
cd Anti-Logic
./scripts/install.sh
```

`scripts/install.sh` detects `pacman`, `apt`, `dnf`, or `zypper`, installs missing build and audio packages, installs Rust if needed, copies the CC0 drum kits and downloads GeneralUser GS v2.0.3 into `~/.local/share/anti-logic/bundled/`, builds `anti-logic` and `daw-scan`, and adds a desktop launcher.

Optional flags: `--yes` (skip prompts), `--skip-deps` (manage packages yourself), `--skip-soundfont` (skip the optional ~32 MB SoundFont download).

## Manual Build & Run

```bash
# Optional: download the GeneralUser GS v2.0.3 SoundFont
./scripts/fetch-assets.sh

# Run workspace tests (excluding phase0-spikes)
cargo test --workspace --exclude phase0-spikes

# Build release binaries (anti-logic and daw-scan)
cargo build --release -p daw-ui -p daw-scan

# Launch (optionally open a project)
./target/release/anti-logic
./target/release/anti-logic --open /path/to/MySong.alo

# Export a project to WAV from the command line
./target/release/anti-logic --bounce /path/to/MySong.alo /path/to/output.wav

# Run a headless audio timing check
./target/release/anti-logic --headless-soak 15
```

## Documentation

- [User Manual](docs/USER_MANUAL.md) — plain-language guide to every feature, shortcut, CLI option, and AI Bridge endpoint
- [Neural Worker Guide](docs/neural-worker.md) — optional custom worker setup for stem splitting

## License

Copyright (c) 2026-2027 PatchTrail. Anti-Logic is free software under the **GNU General Public License, version 3 or later**. See [LICENSE](LICENSE) and [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt). Versions up to 3.0.0 were released under the MIT License and stay available under it.

<img src="assets/branding/asio/asio-compatible.png" alt="ASIO Compatible" height="70">

On Windows, Anti-Logic can use ASIO® drivers. ASIO is a registered trademark of Steinberg Media Technologies GmbH. To build with it, run `cargo build --release -p daw-ui -p daw-scan --features daw-ui/asio` with LLVM installed and `CPAL_ASIO_DIR` pointing to Steinberg's ASIO SDK 2.3.4, which is used under the GPLv3.


- The bundled Acoustic and Electronic drum kits are CC0 1.0 (public domain), generated by `scripts/generate-drum-kits.py`.
- **GeneralUser GS v2.0.3** is not committed to this repository; `scripts/fetch-assets.sh` downloads it locally with its license (`GeneralUser-GS-LICENSE.txt`).
- **Clean Vocal** uses DeepFilterNet (MIT / Apache-2.0) and `tract` (MIT / Apache-2.0). Optional vocal/instrument separation downloads PyTorch, Demucs, `julius`, and `soundfile` only when you click **Install** in **Prefs > Advanced / AI**.
- **Voice models** are downloaded from where they are published and are not part of this repository: **Kim**, the standard one, is [Mel-Band RoFormer by Kimberley Jensen](https://huggingface.co/KimberleyJSN/melbandroformer) (MIT). **Viperx**, an optional alternate, is a BS-RoFormer by Viperx whose maker has not published a license; it is downloaded only if you choose it.
