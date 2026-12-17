# ADR 0004: Let a spawn cut carry the schema lines it needs

**Date:** 2026-12-16
**Status:** Accepted

## Context

[ADR 0002](0002-cut-dcs-traces-to-small-fixtures.md) commits each DCS trace as a fixture of at most 2 MB, cut from an untracked raw probe log by `tools/trace-cut` with one recorded command. Under it, a cut keeps lines byte for byte and in order, so a `--spawn` cut is one contiguous slice of its spawn.

Probe log format 2 changes that (see [ADR 0006](0006-probe-log-format-2.md)). The probe writes each schema once, as an `E` line before its first `C` line, and later `C` lines name the schema by number. A raw log holds several spawns. The second and later spawns use schemas whose `E` lines were written during an earlier spawn, so a contiguous slice of one of them does not parse.

The probe writes the `H` line at `ed_fm_configure`. DCS calls `ed_fm_set_plugin_data_install_path` before that, so the spawn's first call comes before its `H` line.

## Decision

A `--spawn` cut keeps each `E` line from before the spawn that one of its kept `C` lines names, moves those lines ahead of the spawn's first line in their order, and drops the other lines before the spawn.

- A spawn starts at the calls just before its `H` line, back to the last `ed_fm_release` or a line that is neither a call nor an `E` line, so the cut keeps the spawn's `ed_fm_set_plugin_data_install_path` call. A spawn runs to the next spawn's start.
- An export can have several schema numbers, for example after the probe writes its schemas again following a failed file write. The cut keeps the `E` line of each number it needs and no other.
- Every other rule of ADR 0002 holds: the kept lines are byte for byte and in order, the cut fails over `--max-bytes` (default 2,000,000), the fixtures table in [README.md](../../README.md) records each fixture's options, and raw logs never enter the repository.
- Fixtures live in `fixtures/dcs/`, a folder whose name does not change with the DCS version; `fixtures/dcs/dcs-version.txt` holds the DCS build they were recorded in.

## Alternatives Considered

- Keep every `E` line before the spawn: the fixture holds schemas no kept line uses, and a reader cannot tell which ones the spawn needs.

## Consequences

- A fixture is a subset of its raw log's lines, not one contiguous slice. It parses and replays on its own.
- A fixture's line numbers do not match its raw log's. Comments and tests that cite a line cite the fixture's line.
- A cut of a later spawn starts with `E` lines, then the spawn's `ed_fm_set_plugin_data_install_path` call, then its `H` line. The probe does not write the calls before its first `ed_fm_configure`, so a cut of the log's first spawn starts with its `H` line.
- `tools/trace-cut/tests/cut.rs` pins which `E` lines a spawn cut keeps, including after a failed write gives an export a second number.
- A new DCS build that changes the call order or values needs new recordings, which replace the fixtures in `fixtures/dcs/` and the build in `dcs-version.txt`.
