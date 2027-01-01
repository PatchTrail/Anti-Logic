<p align="center">
  <img src="assets/branding/anti-logic-256.png" width="160" alt="Anti-Logic logo" />
</p>

# Anti-Logic

A native Linux digital audio workstation written in Rust, inspired by Logic Pro's dark charcoal studio workflow — **formerly Takt DAW**.

## Highlights (v2.9.0-rc.9)

- **Drum Pad Click Recording & Synced `Rec` Button**:
  - Clicking the 4×4 drum pads inside **Instrument & FX** now records live hits (Bank A `36–51` / Bank B `52–67`) when recording + playing on an unlocked drum track, matching keyboard and Piano Strip behavior.
  - Added a compact **`Rec`** button inside the **Dual-Bank Drums** header synced directly to the top transport `Rec` button.
- **`Undo` / `Redo` Live Plugin State Sync**:
  - Upgraded `project_device_kinds` / `hydrate_missing_devices` to hash external plugin state (`DeviceFingerprint`) and prune deleted handles — undoing/redoing a live `.fxp` patch swap restores the live plugin sound immediately without reloading untouched plugins.
- **AI Agent Bridge `POST /v1/trigger_pad` & `record` Transport Action**:
  - Added `/v1/trigger_pad` (with `bank`, `velocity`, `400`/`404`/`423` validation) and `{"action": "record"}` on `/v1/transport` for automated live beat-recording tests and agent workflows.
- **Audio Export Default Filename**:
  - Audio export now defaults to `<Project-Name>.wav` (matching `.alo` Save As and `.mid` export) instead of hardcoded `bounce.wav`.

### Earlier Highlights (v2.9.0-rc.8)

- **Opt-In Localhost AI Agent Bridge (`Settings → Advanced / AI`)**:
  - Loopback-only (`127.0.0.1`) Bearer-token-authenticated HTTP/1.1 JSON bridge (disabled by default, zero audio-thread overhead; CLI `--agent-port <port>` with optional `ANTI_LOGIC_AGENT_TOKEN`).
  - Live Undo/Redo-safe endpoints: `/v1/health`, `/v1/state`, `/v1/plugins`, `/v1/kits`, `/v1/notes`, `/v1/transport`, `/v1/track/{mix,select,drum_kit,fx/add,fx/bypass,fx/param,load_fxp}`, `/v1/undo`, `/v1/redo`, `/v1/project/{save,open,new}`, and `/v1/bounce`.
- **Piano Roll Drum Kit Picker, FX Row Wrap & Split Drum Keyboard**:
  - Added compact `A:` / `B:` drum kit dropdowns directly in the Piano Roll toolbar when a drum track is selected.
  - Wrapped the Track & Master FX insert button rows so `+Tune` (Auto-Tune) never clips on `1080px` windows.
  - Wrapped modal backdrops (`Settings`, `Plugins`, `Manual`, `Recent`) with `opaque(...)` so clicks never pass through to the timeline behind open modals.
  - Added `0` hold-modifier on the number row for pads `9–16` (great for laptop/TKL keyboards without a numpad) and opt-in **Split Drum Banks** (`Settings → Hotkeys`: number row = Bank A, numpad = Bank B simultaneously).
- **Leaner Dev Builds**: Added `[profile.dev]` `debug = "line-tables-only"` and disabled dep debuginfo to keep `target/debug` fast and compact.

### Earlier Highlights (v2.9.0-rc.7)

- **Plugin Registry Cache & Auto Re-Hydration (`H12`)**:
  - Persists scanned CLAP/VST3/LV2 plugin metadata (`plugins.json` / portable `anti-logic-plugins.json`) so opening plugin projects loads external synths & effects live immediately without needing a manual rescan.
  - Auto-runs background scan on startup when a plugin project is opened with an empty cache, and automatically re-hydrates any missing `DeviceKind::Clap` devices as soon as a scan completes (updating PDC latencies cleanly).
  - Clarified `+Tune` tooltip as **Auto-Tune / Pitch Correct** on track and Master FX bars.

### Earlier Highlights (v2.9.0-rc.6)

