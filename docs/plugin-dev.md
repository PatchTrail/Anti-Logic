# Anti-Logic Developer & Customization Specification

This document describes every open, user-editable contract supported by **Anti-Logic** so users and plugin authors can extend instruments, kits, shortcuts, themes, and optional neural packs cleanly without modifying application code.

---

## 1. Plugin Hosting (`CLAP` & `VST3`)

- **Discovery:** Anti-Logic scans plugins out-of-process via the companion `daw-scan` binary so crashing plugins never take down the DAW.
- **Custom Search Folders:** Configured under **Settings** or directly in `config.json`:
  - `custom_clap_paths`: array of directory paths searched for `*.clap` bundles.
  - `custom_vst3_paths`: array of directory paths searched for `*.vst3` bundles.
- **Linux Editor Wrapping:** Native X11/XWayland editors are embedded inside Anti-Logic's dark graphite chrome (`x11_wrapper.rs`) with a unified header showing track name, plugin name, and accent bar.
- **Transport:** CLAP processors receive a `TransportEvent` per audio block containing `tempo`, `song_pos_beats`, `song_pos_seconds`, `bar_start`, `bar_number`, and `IS_PLAYING`.
- **Missing Plugins:** If a project references a plugin ID that is not installed on the current system, its saved opaque state bytes and parameter values are **preserved intact** and a warning card is shown in **Instrument & FX**.
- **Future Formats:** LV2 hosting (`lilv`) is planned for a later milestone once audio-input recording is added.

---

## 2. Custom Drum Kits (`kit.json`)

Custom drum kits live in `<data_dir>/anti-logic/kits/<kit-id>/kit.json` (16 pads per bank; Bank A uses MIDI notes `36..=51`, Bank B uses `52..=67`):

```json
{
  "id": "my-lofi-kit",
  "name": "My Lo-Fi Kit",
  "category": "Lo-Fi",
  "description": "Warm vinyl one-shots",
  "pads": [
    {
      "index": 0,
      "name": "Kick",
      "file": "kick.wav",
      "gain_db": 0.0,
      "pan": 0.0,
      "tune_semitones": 0.0,
      "choke_group": null
    }
  ]
}
```

- Choke groups are **bank-isolated** (`Bank A` chokes never cut `Bank B` tails).
- Any missing pad sample falls back cleanly to silence without breaking project loading.

---

## 3. Remappable Shortcuts (`keymap.json`)

Stored beside `config.json` at:
- Linux: `$XDG_CONFIG_HOME/anti-logic/keymap.json` (default `~/.config/anti-logic/keymap.json`)
- Windows: `%APPDATA%\anti-logic\keymap.json`
- Portable mode: next to `anti-logic-portable.json`

Example:
```json
{
  "bindings": {
    "PlayPause": "Space",
    "RecordLoop": "R",
    "QuantizeClip": "Q",
    "Undo": "Ctrl+Z",
    "Redo": "Ctrl+Y",
    "Save": "Ctrl+S",
    "ToggleMute": "Alt+M",
    "ToggleSolo": "Alt+S",
    "ToggleMetronome": "Alt+K",
    "DeleteSelected": "Delete"
  }
}
```

Supported modifiers: `Ctrl`, `Shift`, `Alt`. Supported named keys: `Space`, `Delete`, `Backspace`, `Enter`, or single characters.

---

## 4. Theme Presets & `theme.json`

Anti-Logic ships 3 built-in palettes selectable in **Settings**:
- `LogicGraphite` (default dark neutral studio charcoal)
- `MidnightOled` (deep obsidian contrast)
- `WarmAnalog` (subtle espresso/amber hardware console)

Users may optionally place a `theme.json` next to `config.json` to override core palette colors using RGB floats in `0.0..=1.0`:

```json
{
  "name": "Custom Studio",
  "background": [0.09, 0.09, 0.11],
  "text": [0.92, 0.92, 0.94],
  "primary": [0.22, 0.56, 0.98],
  "success": [0.20, 0.78, 0.40],
  "warning": [0.92, 0.73, 0.18],
  "danger": [0.89, 0.26, 0.29]
}
```

---

## 5. Self-Contained `.alo` v2 Project Archive

A `.alo` v2 file is a standard ZIP archive (`PK\x03\x04`, deflate) with **no stray sidecar folders**:

```
song.alo
├── manifest.json       # format, format_version=2, app_version, project_checksum_fnv64, embedded_assets
├── project.json        # validated daw_core::Project schema
├── assets/             # embedded audio WAV/FLAC/MP3 and referenced assets
└── neural_cache/       # cached rendered stems/outputs from optional GPU models
```

Security & integrity checks enforced on load:
- Rejects zip-slip (`..`), absolute paths, backslashes, and drive prefixes.
- Verifies per-file FNV-64 checksums against raw UTF-8 bytes (immune to float re-parse drift).
- Remains backwards-compatible with v1 plain-JSON `.alo` files and legacy `project.json` folders.
- Autosave (`recovery.json` + rolling `recovery.bak.1..5`) stays strictly inside `<data_dir>/anti-logic/autosave/`, with persistent session folders under `<data_dir>/anti-logic/anti-logic-sessions/` so unsaved recordings/imports survive a reboot.

---

## 6. Optional Neural FX & Model Packs (`model.json`)

Anti-Logic never commits pretrained neural weights into git. Users may point **Settings -> Models Folder** at a local directory containing `model.json` manifests alongside `.onnx` / `.nam` weights:

```json
{
  "id": "fcpe-cpu",
  "name": "FCPE Pitch Tracker (INT8)",
  "task": "pitch_detection",
  "backend": "cpu_onnx",
  "file": "fcpe_int8.onnx",
  "sha256": "<hex>",
  "license": "MIT",
  "notes": "Permissive MIT weights; fits behind daw_engine::PitchDetector."
}
```

Any audio/MIDI generated with optional GPU models is intended to be cached inside `neural_cache/` inside the `.alo` archive so systems without a GPU play back the project identically.
