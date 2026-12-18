# dcs-efm-rs

A safe Rust binding of Eagle Dynamics' External Flight Model (EFM) API for DCS World. It includes a fake DCS host for tests and a probe DLL that records how DCS calls an EFM. It knows no aircraft.

It follows ED's EFM API header revision `55c5380e-58e246ee` (the first 8 hex digits of the SHA-256 of `wHumanCustomPhysicsAPI.h`, then of `wHumanCustomPhysicsAPI_ImplementationDeclare.h`).

| Path | What it is |
|---|---|
| `crates/dcs-efm` | The binding: ED's API declared by hand, the `Efm` trait, typed values in aerospace axes, `export_efm!`, the panic barrier, `FakeDcs`, and probe log replay (feature `test-support`) |
| `docs/decisions` | Architecture decision records: why the project is built as it is |
| `examples/probe` | `efm_probe.dll`: answers every call neutrally unless armed and logs it in DCS's raw values (format in `examples/probe/src/format.rs`). A cold or hot start with internal fuel `LIFT_FUEL_KG` (123 kg, a test value) arms its lift mode (`examples/probe/src/lift.rs`): the loads lift the probe 5 m, hold it, and land it within 15 s of model time. Internal fuel `STEP_FUEL_KG` (130 kg, a test value) arms its step profile instead: it climbs slowly with holds at 0.05, 0.1, 0.2 and 0.5 m, settles, climbs at 1 m/s to 2 m and lands within 45 s, and the probe logs every call for `STEP_LOG_FRAMES` frames (48 s) in place of 3,000 (18 s). Its `ed_fm_get_param` answers stay 0 |
| `examples/probe/mod` | The probe mod: a placeholder helicopter on a stock DCS shape that loads `efm_probe.dll` as its EFM. Its numbers are made-up test values |
| `examples/probe/mod/Missions` | Probe missions made by script for probe recording in DCS 2.9.33.31054, each as a `.miz` and its unpacked source in `src/` (`mise run probe-mod` leaves `src/` out of the staged mod): `t6-probe-hot` (hot start), `t7-probe-cold` (cold start), `t7-probe-air` (air start at 500 m, 30 m/s, heading 090), `probe-air-wind` (`t7-probe-air` with wind `speed` 10 and `dir` 0 at every level and `groundTurbulence` 0, a crosswind to the 090 heading), `probe-hot-lift` (`t6-probe-hot` with internal fuel 123 kg, which arms the probe's lift mode) and `probe-hot-steps` (`probe-hot-lift` with internal fuel 130 kg, which arms the lift mode's step profile). One `efm-probe` near Kutaisi, Caucasus. Each `options` file holds only a player name and the format. Each mission loads with that minimal `options` file and starts the probe's flight model [seen in DCS 2.9.33.31054]. Rebuild a `.miz` from its folder with `zip -r -X <name>.miz mission options theatre warehouses l10n` |
| `fixtures/dcs` | Probe logs from DCS, cut with `tools/trace-cut`, and `dcs-version.txt`, the DCS build they were recorded in; `crates/dcs-efm/tests/replay.rs` replays each one. See the table below |
| `tools/dll-check` | Checks a built DLL's export table against the header revision, and that it imports no dynamic C runtime or socket library |
| `tools/probe-install` | Installs and removes the probe in a DCS Saved Games folder: `probe-install install --saved-games <dir> --source <staged mod dir>`, `probe-install uninstall --saved-games <dir> --logs-to <dir>`, `probe-install status --saved-games <dir>`. Install copies the mod to `Mods/aircraft/efm-probe/` and each `Missions/*.miz` to `Missions/efm-probe/`, and lists every file and folder it made in `Mods/aircraft/efm-probe/probe-install.manifest`. It refuses to install over existing files or a second time. Uninstall first moves each `Logs/efm-probe-*.log` to `--logs-to` (outside the Saved Games folder): it deletes a log only after its copy matches byte for byte, and stops before removing any mod file if a log cannot be moved. Then it removes only the files the manifest lists and the folders it made, once empty, and reports any other file it finds |
| `tools/trace-cut` | Cuts a probe log (format 2) to a fixture that still replays: `cargo run -p trace-cut -- [--frames <n>] [--max-bytes <n>] [--ranges <list>] [--spawn <n>] <log> <out>`. It keeps every line but calls and draw-argument (`D`) lines, including every `E` (schema) line, every call the probe always logs, the first `--frames` frames (default 300) after each `ed_fm_configure`, and each frame with an `ed_fm_set_command`. It keeps a `D` line only in a frame whose calls it keeps. `--ranges 6617-7918,9000` keeps the frames in those inclusive ranges in place of the frames with an `ed_fm_set_command`, and drops `ed_fm_set_command` calls outside the ranges and the configure windows. `--spawn <n>` cuts only the log's `n`th spawn, from the calls DCS makes just before its `H` line to the next spawn, and keeps each `E` line written before the spawn that a kept call needs. It fails if the result is over `--max-bytes` (default 2,000,000) and drops a last line that has no line end |