- **Tour & Project-Switch Crash Fix + Startup Project Option**:
  - Fixed a Rust panic (`clamp(10.0, 0.0)`) when starting the Guided Tour or loading a shorter song while playing/scrolled past its end (`minimap_viewport_rect` and `fade_handle_xs` safe clamping).
  - Unified `reset_transport_and_views_for_project_load()` across Open, Guided Tour, embedded demos, and New Blank Project: stops active playback/recording, resets playhead and scroll positions to `0`, and clears stale external plugin handles/latencies before hydrating the new project.
  - Added **Settings → Audio & Theme → Startup Project** (`Demo Song (Back Again)` or `Blank Project`), persisted in `config.json` (defaults to demo for existing configs; applies on next launch).

### Earlier Highlights (v2.9.0-rc.5)

- **Musician-First UI/UX Pass**:
  - **Real `File ▾` menu & responsive bars**: Replaced the wide file icon row with a vector-icon `File ▾` dropdown (New Blank, Open, Recent, Save, Save As `.alo`, Import Audio/MIDI, Export Audio/MIDI/Stems); responsive LCD collapsing below `1200px`/`1340px`, `Wrapping::None` on `Hide Editor` and toolbar controls, compact `F1–F9` pads on narrow Looper bars, slimmer Mic bar, and Piano Roll `Solo Sel`/`Mute`/`Del` moved onto the helper row.
  - **Delayed lingering hover tooltips (`550 ms`)**: Added viewport-snapping hover descriptors across transport, `File ▾`, top-right controls, Channel Strip, timeline toolbar, editor tabs, note tools, and Looper buttons.
  - **Timeline, ghost repeats & Guided Tour**: Clicking/right-clicking ghost loop repeats targets the parent clip instead of spawning destructive clips; empty-lane clip creation requires double-click (skipping locked & Audio-only tracks); fixed scrolled header M/S/Lock hit tests; added `Ctrl+Wheel` timeline zoom; right-aligned dB readout & separate title/subtitle truncation; added glowing teal Tour Step 2 highlight & auto-opened Looper bar on Step 4.
  - **Clearer terminology, blank `New` & empty states**: Renamed `Loop` → `Looper`, `Keys` → `Typing`, `Free Loop` → `Clear Cycle`, `Mon` → `Monitor`; removed duplicate Looper `Click`; bordered `Chords:` `pick_list`; truly blank `New Blank Project` (0 notes); `+ New MIDI Clip` empty-state button in Piano Roll; full FX labels (`+Filter`, `+EQ`, `+Comp`, `+Delay`, `+Reverb`, `+Drive`, `+Tune`) + `All (N)` toggle parity on external FX cards.
  - **Toasts, tabbed Settings, cleaner Plugins & WCAG contrast**: Top-level dismissible toast rendered above modals (bottom-left above Typing Keys); 5-tab Settings (`Audio & Theme`, `Folders & Plugins`, `Hotkeys`, `Layouts`, `Advanced / AI`) with per-tab viewport-clamped sizing and inline conflict/reserved-key warnings; Plugin Browser hides raw VST3 hex IDs and clamps to viewport; Manual clamps to viewport and matches new labels; brightened `TEXT_MUTED` (`#A0A0AB`) and luminance-aware clip-title contrast.

### Earlier Highlights (v2.9.0-rc.4)

- **Audio Engine & Timing Hardening**:
  - Fixed the RT chunk-splitter bug (`e.sample <= self.playhead`) that skipped close notes/flams/chords within `256` samples (~`5.3 ms` @ 48 kHz) of an earlier event on the same track.
  - Excluded drum one-shots from the 128-entry `active_notes` tracker and added overflow fallback (`all_notes_off`) so sustained instruments cannot hang after Stop/Seek/loop wrap.
  - Unified transport reset (`reset_transport_state`) clears PDC delay rings, resets `pitch_bend` to `0`, resets metronome beat tracking, and wraps `playhead >= loop_end_sample` pre-chunk.
  - Raised live track/device slot limits (`32 → 64` tracks, `64 → 128` device slots), preserved live `SetParam` track gain/pan overrides until the next snapshot, and added early-exit `audio_clips` scanning.
