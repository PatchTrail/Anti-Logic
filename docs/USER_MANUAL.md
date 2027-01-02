# Anti-Logic User Manual

Anti-Logic is a music-making app (DAW) for Linux, written in Rust. This guide uses plain language so you can start making music right away.

---

## 1. Getting Started & Guided Tour

- When you open Anti-Logic, it loads the demo song **`Back Again`** (`117 BPM`). Press **`Space`** to play or pause.
- To start with an empty project next time, open **`Prefs` > `Audio & Theme`** and change **`Startup Project`** to **`Blank Project`**.
- On first launch, Anti-Logic offers a 6-step **Guided Tour** on **`Robot Intro`** (`122 BPM`). You can replay it anytime from **`?` > `Replay Tour`** or **`Prefs` > `Hotkeys` > `Replay Tour`**.
  1. Press **`Space`** to play.
  2. Select `House Drums` or `French Chords` and press **`Ctrl+L`** to loop that clip.
  3. Click **Duplicate Track** (**`Ctrl+D`**) to copy a track and try a new sound.
  4. Select `Lead Keys`, press **`R`** (`LOOP REC`), play notes on your keyboard, press **`R`** to stop recording, then press **`Ctrl+L`** to loop your clip.
  5. Flip drum banks (**`9`**) or lock a track (**`Alt+L`**).
  6. Open **`Plugins`**, **`Prefs`**, and **`?`**.
- Click **`Skip · Setup Folders`** if you want to go straight to **`Prefs`** to set your folders.

---

## 2. Studio Layout & Moving Around

- **Top Bar & LCD:** Shows your song position (`Bar.Beat.Tick`), tempo (`BPM`), time signature (`4/4`, `3/4`, `6/8`, `5/4`, `7/8`, `2/4`), CPU/audio-glitch (`xrun`) readout, and the last played **`NOTE`**. Open **`File ▾`** to create, open, save, import, or export.
- **Left Inspector & Selected Track:** Lists your tracks. Use `+ Add Track...`, rename tracks, swap instruments, **Duplicate**, **Lock**, delete, Mute (**`M`**, blue), Solo (**`S`**, yellow), **Mic** arm, Volume, Pan, and the Master output meter.
- **Timeline & Overview Minimap:** Click or drag the minimap above the timeline to jump to any part of your song (right-click to seek). Click **`Fit`** to see the whole song.
- **Scrolling & Zooming:** Mouse wheel scrolls up and down through tracks. Hold **`Shift + Wheel`** (or swipe horizontally) to scroll left and right. Hold **`Ctrl + Wheel`** to zoom in or out. Turn on **`Follow`** to keep the view moving with the playhead.
- **Panels & Themes:** Drag panel dividers to resize, **Undock** panels to float them, or **Minimize** them to give the timeline more room. Save named layouts in **`Prefs` > `Layouts`**. Switch between **`Logic Graphite`**, **`Midnight OLED`**, and **`Warm Analog`** in **`Prefs` > `Audio & Theme`** (or make your own colours: export a theme file, change it, and choose **`My Own`**).

---

## 3. Tracks, Copying & Track Lock

- **Multiple tracks:** Add as many Subtractive Synth, Acoustic/Electronic Drums, SoundFont (`.sf2`), Audio, or plugin tracks as you need. Repeated names get numbered automatically (for example, `GeneralUser GS 2`).
- **Shared SoundFont memory:** Multiple GeneralUser GS tracks share one loaded `.sf2` file in RAM instead of loading duplicates.
- **Duplicate Track (`Ctrl+D`):** Copies a track with its instrument, preset, clips (including loop state and fades), effects, and automation. This makes it easy to turn a copied piano into an organ or layer sounds.
- **Track Lock (`Alt+L` or padlock icon):** Protects a finished track from accidental deletes, clip moves, trims, splits, fades, loop changes, Piano Roll edits, and recording. Locked tracks still play, and you can still Mute, Solo, select, or unlock them.

---

## 4. Looping (3 Tools)

Anti-Logic has three separate loop tools:

| Tool | What it affects | How it works |
|---|---|---|
| **Global Yellow Cycle Bar** | Whole song section | The playhead jumps back at the end of the yellow bar. Drag the edges to resize, drag the middle to move it, or right-click it / click **`Clear Cycle`** to remove it. |
| **`Looper` / `LOOP REC [R]`** | Live MIDI overdub | Records notes on top of the active clip inside the Cycle range. Press **`R`** again to stop recording while playback keeps looping. |
| **Per-Clip Loop (`Ctrl+L`)** | One MIDI or Audio clip | Repeats just that clip forward until the next clip or the end of the song, even when **Cycle** is off. The playhead keeps moving forward. Ghost repeats appear after the clip. |

*(Plain `L` plays a note in Musical Typing, so Per-Clip Loop uses `Ctrl+L` by default. You can change it in `Prefs` > `Hotkeys`.)*

---

## 5. Dual-Bank 32-Pad Drum Sampler

