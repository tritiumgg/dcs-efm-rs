# ADR 0003: Make `FakeDcs` follow DCS's traced call order

**Date:** 2026-12-16
**Status:** Superseded by [ADR 0005](0005-fakedcs-follows-dcs-traces.md)

## Context

`FakeDcs` drives an EFM in tests the way DCS does: it calls the exports for a spawn and for each frame. Its first order came from ED's header and assumptions, not from traces. Probe traces from DCS 2.9.33.31054 show that order was wrong in several ways:

- DCS ends the spawn frame with the first `ed_fm_simulate` (`dt` 0.006); the old fake ran no simulate in the spawn.
- DCS sends `ed_fm_set_draw_args_v2` (size 1024) once per frame, twice in the spawn frame, and never the v1 `ed_fm_set_draw_args`.
- DCS sends `ed_fm_set_clouds_density`, then the pair `ed_fm_wind_vector_field_update_request` and `ed_fm_wind_vector_field_done`, before the start call and in every frame.
- DCS also calls the global force and moment exports, `ed_fm_LERX_vortex_update`, and six spawn-time commands, and never `ed_fm_set_property_string`.

An EFM that passes its tests against the old order can still break in DCS, for example by allocating or reading unset state in the spawn frame.

## Decision

`FakeDcs` calls the exports in the order and with the values DCS sends in the committed traces, and when a test and the traces disagree, the test changes to match DCS.

`crates/dcs-efm/tests/fake_order.rs` pins `FakeDcs::spawn` and `FakeDcs::frame` against the fixtures in `fixtures/dcs/` for cold, hot, and air starts.

## Alternatives Considered

- Keep the old order as the default and add the traced order as an opt-in: tests written against the default would keep passing on an order DCS never uses, and two orders would need upkeep.

## Consequences

- An EFM tested with `FakeDcs` sees the calls DCS makes, including the first `ed_fm_simulate` in the spawn frame.
- Existing tests that relied on the old order changed their expected counts and values, such as the first frame's forces and the number of simulates.
- `fake_order.rs` fails if `FakeDcs` drifts from the fixtures, so a change to the fake needs a trace to back it.
- A new DCS build that changes the order needs new traces, then a change to `FakeDcs` and its tests.
- `Host::restart` does not yet replay the clouds and wind-field calls DCS sends between the atmosphere and the start call.
