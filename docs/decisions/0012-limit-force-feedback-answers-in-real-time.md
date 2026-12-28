# ADR 0012: Limit every force-feedback answer of the probe, in real time

**Date:** 2026-12-28
**Status:** Accepted

## Context

The probe's force-feedback mode answers DCS's stick-force ids (2123-2130 of `ed_fm_get_param`) from a script: a spring center, a spring stiffness and a shake for pitch and roll. On a force-feedback base these answers move a real stick. A strong base can throw the stick against a person or a desk if the spring's center jumps, or if a stiff spring comes on while the stick rests far from the center.

A limit per second of model time is not enough. DCS steps the flight model by a fixed 0.006 s [seen in DCS 2.9.33.31054 and 2.9.34.31370: every logged `ed_fm_simulate` call in `fixtures/dcs/`]. If it runs more of those steps per real second, under time acceleration or to catch up after a stall, a limit in model time lets the stick move faster than intended.

The DLL cannot measure the force, and it cannot control what DCS leaves on the base once the mission ends.

## Decision

One function, `limit` in [`examples/probe/src/ffb.rs`](../../examples/probe/src/ffb.rs), is the only source of the mode's answers, and no answer changes suddenly, whatever the script asks.

- Each value is clamped to a range, and a value that is not finite counts as 0.
- Each center, stiffness and shake amplitude moves at most at a fixed rate. The rate holds in real time: a step counts only as much time as has passed on a monotonic clock, with a small cap on the time saved up. Script time uses the same step, so a script falls behind after a stall and never catches up.
- A spring comes on slowly, with its center at 0. The center moves away from 0 only while the spring is on. The spring goes off only after the center is back at 0.
- A shake's frequency changes only while its amplitude is 0.
- A second start call in one spawn continues from the present answers under the same rules. A new instance starts with every answer at 0.

The values of the limits are in `ffb.rs`, and `examples/probe/tests/ffb.rs` tests the rules on every script, at normal speed, at 8 times speed, after a stall, after a pause and with a stopped clock.

## Alternatives Considered

- Rely on the scripts to ask only for gentle values: one wrong table entry, or a restart in the middle of a script, would move the stick at once.
- Limit per second of model time only: at 8 times speed the center could move 8 times as fast.
- Send 0 for every value at once to stop: DCS reads the ids one at a time, and whether it sends each value to the base as it reads it is unverified, so a center could jump while the spring is still on.

## Consequences

- A new script cannot bypass the limits: it is a table of values that pass through `limit`. Loosening a limit is a change to `ffb.rs` that needs the consent of the person at the stick.
- A script takes longer than its table says when DCS stalls or runs below 20 frames per second. Instructions shown to the pilot must not assume that a script has ended on time.
- The probe cannot play a fast change of center or stiffness, so it cannot show how DCS or a base handles one.
- The rules do not cover leaving a mission, a crash or a respawn with the spring on: DCS drops the instance, and what it leaves on the base is unverified. End a flight only after the script has brought the spring to 0.
- DCS's own force-feedback settings and the base's software can scale every force after the DLL. The limits bound what the DLL asks for, not the force at the grip.
- A flight model that sends force feedback has the same hazard. This record covers the probe; such a DLL needs its own limits.
