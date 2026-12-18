# ADR 0001: Take DCS axis signs from stock aircraft, not a pilot's hardware

**Date:** 2026-12-16
**Status:** Superseded by [ADR 0009](0009-device-axis-values-follow-the-pilot-setup.md)

## Context

An EFM receives each control axis from DCS through `ed_fm_set_command` as a command id and a value in -1..1. The ids are DCS's axis commands, such as `iCommandPlanePitch`, which the probe mod's joystick input file binds, and probe traces show them arriving at `ed_fm_set_command`. Neither shows which direction a positive value means. A flight model that gets a sign wrong flies with a reversed control.

The probe DLL logs every `ed_fm_set_command` call, so a probe run shows the ids and values DCS sends. It does not show which way the pilot moved the control. DCS applies the pilot's device, invert, and curve settings before the value reaches the EFM, so the same physical motion can give a different value on another setup. Keyboard commands reach the EFM under their own ids with value 0; DCS does not map them onto axis ids.

## Decision

Take each axis sign from scripted holds on DCS's stock aircraft: send a fixed value on an axis id with `LoSetCommand` in a stock UH-1H and Ka-50 III, and read the direction from DCS's controls indicator and the cockpit draw args.

The signs found in DCS 2.9.33.31054:

| Id | Axis | Positive value |
|---|---|---|
| 2001 | Cyclic pitch | Cyclic aft |
| 2002 | Cyclic roll | Cyclic right |
| 2003 | Pedals | Right pedal |
| 2087 | Collective | Collective down (-1 is full up) |
| 2004 | Throttle | Toward idle (-1 is full throttle) |

The `Command` constants in `crates/dcs-efm/src/types.rs` (`PITCH`, `ROLL`, `RUDDER`, `THROTTLE`, `COLLECTIVE`) document these signs. Probe traces confirm that DCS passes a scripted axis value to the EFM unchanged.

## Alternatives Considered

- Physical sweep (a pilot moves each control through its range while the probe records): the recorded values depend on that pilot's devices, invert settings, and curves. A force-feedback stick and an unshaped throttle make the result specific to one setup.
- Key commands (press keys that move a control and read the EFM input): keys arrive under their own ids with value 0, so they give no axis sign.

## Consequences

- The signs hold for any pilot setup, because DCS applies device settings before the value reaches the EFM.
- The signs come from stock aircraft, not the EFM itself; a probe trace shows ids and values but cannot show direction.
- The collective and throttle holds have cockpit arg evidence only, no controls-indicator screenshot, and ran with input devices plugged in. Whether a plugged-in device overrides a scripted hold is unknown.
- A new DCS version can change a sign. Repeat the stock-aircraft check when the DCS build changes the command handling, and update the `Command` rustdoc.
