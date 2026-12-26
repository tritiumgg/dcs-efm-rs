//! The probe DLL: it answers every `ed_fm_*` call with a neutral value and logs every
//! call DCS makes, with its raw arguments in DCS axes, so its log can be replayed.
//! Neutral unless armed: a mission's marker fuel turns on the [`lift`] mode, which
//! returns loads that lift a ground-started probe a few meters and land it again.
//! Its `ed_fm_get_param` answers are 0 in every mode but the [`ffb`] mode, which
//! answers the stick-force ids from a script. Its `ed_fm_get_internal_fuel`
//! answer is the mission's fuel plus every `ed_fm_refueling_add_fuel` amount, or plus
//! half of each amount when the start call finds [`REFUEL_HALF_FUEL_KG`] (the
//! half-report fuel mode).
//!
//! The log format is in [`format`](mod@format). The log goes to `<DCS user folder>\Logs\
//! efm-probe-<unix seconds>.log` ([`paths`]).
//!
//! Allocation: only in `ed_fm_configure` and on the writer thread. Each
//! `ed_fm_configure` allocates the [`draw`] copies; the first also allocates the
//! buffers, the file and the writer thread. A call traced before the first `ed_fm_configure` is counted
//! in the `H` line's `pre_init`, not written.
//!
//! Sampling: calls of the exports in [`ALWAYS`] are always written. Calls of every
//! other export are written for the first [`FULL_FRAMES`] frames (18 s) after each
//! `ed_fm_configure`, or [`lift::STEP_LOG_FRAMES`] (48 s) when the start call arms
//! the lift mode's step profile and [`lift::CONTACT_LOG_FRAMES`] (114 s) when it arms
//! the contact profile ([`lift::Lift::log_frames`]), then in every 100th
//! frame. In any frame, at most
//! [`MAX_SAMPLED_PER_FRAME`] sampled calls other than `ed_fm_simulate` are written;
//! the rest are counted in an `S` line. This bounds the log while the frame number
//! stands still (pause, briefing screen). An `ed_fm_get_param` call of a
//! force-feedback id ([`FFB_IDS`]) is also written whenever its answer differs
//! from the last one written for that id since the last `ed_fm_configure`; it does
//! not count against the cap.
//!
//! Draw arguments: a draw-argument call's `D` line ([`draw`]) is written when the
//! call's `C` line is, under the same rule, before it. A start with the marker
//! fuel [`draw::DRAW_FUEL_KG`] arms the [`draw`] marker mode.
//!
//! An air start with the marker fuel [`inertia::INERTIA_FUEL_KG`] arms the
//! [`inertia`] mode, which returns one roll moment for a short time.
//!
//! A hot start with the marker fuel [`ffb::CENTER_FUEL_KG`],
//! [`ffb::STIFFNESS_FUEL_KG`] or [`ffb::SHAKE_FUEL_KG`] arms the [`ffb`] mode's
//! center, stiffness or shake script.

#![deny(unsafe_code)]

pub mod draw;
pub mod ffb;
pub mod format;
pub mod inertia;
pub mod lift;
pub mod paths;
pub mod sink;

use std::cell::{Cell, RefCell};
use std::fs::OpenOptions;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use dcs_efm::{
    Arg, CallRecord, DcsConfig, DrawArgs, ED_HEADER_REVISION, EXPORTS, Efm, Export, FmParam, Loads,
    MassState, StartKind, Surface, WorldState,
};

use crate::draw::Draw;
use crate::ffb::Ffb;

use crate::format::{Header, Schemas, Stamp};
use crate::inertia::Inertia;
use crate::lift::Lift;
use crate::sink::{BUFFER_BYTES, Sink};

/// The probe's version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The internal fuel that arms the half-report fuel mode, kg. Test value, more than
/// [`lift::ARM_TOLERANCE_KG`] from every other marker fuel and the 50 kg refuel
/// missions.
pub const REFUEL_HALF_FUEL_KG: f64 = 60.0;