Each drum track keeps **Bank A (`MIDI 36–51`)** and **Bank B (`MIDI 52–67`)** loaded in RAM at the same time. Hi-hat choke groups stay separate inside each bank, so switching banks never cuts off audio.

- Pick any of the **6 built-in kits** (`Acoustic Drums`, `Electronic (808/909)`, `Lo-Fi Dusty`, `Synthwave / Gated`, `Trap / Sub 808`, `Percussion / Brush`) or custom `kit.json` folders for **`A:`** and **`B:`** inside **`Instrument & FX`** or the Piano Roll toolbar.
- Click the 4×4 pads inside **`Instrument & FX`** to trigger sounds. When playback and recording are on, clicks also record onto an unlocked drum track. The **`Rec`** button in the **DUAL-BANK DRUMS** header stays synced with the top **`Rec`** button.
- **`9` / `Numpad 9`:** Switch between Bank A and Bank B.
- **Hold `Shift`** inside **`Instrument & FX`:** Peek at the other bank while held.
- **`1–8` / `Numpad 1–8`:** Play pads 1–8 of the current bank.
- **Hold `0`, `Numpad 0`, `Numpad .`, or `Shift` + `1–8`:** Play pads 9–16.
- Turn on **Split drum banks** in **`Prefs` > `Hotkeys`** to put Bank A on the number row and Bank B on the numpad at the same time.

---

## 6. Piano Roll, Automation & Audio Clip Editing

- **Piano Roll:** Click empty space to add a note, drag to move it, drag its right edge to resize it, right-click to delete, and middle-click to mute. On drum tracks, rows show pad names instead of piano keys.
- **Selecting and muting:** **`Shift + LMB Drag`** selects multiple notes (group drag, Mute, Delete, or `Esc` to clear). **`Alt + LMB Drag`** sweeps to quick-mute notes. **`Ctrl+I`** (`Solo Sel`) plays only the selected notes without changing saved mute states.
- **Zoom and scroll:** Use `-` / `+` / **`Fit`**, **`Ctrl + Wheel`** (horizontal zoom), **`Alt + Wheel`** (row height/span), **`Shift + Wheel`** or the bottom scrollbar (pan), and the independent **`Follow`** toggle.
- **Automation:** Switch between **Track** and **Clip** scope. Use `Linear`, `Step`, `EaseIn`, or `EaseOut` curves, plus one-click **`Fade In`**, **`Fade Out`**, **`Swell`**, and **`Clear`** presets. Track lanes use exact values by default or **`+Fader`** offset mode. Clip lanes move, copy, and split with the clip.
- **Audio Waveform Editor:** Select an audio clip to trim its edges, slip the audio inside (or `Alt + Drag` on the timeline), drag the yellow line for **Clip Gain**, click **Reverse** (non-destructive), or **Normalize** to `-1.0 dBFS`. Click **`Preview Clip`** to hear just that clip without track volume, pan, automation, or effects.
- **Right-click any clip:** **`Loop Clip (Ctrl+L)`**, **`Edit in Piano Roll`** (MIDI), **`Duplicate`**, **`Split at Playhead`**, **`Quantize`**, fades, **`Normalize (as loud as possible)`**, **`Reset Gain (0.0 dB)`**, **`Turn Melody into Notes`** (built-in CPU pitch tracker that creates a new Synth track), **`Clean Vocal (remove noise)`**, **`Split Vocals / Music`**, **`Split Vocals / Drums / Bass / Other`**, **`Turn into Notes (several at once)`**, or **`Delete Clip`**.

---

## 7. Vocal Cleaning & Splitting

### Clean Vocal (offline, no download, no GPU)

Anti-Logic includes noise removal powered by DeepFilterNet. It runs on your processor (CPU) and works completely offline.

- **From the timeline:** Right-click an audio clip and click **`Clean Vocal (remove noise)`** (uses **Normal** strength).
- **From Instrument & FX:** Select an audio clip to see **`Clean Vocal`** with **`Light`**, **`Normal`**, and **`Strong`** buttons.
- **Hear Before / Hear After:** Your original recording is kept inside the project. Click **`Hear Before`** or **`Hear After`** to compare them and pick the one you like. Switching switches every clip on that track that uses that recording.
- **Add Vocal Polish:** Click **`Add Vocal Polish`** in **`Instrument & FX`** to add a low-cut filter (80 Hz), EQ, and compressor to the track. They are ordinary effects, so you can adjust or remove them anytime.

### Start a New Project

**`File ▾`** offers four starting points: a **Blank Project**, a **Beat** (drums, bass and chords that already play), a **Voice Recording** (two voice tracks with the mic bar open) and a **Song** (empty drum, bass, keys and voice tracks).

### Takes: Record Several Times, Keep the Best Parts

Turn on **Cycle** over the part you want to sing or play, arm the mic and press record. Every round of the loop becomes its own **take**. Recording again over an earlier recording does the same.

