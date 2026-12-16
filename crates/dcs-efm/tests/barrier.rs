//! The panic barrier, the restart after a panic, and calls without an instance.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use dcs_efm::fake::{DcsSnapshot, FakeDcs};
use dcs_efm::{
    Atmosphere, CallRecord, Clouds, DcsConfig, Efm, Export, Host, Loads, MassState, StartKind, Vec3,
};

static PANIC_IN_SIMULATE: AtomicBool = AtomicBool::new(false);
static PANIC_IN_CONFIGURE: AtomicBool = AtomicBool::new(false);
static PANIC_IN_TRACE: AtomicBool = AtomicBool::new(false);
static CONFIGURES: AtomicU32 = AtomicU32::new(0);
static LAST: Mutex<Vec<String>> = Mutex::new(Vec::new());
static LOCK: Mutex<()> = Mutex::new(());

struct Fragile;

impl Efm for Fragile {
    fn configure(_cfg: &DcsConfig<'_>) -> Self {
        CONFIGURES.fetch_add(1, Ordering::SeqCst);
        assert!(!PANIC_IN_CONFIGURE.load(Ordering::SeqCst), "configure");
        Fragile
    }
    fn trace(rec: &CallRecord<'_>) {
        if PANIC_IN_TRACE.load(Ordering::SeqCst) && rec.export == Export::GetParam {
            panic!("trace");
        }
    }
    fn start(&mut self, kind: StartKind) {
        LAST.lock().unwrap().push(format!("start {kind:?}"));
    }
    fn set_mass_state(&mut self, m: &MassState) {
        LAST.lock().unwrap().push(format!("mass {}", m.mass));
    }
    fn set_atmosphere(&mut self, _a: &Atmosphere) {
        LAST.lock().unwrap().push("atmosphere".into());
    }
    fn set_clouds(&mut self, _c: &Clouds) {
        LAST.lock().unwrap().push("clouds".into());
    }
    fn simulate(&mut self, _dt: f64) -> Loads {
        assert!(!PANIC_IN_SIMULATE.load(Ordering::SeqCst), "simulate");
        LAST.lock().unwrap().push("simulate".into());
        Loads {
            force: Vec3::new(1.0, 0.0, 0.0),
            moment: Vec3::ZERO,
        }
    }
    fn param(&self, _p: dcs_efm::FmParam) -> f64 {
        panic!("param");
    }
}

fn quiet() -> std::sync::MutexGuard<'static, ()> {
    let g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    std::panic::set_hook(Box::new(|_| {}));
    PANIC_IN_SIMULATE.store(false, Ordering::SeqCst);
    PANIC_IN_CONFIGURE.store(false, Ordering::SeqCst);
    PANIC_IN_TRACE.store(false, Ordering::SeqCst);
    LAST.lock().unwrap().clear();
    g
}

#[test]
fn calls_without_an_instance_are_neutral_and_counted() {
    let _g = quiet();
    let host: &'static Host<Fragile> = Box::leak(Box::new(Host::new()));
    assert_eq!(host.ed_fm_get_shake_amplitude(), 0.0);
    host.ed_fm_simulate(0.006);
    host.ed_fm_simulate(0.006);
    assert!(!host.ed_fm_need_to_be_repaired());
    let s = host.stats();
    assert_eq!(s.skipped(Export::Simulate), 2);
    assert_eq!(s.skipped(Export::GetShakeAmplitude), 1);
    assert_eq!(s.skipped(Export::NeedToBeRepaired), 1);
    assert_eq!(s.panics.iter().sum::<u64>(), 0);
}