- **Industry-Aligned Looping & Export Parity**:
  - Looped **audio** clips now step in exact **samples** (matching Ableton Live Warp-Off / REAPER Timebase: Time) — eliminating silence gaps across tempo changes (`120 → 60 BPM`).
  - Looped **MIDI & audio** clip fades now span the full looped region (matching Logic Pro): fade-in on pass 0 only, fade-out only at the final stop — zero seam pumping.
  - Fixed `Project::end_tick` for non-`/4` time signatures (`6/8`, `3/2`, `7/8`), clamped audio `source_length`, prevented `pitch_bend` boundary leaks (`< win_end`), capped loop expansion (`4096` repeats/clip), and fixed `clip_loop_stop_tick` for same-tick/interior/earlier overlaps.
  - **Master Bus external plugins (CLAP/VST3/LV2)** now hydrate, save state, persist parameters, and survive Undo/Redo; **offline bounce & stem export** now instantiate active external plugins (matching PDC) and **fail loudly** instead of silently dropping unbypassed missing plugins.
- **Safety, Track Lock, Recovery & Keyboard Focus**:
  - Guarded **Start/Replay Tour** behind the unsaved-changes confirmation dialog.
  - **Autosave recovery** now always reloads bundled assets when `project_folder` is `None`, hides the Welcome prompt, and keeps `recovery.json` on disk until a successful Save or explicit Discard.
  - Complete **Track Lock** protection across instrument swaps, presets, drum kits/pads, FX add/bypass/remove/params, rename, gain/pan, automation, MIDI recording, Loop Rec (also rejects Audio-only tracks), and Mic recording (auto-creates an unlocked Audio track).
  - Real Iced `is_focused` tracking + `Escape` fallback for `kb.enabled`; `format_key_combo` preserves `Super` and warns on reserved Musical Typing / drum / `F1–F9` keys.
- **Security, Portability & Media Fidelity**:
  - Hardened `load_alo_zip_v2` with bounded header/asset reads, streaming FNV-64 extraction, and zip-bomb ratio rejection; blocked path traversal in both `kit:` and plain `Bundled` keys inside `Project::validate()` and `resolve_bundled_key()`.
  - Fixed `bundled_data_dir()` / `user_kits_root()` for Windows (`LOCALAPPDATA`/`APPDATA`) and validated Unix `XDG_DATA_HOME`; deduplicated `load_kit_by_id` assets; hardened `Project::validate()` against `NaN`/`INF`, empty `tempo_map`, negative lengths/fades, and unsorted automation (with zero-alloc unsorted fallback in `evaluate`).
  - Trimmed `rubato` `output_delay()` + flushed tail in `resample_stereo` (sample-aligned transients), added ITU-style `>2`-channel downmix, and upgraded `.mid` import to preserve mid-song tempo changes and split Format 0 multi-channel tracks (labeling ch 10 drums).
- **89/89 workspace tests** (`1` ignored live X11), **`2/2` zero-alloc `rt_check`**, and clean **`x86_64-pc-windows-gnu`** check *(Windows `.exe`/`.zip` builds remain Experimental / Untested on native Windows hardware)*.

### Industry-Standard Comparison (v2.9.0-rc.4)

| Behavior | Industry Standard | Anti-Logic (`v2.9.0-rc.4`) |
|---|---|---|
| **Looped region fades** | Logic Pro: fade-in at absolute start, fade-out at final stop (no seam pumping) | **Aligned** (continuous span fade-in/fade-out) |
| **Unwarped audio loop + BPM change** | Ableton Live (Warp Off) / REAPER (Timebase: Time): constant sample length | **Aligned** (sample-stepped repeats, zero gap drift) |
| **Missing unbypassed plugin on bounce** | Logic / Ableton / REAPER: never silently render dry broken audio | **Aligned** (explicit error naming plugin; bypassed plugins allowed) |
| **Crash recovery retention** | Keep recovery snapshot until Save or explicit Discard | **Aligned** (`recovery.json` retained across load until Save/Discard) |
| **Track Lock (padlock)** | Logic *Track Protect* locks regions + recording only; *Freeze* locks FX/mixer | **Stricter** (locks regions, recording, mixer, FX & automation until a separate Freeze feature exists) |
| **Lone looped clip extent** | Logic / GarageBand: loops to next region or draggable end-of-project marker | **Partial** (loops to next clip or song end `max(4 bars, latest end)`; draggable end marker planned) |

### Earlier Highlights (v2.9.0-rc.3)

