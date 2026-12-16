//! `FakeDcs` calls the exports in the order DCS 2.9.33 does, as the probe traces in
//! `fixtures/dcs-2.9.33.31054/` show.

use std::path::Path;
use std::sync::Mutex;

use dcs_efm::fake::{DcsSnapshot, FakeDcs};
use dcs_efm::replay::{Line, parse};
use dcs_efm::{Arg, CallRecord, DcsConfig, Efm, Export, Host, StartKind};

static SEEN: Mutex<Vec<Export>> = Mutex::new(Vec::new());
static PARAMS: Mutex<Vec<u32>> = Mutex::new(Vec::new());
static LOCK: Mutex<()> = Mutex::new(());

struct Order;

impl Efm for Order {
    fn configure(_cfg: &DcsConfig<'_>) -> Self {
        Order
    }
    fn trace(rec: &CallRecord<'_>) {
        SEEN.lock().unwrap().push(rec.export);
        if let [(_, Arg::U32(id))] = rec.args
            && rec.export == Export::GetParam
        {
            PARAMS.lock().unwrap().push(*id);
        }
    }
}

static HOST: Host<Order> = Host::new();

const FIXTURES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/dcs-2.9.33.31054"
);

/// The probe vehicle has three wheels; DCS reports three posts.
fn probe_snapshot() -> DcsSnapshot {
    let mut s = DcsSnapshot::AT_REST;
    s.post_count = 3;
    s
}

/// Folds each run of `ed_fm_get_param` calls to one item.
fn fold(seq: impl IntoIterator<Item = Export>) -> Vec<Export> {
    let mut out: Vec<Export> = Vec::new();
    for e in seq {
        if e == Export::GetParam && out.last() == Some(&Export::GetParam) {
            continue;
        }
        out.push(e);
    }
    out
}

/// The fixture's calls from its first `ed_fm_configure` to the end of the frame
/// `frames` frames later. Calls from another thread than the configure's (the
/// cockpit's draw-argument calls) keep only the first call of each export, since
/// `FakeDcs` runs on one thread.
fn fixture(name: &str, frames: u64) -> Vec<Export> {
    let log = std::fs::read_to_string(Path::new(FIXTURES).join(name)).unwrap();
    let mut out = Vec::new();
    let mut main = None;
    let mut other_seen = Vec::new();
    let mut simulates = 0;
    for l in parse(&log).unwrap() {
        let Line::Call(c) = l else { continue };
        if main.is_none() {
            if c.export != Export::Configure {
                continue;
            }
            main = Some(c.thread);
        }
        if Some(c.thread) != main {
            if other_seen.contains(&c.export) {
                continue;
            }
            other_seen.push(c.export);
        }
        out.push(c.export);
        if c.export == Export::Simulate {
            simulates += 1;
            if simulates == frames + 1 {
                return out;
            }
        }
    }
    panic!("{name}: fewer than {} frames", frames + 1);
}

/// The fixture's calls in frame `n` after the configure frame, main thread only, and
/// the ids its `ed_fm_get_param` calls read.
fn fixture_frame(name: &str, n: u64) -> (Vec<Export>, Vec<u32>) {
    let log = std::fs::read_to_string(Path::new(FIXTURES).join(name)).unwrap();
    let calls: Vec<_> = parse(&log)
        .unwrap()
        .into_iter()
        .filter_map(|l| match l {
            Line::Call(c) => Some(c),
            _ => None,
        })
        .collect();
    let first = calls
        .iter()
        .find(|c| c.export == Export::Configure)
        .unwrap();
    let (frame, thread) = (first.frame + n, first.thread);
    let frame: Vec<_> = calls
        .iter()
        .filter(|c| c.frame == frame && c.thread == thread)
        .collect();
    let ids = frame
        .iter()
        .filter(|c| c.export == Export::GetParam)
        .map(|c| c.arg("param_enum").unwrap().u32().unwrap())
        .collect();
    (frame.iter().map(|c| c.export).collect(), ids)
}

fn take() -> Vec<Export> {
    PARAMS.lock().unwrap().clear();
    std::mem::take(&mut *SEEN.lock().unwrap())
}

const KINDS: [(StartKind, &str); 3] = [
    (StartKind::Cold, "cold.log"),
    (StartKind::Hot, "hot.log"),
    (StartKind::HotInAir, "air.log"),
];

