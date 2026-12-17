# ADR 0007: Keep `FakeDcs`'s ground reads per frame, as DCS stops them after liftoff

**Date:** 2026-12-17
**Status:** Superseded by [ADR 0008](0008-ground-contact-end-rule-unverified.md)

## Context

[ADR 0005](0005-fakedcs-follows-dcs-traces.md) makes `FakeDcs` follow DCS's traced calls. Under it, `FakeDcs::frame` reads parameters 105, 205 and 11 at the end of a frame's reads when `DcsSnapshot::on_ground` is true. It left open whether DCS stops these reads when the aircraft leaves the ground. If DCS kept reading them for the rest of a spawn, `FakeDcs` would need to latch them from the first frame on the ground instead. ADR 0005's other decisions hold: `FakeDcs` calls the exports in the order and with the values of the committed traces, a test that disagrees with the traces changes to match DCS, and `Host::restart` replays the stored surface, mass, world state, body state, atmosphere and clouds, then the last start.

The probe answers every call neutrally and applies no force, so no trace showed an aircraft leaving the ground. The probe has a lift mode, armed by a marker internal fuel in the mission `probe-hot-lift`: a ground-started probe climbs 5 m, holds, and lands. One DCS 2.9.33.31054 session recorded it, cut to `fixtures/dcs/hot-lift.log`. The ground's share of a step is the next frame's `ed_fm_set_current_state` acceleration minus the probe's own force over the mass, minus gravity. The trace shows:

- The ground last pushes in the step of frame 347. DCS reads 105, 205 and 11 to frame 350, then reads only 8 and 108 in frames 351-2176, with the aircraft at least 0.19 m above its spawn height.
- The ground first pushes again in the step of frame 2177, at touchdown, and DCS reads 105, 205 and 11 again from frame 2177.
- After touchdown DCS keeps reading them through short runs of steps the ground does not push on (frames 2207-2210, 2212-2213 and 2215-2216) as the aircraft settles.

## Decision

`FakeDcs::frame` keeps reading 105, 205 and 11 only in frames whose `DcsSnapshot::on_ground` is true, and a test sets `on_ground` false for frames after liftoff and true again from touchdown.

- `DcsSnapshot::on_ground` means "DCS counts the aircraft as in contact with the ground", not "the ground pushes on this step": it starts with the first step the ground pushes on and holds through short gaps in the push.
- `crates/dcs-efm/tests/fake_order.rs` pins the liftoff and touchdown frames, and the settle frames that keep the reads, against `hot-lift.log`.

## Alternatives Considered

- Latch the ground reads from the first frame on the ground to the end of the spawn: `hot-lift.log` shows DCS stops them in the air, so a latched fake makes calls DCS does not make.
- Derive `on_ground` inside `FakeDcs` from the snapshot's height or acceleration: DCS's rule for ending contact is not known, so a derived rule would be a guess the test cannot see.

## Consequences

- An EFM tested with `FakeDcs` sees the ground reads stop after liftoff and come back at touchdown when its test sets `on_ground` per frame as DCS does.
- `FakeDcs` itself does not change: it already reads them only when `on_ground` is true.
- Which rule ends contact after liftoff, a count of steps without a push or a height, is unverified. A test that needs the exact frame must take it from a trace.
- The finding rests on one session, one hot start, and one probe shape with three wheels. A trace of a cold start or of another shape could show a different lag.
- `hot-lift.log` breaks the contact rule of `the_ground_params_follow_ground_contact_in_the_traces` (first acceleration that is not free fall, latched), because the probe's lift force makes every acceleration in the air not free fall. That test leaves it out.