- **Track Uniformity & `Duplicate Track` (`Ctrl+D`)**: Clone any track with its instrument, preset, clips (including loop state & fades), FX chain, and remapped automation — swap Piano → Organ in one click! New tracks auto-number (`GeneralUser GS 2`, `Elec Drums 2`, etc.), and adding multiple GeneralUser GS tracks reuses the already-loaded 32 MB `.sf2` asset in RAM.
- **Interactive Guided Tour (`Robot Intro`, 122 BPM)**: Widget-highlighted 6-step onboarding tour (zero brittle pixel cutouts) walking through playback (`Space`), per-clip looping (`Ctrl+L`, even on already-filled tracks!), `Duplicate Track`, `LOOP REC [R]` + typing keys, dual-bank drums (`9` / `Shift` peek) + Track Lock, and Plugins / Prefs / Manual. Replayable anytime from **`?`** or **`Prefs`**, or skip straight to setting up your Plugins & Export folders.
- **Click-to-Capture Hotkey Remapping (`Prefs` → `Keyboard Shortcuts`)**: Click **`Rebind`** and press any key combo (e.g. `Ctrl+Shift+L`, `F10`, `P`; `Esc` cancels) — persists to `keymap.json`, flags conflicts, and syncs live into the **`?`** Manual. Adds remappable bindings for `Ctrl+L` (`Loop Clip`), `Ctrl+D` (`Duplicate Track`), and `Alt+L` (`Lock Track`).
- **Comprehensive 8-Section In-App Manual (`?`) + `docs/USER_MANUAL.md`**: Visually cohesive dark cards with keycap pills covering every native feature, looping tools, dual-bank 32-pad drum switching, live hotkey remapping, plugins, `.alo` v2 archives, and CLI tools.
- **Per-Clip Looping (Logic / GarageBand style)**: Toggle looping on any MIDI or audio clip with **`Ctrl+L`** or right-click → **`Loop Clip` / `Stop Looping`** (independent of the global yellow Cycle bar, so the playhead keeps advancing freely!). Looped clips render dimmed/notched ghost repeats forward to the next clip or song end and display a teal loop badge on the track header. *(Musical Typing `L` = `D+1` stays untouched; `R` stays Loop Rec / Overdub.)*
- **Track Lock**: Click the padlock toggle on any track header or Channel Strip to block accidental edits/deletes (clips, notes, fades, loop toggle, track delete) while keeping playback, mute/solo, selection, and unlocking available.
- **UI & Navigation Polish**: Fixed top-bar `NOTE` single-line clipping (`Wrapping::None`, `88px` slot, zero vertical layout shift on long drum pad names); plain wheel on the Timeline scrolls strictly vertically, **`Shift + Wheel`** (or trackpad horizontal scroll) scrolls horizontally, and hiding the bottom editor clamps vertical scroll cleanly.
- **Windows Installer + Portable Bundle (Experimental / Untested on native Windows)**:
  - **`anti-logic-<tag>-windows-x86_64-setup.exe`** — per-user Inno Setup wizard (Start Menu/Desktop shortcuts, `.alo` file association, clean uninstaller, no Admin required unless chosen).
  - **`anti-logic-<tag>-windows-x86_64.zip`** — unzip anywhere and double-click `anti-logic.exe` (just like Blender), built with static CRT.
  - All Linux & Windows release bundles include the CC0 drum kits (`acoustic` & `electronic`, plus 4 procedural kits built into the binary), **GeneralUser GS v2.0.3** SoundFont (with license), and the original **`Back Again`** (`117 BPM`) demo song preloaded on startup — press **Space** to play!
- **Native Linux LV2 Hosting (`liblilv-0`)**: Full LV2 effect/instrument scanning, lock-free control ports, MIDI/transport atoms, `state:interface` non-port property save/restore, and dark wrapped `ui:X11UI` pop-outs, plus non-blocking CLAP/VST3/LV2 Plugin Browser search, format filters, and scroll-to-top reset.

## Screenshots

![Timeline & Dual-Bank Drums](docs/images/timeline-and-drums.png)
![CLAP, VST3 & LV2 Plugin Browser](docs/images/plugins-browser.png)
![Audio, Paths & Neural Settings](docs/images/settings-modal.png)

## Recommended Free Plugins *(Optional — Not Bundled)*

Anti-Logic includes 6 drum kits, GeneralUser GS, and all built-in synths/FX out of the box. Third-party plugins are installed separately and discovered automatically via **`Plugins`**:

