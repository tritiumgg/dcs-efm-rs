//! `FakeDcs` calls the exports in the order DCS 2.9.33 does, as the probe traces in
//! `fixtures/dcs/` show.

use std::path::Path;
use std::sync::Mutex;

use dcs_efm::fake::{DcsSnapshot, FakeDcs};
use dcs_efm::replay::Call;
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

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/dcs");

/// The probe vehicle has three wheels; DCS reports three posts. A ground start
/// is on its wheels; the traced air starts are not, for 200 frames.
fn probe_snapshot(kind: StartKind) -> DcsSnapshot {
    let mut s = DcsSnapshot::AT_REST;
    s.post_count = 3;
    s.on_ground = kind != StartKind::HotInAir;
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
    for (kind, file) in KINDS {
        let snap = probe_snapshot(kind);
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
    for (kind, file) in KINDS {
        let snap = probe_snapshot(kind);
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
    for (kind, file) in KINDS {
        let snap = probe_snapshot(kind);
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
    for (kind, file) in KINDS {
        let snap = probe_snapshot(kind);
        CLOUDS.lock().unwrap().clear();
        let mut dcs = FakeDcs::new(&CLOUD_HOST);
        dcs.spawn(c"C:\\Mods\\T", kind, &snap, 200.0);
        dcs.release();
        let first = CLOUDS.lock().unwrap()[0];
        assert_eq!(first, first_clouds(file), "{file}");
        assert_eq!(first, (-1.0, -1.0), "{file}");
    }
}

const GROUND_TAIL: [u32; 3] = [105, 205, 11];

/// The `ed_fm_get_param` ids a frame reads after the last 108 that follows its
/// `ed_fm_set_draw_args_v2`, on the configure's thread.
fn tail(frame: &[&Call]) -> Vec<u32> {
    let draw = frame
        .iter()
        .rposition(|c| c.export == Export::SetDrawArgsV2)
        .expect("a frame draws");
    let ids: Vec<u32> = frame[draw..]
        .iter()
        .filter(|c| c.export == Export::GetParam)
        .map(|c| c.arg("param_enum").unwrap().u32().unwrap())
        .collect();
    let last = ids
        .iter()
        .rposition(|&id| id == 108)
        .expect("a frame reads 108");
    ids[last + 1..].to_vec()
}

/// Each fixture frame after the spawn frame that ends with `ed_fm_simulate`: whether it reads
/// [`GROUND_TAIL`] after 8 and 108, and whether the ground has pushed back by the
/// next frame. The ground pushes back in a frame whose `ed_fm_set_current_state`
/// acceleration is not free fall (`ay` -9.81); the accelerations lag one frame.
fn tails_and_contact(name: &str) -> Vec<(u64, bool, bool)> {
    let log = std::fs::read_to_string(Path::new(FIXTURES).join(name)).unwrap();
    let mut calls = Vec::new();
    let mut main = None;
    for l in parse(&log).unwrap() {
        let Line::Call(c) = l else { continue };
        if c.export == Export::Configure && main.is_some() {
            break;
        }
        if c.export == Export::Configure {
            main = Some((c.thread, c.frame));
        }
        if let Some((thread, _)) = main
            && c.thread == thread
        {
            calls.push(c);
        }
    }
    let (_, spawn) = main.unwrap();
    // A frame that `ed_fm_release` cuts short reaches no `ed_fm_simulate`.
    let mut frames: Vec<u64> = calls
        .iter()
        .filter(|c| c.export == Export::Simulate && c.frame > spawn)
        .map(|c| c.frame)
        .collect();
    frames.dedup();
    let pushed = |f: u64| {
        calls.iter().any(|c| {
            c.frame == f
                && c.export == Export::SetCurrentState
                && c.arg("ay").unwrap().f64().unwrap() != -9.81
        })
    };
    let first_push = frames.iter().copied().find(|&f| pushed(f));
    frames
        .iter()
        .map(|&f| {
            let frame: Vec<&Call> = calls.iter().filter(|c| c.frame == f).collect();
            let t = tail(&frame);
            assert!(t.is_empty() || t == GROUND_TAIL, "{name} frame {f}: {t:?}");
            (f, t == GROUND_TAIL, first_push.is_some_and(|p| f + 1 >= p))
        })
        .collect()
}

/// DCS reads 105, 205 and 11 after 8 and 108 in every frame from the one in which
/// the ground first pushes back, whatever the start kind: from the first frame of
/// a ground start, and in the air start only once it has fallen to the ground.
#[test]
fn the_ground_params_follow_ground_contact_in_the_traces() {
    for name in [
        "cold.log",
        "hot.log",
        "air.log",
        "air-wind.log",
        "air-contact.log",
        "axis-commands.log",
        "key-commands.log",
    ] {
        let frames = tails_and_contact(name);
        for &(f, reads, contact) in &frames {
            assert_eq!(reads, contact, "{name} frame {f}");
        }
        let any = frames.iter().any(|&(_, reads, _)| reads);
        assert_eq!(
            any,
            !name.starts_with("air") || name == "air-contact.log",
            "{name}"
        );
    }
    let contact = tails_and_contact("air-contact.log");
    let first = contact.iter().find(|&&(_, reads, _)| reads).unwrap();
    assert_eq!(first.0, 14215);
    assert!(contact.iter().any(|&(f, reads, _)| f < 14215 && !reads));
}

/// `FakeDcs` reads [`GROUND_TAIL`] in exactly the frames its snapshot puts on the
/// ground, whatever the start kind.
#[test]
fn fake_dcs_reads_the_ground_params_only_on_the_ground() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for (kind, _) in KINDS {
        let mut snap = probe_snapshot(kind);
        let mut dcs = FakeDcs::new(&HOST);
        dcs.spawn(c"C:\\Mods\\T", kind, &snap, 200.0);
        for on_ground in [false, false, true, true, false] {
            snap.on_ground = on_ground;
            take();
            dcs.frame(&snap, 0.006);
            let ids = PARAMS.lock().unwrap().clone();
            let last = ids.iter().rposition(|&id| id == 108).unwrap();
            let want: &[u32] = if on_ground { &GROUND_TAIL } else { &[] };
            assert_eq!(&ids[last + 1..], want, "{kind:?}, on_ground {on_ground}");
        }
        take();
        dcs.release();
    }
}