1. Click the clip and open **`Instrument & FX`**. The **Take** buttons **1, 2, 3…** switch between the takes.
2. To mix them, put the playhead where you want to change, right-click the clip and choose **`Split at Playhead`**, then click a piece and choose its take. The joins are smoothed by themselves.

All takes stay in the project, so you can change your mind later.

### Crackling Sound

Crackles and short gaps usually mean that the computer could not calculate the sound in time. The level meters do not show this, so Anti-Logic tells you when it happens. In a wide window, the number after the **CPU** percentage counts these dropouts.

- **On Windows with an audio interface:** choose its driver under **`Sound Output`**, as described below.
- Choose a larger **Buffer Size** in **`Prefs` > `Audio & Theme`** and restart the app. 512 is a good start; smaller values are only useful for playing live.
- **Freeze** tracks with many effects.

Heavy songs are spread over several processor cores by themselves, and exports use them too.

### Loudness Meter

**Song loudness**, below the level meter on the left, shows how loud the song is to the ear, in LUFS, measured from the moment you pressed play. Spotify and YouTube play songs at about **-14 LUFS**: louder songs are turned down, so there is nothing to gain from going far above it. The line below tells you in words whether the level is fine. Measuring pauses while the metronome is on. After an export, the loudness of the whole song is shown.

### Sound Output on Windows (ASIO®)

<img src="../assets/branding/asio/asio-compatible.png" alt="ASIO Compatible" height="70">

Anti-Logic normally plays through Windows. If you have an audio interface, its ASIO driver gives you less delay between pressing a key and hearing the note. Install the driver from the maker's website, choose it in **`Prefs` > `Audio & Theme` > `Sound Output`** and restart Anti-Logic.

- While an ASIO driver is in use, other programs may be silent: that is how many of these drivers work.
- The driver can insist on its own buffer size or sample rate. What is really in use is shown in the bottom left.
- The first two outputs of the interface are used. The microphone is still chosen under **`Mic Input`**.
- If the driver does not start, or stops Anti-Logic from starting, Windows sound is used instead and a message tells you so.
- On Linux you do not need this: PipeWire already gives short delays.

ASIO is a registered trademark of Steinberg Media Technologies GmbH.

### MIDI Keyboards & Controllers

Plug in a MIDI keyboard or controller, also while Anti-Logic is running. It connects by itself and plays the **selected track**, or the **armed** one (see below).

- **Record:** Press record as usual. Notes are placed at the moment you pressed the keys, with how hard you played them.
- **Arm a track (the red dot next to `M` and `S`):** That track now gets everything you play, whichever track you select. Without an armed track, the selected one is used. On an audio track, the dot also turns the microphone on and records it there. You can arm one instrument and one audio track together, to sing and play at once.
- **Mod wheel and knobs** are passed on to SoundFonts and plugins. Plugins decide what they do with them: many have a "MIDI learn" function.
- **Sustain pedal** works with every instrument. **Pitch bend** works with the built-in synth, SoundFonts and plugins, and is recorded with the notes. The **Pitch Bend** lane of the Piano Roll shows it: drag to change it, right-click to remove it from the clip.
- **On / Off** and the list of connected devices are in **`Prefs` > `Audio & Theme`**. Some Windows drivers let only one program use a device at a time, so turn it off if another program needs it.
- On Linux and macOS, other programs can send notes to the port named **`Anti-Logic`**.

### Crossfades, Speed & Pitch

- **Crossfade:** Right-click an audio clip and choose **`Crossfade into Next Clip`** to blend it smoothly into the clip after it. Clips that overlap blend over the whole overlap. Clips that only touch, for example after a split, get a short blend from the audio hidden beyond their edges. Drag the fade dots to change it.
- **Speed and Pitch:** Select an audio clip and open **`Instrument & FX`**. **`Speed`** (50% to 200%) does not change the pitch, and **`Pitch`** (12 semitones up or down) does not change the length. Changes take effect when you let go of the slider.
- **Fit to Bars:** Changes the speed a little so that the clip fills whole bars. Handy for loops that drift out of time.
- **Reset** returns to the original recording, which always stays in the project.

### Split Vocals & Instruments (one-time install)

You can split a song or clip into **Vocals / Music** or **Vocals / Drums / Bass / Other**.

1. Open **`Prefs` > `Advanced / AI`** and click **`Install`**. This downloads about **4 GB** (Python 3.12 or `uv` is needed once).
2. During splitting, Anti-Logic uses your graphics card (GPU) when available. If there is no GPU or it runs out of memory, it switches to the fast method automatically and tells you.
   - **`Voice model`** in the same place chooses what takes out the voice: **`Kim (standard)`** is clean and takes about a minute per song, **`Viperx (alternate)`** can let fewer instruments through but takes about twice as long and is downloaded on first use (its maker has not published a license), and **`Demucs (fast)`** takes seconds. **Kim** and **Viperx** need a graphics card with 4 GB of free memory.
   - With **Drums / Bass / Other**, the voice is taken out first, and Demucs then splits the remaining music.
