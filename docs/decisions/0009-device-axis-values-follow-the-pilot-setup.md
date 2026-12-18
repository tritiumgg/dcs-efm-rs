# ADR 0009: Take axis signs from stock aircraft, and leave a device value's sign to the pilot's setup

**Date:** 2026-12-18
**Status:** Accepted

## Context

An EFM receives each control axis from DCS through `ed_fm_set_command` as a command id and a value in -1..1. [ADR 0001](0001-axis-signs-from-stock-aircraft.md) takes each axis sign from scripted holds (`LoSetCommand`) on DCS's stock UH-1H and Ka-50 III, and the `Command` constants in `crates/dcs-efm/src/types.rs` document those signs. It held that the signs hold for any pilot setup, because DCS applies device settings before the value reaches the EFM, and it left open whether a plugged-in device overrides a scripted hold.

Probe sessions with the owner's input devices connected (among them a force-feedback stick with no centering spring) answer both points:

- Scripted values arrive unchanged with a device bound: a pitch hold of 0.3125 arrived bit for bit before the owner set an invert and a curve on the pitch axis, and 0.3125 and -0.6875 on 2001, 2002, 2003, 2004 and 2087 arrived bit for bit after it (DCS 2.9.33.31054, `fixtures/dcs/device-axes.log`).
- A held scripted value lasts until DCS sends the next device value on that axis. The pedals, sent in almost every frame, replaced a hold 2-3 frames later. A stick left alone kept a pitch hold for 9,542 frames. Throttle and collective, with no device bound, kept their holds to the end of the spawn (`device-axes.log`). That DCS sends a device value when the device's reading changes is unverified: it also sent values equal to the one before.
- DCS sends no resting value of a still axis at a spawn. A pedal axis whose reading changed in almost every input poll arrived in every spawn frame; untouched stick axes first came 34 to 503 frames after `ed_fm_configure`; collective and throttle never came from a device (`fixtures/dcs/device-spawn.log`).
- The pilot's DCS invert flips the sign of a device value. With the pitch invert and a curve set, the owner's full forward push arrived as +1 on 2001 (DCS 2.9.33.31054, `fixtures/dcs/device-forward.log`). With no invert and no curve in DCS, the same push on the same stick arrived as -1.0 (DCS 2.9.34.31370, `fixtures/dcs/device-push.log`; the value fell from -0.217 at rest to -1.0). The two pushes ran in different DCS builds.
- The owner's stick is also inverted at the device by its vendor software, by the owner's account. So the sign full forward gives on a device with no vendor invert is unverified.

## Decision

The `Command` constants keep the signs DCS's stock aircraft give scripted values, and the binding passes every axis value, scripted or from a device, to the EFM unchanged, without correcting a device value's sign.

- The signs of ADR 0001 stand for scripted values: +2001 cyclic aft, +2002 cyclic right, +2003 right pedal, +2087 collective down (-1 full up), +2004 throttle toward idle (-1 full throttle).
- A device value's sign is the pilot's setup: the device, its vendor software, and the DCS invert and curve. The EFM cannot tell them apart and does not try.
- An EFM keeps its own default for each axis from each start until DCS sends that axis, since DCS sends no resting value at a spawn.
- `crates/dcs-efm/tests/trace_signs.rs` pins the unchanged scripted values with devices and shaping, the device value that ends each hold, forward as +1 with the invert set, and forward as -1.0 with no DCS invert.

## Alternatives Considered

- Correct a device value's sign in the binding from a known stick direction: the EFM sees only the id and value, and the same push arrived as +1 and -1.0 under two DCS settings, so no rule in the binding is right for every pilot.
- Wait for a resting value at a spawn before flying an axis: DCS sends none for a still axis, so an EFM could wait for the whole flight.

## Consequences

- A pilot whose DCS invert or vendor software reverses an axis flies that axis reversed in the EFM, as in any DCS aircraft; the fix is in the pilot's settings, not the EFM.
- Tests that hold an axis with a scripted value hold it only until the next device value; with a device that sends often, such as pedals, a hold lasts 2-3 frames.
- An EFM flies its default for an axis until the pilot moves it. A default that differs from the real control's position gives a jump at the first value.
- The sign full forward gives on a stick with no vendor invert, and which reading changes make DCS send a value, are unverified.
- A new DCS version can change a sign. Repeat the stock-aircraft check when the DCS build changes the command handling, and update the `Command` rustdoc.
