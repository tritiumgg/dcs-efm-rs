//! The probe DLL: it answers every `ed_fm_*` call with a neutral value and logs every
//! call DCS makes, with its raw arguments in DCS axes, so its log can be replayed.
//!
//! The log format is in [`format`]. The log goes to `<DCS user folder>\Logs\
//! efm-probe-<unix seconds>.log` ([`paths`]).
//!
//! Allocation: only in the first `ed_fm_configure` (buffers, file, writer thread) and
//! on the writer thread. A call traced before the first `ed_fm_configure` is counted
//! in the `H` line's `pre_init`, not written.
//!
//! Sampling: every call of every frame for the first 3,000 frames (18 s) after each
//! `ed_fm_configure`, then every call of every 100th frame. Calls of exports DCS does
//! not make every frame (all but steps 1-11 of dcs-behavior.md section 1.2) are
//! always written.

#![deny(unsafe_code)]

pub mod format;
pub mod paths;
pub mod sink;

use std::cell::Cell;
use std::fs::OpenOptions;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use dcs_efm::{CallRecord, DcsConfig, ED_HEADER_REVISION, EXPORTS, Efm, Export};

use crate::format::{Header, Stamp};
use crate::sink::{BUFFER_BYTES, Sink};

/// The probe's version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Frames after each `ed_fm_configure` in which every call is written.
pub const FULL_FRAMES: u64 = 3_000;
/// After [`FULL_FRAMES`], every call of each frame whose number is a multiple of this
/// is written.
pub const SAMPLE_EVERY: u64 = 100;

/// Exports DCS calls every frame (dcs-behavior.md section 1.2, steps 1-11)
/// [seen in DCS]. Every other export is always written.
pub const PER_FRAME: [Export; 19] = [
    Export::ChangeMass,
    Export::GetParam,
    Export::SuspensionFeedback,
    Export::AddLocalForce,
    Export::AddLocalMoment,
    Export::AddLocalForceComponent,
    Export::AddLocalMomentComponent,
    Export::GetShakeAmplitude,
    Export::PopSimulationEvent,
    Export::GetInternalFuel,
    Export::GetExternalFuel,
    Export::SetDrawArgs,
    Export::EnableDebugInfo,
    Export::SetSurface,
    Export::SetCurrentMassState,
    Export::SetCurrentState,
    Export::SetCurrentStateBodyAxis,
    Export::SetAtmosphere,
    Export::Simulate,
];

struct Counters {
    seq: AtomicU64,
    frame: AtomicU64,
    configure_frame: AtomicU64,
    pre_init: AtomicU64,
    calls: [AtomicU64; EXPORTS.len()],
    panics: [AtomicU64; EXPORTS.len()],
    next_thread: AtomicU32,
}

static COUNTERS: Counters = Counters {
    seq: AtomicU64::new(0),
    frame: AtomicU64::new(0),
    configure_frame: AtomicU64::new(0),
    pre_init: AtomicU64::new(0),
    calls: [const { AtomicU64::new(0) }; EXPORTS.len()],
    panics: [const { AtomicU64::new(0) }; EXPORTS.len()],
    next_thread: AtomicU32::new(1),
};

static START: OnceLock<Instant> = OnceLock::new();
static SINK: OnceLock<&'static Sink> = OnceLock::new();

thread_local! {
    static THREAD: Cell<u32> = const { Cell::new(0) };
}

fn thread_number() -> u32 {
    THREAD
        .try_with(|t| {
            if t.get() == 0 {
                t.set(COUNTERS.next_thread.fetch_add(1, Ordering::Relaxed));
            }
            t.get()
        })
        .unwrap_or(0)
}