/// Frames after each `ed_fm_configure` in which every call is written, unless the
/// start call sets another window ([`lift::Lift::log_frames`]).
pub const FULL_FRAMES: u64 = 3_000;
/// After [`FULL_FRAMES`], every call of each frame whose number is a multiple of this
/// is written.
pub const SAMPLE_EVERY: u64 = 100;

/// At most this many sampled calls are written per frame. In the committed traces,
/// a frame holds at most 633 sampled calls (`fixtures/dcs/cold.log`, the
/// spawn frame) [seen in DCS 2.9.33.31054]. In a hot-start probe run
/// of DCS 2.9.33 (raw log, not a fixture), the loading frame, 11.7 s before the first
/// `ed_fm_simulate`, held 4,325 sampled calls (3,876 of them `ed_fm_get_param`)
/// [seen in DCS 2.9.33]; no test covers it. The cap keeps 2x margin over it. The cap
/// sizes nothing: at about 50 bytes per `C` line (the committed traces), a full frame
/// is about 0.5 MB of the 8 MB log buffer ([`sink::BUFFER_BYTES`]).
pub const MAX_SAMPLED_PER_FRAME: u64 = 10_000;

/// Exports whose every call is written: life cycle, input, fuel set, damage, flags and
/// properties. DCS makes these at spawn or on events [seen in DCS for those probed;
/// unverified for the rest]; `ed_fm_set_command` repeats every 17 ms for a held key
/// \[unverified\]. In the committed traces, a frame holds at most 6 `ed_fm_set_command`
/// calls, the spawn commands (`fixtures/dcs/`) [seen in DCS 2.9.33.31054]; these are
/// not capped. Every other export may come every frame and is sampled.
pub const ALWAYS: [Export; 19] = [
    Export::Configure,
    Export::Release,
    Export::SetPluginDataInstallPath,
    Export::ColdStart,
    Export::HotStart,
    Export::HotStartInAir,
    Export::MakeBalance,
    Export::SetCommand,
    Export::SetInternalFuel,
    Export::SetExternalFuel,
    Export::RefuelingAddFuel,
    Export::OnPlannedFailure,
    Export::OnDamage,
    Export::Repair,
    Export::SetImmortal,
    Export::UnlimitedFuel,
    Export::SetEasyFlight,
    Export::SetPropertyNumeric,
    Export::SetPropertyString,
];

/// The force-feedback ids of `ed_fm_get_param`: the stick's 2123-2130 and the
/// pedals' 2134-2137 [ED header].
pub const FFB_IDS: [u32; 12] = [
    2123, 2124, 2125, 2126, 2127, 2128, 2129, 2130, 2134, 2135, 2136, 2137,
];

/// No answer written yet for an id ([`LAST_FFB`]).
const NONE_WRITTEN: u64 = u64::MAX;

/// The bits of the last answer written for each id from 2123 to 2137, or
/// [`NONE_WRITTEN`].
static LAST_FFB: [AtomicU64; 15] = [const { AtomicU64::new(NONE_WRITTEN) }; 15];

/// The id and answer of an `ed_fm_get_param` call of a force-feedback id.
fn ffb_answer(rec: &CallRecord<'_>) -> Option<(usize, u64)> {
    match (rec.export, rec.args, rec.out) {
        (Export::GetParam, &[(_, Arg::U32(id))], &[(_, Arg::F64(v))]) if FFB_IDS.contains(&id) => {
            Some(((id - FFB_IDS[0]) as usize, v.to_bits()))
        }
        _ => None,
    }
}

struct Counters {
    seq: AtomicU64,
    frame: AtomicU64,
    configure_frame: AtomicU64,
    window: AtomicU64,
    pre_init: AtomicU64,
    frame_sampled: AtomicU64,
    frame_skipped: AtomicU64,
    calls: [AtomicU64; EXPORTS.len()],
    panics: [AtomicU64; EXPORTS.len()],
    next_thread: AtomicU32,
}