#[test]
fn a_panic_poisons_then_the_next_simulate_restarts_once() {
    let _g = quiet();
    let host: &'static Host<Fragile> = Box::leak(Box::new(Host::new()));
    let mut dcs = FakeDcs::new(host);
    dcs.read_params = false;
    let before = CONFIGURES.load(Ordering::SeqCst);
    dcs.spawn(c"C:\\Mods\\T", StartKind::Hot, &DcsSnapshot::AT_REST, 0.0);
    dcs.frame(&DcsSnapshot::AT_REST, 0.006);

    // A panicking param read returns 0 and poisons the instance.
    assert_eq!(host.ed_fm_get_param(8), 0.0);
    assert_eq!(host.stats().panics(Export::GetParam), 1);
    assert!(!host.has_instance());
    // While poisoned, loads are zero and other calls are skipped.
    let out = dcs.frame(&DcsSnapshot::AT_REST, 0.006);
    assert_eq!(out.force, [0.0; 6]);
    assert!(host.stats().skipped(Export::GetShakeAmplitude) >= 1);

    // That frame's simulate restarted the aircraft with the last start and state.
    assert!(host.has_instance());
    assert_eq!(host.stats().restarts, 1);
    assert_eq!(CONFIGURES.load(Ordering::SeqCst) - before, 2);
    let last = LAST.lock().unwrap().clone();
    let restart = &last[last.len() - 5..];
    assert_eq!(
        restart,
        ["mass 1000", "atmosphere", "clouds", "start Hot", "simulate"]
    );

    // A second panic in the same spawn is not restarted.
    assert_eq!(host.ed_fm_get_param(8), 0.0);
    dcs.frame(&DcsSnapshot::AT_REST, 0.006);
    assert!(!host.has_instance());
    assert_eq!(host.stats().restarts, 1);

    // A new configure starts clean and may restart again.
    dcs.spawn(c"C:\\Mods\\T", StartKind::Hot, &DcsSnapshot::AT_REST, 0.0);
    assert!(host.has_instance());
}

#[test]
fn a_panic_in_the_restart_leaves_no_instance_until_configure() {
    let _g = quiet();
    let host: &'static Host<Fragile> = Box::leak(Box::new(Host::new()));
    let mut dcs = FakeDcs::new(host);
    dcs.read_params = false;
    dcs.spawn(c"C:\\Mods\\T", StartKind::Cold, &DcsSnapshot::AT_REST, 0.0);
    PANIC_IN_SIMULATE.store(true, Ordering::SeqCst);
    host.ed_fm_simulate(0.006);
    assert_eq!(host.stats().panics(Export::Simulate), 1);
    // The restart's simulate panics too.
    host.ed_fm_simulate(0.006);
    assert_eq!(host.stats().restarts, 1);
    assert_eq!(host.stats().panics(Export::Simulate), 2);
    host.ed_fm_simulate(0.006);
    assert_eq!(host.stats().restarts, 1);
    assert!(!host.has_instance());

    PANIC_IN_SIMULATE.store(false, Ordering::SeqCst);
    PANIC_IN_CONFIGURE.store(true, Ordering::SeqCst);
    unsafe { host.ed_fm_configure(c"x".as_ptr()) };
    assert_eq!(host.stats().panics(Export::Configure), 1);
    assert!(!host.has_instance());
    PANIC_IN_CONFIGURE.store(false, Ordering::SeqCst);
    unsafe { host.ed_fm_configure(c"x".as_ptr()) };
    assert!(host.has_instance());
}

#[test]
fn a_panic_in_trace_is_caught_and_counted() {
    let _g = quiet();
    let host: &'static Host<Fragile> = Box::leak(Box::new(Host::new()));
    PANIC_IN_TRACE.store(true, Ordering::SeqCst);
    assert_eq!(host.ed_fm_get_param(1), 0.0);
    assert_eq!(host.stats().panics(Export::GetParam), 1);
}

#[test]
fn the_outer_barrier_returns_the_default() {
    let _g = quiet();
    let v: f64 = dcs_efm::__private::barrier(|| panic!("x"));
    assert_eq!(v, 0.0);
    assert!(!dcs_efm::__private::barrier::<bool>(|| panic!("x")));
}
