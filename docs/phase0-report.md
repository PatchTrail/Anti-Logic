# Phase 0 Risk Verification Report

Date: December 31, 2026
Host: CachyOS Linux (`Linux 7.3.8-1-cachyos`), KDE Plasma Wayland (`wayland-1`) + XWayland (`:0`),
12 CPU cores, 31 GiB RAM, NVIDIA GeForce RTX 3060 (driver `620.85.02`), PipeWire `1.6.12`.

All five Phase 0 risk harnesses live in `spikes/phase0/` and were built and executed on this
machine with `rustc 1.101.0` / `cargo 1.101.0`.

## Summary

| Risk Test | Status | Key Measurement / Finding |
| --- | --- | --- |
| CLAP editor windows (`Surge XT`, `Dragonfly Hall Reverb`, `Dexed`) | **PASS** | All 3 require X11/XWayland (`wl_embed=false`, `wl_float=false`). Must call `conn.sync()` before `set_parent()`. `Dexed` busy-polls writable POSIX FDs (`POLLOUT`) — host must throttle FD dispatch! |
| `iced` 0.14 canvas (10,000 notes, pan+zoom sweep) | **PASS** (VSync 60 Hz) | `avg=17.37 ms`, `p50=16.72 ms`, `p95=17.24 ms`, `max=50.57 ms` (X11/wgpu release, clearing both caches every frame). Layered caching + culling stays locked to 60 Hz VSync. |
| PipeWire audio I/O & RT priority (`cpal` 0.18.2) | **PASS** (with caveat) | `Fixed(128)` at 48 kHz gave exact 128-frame callbacks, `max gap 2.79 ms`, **0 late callbacks**. `realtime-dbus` failed (`rtkit` not activatable); thread got `SCHED_OTHER`, `nice=-4`. User belongs to `audio` group (`rtprio 99`, `nice -11`), so `daw-audio` will also attempt direct `SCHED_FIFO` fallback. |
| `rrgmc/rustysynth` vs FluidSynth + zero-alloc check | **PASS** | `GeneralUser-GS.sf2` loaded in `187.90 ms` (debug), `287` presets, **0 warnings**. `assert_no_alloc`: **PASS** (0 allocations across 200 blocks x 128 frames). All tested CCs + velocity-to-brightness modulator work. Output is **1.992x (+6.0 dB)** louder than FluidSynth default -> default `-6.0 dB` trim applied on `SoundFont` device. |
| Physical keyboard, repeat & focus events (`iced` 0.14) | **Partial (automated)** | Verified physical key-code + `repeat` + held-set deduplication + `Window::Unfocused` all-notes-off compiles and launches cleanly. Desktop screen was locked during automated run, preventing synthetic Wayland compositor focus/key-repeat injection; interactive desktop check remains available whenever unlocked. |

## Detailed Results

### 1. CLAP Third-Party Editor Windows (`clap_spike`)

Command: `./target/debug/clap_spike`

- **Surge XT** (`org.surge-synth-team.surge-xt`, `/usr/lib/clap/Surge XT.clap`)
  - APIs: `x11_embed=true`, `x11_float=false`, `wl_embed=false`, `wl_float=false`
  - Initial size: `1141x711`, `can_resize=true`
  - Registered timer `id=1` (`20 ms`), pumped 41 ticks before resize and 42 after
  - Resize: requested `1261x791` -> adjusted `1269x791` -> `set_size=Ok(())`
  - Cleanly unregistered timer and destroyed GUI.
- **Dragonfly Hall Reverb** (`michaelwillis.dragonfly.hall`, `/usr/lib/clap/DragonflyHallReverb.clap`)
  - APIs: `preferred=Some(("x11", false))`, `x11_embed=true`, `x11_float=true`, `wl_embed=false`, `wl_float=false`
  - Initial size: `920x345`, `can_resize=false`
  - Registered timer `id=1` (`16 ms`), cleanly unregistered and destroyed GUI.
- **Dexed** (`com.digital-suburban.dexed`, `/usr/lib/clap/Dexed.clap`)
  - APIs: `x11_embed=true`, `x11_float=false`, `wl_embed=false`, `wl_float=false`
  - Initial size: `866x674`, `can_resize=false`
  - Registered timer `id=1` (`20 ms`) and POSIX FDs `5` & `8` with `READ | WRITE | ERROR`
  - **Actionable finding:** `POLLOUT` on `fd=5`/`fd=8` fired continuously (~680k times/sec in tight poll loop). In `daw-plugins`, we MUST sleep/throttle FD reactor polling (~2-4 ms) when writable events fire continuously so plugins like Dexed never pin a CPU core.
- **Actionable finding:** Without calling `conn.sync()` after `create_window` and before `gui.set_parent()`, Surge XT failed with `X Error: BadWindow` on its separate Xlib connection. `daw-plugins` always calls `conn.sync()` before `set_parent()`.

### 2. Canvas 10,000-Note Performance (`canvas_spike`)

Command: `WINIT_UNIX_BACKEND=x11 ./target/release/canvas_spike`