static COUNTERS: Counters = Counters {
    seq: AtomicU64::new(0),
    frame: AtomicU64::new(0),
    configure_frame: AtomicU64::new(0),
    window: AtomicU64::new(FULL_FRAMES),
    pre_init: AtomicU64::new(0),
    frame_sampled: AtomicU64::new(0),
    frame_skipped: AtomicU64::new(0),
    calls: [const { AtomicU64::new(0) }; EXPORTS.len()],
    panics: [const { AtomicU64::new(0) }; EXPORTS.len()],
    next_thread: AtomicU32::new(1),
};

static START: OnceLock<Instant> = OnceLock::new();
static SINK: OnceLock<&'static Sink> = OnceLock::new();
/// The log's schemas. Held while a `C` line is appended, so a schema's `E` line
/// reaches the buffer before any other thread's `C` line that uses it.
static SCHEMAS: Mutex<Schemas> = Mutex::new(Schemas::new());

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

/// True if a call of `e` in frame `frame` falls in the sample, before the per-frame
/// cap, when every call is written for `window` frames after `configure_frame`.
/// `None` for an export in [`ALWAYS`].
pub fn in_sample(e: Export, frame: u64, configure_frame: u64, window: u64) -> Option<bool> {
    if ALWAYS.contains(&e) {
        None
    } else {
        Some(frame.saturating_sub(configure_frame) < window || frame.is_multiple_of(SAMPLE_EVERY))
    }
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

/// The path input of `ed_fm_set_plugin_data_install_path` and `ed_fm_configure`,
/// shortened as in the `H` line ([`paths::redact`]), so no user folder is written.
fn redacted_path<'a>(rec: &CallRecord<'a>) -> Option<[(&'static str, Arg<'a>); 1]> {
    match (rec.export, rec.args) {
        (Export::SetPluginDataInstallPath | Export::Configure, &[(name, Arg::Str(Some(p)))]) => {
            Some([(name, Arg::Bytes(paths::redact(p.to_bytes())))])
        }
        _ => None,
    }
}

/// Writes a call in format 2, first forgetting every schema if a file write lost
/// some ([`Sink::call_line`]).
fn write_call(
    schemas: &mut Schemas,
    w: &mut dyn core::fmt::Write,
    lost: bool,
    stamp: Stamp,
    rec: &CallRecord<'_>,
) -> core::fmt::Result {
    if lost {
        schemas.forget();
    }
    schemas.write_call(w, stamp, rec)
}

/// Whether a call of `e` in frame `frame` is written. With `count`, a sampled call
/// counts against the per-frame cap, and one past the cap is counted as skipped;
/// without it, the cap is only read.
fn written(e: Export, frame: u64, count: bool) -> bool {
    let c = &COUNTERS;
    match in_sample(
        e,
        frame,
        c.configure_frame.load(Ordering::Relaxed),
        c.window.load(Ordering::Relaxed),
    ) {
        None => true,
        Some(false) => false,
        // A frame's ed_fm_simulate is never capped: it ends the frame.
        Some(true) if e == Export::Simulate => true,
        Some(true) if !count => c.frame_sampled.load(Ordering::Relaxed) < MAX_SAMPLED_PER_FRAME,
        Some(true) => {
            if c.frame_sampled.fetch_add(1, Ordering::Relaxed) < MAX_SAMPLED_PER_FRAME {
                true
            } else {
                c.frame_skipped.fetch_add(1, Ordering::Relaxed);
                false
            }
        }
    }
}

/// The probe's flight model: neutral answers (zero loads, no mass change, every
/// parameter 0, no balance) unless the [`lift`], [`inertia`] or [`ffb`] mode is
/// armed; then only the loads, or only the stick-force parameters, change. It
/// reports its internal fuel: the mission's fuel plus every amount refueled, or
/// plus half of each amount when the start call finds [`REFUEL_HALF_FUEL_KG`].
/// The [`draw`] marker mode writes the draw arguments. Each instance keeps its own
/// lift, inertia, force-feedback, fuel and draw state, and its own clock reading.
pub struct Probe {
    lift: Lift,
    inertia: Inertia,
    ffb: Ffb,
    /// The clock [`ffb`] reads: [`Instant::now`] unless a test sets another.
    clock: fn() -> Instant,
    /// The clock at the previous `ed_fm_simulate`, if any.
    last_simulate: Option<Instant>,
    fuel: f64,
    /// Whether the start call armed the half-report fuel mode.
    half: bool,
    /// A `RefCell` because DCS's draw calls reach the probe through `&self`.
    draw: RefCell<Draw>,
}

