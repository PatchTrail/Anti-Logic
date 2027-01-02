# Anti-Logic Architecture

Anti-Logic is a native Rust Digital Audio Workstation split cleanly across six workspace crates so the real-time audio engine stays lock-free, allocation-free, and testable without a GUI or audio device.

## Workspace Crates

| Crate | Role |
| --- | --- |
| `daw-core` | Pure data model (`Project`, `Track`, `Clip`, `MidiNote`, `Device`, `AutomationLane`, `TempoMap`, `UndoStack`), `.json` round-trip, validation invariants. |
| `daw-engine` | Device-free real-time DSP engine (`AudioEngine`, `ArrangementSnapshot`, `SubtractiveSynth`, `DrumSampler` 32-pad dual-bank, `BuiltinEffectDsp`, `YinPitchDetector` / `PitchCorrect` FX, PDC delay compensation, `clip_fade_gain`). |
| `daw-audio` | `cpal` / PipeWire (Linux) and WASAPI (Windows, *experimental / untested*) stream host with SPSC `rtrb` command, telemetry, and retired-object queues. |
| `daw-plugins` | `CLAP` (`clack-host`), `VST3` (`vst3-host`), and `LV2` (`liblilv-0` on Linux) hosting with real transport tempo/position/time-signature updates across all three formats, control-port + `state:interface` save/restore, latency reporting, and unified dark X11 editor wrapper chrome. |
| `daw-scan` | Out-of-process plugin scanner executable so misbehaving third-party plugins cannot crash the DAW. |
| `daw-ui` | `iced 0.14` (`wgpu` + `canvas`) desktop app (`anti-logic`): slim `main.rs` entrypoint + cohesive `app_devices.rs`, `app_io.rs`, `app_tracks.rs`, `app_canvas.rs` modules; timeline + minimap, piano roll, automation, smart controls, `.alo` v2 ZIP archive I/O, `.mid` I/O, stem bounce, rolling autosave recovery, `keymap.json`, themes + `theme.json` export, `+Chords`, and optional `Models Folder` registry. |

## Real-Time Safety Rules

1. **Zero heap allocation or deallocation in `process_block`:**
   - All live DSP processors (`Synth`, `Drums`, `Effect`, `SoundFont`, `External`) stay boxed inside `DeviceDsp` so live `InstallProcessor` swaps and retirement move pointers only.
   - Removed tracks and devices reclaim their preallocated slots (`32` tracks, `64` devices) inside `install_snapshot_rt` and send retired DSP objects back to the main thread over `retired_tx`.
   - Verified in CI by `cargo test -p daw-engine --features rt-check --test rt_check` using `assert_no_alloc::AllocDisabler`.
2. **Undo/Redo consistency:** `TaktApp::hydrate_missing_devices()` tracks `(DeviceId, kind_tag)` across Undo/Redo and rebuilds any restored device's live processor before pushing the snapshot — without interrupting untouched tracks.
3. **Sample-rate fidelity:** `TaktApp` reads the negotiated stream rate from `AudioHost::info().sample_rate` and passes it uniformly into snapshot compilation, DSP creation, plugin activation, audio decoding, and tick math. Covered at both the engine level (`daw-engine`) and app/decode/snapshot level (`app_devices::tests::app_snapshot_and_audio_decode_match_at_44100_and_96000`).

## Persistence & Recovery

- **Self-contained `.alo` v2 ZIP archives:** bundle `manifest.json`, `project.json`, `assets/`, and future `neural_cache/` with per-file FNV-64 validation and zip-slip rejection; zero stray sidecar folders beside saved files.
- **Autosave & recovery:** writes `RecoveryEnvelope` (`project`, `project_folder`, `alo_file`) plus 5 rolling `.bak` snapshots strictly under `<data_dir>/anti-logic/autosave/`, and stores runtime session working folders (`assets/`, `neural_cache/`) persistently under `<data_dir>/anti-logic/anti-logic-sessions/` (not `/tmp`) so unsaved recordings and imports survive reboots. On startup, unreferenced session folders older than 14 days are safely pruned while keeping every folder referenced by `recovery.json` or `recovery.bak.1..5`. Reloads audio assets and SoundFonts on recovery.
- **Unsaved-changes guards:** `New Project`, `Open`, `Open Recent`, and OS window close share a single modal (`Save & Continue/Quit`, `Discard & Continue/Quit`, `Cancel`).

## Optional Neural Models Strategy

Pretrained neural weights are **never committed to git**. Users may configure an optional `Models Folder` in **Settings** (`neural_models.rs`). Priority open-source targets:

1. **Music Stem Separation:** `Demucs` (`htdemucs`, `htdemucs_ft`, `htdemucs_6s`, MIT repo; research-weights caveat).
2. **Turn into Notes (several at once):** `Basic Pitch` (`spotify/basic-pitch`, Apache-2.0), run by the app itself (`poly_notes.rs`); the 230 KB model is downloaded on first use and checked.
3. **CPU Vocal Pitch Tracking:** `FCPE INT8` (`CNChTu/FCPE`, MIT) behind `daw_engine::PitchDetector`.
4. **Optional GPU / Other:** `CREPE` (MIT), `RMVPE` (Apache-2.0 code caveat), `NAM` (MIT).

All future GPU-rendered outputs cache inside `neural_cache/` inside the `.alo` v2 archive so systems without a GPU play back identically.

## Remaining Future Milestones

- Optional ready-made ONNX Runtime backend inside the worker bridge (CLI protocol & `neural_cache/` `.alo` v2 integration now shipped in `neural_worker.rs`).
- First-Run interactive Spotlight Tutorial *(intentionally deferred until requested)*.