- `10,000` notes across 4 track colors, separate cached layers for grid & notes plus dynamic playhead layer, viewport horizontal culling, clearing **both** caches on every frame during a continuous pan+zoom sweep (worst case):
  - `179` frames: `avg=17.37 ms`, `p50=16.72 ms`, `p95=17.24 ms`, `p99=50.46 ms` (initial shader/map), `max=50.57 ms`.
  - Steady playback never clears the grid or clip/note caches, leaving only the playhead line per frame.
- **Decision:** Keep `iced 0.14` (`wgpu`, `canvas`) with separated cached layers and viewport culling. (Native Wayland frame callbacks paused only while KDE's lockscreen was active; XWayland/wgpu rendered continuously at 60 Hz.)

### 3. PipeWire Audio Stream & RT Priority (`pipewire_spike`)

Command: `./target/debug/pipewire_spike 2`

- Available `cpal` hosts: `[PipeWire, Alsa]`; selected `PipeWire` (`default_output`, 2 ch, 48,000 Hz, `F32`, supported buffer range `32..=2048`).
- `Default`: 94 callbacks / 2 s, `min=1024, max=1024`, `max gap=38.91 ms`, 0 late callbacks.
- `Fixed(128)`: 736 callbacks / 2 s, `min=128, max=128`, `max gap=2.79 ms`, 0 late callbacks.
- `Fixed(256)`: 373 callbacks / 2 s, `min=256, max=256`, `max gap=5.48 ms`, 0 late callbacks.
- Thread scheduling obtained via `cpal` alone: `SCHED_OTHER`, `rt_priority=0`, `nice=-4`.
  - `cpal`'s `realtime-dbus` emitted: `Failed to promote audio thread to real-time priority: org.freedesktop.DBus.Error.ServiceUnknown: The name is not activatable` (no `rtkit-daemon`).
  - `/etc/security/limits.d/20-audio.conf` and `99-realtime-privileges.conf` grant `@audio` `rtprio 99` and `nice -11` when the user is in group `audio`.
- **Actionable findings:**
  1. `daw-audio` must distinguish non-fatal RT-promotion messages from real audio errors/xruns.
  2. `daw-audio` should log the actual scheduling policy/priority/nice obtained inside the callback and attempt a direct `pthread_setschedparam(SCHED_FIFO, ...)` fallback if `realtime-dbus` did not elevate the thread.

### 4. SoundFont Comparison & RT Allocation Proof (`sf2_spike`)

Pinned fork: `https://github.com/rrgmc/rustysynth` rev `234bd0e63ee6243009e5f25810057f23823cb22c` (MIT, zero deps).
SoundFont: `GeneralUser-GS.sf2` v2.0.3 (`32,319,396` bytes, downloaded locally to `~/.local/share/takt/bundled/`).

- Load time (debug): `187.90 ms`, `287` presets, `0` warnings.
- `assert_no_alloc` across 200 blocks x 128 frames (note on, sustain on, note off, sustain off, pitch bend): **PASS** (`19.13 ms` debug).
- Controller & modulator responsiveness:
  - `CC7 Volume=32 vs 100`: RMS ratio `0.102`
  - `CC11 Expression=32 vs 127`: RMS ratio `0.063`
  - `CC10 Pan=0`: `L=0.02516, R=0.00000`
  - `CC64 Sustain=127` tail: `12.53x` louder than unsustained release
  - `Pitch Bend` max up: mean sample diff `0.02483`
  - `CC91 Reverb=127 vs 0` tail: `0.00080 vs 0.00028` (note: fork docs report GeneralUser GS caps CC91 sends at 35%; `SynthesizerSettings::reverb_send_scale` is available)
  - `CC93 Chorus=127 vs 0`: mean diff `0.00463`
  - `CC1 ModWheel=127` (Strings, program 48): mean diff `0.01646`
  - Velocity brightness modulator proxy (piano vel 127 vs 30): **`4.55x` HF energy ratio**
- Comparison vs FluidSynth (`Bond.mid`, first 15 s at 48 kHz):
  - `rustysynth`: rendered 15 s in `1660.1 ms` (**9.0x realtime in debug**), `peak=0.5259`, `rms=0.05022`
  - `fluidsynth`: first 15 s `peak=0.2436`, `rms=0.02521`
  - Ratio: `1.992x` (**+6.0 dB**).
  - Rendered WAVs produced at `/tmp/daw-test-assets/phase0_sf2/` for optional ear comparison.
- **Actionable finding:** Default the `SoundFont` instrument trim (`SoundFontParamId::GainDb`) to **`-6.0 dB`** so GeneralUser GS balances cleanly with built-in synth and drums.

### 5. Keyboard & Focus Events (`keys_spike`)

- `iced::keyboard::Event::KeyPressed` exposes `physical_key: Physical::Code(KeyCode)` and `repeat: bool`.
- `daw-ui` filters out **both** `repeat == true` AND any physical key already present in `held_keys: HashMap<KeyCode, u8>`, mapping each held key to the exact MIDI pitch started when it was pressed so octave shifts (`Z`/`X`) can never strand a note.
- `iced::window::Event::Unfocused` immediately clears `held_keys` and sets the atomic `all_notes_off` flag.
- Interactive Wayland compositor repeat/focus logging was deferred because the KDE screen lock was active during automated execution; run `target/release/keys_spike 20` when unlocked to inspect live `kwin_wayland` events.