3. Right-click an audio clip and choose **`Split Vocals / Music`** (also in **`Instrument & FX`**) or **`Split Vocals / Drums / Bass / Other`**.
4. Each part is placed on a new track directly below the original, lined up in time. If the original track has only that clip, it is **muted** (not deleted) so you do not hear the audio twice.
5. The split audio is saved **inside your `.alo` project**. Anyone you share the `.alo` with can play it without installing the separation engine.

Both **Clean Vocal** and **Split** run in the background with a progress card and **`Cancel`** button in the bottom-right corner. You can undo the result with **`Ctrl+Z`**.

### Turn a recording into notes

Right-click an audio clip (also in **`Instrument & FX`**):

- **`Turn Melody into Notes`** is for one note at a time: humming, singing, a bass line. It works instantly.
- **`Turn into Notes (several at once)`** also hears chords, such as piano or guitar. It runs in the background with a progress card and **`Cancel`**, and needs no graphics card. The first time, it downloads a small model (0.2 MB).

The notes land on a new track with a synthesizer, lined up with the recording. Both work best on a single instrument. In a full song, expect missing and wrong notes: split the song first, and correct the rest in the Piano Roll.

---

## 8. Built-In FX, SoundFonts, Master Bus & Mic Recording

- **8 Built-In Effects:** **Filter**, **3-Band EQ**, **Compressor**, **Delay**, **Reverb**, **Drive**, **`Vocal Tune`** (**`+Tune`**), and the older **`Pitch Correct`** in songs that already use it.
- **Vocal Tune:** moves singing onto the right notes while the voice keeps its character. Pick the song's `Key` and `Scale` (or leave `Chromatic`). `Robot` at 0 sounds natural and keeps vibrato; at 1 it snaps hard to each note. `Amount` sets how far off notes are moved. Use it on one voice at a time, not on chords or full songs. It needs a short look ahead, so playback and export are in time, but you would hear yourself late when monitoring a live microphone through it.
- **Pitch Correct timing:** **`Pitch Correct`** delays its dry signal to match its shifted voice and reports that latency to the engine. Your other tracks wait the same amount, so everything stays in time.
- **SoundFont drum kits:** SoundFont (`.sf2`) presets in **bank 128** (and higher) switch channel 0 to percussion mode, so drum kits play as drums instead of piano notes.
- **Master Bus FX:** Inside **`Instrument & FX`**, switch the right side between **`Track`** and **`Master`** to add effects across the whole mix.
- **Panic (`!`):** Stops stuck notes across built-in synths and external plugins. Losing window focus also releases held notes.
- **Live Mic Recording:** Click **`Mic`** in the timeline toolbar. Pick your input device, set Input Gain (`-12` to `+18 dB`), and toggle **`Monitor`** to hear yourself through the armed track's effects (use headphones to avoid feedback). Adjust alignment with **`Prefs` > `Audio & Theme` > `Mic Latency Offset`** (`-100` to `+100 ms`).

---

## 9. Plugins (CLAP, VST3 & LV2)

### Free Plugins

Open **`Plugins`** and click **`Get Free Plugins`** to install **Dexed** (80s electric pianos and bells), **Dragonfly Reverb** (rooms and halls) or **Surge XT** (a big synthesizer) with one click. Anti-Logic downloads them from their makers' own release pages, checks the download and puts them into your own plugin folder (`~/.clap`, on Windows `%LOCALAPPDATA%\Programs\Common\CLAP`). Other music programs can use them too. They are separate programs with their own licenses.

