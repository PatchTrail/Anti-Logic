# Anti-Logic User Manual (v1.9.1)

Welcome to **Anti-Logic** — a free, open-source, keyboard-first native DAW inspired by Logic Pro's dark studio workflow. No expensive MIDI hardware required.

> **Platform Status**
> - **Linux (`x86_64`):** Actively developed and tested on PipeWire (`48 kHz / 128f`), Wayland/XWayland, CLAP, and VST3.
> - **Windows (`x86_64`):** **Experimental / Untested** — automatically compiled via GitHub Actions on each release tag; no Windows hardware is available for manual QA yet. Feedback and bug reports are welcome!
> - **macOS:** Not currently targeted.

---

## 1. Layout Overview

Anti-Logic is organized into a single dark studio window:

- **Top Control Bar:**
  - **Left:** Project actions (`New`, `Open`, **`Recent`**, `Save`, **`.alo`**, `Import Audio`, `Bounce WAV`), `Undo`/`Redo`, and **`Plugins (N)`** (CLAP & VST3 browser). Saved `.alo` files are self-contained ZIP archives containing `manifest.json`, `project.json`, embedded `assets/`, and future `neural_cache/` with zero stray files beside your song (legacy v1 plain-JSON `.alo` files and `project.json` folders still open automatically).
  - **Center:** Transport (`Rewind`, `Stop`, `Play/Pause`, `Record`, `Cycle`, **`Click`** metronome) + recessed **LCD** (`POSITION`, `TEMPO`, `SIG`, `CPU / XR`, live `NOTE`).
  - **Right:** Musical Typing Octave (`O-`/`O+`), Velocity (`V-`/`V+`), **`Looper`** strip toggle, **`Keys`** strip toggle, **`!`** Panic (All-Notes-Off), **`Guide`** in-app manual, and Inspector toggle.
- **Left Inspector:** Track selector, **`+ Add Track...`**, track name, **`Instrument`** switcher, Mute (`M` blue) / Solo (`S` yellow), Volume fader, Pan slider, and 16-segment **Master Output** LED meter.
- **Center Timeline:**
  - **Overview Minimap** (Adobe Audition-style): shows the entire song at once. Drag to jump the viewport, right-click to seek the playhead.
  - **Toolbar:** **`Del Clip`**, **`Fit`**, zoom `-`/`+`, and **`Hide Editor` / `Editor`**.
  - **Scrollable Tracks:** Scroll mouse wheel over the timeline to scroll down through tracks while the editor dock stays open.
- **Bottom Editor Dock:** Three tabs — **`Piano Roll`**, **`Automation`**, and **`Instrument & FX`** — resizable via draggable splitters and dockable/undockable/minimizable.
- **Bottom Strips (collapsible):** **`Looper`** groovebox bar and **`Keys`** live QWERTY keyboard visualizer.

---

## 2. Working With Tracks & Clips

- **Add a track:** Click **`+ Add Track...`** at the top of the Inspector (Subtractive Synth, Acoustic Drums, Electronic Drums, SoundFont Player, Audio Track, or any scanned CLAP/VST3 instrument).
- **Switch an instrument:** Select a track and pick a new entry from **`Instrument`** — clips, volume, pan, automation, and effects stay intact.
- **Create a clip:** Click an empty lane on the Timeline (snaps to the bar grid).
- **Move a clip:** Drag it horizontally.
- **Clip Context Menu:** **Right-click** any clip for **`Edit in Piano Roll`**, **`Convert Melody to MIDI`** *(CPU-only `YinPitchDetector` on audio clips)*, **`Duplicate`**, **`Split at Playhead`**, **`Quantize`**, or **`Delete Clip`**. Fast deletion stays available via **`Delete` / `Backspace`** or **`Del Clip`** (all undoable).

---

## 3. Instruments, Drum Kits & Numpad Controls

- **Melodic Typing Keyboard (`A–;` + `W,E,T,Y,U,O,P`):** Plays the selected track live. `Z`/`X` shifts octave, `C`/`V` shifts velocity. Toggle **`Keys`** to see live lit keycaps and click keys to audition.
- **16-Pad Drum Sampler (Auto-Framed on Drum Tracks):**
  - Selecting a drum track locks the Piano Roll to MIDI `36–51` with real pad names and shifts Musical Typing to `Oct 2` (restoring your melodic octave when leaving).
  - **`1–8` / `Numpad 1–8`** → Pads `1–8`.
  - **Hold `Numpad .` + `1–8` / `Numpad 1–8`** (or **`Shift + 1–8`**) → Pads `9–16`. *(Holding `Numpad .` avoids Linux `Shift+NumLock` quirks where `Numpad 1` becomes `End`.)*
  - **`9` / `Numpad 9`** → Flip active bank (**Bank A `36–51` ↔ Bank B `52–67`**) with zero audio cuts or Undo entries.
  - **Hold `Shift` inside `Instrument & FX`** → Momentarily peek the companion bank across both the 16-pad grid and bottom `Keys` strip; release `Shift` to snap straight back!
  - **`A:` / `B:` Kit Dropdowns:** Independently assign any of the 6+ drum kits (`Acoustic`, `Electronic 808/909`, `Lo-Fi Dusty`, `Synthwave / Gated`, `Trap / Sub 808`, `Percussion / Brush`, or custom `kit.json` folders) to Bank A and Bank B inside `Instrument & FX`. Both stay hot in RAM with bank-isolated choke groups.
  - **`F1–F9`** are reserved for live track mutes (never drums).
