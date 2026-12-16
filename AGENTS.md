# AGENTS.md

- **Know no aircraft.** No aircraft, model, or mod code or data goes here. Only ED's API and DCS behavior, plus a minimal probe mod that loads the probe DLL: a placeholder test vehicle whose made-up round values are labeled as test values.
- **Contain all `unsafe` code at the FFI boundary.** The safe API exposes no raw pointers. Panics never cross into DCS.
- **Record how DCS behaves only from evidence.** Tag each claim with its source: ED's header, a probe run or flight, or unverified.