impl Probe {
    /// Sets the clock the [`ffb`] mode reads in `ed_fm_simulate`, so a test can
    /// run real time at any pace. A clock that goes back counts as no time.
    pub fn set_clock(&mut self, clock: fn() -> Instant) {
        self.clock = clock;
        self.last_simulate = None;
    }

    /// One draw-argument call: logs the changed entries and, in the marker mode,
    /// writes the marker.
    fn draw_call(&self, cockpit: bool, out: &mut DrawArgs<'_>) {
        let export = draw::export(cockpit, out);
        let frame = COUNTERS.frame.load(Ordering::Relaxed);
        let sink = SINK
            .get()
            .copied()
            .filter(|_| written(export, frame, false));
        self.draw.borrow_mut().call(export, out, |entries| {
            if let Some(sink) = sink {
                sink.line(|w| format::write_draw(w, t_ns(), frame, export.name(), entries));
            }
        });
    }
}

impl Efm for Probe {
    fn configure(cfg: &DcsConfig<'_>) -> Self {
        COUNTERS
            .configure_frame
            .store(COUNTERS.frame.load(Ordering::Relaxed), Ordering::Relaxed);
        COUNTERS.window.store(FULL_FRAMES, Ordering::Relaxed);
        for last in &LAST_FFB {
            last.store(NONE_WRITTEN, Ordering::Relaxed);
        }
        let sink = match SINK.get() {
            Some(s) => Some(*s),
            None => open_sink(cfg.install_path()).map(|s| *SINK.get_or_init(|| s)),
        };
        if let Some(sink) = sink {
            let h = Header {
                probe: VERSION,
                dcs_efm: dcs_efm::VERSION,
                ed_header: ED_HEADER_REVISION,
                install_path: cfg.install_path_c().map(|c| paths::redact(c.to_bytes())),
                cfg_path: cfg.cfg_path_c().map(|c| paths::redact(c.to_bytes())),
                pre_init: COUNTERS.pre_init.load(Ordering::Relaxed),
            };
            sink.line(|w| format::write_header(w, &h));
        }
        Probe {
            lift: Lift::NEUTRAL,
            inertia: Inertia::NEUTRAL,
            ffb: Ffb::NEUTRAL,
            clock: Instant::now,
            last_simulate: None,
            fuel: f64::NAN,
            half: false,
            draw: RefCell::new(Draw::new()),
        }
    }

    fn set_internal_fuel(&mut self, kg: f64) {
        self.fuel = kg;
        self.lift.set_fuel(kg);
    }

    /// The mission's fuel plus every amount refueled since (half of each in the
    /// half-report mode), or 0 before DCS sends the mission's fuel.
    fn internal_fuel(&self) -> f64 {
        if self.fuel.is_nan() { 0.0 } else { self.fuel }
    }

    /// Adds `kg` to the reported fuel, or half of `kg` in the half-report mode. The
    /// lift, inertia and draw modes keep what the start call armed.
    fn refuel_add(&mut self, kg: f64) {
        let added = if self.half { 0.5 * kg } else { kg };
        self.fuel = self.internal_fuel() + added;
    }

    fn start(&mut self, kind: StartKind) {
        self.lift.start(kind);
        self.inertia.start(self.fuel, kind);
        self.ffb.start(self.fuel, kind);
        self.draw.get_mut().start(self.fuel);
        self.half = (self.fuel - REFUEL_HALF_FUEL_KG).abs() <= lift::ARM_TOLERANCE_KG;
        COUNTERS
            .window
            .store(self.lift.log_frames(), Ordering::Relaxed);
    }

    fn set_world_state(&mut self, s: &WorldState) {
        self.lift.set_world(s);
    }