- **SoundFont Player (GS):** Reads real presets (`bank`, `program`, `name`) directly out of any loaded `.sf2` file.
- **Settings (`Settings` button in topbar):** Configure Sample Rate (`44.1 / 48 / 96 kHz`), Buffer Size (`64–1024`), Default Export Folder, custom CLAP/VST3 search folders, and Saved Workspace Layouts (`config.json` or portable `anti-logic-portable.json` next to the binary).
- **Time Signature:** Click the **`SIG`** readout in the LCD to cycle `4/4`, `3/4`, `6/8`, `5/4`, `7/8`, `2/4`.
- **CLAP & VST3 Plugins:**
  - Click **`Plugins`** to open the unified browser (`CLAP` and `VST3` badges).
  - Searchable dark parameter Controls view lives inside `Instrument & FX`.
  - On Linux, click **`Pop-out UI`** to open the plugin's native X11 editor inside Anti-Logic's dark wrapper header bar (`Controls`, `Save`, `Pin`, `X`).
  - *Windows note:* Native X11 pop-out windows are Linux-only; Windows CI builds support audio, state save/restore, and the dark Controls View.

---

## 4. Piano Roll & Automation

- **Piano Roll:**
  - **Add / Move / Resize / Delete / Mute:** Click empty grid = add note; drag body (or any note inside a multi-selection) = move; drag right edge = resize; right-click = delete; middle-click = mute/unmute.
  - **Marquee Selection (`Shift + LMB Drag`):** Draw a blue box around multiple notes (`Shift + click` toggles individual notes). Move the whole group, click **`Mute (N)`** / **`Del (N)`** (or press **`Delete`** / **`Backspace`**), or press **`Esc`** to clear.
  - **Quick Mute Sweep (`Alt + LMB Drag`):** Draw an amber box over notes to mute them all (or unmute them if already muted) in one undoable edit.
  - **Note Isolation (`Solo Sel` / `Ctrl + I`):** Non-destructively previews *only* the highlighted notes inside that clip without modifying saved mute flags or bounces. Non-isolated notes dim visually until `Solo Sel` is toggled off or selection clears.
  - **Independent Zoom, Horizontal Scroll & Playhead Follow:** Use **`-` / `+` / `Fit`** (or **`Ctrl + Wheel`** horizontal, **`Alt + Wheel`** vertical pitch-span zoom) without affecting Timeline zoom. Pan left/right across long clips with **`Shift + Wheel`**, horizontal trackpad scroll, or the draggable **bottom horizontal scrollbar**. Toggle **`Follow`** in both the **Timeline** and **Piano Roll** toolbars to auto-follow the playhead during playback. Click/drag the top mini-ruler to scrub the playhead directly.
- **Automation:** Pick a Target (Gain, Pan, synth/FX/plugin parameter) and Curve (`Linear`, `Step`, `EaseIn`, `EaseOut`). Click to add nodes, drag to reshape, right-click to delete.

---

## 5. Live MIDI Looper & Metronome

- **Metronome (`Click`):** Available directly in the main topbar transport cluster (beat 1 accented, sample-accurate zero-allocation synthesis). Also mirrored inside the `Looper` bar.
- **Looper Bar (`Looper` button or press `R`):**
  - **`R`:** Arm live loop-overdub recording (creates/uses a loop clip spanning `1/2/4/8` bars). Press **`R`** again to stop recording while playback keeps looping seamlessly.
  - **`Space`:** Play / Pause.
  - **`Q`:** Quantize active loop clip notes to `1/16`.
  - **`Shift + R`** (or **`Clear`**): Wipe notes from the active loop clip (undoable).
  - **`Free Loop`** (or **right-click the yellow Cycle bar**): Disable and clear the loop range. Drag the bar's left/right edges to resize (bar-snapped) or drag its body to slide the range along the Timeline.
  - **`F1–F9`:** Live Mute/Unmute pads for Tracks `1–9`.

---

## 6. Keyboard Shortcuts Summary

| Key | Action |
| --- | --- |
| `Space` | Play / Pause |
| `R` | Arm / stop Live Loop Overdub |
| `Shift + R` | Clear active clip notes |
| `Q` | Quantize active clip (`1/16`) |
| `Delete` / `Backspace` | Delete selected clip |
| `F1–F9` | Toggle Mute on Tracks `1–9` |
| `A–;` / `W,E,T,Y,U,O,P` | Musical Typing keyboard |
| `Z` / `X` | Octave Down / Up |
| `C` / `V` | Velocity Down / Up |
| `1–8` / `Numpad 1–8` | Drum Pads `1–8` |
| `Numpad .` + `1–8` (or `Shift + 1–8`) | Drum Pads `9–16` |
| `9` / `Numpad 9` | Switch Acoustic ↔ Electronic Kit |

---

## 7. Command-Line Options

```bash
anti-logic --open /path/to/ProjectFolder
anti-logic --bounce /path/to/ProjectFolder /path/to/output.wav
anti-logic --headless-soak 15
```

- **Export Audio (`Bounce` button):** Choose **WAV** (float32), **MP3** (`320 kbps`), **AAC** (`.m4a` or `.aac`, `256 kbps`), or **FLAC** by selecting the file extension in the Save dialog. Uses your configured Default Export Folder when set. *(MP3/AAC/FLAC require `ffmpeg` on `PATH`.)*

Plugin discovery runs out-of-process via `daw-scan`:
- Linux: `~/.clap`, `/usr/lib/clap`, `CLAP_PATH`, `~/.vst3`, `/usr/lib/vst3`, `VST3_PATH`.
- Windows: `%COMMONPROGRAMFILES%\CLAP`, `%COMMONPROGRAMFILES%\VST3`, `%LOCALAPPDATA%\Programs\Common\{CLAP,VST3}`.
