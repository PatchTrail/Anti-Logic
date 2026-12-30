# Takt DAW

A clean-room, single-window, dark-mode Linux DAW inspired by Logic Pro, written in Rust for
Wayland and PipeWire.

## Features (v1.0.0)

- **Real-time audio engine (`daw-engine`)**: device-free scheduler, mixer, built-in instruments,
  effects, and Plugin Delay Compensation (PDC). Verified zero heap allocations inside
  `process_planar` via `assert_no_alloc` (`--features rt-check`).
- **Lock-free PipeWire I/O (`daw-audio`)**: `cpal 0.18.2` (`pipewire`, `realtime-dbus`) with
  automatic POSIX `SCHED_FIFO` elevation fallback, SPSC `rtrb` command/telemetry/retirement queues,
  and an atomic all-notes-off safety flag so a full queue can never strand a note.
- **Data model & persistence (`daw-core` + `project_io`)**: integer ticks at 960 PPQN,
  segment-anchored drift-free tempo map, single-source parameter descriptor tables, undo/redo with
  drag coalescing, atomic project folder save/load (`project.json` + `assets/`), and autosave
  recovery (`recovery.json`).
- **Single-window dark UI (`daw-ui` / `takt`)**: `iced 0.14` (`wgpu`, `canvas`) with top
  transport bar, left inspector channel strip & live peak meters, multi-track timeline with
  separate cached grid/clip layers + dynamic playhead/loop/overlap warning overlays, and a
  collapsible bottom drawer containing:
  - **Piano Roll** with velocity and pitch-bend lanes, add/move/resize/delete, and per-note mute.
  - **Automation Editor** with `Step`, `Linear`, `EaseIn`, and `EaseOut` curves targeting track
    gain/pan, built-in instrument/FX parameters, and CLAP plugin parameters.
  - **Instrument & FX Rack** with live parameter sliders, 16-pad drum grid, SoundFont controls,
    insert FX chain, and CLAP editor/state controls.
- **Built-in instruments**:
  - **8-voice subtractive synth**: PolyBLEP Saw/Square/Triangle/Sine oscillators with subtle stereo
    detune, Cytomic SVF resonant low-pass filter, filter envelope, ADSR amp envelope, pitch bend.
  - **16-pad drum sampler**: fixed `[Option<PadBuffer>; 16]`, per-pad gain/pan/tune/mute, choke
    groups, and two original CC0 1.0 drum kits (Acoustic & Electronic) in `assets/drums/`.
  - **SoundFont (`.sf2`) player**: pinned `rrgmc/rustysynth` fork with SF2 modulator support,
    bank/program, CC7/10/11/64/91/93, pitch bend, and `-6.0 dB` calibrated default trim.
- **Built-in insert effects**: Filter (LP/HP/BP), 3-Band EQ, Compressor, Stereo Delay,
  Algorithmic Reverb, and Drive (soft-clipping saturator + tone filter).
- **Audio import & deterministic bounce**: WAV & FLAC decoding (`symphonia 0.6.1`), off-thread
  sinc resampling (`rubato 5.2.0`), min/max waveform peaks, and byte-identical offline WAV bounce
  (`hound 3.5.1`).
- **CLAP plugin hosting (`daw-plugins` + `daw-scan`)**: isolated out-of-process scanner
  (`daw-scan`) covering `~/.clap`, `/usr/lib/clap`, and `CLAP_PATH` with no DRM or allowlist
  added; `clack-host`/`clack-extensions 0.2.0` hosting with X11/XWayland editor windows (synced
  parent creation + throttled `POLLOUT` FD reactor), state save/restore (preserved if missing),
  parameter automation, and per-track Plugin Delay Compensation (PDC).

## Workspace Layout

