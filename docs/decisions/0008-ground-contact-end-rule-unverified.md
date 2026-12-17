# ADR 0008: Keep `on_ground` set by the test, as no rule tied to the push ends DCS's ground reads

**Date:** 2026-12-17
**Status:** Accepted

## Context

[ADR 0007](0007-ground-reads-stop-after-liftoff.md) keeps `FakeDcs::frame` reading parameters 105, 205 and 11 only in frames whose `DcsSnapshot::on_ground` is true, with the test setting `on_ground` per frame. It left open which rule DCS uses to end contact after liftoff. The candidates were a rise of about 1 cm above the height at the last step the ground pushes on, an up speed past about 0.5 m/s, a height about 0.19 m above the spawn height, and about 34 ms of wall time since the last pushed step.

ADR 0007 took the ground's share of a step from the next frame's `ed_fm_set_current_state` acceleration. A frame's acceleration is the velocity change since the previous frame's state, and it matches the force the aircraft returned in the same frame to 1e-4 m/s2 in the air. So the ground's share of the step that ends in a frame is that frame's acceleration minus the aircraft's force over the mass, minus gravity, and every pushed step in ADR 0007 is one frame later. In `fixtures/dcs/hot-lift.log` the ground last pushes in the step of frame 348, not 347. It first pushes again at touchdown in the step of frame 2178, one frame after the reads start at frame 2177. The steps it does not push on as the aircraft settles are 2208-2211, 2213-2214 and 2216-2217.

A third DCS 2.9.33.31054 session recorded the probe's step profile (mission `probe-hot-steps`). The probe climbed at 0.05 m/s with holds at 0.05, 0.1, 0.2 and 0.5 m, settled, then climbed at 1 m/s. The session is cut to `fixtures/dcs/hot-steps.log`. It rejects every candidate:

- Rise: the reads stop at frame 1214, 0.04 mm above frame 1212, the last pushed step, and at frame 1691, 0.6 mm above frame 1688.
- Up speed: they stop at frame 1214 at 0.002 m/s, and go on at frame 5130 at 0.89 m/s.
- Height: frame 972, 0.43 m above the spawn height, reads them.
- Time: they stop 0.2 ms after the last pushed step at frame 1214, and 103 ms after it at frame 1704.
- Frames 1694-1703 read them again with no pushed step from frame 1689 to 1710.

The probe was level within 0.01 rad at the slow stops. Every frame in which the reads start or stop is 1, 4 or 7 mod 10 after the spawn's `ed_fm_configure`: 14 changes in `hot-steps.log`, 2 in `hot-lift.log`, and 1 in `fixtures/dcs/air-contact.log`. At those frames, the reads stopped exactly when the ground pushed on neither that frame's step nor the next. That fits all 8 stops but not frames 1697 and 1701, so it is not a rule.

## Decision

`FakeDcs` keeps `DcsSnapshot::on_ground` as an input the test sets, and its docs state the rule that ends contact as unverified.

- `crates/dcs-efm/tests/fake_order.rs` pins only what the traces show: each rejected candidate at its named frame, the 10-frame grid of changes in three spawns, and the corrected pushed frames of `hot-lift.log`.
- The docs of `DcsSnapshot::on_ground` and of the ground-read constant in `crates/dcs-efm/src/fake.rs` say that a test's own contact rule matches DCS's liftoff and touchdown frames only within a few frames.

## Alternatives Considered

- Replace `on_ground` with a `ground_push` input and derive contact inside `FakeDcs`: no rule fits every frame, so the derived frames would be a guess.
- A second DCS session to find the rule: the owner allowed one session.

## Consequences

- An EFM tested with `FakeDcs` sees the ground reads only where its test puts them. DCS can start them up to 4 frames before the first pushed step, and end them 2 to 16 frames after the last one.
- The 10-frame grid hints that DCS updates contact in its own cycle, but the start rule and the end rule stay unverified.
- The evidence is three sessions in one DCS build (2.9.33.31054): one probe shape with three wheels, hot starts and one air start. A cold start, another shape, or another build could differ.
- ADR 0007's frame numbers for pushed steps (347, 2177, 2207-2210, 2212-2213, 2215-2216) are one frame early. This ADR gives the corrected ones, and ADR 0007's decision is unchanged.