- **[Surge XT](https://surge-synthesizer.github.io/)** — open-source hybrid synthesizer & FX (`CLAP` / `VST3` / `LV2`, Linux & Windows)
- **[Dexed](https://asb2m10.github.io/dexed/)** — classic DX7 FM synthesizer (`CLAP` / `VST3`, Linux & Windows)
- **[Dragonfly Reverb](https://michaelwillis.github.io/dragonfly-reverb/)** — concert hall, plate, room & early reflections reverbs (`CLAP` / `VST3` / `LV2`, Linux & Windows)
- **[LSP Plugins](https://lsp-plug.in/)** — mastering EQs, compressors, limiters, delays & analyzers (`LV2` / `CLAP` / `VST3`, primarily Linux)

### Earlier Highlights (v1.9.1)

- **Timeline Clip Context Menu**: Right-clicking any clip opens a clean dark menu under your cursor instead of instantly deleting it:
  - **MIDI clips:** `Edit in Piano Roll` · `Duplicate` · `Split at Playhead` · `Quantize` · `Delete Clip`
  - **Audio clips:** **`Convert Melody to MIDI`** *(CPU-only, built on `YinPitchDetector` — creates a new Synth track underneath with the extracted Piano Roll notes, keeping your audio clip untouched!)* · `Duplicate` · `Split at Playhead` · `Delete Clip`
  - Fast deletion still works via **`Delete` / `Backspace`** and the **`Del Clip`** toolbar button (undoable). Also added a **`Convert Melody to MIDI (CPU)`** button in the Audio Track `Instrument & FX` card.

- **Dual-Bank 32-Pad `DrumSampler` + Momentary `Shift` Peek (v1.9.0)**:
  - **Bank A (`MIDI 36–51`)** and **Bank B (`MIDI 52–67`)** stay **simultaneously preloaded in RAM** with bank-isolated choke groups (zero audio cuts or dropped tails when flipping banks!).
  - Assign **any** of the 6+ built-in / custom `kit.json` drum kits to **`A:`** and **`B:`** independently inside `Instrument & FX`.
  - **`9` / `Numpad 9`** flips active bank (`Bank A` ↔ `Bank B`) with zero Undo spam.
  - **Hold `Shift`** inside `Instrument & FX` to **momentarily peek** at the opposite bank (`PEEK B (Shift)` / `PEEK A (Shift)`) across both the 16-pad grid and bottom `Keys` strip; release `Shift` to snap straight back!
  - **`Numpad .` + `1–8` / `Numpad 1–8`** plays Pads `9–16` of whichever bank is exposed. Legacy single-bank projects auto-populate `Bank B` with a companion kit on load.

- **Built-In Real-Time `Pitch Correct` (`Auto-Tune`) FX (v1.8.4)**: Click **`+Tune`** inside `Instrument & FX` (Track or Master FX) for zero-allocation, real-time pitch correction behind a swappable **`PitchDetector` trait** (Tier 0 YIN pitch estimator + constant-power dual-tap Hann granular shifter today; ready for optional `FCPE` CPU neural detection later). Controls: **`Key`** (`C..B`), **`Scale`** (`Chromatic / Major / Minor / Pent Maj / Pent Min`), **`Retune`** (`0–200 ms`), and **`Mix`**. Enum parameter pills (`Key`, `Scale`, `Filter Mode`) now show readable labels directly.

- **Rock-Steady LCD & Title Name (v1.8.3)**: Fixed monospace column widths across `POSITION`, `TEMPO`, `SIG`, `CPU / XR`, `NOTE`, `O#`, and `V#` stop the top control bar from shaking as CPU spikes or playhead digits change. The active project name (`*` when unsaved) now displays right next to **`ANTI-LOGIC`** and in the window title.
- **Full-Song Timeline & Automation Fit**: Lowered Timeline zoom/fit floor from `8–12 px/beat` to **`2 px/beat`** so 52–120+ bar songs fit cleanly edge-to-edge on click of **`Fit`**. `Automation` now auto-fits the full song width and shows the live playhead line.
- **One-Click Automation Fades**: Added **`Fade In`** (4-bar `EaseOut`), **`Fade Out`** (4-bar `EaseIn`), **`Swell`**, and **`Clear`** preset buttons right inside the `Automation` tab (preserving each track's fader level as the peak target!).

- **Self-Contained `.alo` v2 Project Archive (v1.8.2)**: Every saved `.alo` is now a single portable ZIP archive (`PK\x03\x04`) bundling `manifest.json`, `project.json`, all embedded `assets/`, and future `neural_cache/` renders (lossless `Stored` for compressed audio, `Deflated` for WAV/JSON) — **zero stray folders or recovery files** next to your song! Enforces `../` zip-slip rejection and per-file FNV-64 checksums (raw-byte `project.json` check immune to float drift). Seamlessly opens legacy v1 plain-JSON `.alo` files and `project.json` folders too.

- **Validated `.alo` Project Format & Dual `Follow` (v1.8.0–v1.8.1)**:
- **Recent Projects Menu**: Up to 10 recent `.alo` files / legacy folders persisted in `config.json`, accessible from **`Recent`** in the topbar with `ALO` / `LEGACY` badges.
- **Piano Roll Horizontal Scroll + Dual `Follow` Playhead Catch**: Pan left/right across long clips with **`Shift + Wheel`**, horizontal trackpad scroll, or the draggable **bottom scrollbar** beneath Pitch Bend. Toggle **`Follow`** independently in **both** the **Timeline** and **Piano Roll** toolbars to page-turn during playback.
- **Custom Plugin Folders Wired**: User-configured CLAP and VST3 paths from **`Settings`** now feed directly into `daw-scan` out-of-process discovery.

- **Free & Resizable Loop Range (v1.7.2)**: Drag the Timeline yellow Cycle bar's **edges** to resize (bar-snapped, min 1 bar), drag its **body** to slide, **right-click** it (or click **`Free Loop`** in the Looper bar) to disable & clear the loop range; toggling `Cycle` back on auto-seeds a clean range.
- **Piano Roll Pro Editing**:
  - **Independent Zoom**: `-` / `+` / `Fit` buttons + **`Ctrl + Wheel`** horizontal zoom & **`Alt + Wheel`** pitch-span zoom (independent of Timeline zoom).
  - **In-Editor Playhead Scrubbing**: Live vertical playhead drawn inside the Piano Roll; click/drag its top mini-ruler to seek directly.
  - **`Shift + LMB Drag` Marquee Selection**: Select multiple notes for group drag, **`Mute (N)`**, **`Del (N)`** / `Delete`, or `Esc` to clear.
  - **Non-Destructive Note Isolation (`Solo Sel` / `Ctrl + I`)**: Preview *only* highlighted notes without mutating saved mute flags or bounces.
  - **`Alt + LMB Drag` Quick Mute Sweep**: Amber sweep box toggles mute across enclosed notes in one undoable edit.

- **Multi-Format Audio Export (v1.7.1)**: Export directly to **WAV** (float32), **MP3** (`320 kbps`), **AAC** (`.m4a` / `.aac`, `256 kbps`), or **FLAC** from the Export dialog (requires `ffmpeg` on `PATH` for compressed formats); respects Default Export Folder in `Settings`.
- **Windows CI Fix**: Guarded Linux-only `window.platform_specific.application_id` for `windows-latest` release builds *(still marked Experimental / Untested on Windows)*.

- **De-hardcoding & Data-Driven Studio**:
  - Persistent `config.json` (XDG / Windows `%APPDATA%` / optional portable `anti-logic-portable.json`) + **Settings** modal for **Sample Rate (`44.1 / 48 / 96 kHz`)**, **Buffer Size (`64–1024`)**, **Default Export Folder**, **Custom CLAP/VST3 Paths**, and **Saved Workspace Layouts**.
  - **6 Royalty-Free Data-Driven Drum Kits** (*Acoustic*, *Electronic 808/909*, *Lo-Fi Dusty*, *Synthwave / Gated*, *Trap / Sub 808*, *Percussion / Brush*) + automatic user `kit.json` folder discovery; explicit `kit_id` replaces fragile name matching.
  - **Dynamic `.sf2` Preset Reading** straight from loaded SoundFont files via `rustysynth` (no more static GeneralUser GS slice).
  - **Removed `512`-parameter plugin cap** so large synths like Surge XT expose every parameter.
  - **Exact `/8` Bar-Length Math** (`ticks_per_bar`) + clickable **Time Signature** LCD picker (`4/4`, `3/4`, `6/8`, `5/4`, `7/8`, `2/4`) + Looper **Grid** switcher (`1/16`, `1/8`, `1/4`).

- **Clip Deletion & Always-Visible Metronome**:
  - Delete any timeline clip via **right-click**, **`Delete`/`Backspace`**, or the **`Del Clip`** toolbar button (all undoable).
  - Beat-1-accented **`Click`** metronome toggle moved right into the main topbar transport cluster (synced with the `Looper` bar).
- **Documentation & Automated Windows CI Releases**:
  - Added full [User Manual (`docs/USER_MANUAL.md`)](docs/USER_MANUAL.md) covering layout, shortcuts, drum pads, looper, CLAP/VST3, and CLI tools.
  - Added `.github/workflows/release.yml` to build **Linux (`x86_64`)** and **Windows (`x86_64`)** release archives on every `v*` tag *(no macOS target)*.
  - > **Windows Warning:** Automated Windows builds are **EXPERIMENTAL / UNTESTED** — compiled via GitHub Actions because there is no Windows PC available for manual testing yet. Audio runs via WASAPI (`cpal`); native X11 pop-out editors remain Linux-only (use the dark Controls View on Windows).

- **Linux VST3 Hosting (`vst3-host` + shared `x11_wrapper.rs`)**:
  - Unified out-of-process discovery (`daw-scan`) across `~/.clap`, `/usr/lib/clap`, `~/.vst3`, and `/usr/lib/vst3` (`CLAP_PATH` / `VST3_PATH`).
  - Both **CLAP** and **VST3** instruments & effects share the `ExternalAudioProcessor` real-time seam, searchable dark Controls view, state persistence, and cohesive Anti-Logic wrapped X11 editor chrome (`Controls` / `Save` / `Pin` / `X`).
  - Backwards-compatible `PluginFormat` field in project files (existing projects default cleanly to `CLAP`).

- **Live MIDI Looper / Groovebox Workflow (`looper.rs`)**:
  - Toggle the compact **`Looper`** bar next to **`Keys`** (or press **`R`**) to record and layer loops (`1 / 2 / 4 / 8` bars) like a standalone MIDI board.
  - **`R`** arms/stops live overdub while playback keeps rolling (held notes commit cleanly across loop wraps); **`Space`** Play/Stop; **`Q`** quantizes to `1/16`; **`Shift+R`** clears the active loop clip; **`F1–F9`** mute/unmute Tracks 1–9 live; sample-accurate zero-allocation **`Click`** metronome in `daw-engine`.

- **Cohesive Logic Pro-inspired dark UI (`daw-ui` / `anti-logic`)**:
  - Neutral pro-audio graphite theme (`theme.rs`) applied uniformly across every widget, slider, fader cap, recessed LCD display, dropdown menu, scrollbar, and popup.
  - Zero-dependency vector icon library (`icons.rs`) for transport controls, file/edit actions, track instrument badges, drawer tabs, and FX bypass LEDs.
  - 3-zone Control Bar with transport cluster (`|◀ ■ ▶ ● ⟳`), recessed LCD (`BAR.BEAT.TICK`, `TEMPO`, `SIG`, `CPU / XR`), and embedded Anti-Logic emblem.
  - Left Inspector Channel Strip with track list, blue **M**ute / yellow **S**olo toggles, brushed-silver volume fader, pan control, and 16-segment dual LED Stereo Out meter.
  - Multi-layer cached Timeline with accurate time-signature bar lines (`4/4`, `3/4`, `6/8`), yellow Cycle bar, white Playhead pentagon, inline track headers with `M`/`S`, vertical track scrolling + scrollbar (plus auto-scroll on track selection), rounded regions, waveform peaks, and overlap warnings.
  - Adobe Audition-style full-arrangement Overview Minimap above the Timeline + `Fit` zoom button.
  - Collapsible bottom **Musical Typing Keyboard** visualizer strip (`Keys` toggle) displaying exact QWERTY-to-note keycaps (`A`..`;`, `W/E/T/Y/U/O/P`), lighting up live presses in the active track color, mirroring held rows in the Piano Roll, and showing the last played note in the LCD.
  - **`CLAP (N)` Plugin Browser** popover with one-click `+ New Track`, `Use on Track`, `+ Track FX`, and `+ Master FX` actions, always-visible CLAP card in `Instrument & FX`, and searchable/expandable CLAP Controls (`params(512)` + `Top 12` / `All`).
  - **Master Bus FX** rack switcher (`Track` | `Master`) inside `Instrument & FX` for live Master Gain/Pan and master-bus insert effects.
  - Draggable horizontal/vertical splitters, dockable/undockable/minimizable Inspector & Editor panels with smart space checks on redock, `+ Add Track` / `Instrument` / SoundFont `Preset` dropdowns, and an interactive built-in User Manual (`? Guide`).
  - Auto-framed Piano Roll: drum tracks automatically lock to `36..=51` with real pad names (`Kick`, `Rim`, `Snare`, `CHH`, `OHH`, `Crash`, etc.); melodic tracks auto-center on notes with vertical scroll and octave shift buttons, velocity lollipop lane, and pitch-bend curve.
  - Automation editor with `Step`/`Linear`/`EaseIn`/`EaseOut` curves and translucent yellow fill.
- **Deterministic real-time audio engine (`daw-engine`, `daw-audio`)**:
  - PipeWire (`cpal 0.18.2`) with direct POSIX `SCHED_FIFO prio=65` fallback, lock-free `rtrb` queues, zero-alloc audio callback (`assert_no_alloc`), sample-accurate PDC, chunk/loop/note splitting, and lock-free retirement ring.
  - Built-in 8-voice PolyBLEP subtractive synth, 16-pad drum sampler with choke groups, `rustysynth` SoundFont player (calibrated `-6.0 dB` default trim), and 6 built-in effects (Filter, 3-Band EQ, Compressor, Delay, Reverb, Drive).
  - Exact live/offline SoundFont parity during WAV bounce (`--bounce <folder> <output.wav>`).
- **CLAP Plugin Hosting (`daw-plugins`, `daw-scan`)**:
  - **Cohesive floating CLAP wrapper chrome**: X11/XWayland plugin windows open inside an Anti-Logic charcoal header bar with track-color accent strip, `Controls` / `Save` / `Pin` (Always on Top) / `X` actions, dark window hints, and clean `WM_DELETE_WINDOW` handling.
  - Out-of-process scanning (`daw-scan --all`), `conn.sync()` before `set_parent()`, throttled `POLLOUT` FD reactor, state save/restore, latency/PDC reporting.
- **Clean-room CC0-1.0 Assets**:
  - 32 bundled stereo 48 kHz 24-bit WAV drum samples (`assets/drums/acoustic/`, `assets/drums/electronic/`).
  - Optional GeneralUser GS v2.0.3 SoundFont fetched via `scripts/fetch-assets.sh` (resolves from `~/.local/share/anti-logic/bundled/` or legacy `~/.local/share/takt/bundled/`).

## Quick Install (Any Linux Distro)

```bash
git clone https://github.com/PatchTrail/Anti-Logic.git
cd Anti-Logic
./scripts/install.sh
```

`scripts/install.sh` detects `pacman` (Arch/CachyOS), `apt` (Debian/Ubuntu), `dnf` (Fedora), or `zypper` (openSUSE), checks/installs missing build & audio dependencies (only prompting for `sudo` when needed), installs Rust via `rustup.rs` if missing, copies the CC0 drum kits & fetches GeneralUser GS v2.0.3 once into `~/.local/share/anti-logic/bundled/`, builds release binaries (`anti-logic` and `daw-scan`), and installs icons + desktop launcher into `~/.local/`.

Pass `--yes` for non-interactive setup, `--skip-deps` to manage packages manually, or `--skip-soundfont` to skip the optional 32 MB GeneralUser GS download.

## Manual Build & Run

```bash
# Optional: fetch GeneralUser GS v2.0.3 SoundFont
./scripts/fetch-assets.sh

# Run workspace tests (excluding phase0-spikes)
cargo test --workspace --exclude phase0-spikes

# Build release binaries (`anti-logic` and `daw-scan`)
cargo build --release -p daw-ui -p daw-scan

# Launch interactively (optionally opening a project folder)
./target/release/anti-logic
./target/release/anti-logic --open /path/to/ProjectFolder

# Headless deterministic WAV bounce
./target/release/anti-logic --bounce /path/to/ProjectFolder /path/to/output.wav

# Headless real-time audio soak test
./target/release/anti-logic --headless-soak 15
```

## License

MIT — see [LICENSE](LICENSE) and [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt).