```
takt-daw/
  crates/
    daw-core/      data model, ticks, tempo map, param descriptors, undo (no I/O)
    daw-engine/    device-free scheduler, mixer, instruments, effects, PDC
    daw-audio/     cpal/PipeWire stream and lock-free rtrb queues
    daw-plugins/   CLAP hosting, state, params, latency, X11 editors
    daw-scan/      isolated out-of-process CLAP scanner executable
    daw-ui/        iced 0.14 application (`takt`)
  spikes/phase0/   standalone Phase 0 risk-verification harnesses
  assets/drums/    clean-room CC0 1.0 Acoustic & Electronic 16-pad WAV kits
  docs/            Phase 0 verification report (`docs/phase0-report.md`)
  scripts/         `fetch-assets.sh` (GeneralUser GS), `generate-drum-kits.py`
```

## Quick Start

```bash
# Optional: fetch GeneralUser GS v2.0.3 SoundFont into ~/.local/share/takt/bundled/
./scripts/fetch-assets.sh

# Build release binaries (`takt` and `daw-scan`)
cargo build --release -p daw-scan -p daw-ui

# Run the DAW
./target/release/takt

# Run the isolated CLAP scanner directly
./target/release/daw-scan --all

# Run automated PipeWire 128-frame / 48 kHz live soak test
./target/release/takt --headless-soak 15
```

## Typing Keyboard Shortcuts

| Keys | Action |
| --- | --- |
| `A` `S` `D` `F` `G` `H` `J` `K` `L` `;` | White keys (C .. E+1) |
| `W` `E` `T` `Y` `U` `O` `P` | Black keys (C# .. D#+1) |
| `Z` / `X` | Octave down / up (held notes never strand) |
| `C` / `V` | Velocity down / up |

Note input ignores OS key-repeat, sends all-notes-off on window focus loss, and disables while
typing inside text fields (BPM, track name).

## Verification & Release History

- **`v0.1.0-phase0`** — Phase 0 spikes & report (`docs/phase0-report.md`): Surge XT, Dragonfly Hall
  Reverb, and Dexed X11 editors; 10,000-note `iced` canvas at 60 Hz VSync (`16.72 ms` p50);
  PipeWire `Fixed(128)` callback timing; `rustysynth` vs FluidSynth + zero-alloc check.
- **`v0.1.0`** — Phase 1 (Sound): 8-voice synth, PipeWire `SCHED_FIFO` audio I/O, queues, meters,
  typing keyboard, 10 s soak at 128 f / 48 kHz (`xruns=0`, `max_cpu=3.0%`).
- **`v0.2.0`** — Phase 2 (Compose): timeline with cached layers, piano roll + velocity/pitch-bend,
  MIDI recording, undo/redo with drag coalescing, atomic save/load + autosave recovery.
- **`v0.3.0`** — Phase 3a (Produce): WAV/FLAC decode + 44.1→48 kHz sinc resampling, waveform
  peaks, automation editor, byte-identical double WAV bounce.
- **`v0.4.0`** — Phase 3b (Instruments & FX): 16-pad drum sampler (2 CC0 kits + choke groups),
  SoundFont player, 6 built-in effects, full bounce + reopen round-trip test.
- **`v0.5.0`** — Phase 4 (Plugins): `daw-scan` out-of-process scanner, CLAP hosting (`Dexed` +
  `Dragonfly Hall Reverb` + `Surge XT`), X11 editors, automation, state persistence, PDC.
- **`v1.0.0`** — Cleanup, zero dead-code/unused-dep warnings, clippy audit, docs, final soak.

## Tests

```bash
cargo test --workspace --exclude phase0-spikes
cargo test -p daw-engine --features rt-check
cargo clippy --workspace --exclude phase0-spikes --all-targets
```

## Limitations / Not in v1

- Audio (microphone/line) recording, FLAC export, time-stretching, sends/buses, VST3/LV2 hosting,
  GPU DSP, Windows plugin bridging, and out-of-process audio-thread plugin sandboxing.
- Because the KDE desktop screen lock was active during automated execution, interactive Wayland
  key-repeat/focus visual verification was deferred (use `keys_spike` when unlocked).

## License

MIT — see [LICENSE](LICENSE). Third-party assets and dependencies are documented in
[THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt).
