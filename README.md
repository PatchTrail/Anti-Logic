# Takt DAW

Clean-room, single-window, dark-mode Linux DAW inspired by Logic Pro, written in Rust for Wayland and PipeWire.

> Status: Phase 0 (risk verification spikes) in progress. See `docs/phase0-report.md` once complete.

## Planned Workspace Layout

- `crates/daw-core` — data model, integer ticks (960 PPQN), tempo map, parameter descriptors, undo stack (no I/O)
- `crates/daw-engine` — device-free scheduler, mixer, built-in instruments, and insert effects
- `crates/daw-audio` — `cpal` (PipeWire) audio stream and lock-free `rtrb` queues
- `crates/daw-plugins` — CLAP plugin hosting (`clack-host` / `clack-extensions` 0.2.0) and editor windows
- `crates/daw-scan` — out-of-process CLAP plugin scanner
- `crates/daw-ui` — `iced` 0.14 (`wgpu`, `canvas`) desktop UI (`takt`)
- `spikes/phase0` — standalone Phase 0 verification harnesses

## License

MIT — see [LICENSE](LICENSE). Third-party assets and dependency licenses are listed in [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt).
