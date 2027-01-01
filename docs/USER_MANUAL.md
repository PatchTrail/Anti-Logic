# Anti-Logic User Manual

Anti-Logic is a native Rust digital audio workstation inspired by Logic Pro's dark-charcoal single-window studio workflow.

---

## 1. Getting Started & Interactive Guided Tour

- Launch Anti-Logic to open straight into **`Back Again`** (`117 BPM`, original electro-funk demo — press **`Space`** to play).
- On first launch (or anytime via **`?` → `Replay Tour`** or **`Prefs` → `Replay Tour`**), Anti-Logic offers a 6-step **interactive Guided Tour** using **`Robot Intro`** (`122 BPM`, French-house starter):
  1. Press **`Space`** to play.
  2. Select `House Drums` or `French Chords` and press **`Ctrl+L`** (per-clip loop without locking the playhead).
  3. Click **Duplicate Track** (copy icon / **`Ctrl+D`**) to clone a track and swap its instrument/preset.
  4. Select `Lead Keys`, press **`R`** (`LOOP REC`), jam on your QWERTY keyboard, stop with **`R`**, then loop your recorded clip with **`Ctrl+L`**.
  5. Flip dual-bank drums (**`9`**) or lock a track with the padlock (**`Alt+L`**).
  6. Explore **`Plugins`**, **`Prefs`** (folders + click-to-rebind hotkeys), and **`?`**.
- Experienced users can click **`Skip · Setup Folders`** to jump straight to `Prefs` and configure custom plugin & export folders.

---

## 2. Studio Layout & Navigation

- **Top Control Bar & LCD:** Live `Bar.Beat.Tick` position, editable `BPM`, time signature (`4/4`, `3/4`, `6/8`, `5/4`, `7/8`, `2/4`), CPU/xrun readout, and fixed-height single-line **`NOTE`** indicator.
- **Left Inspector & Channel Strip:** Track list, `+ Add Track...`, track rename, instrument switcher, **Duplicate Track**, **Lock / Unlock**, Delete, `M` (Mute, blue), `S` (Solo, yellow), `Mic` arm, Volume, Pan, and 16-segment Master Output peak meter.
- **Timeline & Overview Minimap:** Click/drag the minimap to jump anywhere across long songs (right-click to seek). Click **`Fit`** to frame the entire arrangement.
- **Timeline Scrolling:** Plain mouse wheel scrolls strictly **vertically**. Hold **`Shift + Wheel`** (or use horizontal trackpad scroll) to pan **horizontally**. Hiding the bottom editor clamps vertical scroll cleanly.
- **Docking & Themes:** Drag panel splitters, **Undock** panels to float them, **Minimize** to collapse to the dock rail, save named **Workspace Layouts**, and switch between `Logic Graphite`, `Midnight OLED`, and `Warm Analog` (or export `theme.json`).

---

## 3. Tracks, Uniformity & Track Lock

- **Multiple tracks of any instrument:** Add as many Subtractive Synth, Acoustic/Electronic Drums, SoundFont (GS), Audio, or CLAP/VST3/LV2 tracks as you need — names auto-number cleanly (`GeneralUser GS`, `GeneralUser GS 2`, etc.).
- **Shared SoundFont RAM reuse:** Adding multiple GeneralUser GS tracks reuses the already-loaded 32 MB `.sf2` asset instead of loading duplicate copies.
- **Duplicate Track (`Ctrl+D` / Copy icon):** Clones the track's instrument, preset, clips (including loop state & fades), FX chain, and remapped automation so you can quickly turn a copied piano into an organ or layer synths.
- **Track Lock (`Alt+L` / Padlock icon):** Protects finished tracks against accidental delete, clip move/trim/split/fade/loop edits, Piano Roll edits, and quantize/clear — while keeping playback, Mute, Solo, selection, and unlocking available.

---

## 4. Looping Explained (3 Distinct Tools)

| Tool | Scope | Behavior |
|---|---|---|
| **Global Yellow Cycle Bar** | Entire song section | Playhead jumps back at the end of the yellow bar. Drag edges to resize, body to slide, right-click or click **`Free Loop`** to clear. |
| **`LOOP REC [R]`** | Live MIDI overdub | Overdubs notes into the active clip inside the Cycle range (preserves any existing loop range). Press **`R`** again to stop recording while playback keeps looping. |
| **Per-Clip Loop (`Ctrl+L`)** | One MIDI or Audio clip | Repeats *just that clip* forward until the next clip on the track or song end — **even when Cycle is OFF**, so the playhead keeps moving freely! Shows dimmed/notched ghost repeats and a teal loop badge on the track header. |

*(Plain `L` remains mapped to `D+1` in Musical Typing, so Per-Clip Loop defaults to `Ctrl+L` and can be remapped in `Prefs`.)*

---

## 5. Dual-Bank 32-Pad Drum Sampler

Every drum track preloads **Bank A (`MIDI 36–51`)** and **Bank B (`MIDI 52–67`)** simultaneously with **bank-isolated choke groups**:
- Pair any of the **6 built-in kits** (`Acoustic`, `Electronic 808/909`, `Lo-Fi`, `Synthwave`, `Trap`, `Percussion`) or custom `kit.json` folders on **`A:`** and **`B:`** inside `Instrument & FX`.
- **`9` / `Numpad 9`:** Flip active bank (`Bank A` ↔ `Bank B`).
- **Hold `Shift`** inside `Instrument & FX`: Momentarily peek the opposite bank across the 16-pad grid and bottom `Keys` strip.
- **`1–8` / `Numpad 1–8`:** Play Pads 1–8 of the visible bank.
- **`Numpad .` + `1–8`** (or `Shift + 1–8`): Play Pads 9–16 of the visible bank.