    fn set_mass_state(&mut self, m: &MassState) {
        self.lift.set_mass(m);
    }

    fn set_surface(&mut self, s: &Surface) {
        self.lift.set_surface(s);
    }

    /// The lift mode arms only on a ground start and the inertia mode only on an
    /// air start, so at most one is armed. The [`ffb`] mode steps in every call,
    /// with the real time since the previous call (0 at the first).
    fn simulate(&mut self, dt: f64) -> Loads {
        let now = (self.clock)();
        let real = self
            .last_simulate
            .map_or(0.0, |l| now.saturating_duration_since(l).as_secs_f64());
        self.last_simulate = Some(now);
        self.ffb.step(dt, real);
        if self.inertia.armed() {
            self.inertia.step(dt)
        } else {
            self.lift.step(dt)
        }
    }

    /// The [`ffb`] mode's answer: 0 for every id unless it is armed.
    fn param(&self, p: FmParam) -> f64 {
        self.ffb.param(p)
    }

    fn draw_args(&self, out: &mut DrawArgs<'_>) {
        self.draw_call(false, out);
    }

    fn fc3_cockpit_draw_args(&self, out: &mut DrawArgs<'_>) {
        self.draw_call(true, out);
    }

    fn trace(rec: &CallRecord<'_>) {
        let t = t_ns();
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
        // A force-feedback answer that changed is written outside the sample and
        // the cap.
        let ffb = ffb_answer(rec);
        let changed = ffb.is_some_and(|(i, bits)| LAST_FFB[i].load(Ordering::Relaxed) != bits);
        let write = changed || written(rec.export, frame, true);
        if let (true, Some((i, bits))) = (write, ffb) {
            LAST_FFB[i].store(bits, Ordering::Relaxed);
        }
        if rec.export == Export::Simulate {
            c.frame_sampled.store(0, Ordering::Relaxed);
            let skipped = c.frame_skipped.swap(0, Ordering::Relaxed);
            if skipped > 0 {
                sink.line(|w| format::write_skipped(w, t, frame, skipped));
            }
        }
        if write {
            let stamp = Stamp {
                seq,
                t_ns: t,
                frame,
                thread: thread_number(),
            };
            let mut schemas = SCHEMAS.lock().unwrap_or_else(PoisonError::into_inner);
            match redacted_path(rec) {
                Some(args) => {
                    let rec = CallRecord {
                        args: &args,
                        ..*rec
                    };
                    sink.call_line(|w, lost| write_call(&mut schemas, w, lost, stamp, &rec));
                }
                None => sink.call_line(|w, lost| write_call(&mut schemas, w, lost, stamp, rec)),
            }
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
        let w = FULL_FRAMES;
        assert_eq!(in_sample(Export::GetParam, 2_999, 0, w), Some(true));
        assert_eq!(in_sample(Export::GetParam, 3_001, 0, w), Some(false));
        assert_eq!(in_sample(Export::GetParam, 3_100, 0, w), Some(true));
        assert_eq!(in_sample(Export::GetParam, 5_001, 3_000, w), Some(true));
        assert_eq!(in_sample(Export::SetDrawArgsV2, 3_001, 0, w), Some(false));
        assert_eq!(
            in_sample(Export::WindVectorFieldDone, 3_001, 0, w),
            Some(false)
        );
        assert_eq!(in_sample(Export::SetCommand, 3_001, 0, w), None);
        assert_eq!(in_sample(Export::OnDamage, 99_999, 0, w), None);
        // A wider window, as the step profile sets.
        let w = lift::STEP_LOG_FRAMES;
        assert_eq!(in_sample(Export::GetParam, 3_001, 0, w), Some(true));
        assert_eq!(in_sample(Export::GetParam, 7_999, 0, w), Some(true));
        assert_eq!(in_sample(Export::GetParam, 8_001, 0, w), Some(false));
        assert_eq!(in_sample(Export::GetParam, 8_999, 1_000, w), Some(true));
        assert_eq!(in_sample(Export::SetCommand, 8_001, 0, w), None);
    }
}
