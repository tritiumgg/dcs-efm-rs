# ADR 0002: Commit DCS traces only as small fixtures cut by `trace-cut`

**Date:** 2026-12-16
**Status:** Accepted

## Context

The probe DLL logs every call DCS makes to an EFM. In DCS 2.9.33 a probe log grows about 0.4 MB/s at full rate, and one recording session of three spawns made a 63-72 MB log. A full-rate frame is about 8-9 KB at the median and up to about 100 KB when an input device sends a burst of `ed_fm_set_command` calls. Tests need real DCS traces to replay, but logs of that size do not belong in git.

## Decision

Commit each DCS trace as a fixture of at most 2 MB, cut from an untracked raw probe log by `tools/trace-cut` with one command whose options are recorded.

- `--spawn <n>` takes one spawn from a raw session log, `--frames <n>` keeps that many full frames after `ed_fm_configure`, and `--ranges` keeps chosen frame ranges, such as the frames with scripted commands. The tool fails if the result is over `--max-bytes` (default 2,000,000).
- The fixtures table in [README.md](../../README.md) records each fixture's session and `trace-cut` options.
- Raw probe logs never enter the repository.
- Fixtures live in `fixtures/dcs/`, a folder whose name does not change with the DCS version; `fixtures/dcs/dcs-version.txt` holds the DCS build they were recorded in. Re-record only when DCS's EFM API or the way it calls the exports changes.

## Alternatives Considered

- Rely on the 300-frame default: real frames measured 8-9 KB, so 300 frames exceed 2 MB and the cut fails. Each fixture passes `--frames` and records it instead.
- Trim the raw log with an untracked `awk` step before `trace-cut`: the step would not be recorded, so a fixture could not be rebuilt from the raw log with one command. `--spawn` does the split inside the tool.

## Consequences

- The repository stays small, and each fixture can be rebuilt from its raw log with one recorded command.
- Raw logs are kept outside the repository. A fixture cannot be extended without the raw log it came from.
- A fixture holds a short window of each spawn. Behavior that appears only later in a flight, or only in a dropped frame, is not in the fixtures.
- The 2 MB limit bounds bytes, not frames: a paused DCS can pile many calls into one frame, so a frame window can go over the limit. The cut then fails, and the user passes a smaller `--frames` or narrower `--ranges`.
- A new DCS build that changes the call order or values needs new recordings, which replace the fixtures in `fixtures/dcs/` and the build in `dcs-version.txt`.