---

## 6. Piano Roll, Automation & Clip Tools

- **Piano Roll:** Click empty grid to add notes, drag to move, drag right edge to resize, right-click to delete, middle-click to mute.
- **Marquee, Quick Mute & Isolation:** `Shift + LMB` drag selects multiple notes (`Delete`/`Mute`/`Esc`); `Alt + LMB` drag sweeps amber to quick-mute; **`Ctrl+I`** (`Solo Sel`) isolates selected notes non-destructively.
- **Zoom & Scrub:** `-` / `+` / `Fit`, `Ctrl + Wheel` (horizontal zoom), `Alt + Wheel` (row span), `Shift + Wheel` or bottom scrollbar (pan), independent **`Follow`** toggles in both Timeline and Piano Roll.
- **Right-Click Any Clip:** `Loop Clip (Ctrl+L)`, `Edit in Piano Roll`, `Duplicate`, `Split at Playhead`, `Quantize`, independent Fade In / Fade Out curves, `Convert Melody to MIDI (CPU)`, optional Demucs stem split / Basic Pitch MIDI, or `Delete Clip`.
- **Automation:** Curves (`Linear`, `Step`, `EaseIn`, `EaseOut`) plus one-click `Fade In`, `Fade Out`, `Swell`, and `Clear` presets for Track Gain, Pan, Synth, FX, and plugin parameters.

---

## 7. Built-In FX, Master Bus & Live Mic Recording

- **7 Built-In Effects:** Filter, 3-Band EQ, Compressor, Delay, Reverb, Drive, and real-time **`Pitch Correct` (`+Tune`)** with `Key`, `Scale`, `Retune ms`, and `Mix`. Small-range controls display 2-decimal precision.
- **Master Bus FX:** Toggle `Track` ↔ `Master` inside `Instrument & FX`.
- **Panic (`!`):** Releases stuck notes across built-in synths and all CLAP/VST3/LV2 plugins (also triggered automatically on focus loss).
- **Live Mic Recording:** Click **`Mic`** in the Timeline toolbar to select an input device, set Input Gain (`-12..+18 dB`), enable headphone-safe **`Mon`** (routes live through the armed track's insert FX chain), and watch the live crimson waveform preview. Tune alignment via **`Prefs` → `Mic Latency Offset` (`-100..+100 ms`)**.

---

## 8. Plugins (CLAP, VST3 & LV2) & Recommended Free Suite

- Click **`Plugins`** to run a **non-blocking background scan** across standard paths plus your custom directories in `Prefs`. Filter by `All` / `CLAP` / `VST3` / `LV2` or search by name/vendor/URI.
- Tune parameters in the dark Controls view or pop out native X11 editors on Linux (LV2 `ui:X11UI` + `state:interface` property save/restore).
- **Recommended Free Plugins *(optional — not bundled)*:**
  - [Surge XT](https://surge-synthesizer.github.io/) (`CLAP` / `VST3` / `LV2`)
  - [Dexed](https://asb2m10.github.io/dexed/) (`CLAP` / `VST3`)
  - [Dragonfly Reverb](https://michaelwillis.github.io/dragonfly-reverb/) (`CLAP` / `VST3` / `LV2`)
  - [LSP Plugins](https://lsp-plug.in/) (`LV2` / `CLAP` / `VST3`, primarily Linux)

---

## 9. Hotkey Remapping (`Prefs` → `Keyboard Shortcuts`)

Open **`Prefs`**, click **`Rebind`** next to any action, and press the key or chord you want (e.g., `Ctrl+Shift+L`, `F10`, `P`). Press **`Esc`** to cancel. Bindings save automatically to `keymap.json`, detect conflicts immediately, and sync live into the in-app **`?`** Manual.

Default global bindings:
- `Space` — Play / Pause
- `R` — Record / Loop Overdub (`Shift+R` clears active loop clip)
- `Ctrl+L` — Loop Selected Clip
- `Q` — Quantize Active Clip
- `Ctrl+D` — Duplicate Track
- `Alt+L` — Lock / Unlock Track
- `Ctrl+Z` / `Ctrl+Y` — Undo / Redo
- `Ctrl+S` — Save Project
- `Alt+M` / `Alt+S` — Toggle Selected Track Mute / Solo
- `Alt+K` — Toggle Metronome
- `Delete` — Delete Selected Note / Clip
- `F1–F9` — Live Track Mute Pads (Tracks 1–9)
- `A–L, W/E/T/Y/U/O/P` — Musical Typing (`Z`/`X` octave, `C`/`V` velocity)

---

## 10. Projects (`.alo` v2), Export & CLI

- **`.alo` v2 Archives:** Single self-contained ZIP bundling `manifest.json`, `project.json`, embedded `assets/`, and `neural_cache/` with FNV-64 checksums (legacy v1 `.alo` and folder projects still open cleanly).
- **Persistent Recovery:** Autosaves and unsaved mic/import session folders live in your user app-data directory (never `/tmp`), surviving reboots with safe 14-day stale pruning.
- **Export:** WAV (float32), MP3 (320k), AAC (256k), FLAC, MIDI (`.mid`), and individual track stems.
- **CLI Commands:**
  - `anti-logic --open /path/to/MySong.alo` (or pass `MySong.alo` directly)
  - `anti-logic --bounce /path/to/MySong.alo /path/to/output.wav`
  - `anti-logic --headless-soak 5`
  - `daw-scan --all`
