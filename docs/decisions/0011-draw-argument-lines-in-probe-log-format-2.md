# ADR 0011: Add draw-argument `D` lines to probe log format 2 without a new format number

**Date:** 2026-12-18
**Status:** Accepted

## Context

[ADR 0006](0006-probe-log-format-2.md) defines probe log format 2: an `H` line names the format, each schema is an `E` line, each call is a `C` line, and `dcs_efm::replay` reads format 2 only, rejecting an `H` line of another format. A `C` line logs a draw-argument array as pointer and size only, so no log showed which entries DCS writes into the arrays it passes to `ed_fm_set_draw_args_v2` and `ed_fm_set_fc3_cockpit_draw_args_v2`.

Every committed fixture in `fixtures/dcs/` was in format 2. A new line kind is needed to record array entries, and the probe, `dcs_efm::replay` and `tools/trace-cut` change together in this repository.

## Decision

Format 2 gains a `D` line for draw-argument entries, and the format number stays 2.

- `D,<t_ns>,<frame>,<export>,<index>=<value>;...` lists the entries of a draw-argument array, passed to `export` (its full name), that differ on entry from what the probe left there after its previous call to that export. The first call of a spawn lists every entry that is not `+0.0`. Indexes are 0-based and increasing. The probe writes a `D` line under the same sampling as its `C` lines.
- `dcs_efm::replay` parses a `D` line into `replay::Line::DrawArgs` and does not dispatch it: `replay` skips it, and replayed draw-argument calls get zeroed arrays as before. It rejects a `D` line whose export takes no draw arguments or whose indexes do not increase.
- `tools/trace-cut` keeps a `D` line only in a frame it keeps in full: a frame in a configure window, or a frame with an `ed_fm_set_command` (with `--ranges`, a frame in a range in its place). It drops a `D` line in a frame where it keeps only the calls the probe always logs.
- [`examples/probe/src/format.rs`](../../examples/probe/src/format.rs) defines the line.

The number stays 2 because no format-2 line changed: every log written before the `D` line is still a valid format-2 log, and a log keeps parsing with any of its `C` or `D` lines removed, as long as every `E` line stays. A new number would make `replay` reject every committed fixture, unless it read two numbers for one layout.

## Alternatives Considered

- Format 3: every committed fixture would need recording again, or `replay` would need to accept two numbers. Neither gives a reader anything, since no other line changed.

## Consequences

- Fixtures recorded before and after the `D` line replay with the same reader. Those recorded in DCS 2.9.34.31370 hold `D` lines; the earlier ones hold none.
- The `H` line does not say whether a log can hold `D` lines. A reader built before them fails on a log that has one, with "unknown line kind", and the format number does not warn it.
- A later change to an existing line kind needs a new format number; a new line kind that no existing line depends on can join format 2 the same way.
- Replay does not apply logged entries to the arrays it passes, so a replayed EFM sees zeroed arrays, not what DCS wrote. Tests that need DCS's entries read `Line::DrawArgs` themselves or use `FakeDcs`.
- `replay::Line::DrawArgs` is a public API addition behind the `test-support` feature.
