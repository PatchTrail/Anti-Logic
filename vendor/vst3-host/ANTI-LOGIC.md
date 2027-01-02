# Changes to vst3-host

This is [vst3-host](https://crates.io/crates/vst3-host) 0.13.1 (MIT, see `LICENSE`) with these changes:

- `src/internal/module_loader/mod.rs`, `without_verbatim_prefix`: plugins on Windows are loaded from
  `C:\...` instead of `\\?\C:\...`. Some plugins look at their own path and refuse the second form.
- `ControlLink::capture_state`: also works while audio is running for plugins whose component and
  controller are one object. Before, saving a song lost the settings of those plugins.
- `ControlLink::latency_samples` (new): asks for the latency without taking the `Plugin`.

Go back to the crates.io version once it does the same.
