# ADR 0005: Make `FakeDcs` follow DCS's traced calls, with ground reads by contact

**Date:** 2026-12-16
**Status:** Superseded by [ADR 0007](0007-ground-reads-stop-after-liftoff.md)

## Context

`FakeDcs` drives an EFM in tests the way DCS does: it calls the exports for a spawn and for each frame. [ADR 0003](0003-fakedcs-follows-dcs-traces.md) made it follow the order and values in probe traces from DCS 2.9.33.31054. Its trace findings hold:

- DCS ends the spawn frame with the first `ed_fm_simulate` (`dt` 0.006).
- DCS sends `ed_fm_set_draw_args_v2` (size 1024) once per frame, twice in the spawn frame, and never the v1 `ed_fm_set_draw_args`.
- DCS sends `ed_fm_set_clouds_density`, then the pair `ed_fm_wind_vector_field_update_request` and `ed_fm_wind_vector_field_done`, before the start call and in every frame.
- DCS also calls the global force and moment exports, `ed_fm_LERX_vortex_update`, and six spawn-time commands, and never `ed_fm_set_property_string`.

Two points changed after it:

- ADR 0003 left `Host::restart` without the clouds and wind-field calls DCS sends between the atmosphere and the start call. `Host::restart` replays the clouds call. The wind-field pair has no `Efm` callback, because `Host` answers the request with "no points" itself, so there is nothing to replay for it.
- New traces (`air-contact.log`, an air start that falls to the ground) show that DCS reads parameters 105, 205 and 11 at the end of a frame's reads in each frame in which the aircraft is in contact with the ground, whatever the start kind. In the traces of ground starts this begins in the first frame after the spawn frame; in the air start it begins only once the aircraft reaches the ground. Reads of 105 and 11 earlier in some frames of every start kind come with DCS's rotor-speed reads, which `FakeDcs` does not make.

## Decision

`FakeDcs` calls the exports in the order and with the values DCS sends in the committed traces, and when a test and the traces disagree, the test changes to match DCS.

- `FakeDcs::frame` reads parameters 105, 205 and 11 after its other reads when `DcsSnapshot::on_ground` is true, and not otherwise.
- `Host::restart` replays the stored surface, mass, world state, body state, atmosphere and clouds, then the last start, in the order DCS sends them at a spawn.
- `crates/dcs-efm/tests/fake_order.rs` pins `FakeDcs::spawn` and `FakeDcs::frame` against the fixtures in `fixtures/dcs/` for cold, hot and air starts, and checks the ground reads against ground contact in every fixture.

## Alternatives Considered

- Keep the old order as the default and add the traced order as an opt-in: tests written against the default would keep passing on an order DCS never uses, and two orders would need upkeep.
- Read 105, 205 and 11 by start kind (ground starts only): `air-contact.log` shows DCS reads them in an air start once the aircraft is on the ground, so a start-kind rule is wrong for any frame after touchdown.

## Consequences

- An EFM tested with `FakeDcs` sees the calls DCS makes, including the first `ed_fm_simulate` in the spawn frame and the ground reads in each frame on the ground.
- A test sets `DcsSnapshot::on_ground` for each frame. `DcsSnapshot::AT_REST` sets it to true.
- `FakeDcs` does not make DCS's rotor-speed reads, so an EFM's answers to those reads go untested by it.
- Whether DCS stops the ground reads when the aircraft leaves the ground is unverified.
- `fake_order.rs` fails if `FakeDcs` drifts from the fixtures, so a change to the fake needs a trace to back it. A new DCS build that changes the order needs new traces, then a change to `FakeDcs` and its tests.