## Fixtures

Probe logs in `fixtures/dcs/`, recorded with the probe missions in three DCS sessions with no input devices plugged in, each at most 2,000,000 bytes. `fixtures/dcs/dcs-version.txt` holds the DCS build they were recorded in. "Frames" counts the frame numbers with `C` lines. Every fixture holds one spawn. The first session is one probe log with five spawns: 1 cold, 2 hot, 3 air, 4 air with wind, and 5 hot with scripted commands; every fixture but `hot-lift.log` and `hot-steps.log` comes from it. The second session is one probe log with one spawn, `probe-hot-lift`, cut to `hot-lift.log`. The third session, in the same DCS build, is one probe log with one spawn, `probe-hot-steps`, cut to `hot-steps.log`. "Cut from" gives the `trace-cut` options. The frame counter runs on across the spawns of a session, so ranges are session frame numbers.

| File | Spawn | Bytes | Frames | Cut from |
|---|---|---|---|---|
| `cold.log` | `t7-probe-cold` | 978,849 | 201 | `--spawn 1 --frames 200` |
| `hot.log` | `t6-probe-hot` | 1,061,542 | 201 | `--spawn 2 --frames 200` |
| `air.log` | `t7-probe-air`; `ed_fm_make_balance` follows the start | 1,037,420 | 201 | `--spawn 3 --frames 200` |
| `air-wind.log` | `probe-air-wind`: `t7-probe-air`, but the mission sets wind speed 10 across the heading; `ed_fm_make_balance` follows the start | 1,053,827 | 201 | `--spawn 4 --frames 200` |
| `air-contact.log` | `t7-probe-air`: the spawn frame, then the 300 frames before the probe reaches the ground and the frames after it, to the end of the spawn | 1,636,435 | 318 | `--spawn 3 --frames 1 --ranges 13913-14229` |
| `axis-commands.log` | `t6-probe-hot` with scripted `LoSetCommand` axis values on 2001, 2002, 2003, 2004 and 2087 (0.3125, then -0.6875), one frame each | 311,491 | 61 | `--spawn 5 --frames 50 --ranges 25351,25636,25913,26193,26475,26758,27040,27326,27608,27893` |
| `key-commands.log` | The same spawn: scripted keyboard commands (193-204, 631, 632, 839, 66, 67, 1032-1034), which arrive under their own ids with value 0 | 185,353 | 43 | `--spawn 5 --frames 20 --ranges 17021,17473,17756,18219,18501,18953,19236,19710,19993,20442,20724,21179,21473,21922,22210,22670,22956,23408,23868,24320,24605,25066` |
| `hot-lift.log` | `probe-hot-lift` (second session): the spawn frame, then the frames around liftoff and around touchdown | 1,887,283 | 364 | `--spawn 1 --frames 1 --ranges 261-441,2087-2267` |
| `hot-steps.log` | `probe-hot-steps` (third session): the spawn frame, then the frames around each start and stop of the ground reads (105, 205 and 11): a bounce at the spawn, a jump at the first commanded move, a slow lift-off, a fast climb and a bounce after touchdown | 1,436,718 | 274 | `--spawn 1 --frames 1 --ranges 165-210,740-770,960-975,1190-1250,1680-1710,4262-4280,5118-5135,6366-6376,6430-6450,6515-6532` |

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
