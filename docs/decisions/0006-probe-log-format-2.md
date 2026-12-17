# ADR 0006: Write each schema once in probe log format 2

**Date:** 2026-12-16
**Status:** Accepted

## Context

The probe DLL logs every call DCS makes to an EFM, one line per call. In log format 1, each call line named its export and every input and output, as `C,<seq>,<t_ns>,<frame>,<thread>,ed_fm_<export>,<name>=<value>,...,|,<name>=<value>,...`. Those names are the same on every call of an export. `ed_fm_get_param` calls alone are about half of a log's bytes: 51-55% of the bytes of a whole format-1 file, for each fixture in `fixtures/dcs/` written in format 1.

Fixtures are cut to at most 2 MB (see [ADR 0004](0004-spawn-cuts-carry-their-schema-lines.md)), so the bytes per call bound how many frames a fixture holds.

## Decision

Probe log format 2 writes each schema once, as an `E` line, and each call as a `C` line of the schema number and the values only.

- `E,<schema>,<export>,<input name>,...,|,<output name>,...` names an export, without its `ed_fm_` prefix, and its inputs and outputs, in the order and with the names of ED's header. The probe numbers schemas from 1 in order of first use and writes a schema's `E` line before its first `C` line.
- `C,<seq>,<t_ns>,<frame>,<thread>,<schema>,<value>,...` gives one value per name of the schema.
- After a failed file write, the probe cuts the file back to its length before the lost batch, so no partial line stays, and drops the `C` lines appended since, counted in the next `X` line. It then writes each schema's `E` line again, under a new number, before that schema's next `C` line. No number is defined twice in one log. If the file cannot be cut back, the probe writes nothing more to it.
- `dcs_efm::replay` reads format 2 only. It rejects an `H` line of another format and a `C` line whose schema has no earlier `E` line.

[`examples/probe/src/format.rs`](../../examples/probe/src/format.rs) defines the format.

## Alternatives Considered

- Keep a format-1 reader next to the format-2 reader: every fixture was recorded again in format 2, so a format-1 reader would serve only old raw logs. New logs are captured instead.

## Consequences

- A format-2 call line is 0.52-0.55 of the bytes of the same call in format 1, across the fixtures, so a fixture holds about twice the frames in the same 2 MB.
- A `C` line no longer stands alone: a reader needs its schema's `E` line. A cut that drops lines must keep the `E` lines its kept `C` lines name.
- An export can have several schema numbers in one log, after a failed write or when a null pointer input changes its names. Readers key schemas by number, not by export.
- A failed write loses its batch of calls. The log still parses, and the `X` line counts only the lines dropped after the batch, not the batch itself.
- Format-1 logs cannot be replayed or cut. Any trace kept only in format 1 must be recorded again.