- Click **`Plugins`** to scan for plugins in the background without freezing the window. Add extra folders in **`Prefs` > `Folders & Plugins`**.
- Filter by **`All`**, **`CLAP`**, **`VST3`**, or **`LV2`**, or search by name, vendor, or URI. Scanned plugins are cached so projects reopen with live plugins right away.
- Tweak knobs in the built-in dark Controls panel (**`Top 12`** or **`All`** with search), or click **`Pop-out UI`** to open the plugin's own window (for example, to browse presets). Click **`Save State`** to store the patch inside your `.alo` file.
- **Unsaved changes in plugin windows:** When you change settings inside a **VST3** or **LV2** plugin window, Anti-Logic compares the saved state while the window is open, when it closes, and before quitting or switching projects. Those edits now trigger the unsaved-changes prompt. *(CLAP plugins report changes directly. A plugin that writes a new timestamp on every save cannot be compared automatically.)*
- **Recommended free plugins *(optional — not bundled)*:**
  - [Surge XT](https://surge-synthesizer.github.io/) (`CLAP` / `VST3` / `LV2`)
  - [Dexed](https://asb2m10.github.io/dexed/) (`CLAP` / `VST3`)
  - [Dragonfly Reverb](https://michaelwillis.github.io/dragonfly-reverb/) (`CLAP` / `VST3` / `LV2`)
  - [LSP Plugins](https://lsp-plug.in/) (`LV2` / `CLAP` / `VST3`, mainly Linux)

---

## 10. Hotkeys & Remapping

Open **`Prefs` > `Hotkeys`**, click **`Rebind`** next to an action, and press the key or shortcut you want (`Esc` cancels). Changes save to `keymap.json`, warn about conflicts or reserved typing keys, and update live inside the in-app **`?`** Manual.

Default global shortcuts:

| Action | Default Key |
|---|---|
| Play / Pause | `Space` |
| Record / Loop Overdub | `R` |
| Loop Selected Clip | `Ctrl+L` |
| Quantize Active Clip | `Q` |
| Duplicate Track | `Ctrl+D` |
| Lock / Unlock Track | `Alt+L` |
| Undo / Redo | `Ctrl+Z` / `Ctrl+Y` |
| Save Project | `Ctrl+S` |
| Toggle Track Mute / Solo | `Alt+M` / `Alt+S` |
| Toggle Metronome | `Alt+K` |
| Delete Selected | `Delete` |

Fixed studio keys:
- **`F1–F9`:** Live Mute/Unmute Tracks 1–9
- **`Shift+R`:** Clear the active loop clip
- **`Typing`** in the top bar turns Musical Typing on and off. While it is off, the keys below play nothing and shortcuts still work.
- **`A–L, W/E/T/Y/U/O/P`:** Musical Typing notes (**`Z`/`X`** octave, **`C`/`V`** velocity)
- **`Ctrl+I`:** Isolate selected notes (**`Solo Sel`**) in Piano Roll
- **`Shift + Wheel`:** Scroll timeline or Piano Roll horizontally
- **`Ctrl + Wheel`:** Zoom timeline or Piano Roll horizontally
- **`Alt + Wheel`:** Zoom Piano Roll pitch span

---

## 11. Projects (`.alo` v2), Import, Export & CLI

### Project files and recovery
- **`.alo` v2 archives:** Each `.alo` file is one ZIP archive holding `manifest.json`, `project.json`, embedded audio files, cleaned vocal files, and split stems (`neural_cache/`), checked with FNV-64 checksums. Older v1 `.alo` files and folder projects still open.
- **Recent projects:** Keeps up to 10 recent projects under **`File ▾` > `Recent Projects…`**.
- **Recovery:** Autosaves and unsaved working folders live in your user app-data folder (not `/tmp`), so they survive reboots. Unused session folders are pruned after 14 days.

### Import
- **Audio (`File ▾` > `Import Audio`):** Accepts **WAV**, **FLAC**, **MP3**, **M4A/AAC**, and **OGG**. Files are resampled to your project sample rate. **MP3**, **M4A/AAC**, and **OGG** files are saved decoded as WAV inside the project so any version of Anti-Logic can open them.
- **MIDI (`File ▾` > `Import MIDI (.mid)`):** Imports `.mid` and `.midi` files.

### Export
- **Formats (`File ▾` > `Export Audio` / `Export MIDI` / `Export Track Stems`):**
  - **WAV** (32-bit float stereo)
  - **MP3** (`320 kbps`), **AAC** (`.m4a` or `.aac`, `256 kbps`), and **FLAC** — require `ffmpeg` installed and on your `PATH`
  - **MIDI** (`.mid`)
  - **Track stems** (one WAV file per audible track in a folder you choose)
- **Progress and safety:** Exports run in the background with a bottom-right card showing progress, estimated **time left**, and a **`Cancel`** button. Output is written to a hidden temporary file first and moved into place only after it succeeds, so a cancelled or failed export never damages an earlier file. Closing the window is blocked until the export finishes or you cancel it.
- **Missing plugins:** If an unbypassed external plugin cannot be loaded during export, Anti-Logic stops with an error naming the plugin instead of exporting silent or dry audio.

### Command-line tools
- `anti-logic --open /path/to/MySong.alo` (or pass `MySong.alo` directly)
- `anti-logic --bounce /path/to/MySong.alo /path/to/output.wav`
- `anti-logic --headless-soak 5`
- `anti-logic --agent-port 47890` (starts the local AI Bridge; set its token with the environment variable `ANTI_LOGIC_AGENT_TOKEN`)
- `daw-scan --all`

---

## 12. AI Bridge (Optional Local Control API)

The **AI Bridge** lets local scripts or AI assistants read and edit your open project live. It is **off by default**.

- Turn it on in **`Prefs` > `Advanced / AI`**, or pass `--agent-port <port>`.
- It listens only on **`127.0.0.1`** (default port **`47890`**), never on your network.
- Every request needs `Authorization: Bearer <token>` or `X-Agent-Token: <token>`. Copy the token in **`Prefs` > `Advanced / AI`**.
- Edits respect **Track Lock** (`423`), refuse to throw away unsaved work without `"discard_changes": true` (`409`), and record **Undo** history so **`Ctrl+Z`** undoes them.
- Max request body size is **2 MiB**. Error codes: `400` bad input, `401` missing/wrong token, `404` not found, `409` conflict/busy/unsaved changes, `413` body too large, `423` track locked, `500` I/O or export failure, `503` timeout or shutdown.

### Endpoints (`crates/daw-ui/src/agent_api.rs`)

| Method & Path | Request JSON / Query | Response JSON (`200`) | Notes |
|---|---|---|---|
| `GET /v1/health` | — | `ok`, `app`, `version`, `project`, `tracks`, `playing`, `plugins_cached`, `plugins_hydrated` | Quick check that the bridge is running. |
| `GET /v1/state` | — | `project`, `project_file`, `dirty`, `bpm`, `time_sig`, `playing`, `recording`, `playhead_samples`, `playhead_bbt`, `loop_enabled`, `loop_start`, `loop_end`, `selected_track`, `selected_clip`, `peak_l`, `peak_r`, `cpu_load`, `xruns`, `master`, `tracks` | Full snapshot; see nested fields below. |
| `GET /v1/plugins` | — | `count`, `plugins`: `[{id, format, name, vendor, is_instrument}]` | Cached scanned CLAP/VST3/LV2 plugins. |
| `GET /v1/kits` | — | `kits`: `[{id, name}]` | Available built-in and custom drum kits. |
| `GET /v1/plugin/params` | Query: `device_id` (required), `search` (optional, part of the name) | `device_id`, `params`: `[{id, name, min, max, value}]` | Lists the knobs of a loaded plugin. Set one with `POST /v1/track/fx/param`. |
| `GET /v1/notes` | Query: `track_id` (required), `clip_id` (optional) | `track_id`, `clip_id`, `name`, `notes`: `[{id, pitch, start, length, velocity, muted}]`, `pitch_bend`: `[{tick, value}]` | Defaults to the track's first clip if `clip_id` is omitted. |
| `POST /v1/transport` | `action` (`"play"`, `"stop"`, `"record"`, `"seek"`, `"bpm"`, `"loop"`, `"metronome"`); action fields: `enabled` (opt for `record`, `loop`, `metronome`), `samples` or `tick` (`seek`), `bpm` (`bpm`, clamped `20–400`), `start` / `end` (opt for `loop`) | `ok`, `playing`, `playhead_samples` | Controls playback, recording, tempo, Cycle range, and metronome. |
| `POST /v1/track/mix` | `track_id` (required); opt: `gain_db` (`-48..6`), `pan` (`-1..1`), `muted`, `solo`, `locked`, `armed`, `name`, `reverb_send` / `delay_send` (`0..1`), `group` (name; created if new, `null` for none) | `ok`, `track_id` | Returns `423` if locked when changing `gain_db`, `pan`, or `name` without `locked: false`. |
| `POST /v1/track/select` | `track_id` (required); opt: `clip_id` | `ok`, `selected_track`, `selected_clip` | Selects a track and clip (defaults to first clip). |
| `POST /v1/track/drum_kit` | `track_id`, `kit_id` (required); opt: `bank` (`"A"` or `"B"`, default `"A"`) | `ok`, `track_id`, `bank`, `kit_id` | Swaps the kit on a DrumSampler bank. Respects Track Lock. |
| `POST /v1/trigger_pad` | `track_id`, `pad` (`0..=15`, required); opt: `bank` (`"A"` or `"B"`), `velocity` (`1..=127`) | `ok`, `track_id`, `pad`, `bank`, `pitch`, `velocity`, `recorded` | Triggers a drum pad; records it when playing and recording. Returns `423` if recording on a locked track. |
| `POST /v1/track/fx/add` | `track_id`, `kind` (`"filter"`, `"eq"`, `"comp"`/`"compressor"`, `"delay"`, `"reverb"`, `"drive"`, `"tune"`/`"vocal_tune"`/`"autotune"`, `"pitch_correct"` (older effect)) | `ok`, `device_id`, `kind` | Adds a built-in effect to a track. Respects Track Lock. |
| `POST /v1/track/fx/bypass` | `device_id` (required) | `ok`, `device_id` | Toggles bypass on a track or Master effect. |
| `POST /v1/track/fx/param` | `device_id`, `param_id`, `value` (all required) | `ok`, `device_id`, `param_id`, `value`, `master` | Sets a parameter on a built-in effect, plugin, or Master effect. |
| `POST /v1/track/load_fxp` | `track_id`, `fxp_path` (required) | `ok`, `track_id`, `bytes`, `restored` | Loads a Surge XT `.fxp` patch (`sub3` chunk) into a Surge XT track. |
| `POST /v1/track/vocal_polish` | `track_id` (required) | `ok` | Adds low-cut filter, EQ, and compressor. Returns `409` if locked or missing. |
| `POST /v1/group/mix` | `group` (name, required); opt: `gain_db` (`-48..6`), `muted` | `ok`, `group`, `gain_db`, `muted` | Volume and mute of a track group. |
| `POST /v1/screenshot` | `output_path` (`.png`) | `output_path`, `width`, `height` | Saves a picture of the Anti-Logic window, and nothing else on the screen. |
| `GET /v1/mic`, `POST /v1/mic` | opt: `armed`, `device` | `armed`, `connected`, `recording`, `device`, `devices`, `level` | Arms the microphone and picks the device. Record with `/v1/transport` `record`. |
| `GET /v1/midi`, `POST /v1/midi` | opt: `enabled`, `typing` | `ok`, `enabled`, `devices`, `typing`, `plays_track` | Shows connected MIDI devices and which track they play, and turns MIDI input or Musical Typing on or off. |
| `GET /v1/audio`, `POST /v1/audio` | opt: `asio_driver` (name, or `null` for Windows sound), `buffer_size`, `sample_rate` | `ok`, `restart_needed`, `asio_driver`, `asio_drivers`, `buffer_size`, `sample_rate`, `in_use` | Shows and saves the sound settings. Changes apply after a restart. |
| `POST /v1/plugins/scan` | — | `ok`, `count`, `message` | Looks for plugins in the background. |
| `POST /v1/plugins/add` | `id` (from `/v1/plugins`, required); opt: `track_id` (effects; Master without it) | `ok`, `device_id`, `track_id` | Instruments get a new track. |
| `GET /v1/plugins/free` | — | `plugins`: `id`, `name`, `about`, `megabytes`, `installed` | Lists the free plugins that can be installed. |
| `POST /v1/plugins/install` | `id` (from `/v1/plugins/free`) | `running`, `title`, `percent` | Downloads and installs a free plugin. Follow it with `/v1/task`. |
| `POST /v1/plugins/window` | `device_id` (required); opt: `open` (default `true`) | `ok`, `open` | Opens or closes the plugin's own window. |
| `POST /v1/view` | `tab` (`"piano_roll"`, `"automation"`, `"instrument"`, `"mixer"`) or `preferences` (`"audio"`, `"folders"`, `"hotkeys"`, `"layouts"`, `"advanced"`, `"close"`) or `window` (`"file_menu"`, `"clip_menu"`, `"recent"`, `"plugins"`, `"free_plugins"`, `"manual"`, `"close"`) | `ok` | Shows a tab of the bottom editor, or opens or closes Preferences, a menu or a window. |
| `POST /v1/track/freeze` | `track_id` (required) | Task JSON (same as `GET /v1/task`) | Freezes the track, or unfreezes it if it is frozen. Returns `409` if the track is empty or a task is running. |
| `POST /v1/project/share_copy` | `path` (required) | Task JSON (same as `GET /v1/task`) | Saves a copy with recordings of all plugin tracks. |
| `POST /v1/track/add` | `instrument` (`"synth"`, `"acoustic_drums"`, `"electronic_drums"`, `"soundfont"`, `"audio"`) | `ok`, `track_id` | Adds a track. Plugin instruments: `/v1/plugins/add`. |
| `POST /v1/track/duplicate`, `POST /v1/track/delete` | `track_id` (required) | `ok`; `track_id` of the copy | Copies or removes a track. |
| `POST /v1/track/instrument` | `track_id`, `instrument` (as in `/v1/track/add`, without `"audio"`) | `ok`, `track_id`, `message` | Gives a track another instrument. |
| `POST /v1/track/synth` | `track_id`, `param_id`, `value` (all required) | `ok` | Turns a knob of the built-in synth. |
| `POST /v1/track/fx/remove` | `device_id` (required) | `ok` | Removes an effect from a track or Master. |
| `POST /v1/clip/new` | `track_id` (required); opt: `start`, `length` (ticks; default: one bar at the beginning) | `ok`, `track_id`, `clip_id` | Adds an empty clip for notes. |
| `POST /v1/clip/edit` | `track_id`, `clip_id` (required); opt: `start`, `end`, `fade_in`, `fade_out` (ticks), `gain_db`, `loop`, `reverse` (bool), `action` (`"delete"`, `"duplicate"`, `"quantize"`, `"normalize"`, `"melody_to_notes"`) | `ok`, `selected_clip`, `message` | Moves, trims, fades or changes a clip. |
| `POST /v1/automation` | `track_id`, `target` (`"volume"`, `"pan"`, or `"device"` with `device_id` and `param_id`), `points`: `[{tick, value, curve}]` (`curve`: `"linear"` default, `"step"`, `"ease_in"`, `"ease_out"`); opt: `clip_id`, `relative` (bool) | `ok`, `points` | Replaces an automation line. An empty list removes it. |
| `POST /v1/notes` | `track_id` (required); opt: `clip_id`, `op` (`"add"` default, `"replace"`, `"clear"`), `notes`: `[{pitch, start, length, velocity, muted}]`, `pitch_bend`: `[{tick, value}]` (`-8192` to `8191`; replaces the clip's pitch bend) | `ok`, `note_count` | Edits MIDI notes in a clip. `"clear"` removes notes and pitch bend. An empty track gets a clip by itself. Respects Track Lock. |
| `POST /v1/import_audio` | `path` (required) | `ok`, `track_id`, `clip_id` | Imports an audio file onto a new track at the playhead. |
| `POST /v1/clip/clean` | `track_id`, `clip_id` (required); opt: `strength` (`"light"`, `"normal"` default, `"strong"`) | Task JSON (same as `GET /v1/task`) | Starts background noise removal. Returns `409` if locked or busy. |
| `POST /v1/clip/split` | `track_id`, `clip_id` (required); opt: `tick` (default: playhead) | `ok`, `left_clip_id`, `right_clip_id` | Cuts a clip in two. |
| `POST /v1/clip/crossfade` | `track_id`, `clip_id` (required); opt: `seconds` (default `0.1`, for clips that only touch) | `ok` | Blends an audio clip into the next one. |
| `POST /v1/clip/take` | `track_id`, `clip_id`, `take` (counted from 1) | `ok` | Lets a clip play another take. Clips in `/v1/state` show `take` and `takes`. |
| `POST /v1/clip/speed` | `track_id`, `clip_id` (required); `speed` (`0.5` to `2.0`), `semitones` (`-12` to `12`), or `fit_to_bars: true` | Task JSON (same as `GET /v1/task`) | Changes speed and pitch in the background. `1.0` and `0` return to the original. |
| `POST /v1/clip/clean/toggle` | `track_id`, `clip_id` (required) | Task JSON (same as `GET /v1/task`) | Switches between original and cleaned recording. Returns `409` if locked or not yet cleaned. |
| `POST /v1/clip/notes` | `track_id`, `clip_id` (required) | Task JSON (same as `GET /v1/task`) | Writes down the notes of an audio clip, several at once, on a new track. Runs in the background. |
| `POST /v1/clip/separate` | `track_id`, `clip_id` (required); opt: `parts` (`2` default, or `4`), `voice_model` (`"kim"`, `"viperx"`, `"demucs"`; default: the one chosen in Prefs) | Task JSON (same as `GET /v1/task`) | Starts background separation (`2` = Vocals/Music, `4` = Vocals/Drums/Bass/Other). Returns `409` if not installed or busy. |
| `GET /v1/task` | — | Running: `running`, `title`, `status`, `percent`. Idle: `running`, `last_result`, `separation_installed` | Checks Clean Vocal, Split, or Separation Install progress. |
| `POST /v1/task/cancel` | — | Task JSON (same as `GET /v1/task`) | Cancels the running background AI task. |
| `POST /v1/undo` | — | `ok`, `project` | Undoes the last edit. |
| `POST /v1/redo` | — | `ok`, `project` | Redoes the last undone edit. |
| `POST /v1/project/save` | opt: `path` | `ok`, `path` | Saves the project as `.alo` (uses current path if omitted). |
| `POST /v1/project/open` | `path` (required); opt: `discard_changes` | `ok`, `project` | Returns `409` if unsaved changes exist and `discard_changes` is not `true`. |
| `POST /v1/project/new` | opt: `template` (`blank`, `beat`, `vocals`, `song`), `discard_changes` | `ok`, `project` | Starts a new project. Returns `409` if unsaved changes exist and `discard_changes` is not `true`. |
| `POST /v1/bounce` | `output_path` (required); opt: `stems` (bool, default `false`), `async` (bool, default `false`) | `async: true`: `ok`, `started`, `output_path`. Mixdown: `ok`, `output_path`, `frames`, `sample_rate`, `duration_s`, `peak_db`, `rms_db`. Stems: `ok`, `output_path`, `stem_files` | Waits for export to finish unless `async: true`. Returns `409` if an export is already running. |
| `GET /v1/export` | — | Running: `running`, `output_path`, `percent`, `eta_s`, `last`. Idle: `running`, `last` | Checks background export progress and last export result. |
| `POST /v1/export/cancel` | — | `ok`, `was_running` | Cancels the running export without damaging any earlier file. |

Nested fields in `GET /v1/state`:
- `master`: `gain_db`, `pan`, `muted`, `effects` (each `{id, kind, bypassed}`, plus `plugin_id`, `name`, `hydrated` for external plugins).
- `tracks[]`: `id`, `name`, `gain_db`, `pan`, `muted`, `solo`, `locked`, `instrument`, `effects`, `clips`, `automation_lanes`.
  - `instrument`: `null` or `{id, kind, hydrated}`, plus `kit_a`/`kit_b` (`DrumSampler`), `bank`/`program`/`gain_db` (`SoundFont`), or `plugin_id`/`format`/`name` (`Plugin`).
  - `effects[]`: `{id, kind, bypassed, hydrated}` (plus `plugin_id`, `format`, `name` for external plugins).
  - `clips[]`: MIDI `{id, kind, name, start, length, note_count, loop_enabled}` or Audio `{id, kind, name, start, source_length_frames, loop_enabled}`.
