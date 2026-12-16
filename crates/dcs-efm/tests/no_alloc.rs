//! No export allocates after `ed_fm_configure` returns.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use dcs_efm::fake::{DcsSnapshot, FakeDcs};
use dcs_efm::{DcsConfig, Efm, Host, Loads, MassChange, StartKind, Vec3};

struct Counting;

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static COUNT: Cell<u64> = const { Cell::new(0) };
}

fn note() {
    // `try_with` so a call during thread teardown does not panic.
    let _ = COUNTING.try_with(|on| {
        if on.get() {
            let _ = COUNT.try_with(|c| c.set(c.get() + 1));
        }
    });
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        note();
        // SAFETY: forwarded from the caller.
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        // SAFETY: forwarded from the caller.
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        note();
        // SAFETY: forwarded from the caller.
        unsafe { System.realloc(p, l, n) }
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

struct Quiet {
    pending: u32,
}

impl Efm for Quiet {
    fn configure(_cfg: &DcsConfig<'_>) -> Self {
        Quiet { pending: 0 }
    }
    fn simulate(&mut self, _dt: f64) -> Loads {
        self.pending = 2;
        Loads {
            force: Vec3::new(0.0, 0.0, -9810.0),
            moment: Vec3::ZERO,
        }
    }
    fn next_mass_change(&mut self) -> Option<MassChange> {
        self.pending = self.pending.checked_sub(1)?;
        Some(MassChange::default())
    }
}

static HOST: Host<Quiet> = Host::new();

#[test]
fn a_spawn_and_1000_frames_allocate_nothing_after_configure() {
    let mut dcs = FakeDcs::new(&HOST);
    // Count from the end of configure, so the rest of the spawn frame, with its
    // first simulate, is checked too.
    dcs.after_configure = || COUNTING.with(|c| c.set(true));
    dcs.spawn(c"C:\\Mods\\T", StartKind::Hot, &DcsSnapshot::AT_REST, 50.0);
    dcs.command(2001, 0.5);
    let mut changes = 0;
    for _ in 0..1000 {
        changes += dcs.frame(&DcsSnapshot::AT_REST, 0.006).mass_change_count;
    }
    COUNTING.with(|c| c.set(false));
    assert_eq!(COUNT.with(Cell::get), 0);
    // The spawn frame's simulate queued two changes, so every frame takes two.
    assert_eq!(changes, 1000 * 2);
}

#[test]
fn the_counter_sees_allocations() {
    COUNTING.with(|c| c.set(true));
    let v = std::hint::black_box(vec![1u8; 10]);
    COUNTING.with(|c| c.set(false));
    drop(v);
    assert!(COUNT.with(Cell::get) > 0);
}
