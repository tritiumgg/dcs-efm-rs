# dcs-efm-rs

A safe Rust binding of Eagle Dynamics' External Flight Model (EFM) API for DCS World. It includes a fake DCS host for tests and a probe DLL that records how DCS calls an EFM. It knows no aircraft.

It follows ED's EFM API header revision `55c5380e-58e246ee` (the first 8 hex digits of the SHA-256 of `wHumanCustomPhysicsAPI.h`, then of `wHumanCustomPhysicsAPI_ImplementationDeclare.h`).

| Path | What it is |
|---|---|
| `crates/dcs-efm` | The binding: ED's API declared by hand, the `Efm` trait, typed values in aerospace axes, `export_efm!`, the panic barrier, `FakeDcs`, and probe log replay (feature `test-support`) |
| `examples/probe` | `efm_probe.dll`: answers every call neutrally and logs it in DCS's raw values (format in `examples/probe/src/format.rs`) |
| `examples/probe/mod` | The probe mod: a placeholder helicopter on a stock DCS shape that loads `efm_probe.dll` as its EFM. Its numbers are made-up test values |
| `tools/dll-check` | Checks a built DLL's export table against the header revision, and that it imports no dynamic C runtime or socket library |
| `tools/trace-cut` | Cuts a probe log to a fixture that still replays: `cargo run -p trace-cut -- [--frames <n>] [--max-bytes <n>] <log> <out>`. It keeps every line but calls, every call the probe always logs, the first `--frames` frames (default 300) after each `ed_fm_configure`, and each frame with an `ed_fm_set_command`. It fails if the result is over `--max-bytes` (default 2,000,000) and drops a last line that has no line end |

## Build

`rust-toolchain.toml` pins Rust; `mise.toml` pins `cargo-xwin` and Lua 5.1.5 and holds the tasks. Run `mise install`, then:

- `mise run test`: the workspace tests.
- `mise run lint`: format check and clippy.
- `mise run probe-dll`: cross-builds `target/x86_64-pc-windows-msvc/release/efm_probe.dll` with the C runtime linked statically, then runs `dll-check` on it.
- `mise run probe-mod`: runs `probe-dll`, stages `examples/probe/mod` with the DLL in `target/probe-mod/`, and runs Lua 5.1's `luac -p` on every `.lua` file. It runs on macOS and Linux only. To fly the probe, copy `target/probe-mod/` to `<DCS user folder>\Mods\aircraft\efm-probe` [unverified: the deploy is untested].

## License

Copyright (C) 2026 tritiumgg

This program is free software: you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, either version 3 of the License, or (at your option) any later version. See [LICENSE](LICENSE).
