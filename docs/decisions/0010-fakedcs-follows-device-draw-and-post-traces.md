# ADR 0010: Make `FakeDcs` follow the device, draw-argument, cockpit and post traces

**Date:** 2026-12-18
**Status:** Accepted

## Context

[ADR 0005](0005-fakedcs-follows-dcs-traces.md) makes `FakeDcs` call the exports in the order and with the values DCS sends in the committed traces, and has a test change to match DCS when the two disagree. [ADR 0007](0007-ground-reads-stop-after-liftoff.md) supersedes ADR 0005 and keeps that rule, and [ADR 0008](0008-ground-contact-end-rule-unverified.md), which supersedes ADR 0007, changes only the ground reads, so the rule stands in ADR 0008. New probe sessions, in DCS 2.9.33.31054 with the owner's input devices connected and in DCS 2.9.34.31370, recorded calls the fake did not make or made with other values:

- Posts: every `ed_fm_suspension_feedback` call in every `uh-60a` fixture in `fixtures/dcs/` reports all nine values 0, `integrity_factor` included: level rests, an air start that falls to the ground, a touchdown and its bounces, a tipped rest and damage bursts. `DcsSnapshot::AT_REST` reported `integrity_factor` 1. The probe's shape has no wheel cells, and `dcs.log` reports no cell for its wheels at each spawn. On the `MI-24W` shape, whose collision shell has the wheel cells, the probe parked level reported a load on its nose post only, about a third of its weight (3,286 N up, at 2.415 m forward and 1.250 m down, compression 0.173, integrity 0), and all nine values 0 on the two main posts [seen in DCS 2.9.34.31370] (`fixtures/dcs/refuel-stop.log`). What carries the rest of the weight is unverified.
- Draw arguments: DCS writes some entries of the `ed_fm_set_draw_args_v2` array itself, before the call, with fixed timing: some at the first call of a spawn, some at every later call, one after each cockpit call, and some at 50 Hz ticks of the frame counter (`fixtures/dcs/draw.log`). The first `D` line of each spawn lists only the first call's entries, so DCS passes a fresh array at each spawn. The fake wrote none.
- Cockpit array: with a cockpit shape (the stock `Cockpit_Su-25T`), DCS 2.9.34.31370 passes `ed_fm_set_fc3_cockpit_draw_args_v2` an array of 1024 at every call and writes nothing into it (`fixtures/dcs/cockpit.log`, `draw.log`). DCS 2.9.33.31054, with no cockpit shape, passed a null array of size 0 (`cold.log`). No spawn shows 2.9.34 without a shape, so whether the shape or the build makes the difference is unverified. The fake passed the null array.
- Device axes: with input devices connected, DCS sends a moving axis in the spawn frame among its spawn commands, between `1609 = 0` and `2035 = 0`: the pedal axis came there as 12 to 16 calls in each start kind. It sends no resting value of a still axis (`fixtures/dcs/device-spawn.log`). The fake had no way to send an axis in the spawn frame.

## Decision

`FakeDcs` follows these traces, under the rule first set in ADR 0005, which stands through ADR 0008; this ADR applies that rule and supersedes no ADR.

- `DcsSnapshot::AT_REST` posts report all nine values 0.
- Before each `ed_fm_set_draw_args_v2` call, `FakeDcs` writes the entries DCS writes itself, in the traced timing, from a fresh array at each spawn (`DCS_FIRST_DRAW_ARGS`, `DCS_DRAW_ARGS`, `DCS_SPAWN_VARYING_DRAW_ARGS`, `DCS_COCKPIT_DRAW_ARG`, `DCS_TICK_DRAW_ARGS` in `crates/dcs-efm/src/fake.rs`). It writes the undamaged values, and the neutral spawn's values of 324 and 325, which DCS changes at every spawn.
- `FakeDcs` models an aircraft with a cockpit shape: it passes `ed_fm_set_fc3_cockpit_draw_args_v2` an array of 1024, fresh at each spawn, and writes nothing into it.
- `FakeDcs::spawn_axes` holds axis commands that `FakeDcs::spawn` sends between `1609 = 0` and `2035 = 0`. It is empty by default, as with no input device.
- `crates/dcs-efm/tests/fake_order.rs` pins each against the fixtures; `crates/dcs-efm/tests/trace_draw.rs` and `trace_cockpit.rs` pin the traced draw arguments and cockpit array.

## Alternatives Considered

- Keep the null cockpit array: an aircraft with a cockpit shape gets an array in DCS 2.9.34, so its writes into it would go untested. An aircraft that ships a cockpit has a shape.
- Write 324 and 325 with new values at each spawn, as DCS does: what sets them is unverified, and fixed values keep tests repeatable.

## Consequences

- An EFM tested with `FakeDcs` sees the draw arguments DCS writes, so a test catches an EFM that relies on an entry DCS overwrites.
- Posts that report zeros test no post-load code. What DCS reports for posts that touch the ground, beyond one parked rest on the `MI-24W` shape, is unverified, and a test of post loads sets its own snapshot.
- The draw-argument values and the cockpit array come from DCS's stock UH-60A shape and one cockpit shape, and may differ with another shape or build. An EFM with no cockpit shape gets an array in `FakeDcs` that DCS 2.9.33 did not pass it.
- The fake writes no damage values (DCS ramps 50, 99 and 459 after damage).
- A test that needs device axes at a spawn sets `spawn_axes` itself; the fake does not model which axes move.
