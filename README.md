# dcs-efm-rs

A safe Rust binding of Eagle Dynamics' External Flight Model (EFM) API for DCS World. It includes a fake DCS host for tests and a probe DLL that records how DCS calls an EFM. It knows no aircraft.

It follows ED's EFM API header revision `55c5380e-58e246ee` (the first 8 hex digits of the SHA-256 of `wHumanCustomPhysicsAPI.h`, then of `wHumanCustomPhysicsAPI_ImplementationDeclare.h`).

| Path | What it is |
|---|---|
| `crates/dcs-efm` | The binding: ED's API declared by hand, the `Efm` trait, typed values in aerospace axes, `export_efm!`, the panic barrier, `FakeDcs`, and probe log replay (feature `test-support`) |
| `docs/decisions` | Architecture decision records: why the project is built as it is |
| `examples/probe` | `efm_probe.dll`: answers every call neutrally and logs it in DCS's raw values (format in `examples/probe/src/format.rs`) |
| `examples/probe/mod` | The probe mod: a placeholder helicopter on a stock DCS shape that loads `efm_probe.dll` as its EFM. Its numbers are made-up test values |
| `examples/probe/mod/Missions` | Probe missions made by script for probe recording in DCS 2.9.33.31054, each as a `.miz` and its unpacked source in `src/` (`mise run probe-mod` leaves `src/` out of the staged mod): `t6-probe-hot` (hot start), `t7-probe-cold` (cold start) and `t7-probe-air` (air start at 500 m, 30 m/s, heading 090). One `efm-probe` near Kutaisi, Caucasus. Each `options` file is a placeholder that holds only a player name and the format: [unverified] minimal options file; not yet loaded in DCS. Rebuild a `.miz` from its folder with `zip -r -X <name>.miz mission options theatre warehouses l10n` |
| `fixtures/dcs-2.9.33.31054` | Probe logs from DCS 2.9.33.31054, cut with `tools/trace-cut`; `crates/dcs-efm/tests/replay.rs` replays each one. See the table below |
| `tools/dll-check` | Checks a built DLL's export table against the header revision, and that it imports no dynamic C runtime or socket library |
| `tools/probe-install` | Installs and removes the probe in a DCS Saved Games folder: `probe-install install --saved-games <dir> --source <staged mod dir>`, `probe-install uninstall --saved-games <dir> --logs-to <dir>`, `probe-install status --saved-games <dir>`. Install copies the mod to `Mods/aircraft/efm-probe/` and each `Missions/*.miz` to `Missions/efm-probe/`, and lists every file and folder it made in `Mods/aircraft/efm-probe/probe-install.manifest`. It refuses to install over existing files or a second time. Uninstall first moves each `Logs/efm-probe-*.log` to `--logs-to` (outside the Saved Games folder): it deletes a log only after its copy matches byte for byte, and stops before removing any mod file if a log cannot be moved. Then it removes only the files the manifest lists and the folders it made, once empty, and reports any other file it finds |
| `tools/trace-cut` | Cuts a probe log (format 2) to a fixture that still replays: `cargo run -p trace-cut -- [--frames <n>] [--max-bytes <n>] [--ranges <list>] [--spawn <n>] <log> <out>`. It keeps every line but calls, including every `E` (schema) line, every call the probe always logs, the first `--frames` frames (default 300) after each `ed_fm_configure`, and each frame with an `ed_fm_set_command`. `--ranges 6617-7918,9000` keeps the frames in those inclusive ranges in place of the frames with an `ed_fm_set_command`, and drops `ed_fm_set_command` calls outside the ranges and the configure windows. `--spawn <n>` cuts only the log's `n`th spawn, from the calls DCS makes just before its `H` line to the next spawn, and keeps each `E` line written before the spawn that a kept call needs. It fails if the result is over `--max-bytes` (default 2,000,000) and drops a last line that has no line end |

## Fixtures

Probe logs recorded in DCS 2.9.33.31054 with the probe missions, each at most 2,000,000 bytes. "Frames" counts the frame numbers with `C` lines. Every fixture holds one spawn. Each recording session is one probe log with three spawns; "Cut from" gives the session and the `trace-cut` options. Session 1 ran with the owner's input devices plugged in, session 2 with none. The frame counter runs on across the spawns of a session, so ranges are session frame numbers.

| File | Spawn | Bytes | Frames | Cut from |
|---|---|---|---|---|
| `cold.log` | `t7-probe-cold`, no input devices | 1,878,393 | 201 | session 2, `--spawn 1 --frames 200` |
| `hot.log` | `t6-probe-hot`, no input devices | 1,971,872 | 201 | session 2, `--spawn 2 --frames 200` |
| `air.log` | `t7-probe-air`, no input devices; `ed_fm_make_balance` follows the start | 1,944,286 | 201 | session 2, `--spawn 3 --frames 200` |
| `axis-commands.log` | `t6-probe-hot` with scripted `LoSetCommand` axis values on 2001, 2002, 2003, 2004 and 2087 (0.3125, then -0.6875; 2003 in frames 7192 and 7216), and a plugged-in pedal sending 2003 in every frame (up to 1,029 calls in one frame; up to 1,039 in `key-commands.log`) | 1,932,773 | 506 | session 1, `--spawn 3 --frames 50 --ranges 6617-7918` |
| `key-commands.log` | The same spawn: scripted keyboard commands (193-204, 631, 632, 839, 66, 67, 1032-1034), which arrive under their own ids with value 0 | 1,848,456 | 44 | session 1, `--spawn 3 --frames 20 --ranges 3385,3505,3541,3959,4041,4057,4350,4423,4449,4777,4893,4945,5060,5224,5281,5570,5736,5794,6237,6263,6335,6566,6611` |

## Build

`rust-toolchain.toml` pins Rust; `mise.toml` pins `cargo-xwin` and Lua 5.1.5 and holds the tasks. Run `mise install`, then:

- `mise run test`: the workspace tests.
- `mise run lint`: format check, clippy, and `cargo doc` with warnings as errors.
- `mise run probe-dll`: cross-builds `target/x86_64-pc-windows-msvc/release/efm_probe.dll` with the C runtime linked statically, then runs `dll-check` on it.
- `mise run probe-mod`: runs `probe-dll`, stages `examples/probe/mod` with the DLL in `target/probe-mod/`, without `Missions/src`, and runs Lua 5.1's `luac -p` on every `.lua` file. It runs on macOS and Linux only.
- `mise run probe-package`: runs `probe-mod`, cross-builds `probe-install.exe`, and stages it with the mod in `target/probe-package/` (`probe-install.exe` and `probe-mod/`). It runs on macOS and Linux only. To fly the probe, copy `target/probe-package/` to the DCS PC and run `probe-install install --saved-games <DCS user folder> --source probe-mod` there; the mod goes to `<DCS user folder>\Mods\aircraft\efm-probe` [seen in DCS 2.9.33]. Afterward, run `probe-install uninstall --saved-games <DCS user folder> --logs-to <dir>`.

## License

Copyright (C) 2026 tritiumgg

This program is free software: you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, either version 3 of the License, or (at your option) any later version. See [LICENSE](LICENSE).