#[test]
fn a_spawn_and_its_first_frame_match_the_traces() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let snap = probe_snapshot();
    for (kind, file) in KINDS {
        let mut dcs = FakeDcs::new(&HOST);
        take();
        dcs.spawn(c"C:\\Mods\\T", kind, &snap, 200.0);
        dcs.frame(&snap, 0.006);
        // The probe logs from `ed_fm_configure` on; the install path comes before.
        let seen = take();
        let from = seen.iter().position(|&e| e == Export::Configure).unwrap();
        let got = fold(seen[from..].iter().copied());
        dcs.release();
        assert_eq!(got, fold(fixture(file, 1)), "{file}");
    }
}

/// The spawn frame's `ed_fm_get_param` ids on the configure's thread, up to the
/// first cockpit draw-argument call: after it, DCS's rotor-speed reads vary in count
/// with the cockpit thread's timing.
fn spawn_ids(name: &str) -> Vec<u32> {
    let log = std::fs::read_to_string(Path::new(FIXTURES).join(name)).unwrap();
    let mut ids = Vec::new();
    for l in parse(&log).unwrap() {
        let Line::Call(c) = l else { continue };
        match c.export {
            Export::SetFc3CockpitDrawArgsV2 => return ids,
            Export::GetParam => ids.push(c.arg("param_enum").unwrap().u32().unwrap()),
            _ => {}
        }
    }
    panic!("{name}: no cockpit draw-argument call");
}

#[test]
fn the_spawn_reads_the_traced_params_before_the_cockpit_call() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let snap = probe_snapshot();
    for (kind, file) in KINDS {
        let mut dcs = FakeDcs::new(&HOST);
        take();
        dcs.spawn(c"C:\\Mods\\T", kind, &snap, 200.0);
        let ids = PARAMS.lock().unwrap().clone();
        let seen = take();
        dcs.release();
        let fc3 = seen
            .iter()
            .position(|&e| e == Export::SetFc3CockpitDrawArgsV2)
            .unwrap();
        let before = seen[..fc3]
            .iter()
            .filter(|&&e| e == Export::GetParam)
            .count();
        assert_eq!(ids[..before], spawn_ids(file)[..], "{file}");
    }
}

/// Frame 2 after the configure frame is a plain frame in each fixture: no cockpit
/// draw-argument call and no rotor-speed reads.
#[test]
fn a_later_frame_matches_the_traces() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let snap = probe_snapshot();
    for (kind, file) in KINDS {
        let mut dcs = FakeDcs::new(&HOST);
        dcs.spawn(c"C:\\Mods\\T", kind, &snap, 200.0);
        dcs.frame(&snap, 0.006);
        take();
        dcs.frame(&snap, 0.006);
        let ids = PARAMS.lock().unwrap().clone();
        let got = fold(take());
        dcs.release();
        let (want, want_ids) = fixture_frame(file, 2);
        assert_eq!(got, fold(want), "{file}");
        assert_eq!(ids, want_ids, "{file}: get_param ids");
    }
}

static CLOUDS: Mutex<Vec<(f32, f32)>> = Mutex::new(Vec::new());

struct CloudLog;

impl Efm for CloudLog {
    fn configure(_cfg: &DcsConfig<'_>) -> Self {
        CloudLog
    }
    fn trace(rec: &CallRecord<'_>) {
        if let [(_, Arg::F32(d)), (_, Arg::F32(p))] = rec.args
            && rec.export == Export::SetCloudsDensity
        {
            CLOUDS.lock().unwrap().push((*d, *p));
        }
    }
}

static CLOUD_HOST: Host<CloudLog> = Host::new();

/// The values of each fixture's first `ed_fm_set_clouds_density`.
fn first_clouds(name: &str) -> (f32, f32) {
    let log = std::fs::read_to_string(Path::new(FIXTURES).join(name)).unwrap();
    for l in parse(&log).unwrap() {
        if let Line::Call(c) = l
            && c.export == Export::SetCloudsDensity
        {
            let v = |n| c.arg(n).unwrap().f32().unwrap();
            return (v("density"), v("precipation"));
        }
    }
    panic!("{name}: no clouds call");
}

#[test]
fn the_pre_start_clouds_call_sends_the_traced_values() {
    let snap = probe_snapshot();
    for (kind, file) in KINDS {
        CLOUDS.lock().unwrap().clear();
        let mut dcs = FakeDcs::new(&CLOUD_HOST);
        dcs.spawn(c"C:\\Mods\\T", kind, &snap, 200.0);
        dcs.release();
        let first = CLOUDS.lock().unwrap()[0];
        assert_eq!(first, first_clouds(file), "{file}");
        assert_eq!(first, (-1.0, -1.0), "{file}");
    }
}