fn t_ns() -> u64 {
    let start = START.get_or_init(Instant::now);
    u64::try_from(start.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

/// True if a call of `e` in frame `frame` is written.
pub fn should_write(e: Export, frame: u64, configure_frame: u64) -> bool {
    !PER_FRAME.contains(&e)
        || frame.saturating_sub(configure_frame) < FULL_FRAMES
        || frame.is_multiple_of(SAMPLE_EVERY)
}

/// Writes the `X` and `K` lines after each buffer, on the writer thread.
fn trailer(out: &mut Vec<u8>, dropped: u64, counts_due: bool) {
    use std::io::Write;
    let t = t_ns();
    let frame = COUNTERS.frame.load(Ordering::Relaxed);
    if dropped > 0 {
        let _ = writeln!(out, "X,{t},{frame},dropped={dropped}");
    }
    if counts_due {
        let _ = write!(out, "K,{t},{frame},");
        let mut first = true;
        for (name, n) in EXPORTS.iter().zip(&COUNTERS.calls) {
            let n = n.load(Ordering::Relaxed);
            if n > 0 {
                let _ = write!(out, "{}{name}={n}", if first { "" } else { ";" });
                first = false;
            }
        }
        let _ = writeln!(out);
    }
}

/// Opens the log and starts the writer. Allocates; runs once per DLL load.
fn open_sink(install_path: Option<&str>) -> Option<&'static Sink> {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let profile = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let file = paths::log_dirs(install_path, profile.as_deref())
        .into_iter()
        .find_map(|dir| {
            std::fs::create_dir_all(&dir).ok()?;
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join(paths::file_name(secs)))
                .ok()
        })?;
    let sink: &'static Sink = Box::leak(Box::new(Sink::new(BUFFER_BYTES)));
    std::thread::Builder::new()
        .name("efm-probe-writer".into())
        .spawn(move || sink.run_writer(file, BUFFER_BYTES, trailer))
        .ok()?;
    Some(sink)
}

/// The probe's flight model: neutral answers everywhere (zero loads, no mass change,
/// every parameter 0, no balance).
pub struct Probe;

impl Efm for Probe {
    fn configure(cfg: &DcsConfig<'_>) -> Self {
        t_ns();
        COUNTERS
            .configure_frame
            .store(COUNTERS.frame.load(Ordering::Relaxed), Ordering::Relaxed);
        let sink = match SINK.get() {
            Some(s) => Some(*s),
            None => open_sink(cfg.install_path()).map(|s| *SINK.get_or_init(|| s)),
        };
        if let Some(sink) = sink {
            let h = Header {
                probe: VERSION,
                dcs_efm: dcs_efm::VERSION,
                ed_header: ED_HEADER_REVISION,
                install_path: cfg.install_path_c().map(|c| c.to_bytes()),
                cfg_path: cfg.cfg_path_c().map(|c| c.to_bytes()),
                pre_init: COUNTERS.pre_init.load(Ordering::Relaxed),
            };
            sink.line(|w| format::write_header(w, &h));
        }
        Probe
    }

    fn trace(rec: &CallRecord<'_>) {
        let c = &COUNTERS;
        let seq = c.seq.fetch_add(1, Ordering::Relaxed) + 1;
        c.calls[rec.export.index()].fetch_add(1, Ordering::Relaxed);
        let frame = if rec.export == Export::Simulate {
            c.frame.fetch_add(1, Ordering::Relaxed)
        } else {
            c.frame.load(Ordering::Relaxed)
        };
        let Some(sink) = SINK.get() else {
            c.pre_init.fetch_add(1, Ordering::Relaxed);
            return;
        };
        let t = t_ns();
        if should_write(rec.export, frame, c.configure_frame.load(Ordering::Relaxed)) {
            let stamp = Stamp {
                seq,
                t_ns: t,
                frame,
                thread: thread_number(),
            };
            sink.line(|w| format::write_call(w, stamp, rec));
        }
        if rec.panicked {
            let n = c.panics[rec.export.index()].fetch_add(1, Ordering::Relaxed) + 1;
            sink.line(|w| format::write_panic(w, t, frame, rec.export.name(), n));
        }
        if rec.export == Export::Release {
            sink.release();
        }
    }
}

dcs_efm::export_efm!(Probe);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sampling_follows_the_rule() {
        assert!(should_write(Export::GetParam, 2_999, 0));
        assert!(!should_write(Export::GetParam, 3_001, 0));
        assert!(should_write(Export::GetParam, 3_100, 0));
        assert!(should_write(Export::GetParam, 5_001, 3_000));
        assert!(should_write(Export::SetCommand, 3_001, 0));
        assert!(should_write(Export::OnDamage, 99_999, 0));
        assert!(should_write(Export::SetDrawArgsV2, 99_999, 0));
    }
}
