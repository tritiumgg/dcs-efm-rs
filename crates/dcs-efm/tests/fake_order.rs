//! `FakeDcs` calls the exports in the order DCS 2.9.33 does, as the probe traces in
//! `fixtures/dcs/` show.

use std::path::Path;
use std::sync::Mutex;

use dcs_efm::fake::{DcsSnapshot, FakeDcs};
use dcs_efm::replay::{Call, Line, parse};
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
/// is in contact with the ground; the traced air starts are not, for 200 frames.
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

/// Each fixture frame after the spawn frame that ends with `ed_fm_simulate`:
/// whether it reads [`GROUND_TAIL`] after 8 and 108, and whether the ground has
/// pushed back by the next frame. The ground pushes on the step that ends in a
/// frame whose `ed_fm_set_current_state` acceleration is not free fall (`ay`
/// -9.81): a frame's acceleration is the velocity change from the previous frame's
/// state to this frame's, with no lag. The reads start one frame before that frame.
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

/// One frame of a probe log after the spawn frame, on the configure's thread.
struct LiftFrame {
    frame: u64,
    /// `ed_fm_set_current_state` py minus `ed_fm_set_surface` h, m.
    height: f64,
    /// `ed_fm_set_current_state` vy, m/s.
    up_speed: f64,
    /// Nanoseconds since the DLL's first call, at the frame's `ed_fm_simulate`.
    t_ns: u64,
    /// Roll and pitch, rad: the heights of the body's right (z) and forward (x)
    /// unit vectors in world axes, as angles.
    roll: f64,
    pitch: f64,
    /// The tail after 8 and 108 is [`GROUND_TAIL`] (else empty).
    reads: bool,
    /// Some `ed_fm_suspension_feedback` call of this frame reports a force.
    loaded: bool,
    /// `ed_fm_simulate` dt, s.
    dt: f64,
    /// The ground's share of the step that ends in this frame, m/s2: this frame's
    /// `ed_fm_set_current_state` ay minus the probe's force read in this frame
    /// (`ed_fm_add_local_force`, rotated to DCS world axes) over the mass, minus
    /// gravity. This frame's ay is the velocity change since the last frame's state
    /// over dt, and the force read in this frame drives that step: in the air the
    /// two agree to 1e-4 m/s2.
    push: f64,
}

impl LiftFrame {
    /// The ground pushes on this frame's step, by more than numerical noise.
    fn pushed(&self) -> bool {
        self.push.abs() > PUSH_NOISE
    }
}

/// Largest |push| in a frame with no ground contact, m/s2: in the air the push is
/// within 1e-4 of 0 (`hot-lift.log` frames 360-440, `hot-steps.log` frames
/// 5118-5135).
const PUSH_NOISE: f64 = 0.001;

/// The frames of a one-spawn probe log after the spawn frame, on the configure's
/// thread, with the frame of the spawn's `ed_fm_configure`.
fn lift_frames(name: &str) -> (u64, Vec<LiftFrame>) {
    let log = std::fs::read_to_string(Path::new(FIXTURES).join(name)).unwrap();
    let calls: Vec<Call> = parse(&log)
        .unwrap()
        .into_iter()
        .filter_map(|l| match l {
            Line::Call(c) => Some(c),
            _ => None,
        })
        .collect();
    let configure = calls
        .iter()
        .find(|c| c.export == Export::Configure)
        .unwrap();
    let (thread, spawn) = (configure.thread, configure.frame);
    let mut frames: Vec<u64> = calls
        .iter()
        .filter(|c| c.thread == thread && c.export == Export::Simulate && c.frame > spawn)
        .map(|c| c.frame)
        .collect();
    frames.dedup();
    let last = |frame: &[&Call], e: Export| -> Call {
        (*frame.iter().rev().find(|c| c.export == e).unwrap()).clone()
    };
    let num = |c: &Call, name: &str| c.arg(name).unwrap().f64().unwrap();
    let mut by_frame: std::collections::BTreeMap<u64, Vec<&Call>> = Default::default();
    for c in calls.iter().filter(|c| c.thread == thread) {
        by_frame.entry(c.frame).or_default().push(c);
    }
    let out = frames
        .iter()
        .map(|&f| {
            let frame = &by_frame[&f];
            let t = tail(frame);
            assert!(t.is_empty() || t == GROUND_TAIL, "{name} frame {f}: {t:?}");
            let state = last(frame, Export::SetCurrentState);
            let surface = last(frame, Export::SetSurface);
            let force = last(frame, Export::AddLocalForce);
            let out = |n: &str| force.out(n).unwrap().f64().unwrap();
            let q = dcs_efm::Quat::new(
                num(&state, "quaternion_w"),
                num(&state, "quaternion_x"),
                num(&state, "quaternion_y"),
                num(&state, "quaternion_z"),
            );
            let world = q.rotate(dcs_efm::Vec3::new(out("x"), out("y"), out("z")));
            let mass = num(&last(frame, Export::SetCurrentMassState), "mass");
            let up = |v: dcs_efm::Vec3| q.rotate(v).y.clamp(-1.0, 1.0).asin();
            LiftFrame {
                frame: f,
                height: num(&state, "py") - num(&surface, "h"),
                up_speed: num(&state, "vy"),
                t_ns: last(frame, Export::Simulate).t_ns,
                roll: up(dcs_efm::Vec3::new(0.0, 0.0, 1.0)),
                pitch: up(dcs_efm::Vec3::new(1.0, 0.0, 0.0)),
                reads: t == GROUND_TAIL,
                loaded: frame.iter().any(|c| {
                    c.export == Export::SuspensionFeedback
                        && (0..3).any(|i| num(c, &format!("acting_force_{i}")) != 0.0)
                }),
                dt: num(&last(frame, Export::Simulate), "dt"),
                push: num(&state, "ay") - (world.y / mass - dcs_efm::axes::G),
            }
        })
        .collect();
    (spawn, out)
}

/// A ground-started probe that lifts itself off and lands again (the probe's lift
/// mode, `probe-hot-lift`): DCS stops reading 105, 205 and 11 after 8 and 108 in
/// the third frame after the last step the ground pushes on, while the aircraft
/// is 0.19 m above its spawn height. It reads them again from the frame before the
/// first step the ground pushes on at touchdown, and goes on reading them through
/// later steps the ground does not push on.
///
/// `the_ground_params_follow_ground_contact_in_the_traces` does not take this
/// fixture: its contact rule latches at the first acceleration that is not free
/// fall, and the probe's lift force makes the acceleration in the air not free fall.
#[test]
fn the_ground_params_stop_after_liftoff_in_the_trace() {
    let (_, frames) = lift_frames("hot-lift.log");
    let at = |f: u64| frames.iter().find(|l| l.frame == f).unwrap();
    let spawn_height = 0.95;

    // The cut holds frames 261-441 (liftoff) and 2087-2267 (touchdown).
    let kept: Vec<u64> = frames.iter().map(|l| l.frame).collect();
    assert_eq!(kept.first(), Some(&261));
    assert_eq!(kept.last(), Some(&2267));
    assert_eq!(kept.len(), 362);

    for l in &frames {
        let air = (351..=2176).contains(&l.frame);
        assert_eq!(l.reads, !air, "frame {}", l.frame);
        if air {
            assert!(l.height > spawn_height + 0.19, "frame {}", l.frame);
            assert!(!l.pushed(), "frame {}: {}", l.frame, l.push);
        }
    }

    // Liftoff: the last pushed step is 348; the reads stop at 351.
    let last_push = frames
        .iter()
        .filter(|l| l.frame < 351 && l.pushed())
        .map(|l| l.frame)
        .max();
    assert_eq!(last_push, Some(348));
    assert!((349..=351).all(|f| !at(f).pushed()));
    assert!((at(350).height - 1.138).abs() < 5e-4, "{}", at(350).height);
    assert!((at(351).height - 1.141).abs() < 5e-4, "{}", at(351).height);

    // Touchdown: frame 2177 reads the ground params again, and frame 2178's step
    // is the first the ground pushes on.
    assert!(!at(2177).pushed(), "{}", at(2177).push);
    assert!(at(2178).pushed(), "{}", at(2178).push);
    assert!(
        (at(2176).height - 1.380).abs() < 5e-4,
        "{}",
        at(2176).height
    );
    assert!(
        (at(2177).height - 1.374).abs() < 5e-4,
        "{}",
        at(2177).height
    );

    // After touchdown the reads go on through steps the ground does not push on.
    let unpushed: Vec<u64> = frames
        .iter()
        .filter(|l| l.frame > 2178 && !l.pushed())
        .map(|l| l.frame)
        .collect();
    assert_eq!(unpushed, [2208, 2209, 2210, 2211, 2213, 2214, 2216, 2217]);
}

/// The frames, counted from the spawn's `ed_fm_configure`, in which DCS changed
/// whether it reads [`GROUND_TAIL`]: each is 1, 4 or 7 mod 10.
const CONTACT_GRID: [u64; 3] = [1, 4, 7];

/// A probe that lifts itself off several times (`probe-hot-steps`, the lift mode's
/// step profile). The reads stop after a bounce at the spawn (177), a jump at
/// 0.73 m/s at the first commanded move (761), a small rebound while it sits on its
/// wheels (1214), a slow lift-off (1691, and 1704 after reading again in
/// 1694-1703), a climb at 0.93 m/s (5131), and a bounce after the last touchdown
/// (6444). It is level within 0.01 rad at 1214, 1691, 1704 and 6444, and within
/// 0.065 rad at 761 and 5131.
/// The frames each candidate rule predicts disagree with the trace, each at a
/// named frame:
///
/// - a rise of about 1 cm since the last pushed step: the reads stop at frame
///   1214, 0.04 mm above frame 1212, the last pushed step, and at frame 1691,
///   0.6 mm above frame 1688;
/// - an up speed past about 0.5 m/s: the reads stop at frame 1214 at 0.002 m/s and
///   go on at frame 5130 at 0.89 m/s;
/// - a height above about 0.19 m over the spawn height: frame 972, 0.43 m above
///   it, reads them;
/// - about 34 ms of wall time since the last pushed step: the reads stop at frame
///   1214, 0.2 ms after frame 1212, and at frame 1704, 103 ms after frame 1688.
///
/// In this trace and in `hot-lift.log` and `air-contact.log`, every frame in which
/// the reads start or stop is 1, 4 or 7 mod 10 after the spawn's
/// `ed_fm_configure`.
#[test]
fn no_height_speed_or_time_rule_ends_the_ground_reads_in_the_step_trace() {
    let (spawn, frames) = lift_frames("hot-steps.log");
    let at = |f: u64| frames.iter().find(|l| l.frame == f).unwrap();
    let ms = |a: u64, b: u64| (at(b).t_ns - at(a).t_ns) as f64 / 1e6;
    let rise = |a: u64, b: u64| at(b).height - at(a).height;
    let changes: Vec<u64> = frames
        .windows(2)
        .filter(|w| w[1].frame == w[0].frame + 1 && w[1].reads != w[0].reads)
        .map(|w| w[1].frame)
        .collect();
    assert_eq!(
        changes,
        [
            177, 201, 761, 967, 1214, 1244, 1691, 1694, 1704, 4271, 5131, 6371, 6444, 6524
        ]
    );
    for &f in &changes {
        assert!(CONTACT_GRID.contains(&((f - spawn) % 10)), "frame {f}");
    }
    let tilt = |f: u64| at(f).roll.abs().max(at(f).pitch.abs());
    for f in [1214, 1691, 1704, 6444] {
        assert!(tilt(f) < 0.01, "frame {f}: {}", tilt(f));
    }
    for f in [761, 5131] {
        assert!(tilt(f) < 0.065, "frame {f}: {}", tilt(f));
    }

    // Each stop and its last pushed step.
    for (stop, last) in [
        (177, 175),
        (761, 758),
        (1214, 1212),
        (1691, 1688),
        (5131, 5128),
        (6444, 6442),
    ] {
        assert!(at(stop - 1).reads && !at(stop).reads, "frame {stop}");
        assert!(at(last).pushed(), "frame {last}: {}", at(last).push);
        assert!(
            (last + 1..=stop).all(|f| !at(f).pushed()),
            "frames {last}-{stop}"
        );
    }

    // Rise since the last push.
    assert!(rise(1212, 1214) < 1e-4, "{}", rise(1212, 1214));
    assert!(rise(1688, 1691) < 1e-3, "{}", rise(1688, 1691));
    // Up speed.
    assert!(at(1214).up_speed < 0.003, "{}", at(1214).up_speed);
    assert!(
        at(5130).reads && at(5130).up_speed > 0.88,
        "{}",
        at(5130).up_speed
    );
    // Height.
    assert!(
        at(972).reads && at(972).height > 0.95 + 0.42,
        "{}",
        at(972).height
    );
    // Wall time since the last push.
    assert!(ms(1212, 1214) < 1.0, "{}", ms(1212, 1214));
    assert!(ms(1688, 1704) > 100.0, "{}", ms(1688, 1704));

    // Frames 1694-1703 read them with no pushed step from frame 1689 to frame 1710.
    assert!((1694..=1703).all(|f| at(f).reads));
    assert!((1689..=1710).all(|f| !at(f).pushed()));
}

/// The probe on DCS's `MI-24W` shape, level, through a spawn bounce, three slow
/// lift-offs and three touchdowns at 0.1, 0.25 and 0.5 m/s (`probe-hot-contact`,
/// DCS 2.9.34.31370): the ground reads change on the same grid. No rule on the
/// main posts' height gives the slow stops: each comes with both main posts lower
/// than at a check three frames after the first touchdown, still descending,
/// where the reads went on. The main posts are taken at `main_gear_pos` of the
/// probe's Lua, (-1, -1, +-1) m in body axes; that DCS places them there is not in
/// the log.
#[test]
fn no_main_post_height_rule_ends_the_ground_reads_on_the_mi_24w_shape() {
    let (spawn, frames) = lift_frames("contact.log");
    let at = |rel: u64| frames.iter().find(|l| l.frame == spawn + rel).unwrap();
    let changes: Vec<(u64, bool)> = frames
        .windows(2)
        .filter(|w| w[1].frame == w[0].frame + 1 && w[1].reads != w[0].reads)
        .map(|w| (w[1].frame - spawn, w[1].reads))
        .collect();
    assert_eq!(
        changes,
        [
            (14, false),
            (34, true),
            (47, false),
            (284, true),
            (324, false),
            (441, true),
            (2671, false),
            (5534, true),
            (8561, false),
            (10947, true),
            (13674, false),
            (15917, true)
        ]
    );
    assert!(at(1).reads);
    for &(f, _) in &changes {
        assert!(CONTACT_GRID.contains(&(f % 10)), "frame {f}");
    }

    // The spawn bounce: the reads come back at 34 with the CG 1.52 m above the
    // ground (0.95 m at the spawn) and rising at 2.9 m/s.
    assert!(at(34).height > 1.5 && at(34).up_speed > 2.8);

    // The height of a body point (x, y, z) above the ground. `roll` and `pitch` are
    // the asin of the world-up parts of the body's z and x axes, and the world-up
    // parts of the three body axes form a unit vector.
    let point = |l: &LiftFrame, (x, y, z): (f64, f64, f64)| {
        let (sp, sr) = (l.pitch.sin(), l.roll.sin());
        l.height + x * sp + z * sr + y * (1.0 - sp * sp - sr * sr).sqrt()
    };
    let mains = |l: &LiftFrame| point(l, (-1.0, -1.0, -1.0)).min(point(l, (-1.0, -1.0, 1.0)));

    // The slow lift-offs: every stop at the same CG height, up speed and main post
    // height, level.
    let stops = [2671, 8561, 13674];
    for f in stops {
        let l = at(f);
        assert!((l.height - 1.2326).abs() < 2e-4, "{f}: {}", l.height);
        assert!((0.010..0.014).contains(&l.up_speed), "{f}: {}", l.up_speed);
        assert!(l.roll.abs().max(l.pitch.abs()) < 0.005, "{f}");
        assert!((mains(l) - 0.2297).abs() < 2e-4, "{f}: {}", mains(l));
    }
    // Three frames after the first touchdown, still descending, the reads go on
    // with both main posts more than 8 mm higher than at every stop.
    let l = at(5537);
    assert!(l.reads && l.up_speed < -0.08, "{}", l.up_speed);
    for f in stops {
        assert!(mains(l) > mains(at(f)) + 0.008, "{f}: {}", mains(l));
    }
}

/// The changes in `hot-lift.log` and `air-contact.log` are on the same grid as in
/// `hot-steps.log`.
#[test]
fn the_ground_reads_change_on_a_ten_frame_grid_in_the_traces() {
    for (name, want) in [
        ("hot-lift.log", &[351u64, 2177][..]),
        ("air-contact.log", &[14215][..]),
    ] {
        let (spawn, frames) = lift_frames(name);
        let changes: Vec<u64> = frames
            .windows(2)
            .filter(|w| w[1].frame == w[0].frame + 1 && w[1].reads != w[0].reads)
            .map(|w| w[1].frame)
            .collect();
        assert_eq!(changes, want, "{name}");
        for f in changes {
            assert!(
                CONTACT_GRID.contains(&((f - spawn) % 10)),
                "{name} frame {f}"
            );
        }
    }
}

/// The `EFMPROBE AIR` lines of `contact-fixed-inair.txt` as (script time in ms,
/// `Unit:inAir()`, height above the ground in m).
fn in_air_lines() -> Vec<(u64, bool, f64)> {
    let text =
        std::fs::read_to_string(Path::new(FIXTURES).join("contact-fixed-inair.txt")).unwrap();
    text.lines()
        .map(|l| {
            let field = |key: &str| {
                l.split_whitespace()
                    .find_map(|w| w.strip_prefix(key))
                    .unwrap_or_else(|| panic!("{key} in {l}"))
            };
            let t: f64 = field("t=").parse().unwrap();
            let air = match field("air=") {
                "true" => true,
                "false" => false,
                a => panic!("{a}"),
            };
            (
                (t * 1000.0).round() as u64,
                air,
                field("agl=").parse().unwrap(),
            )
        })
        .collect()
}

/// The script clock of `probe-hot-contact-fixed` leads the probe's frames by this
/// many ms: the line at script time `SCRIPT_LEAD_MS + 6 * (n - 1)` ms gives the
/// height of `ed_fm_set_current_state` in frame `n` after the configure.
const SCRIPT_LEAD_MS: u64 = 20;

/// `efm-probe-fixed` on the `MI-24W` shape through the same contact profile as
/// `contact.log` (`probe-hot-contact-fixed`, DCS 2.9.34.31370), with a mission
/// script that writes `Unit:inAir()` to `dcs.log` every 1 ms of script time
/// (`contact-fixed-inair.txt` keeps 12 lines either side of each change). The
/// reads change in the same 12 frames as in `contact.log`, and each change of
/// `inAir()` falls in the 6 ms step of the frame where the reads change, the other
/// way: the reads come exactly while DCS does not count the unit in the air. In the
/// raw spawn, frames 1-19,000 and the 52 frames it logs after them (every 100th,
/// 19,100-24,200) all agree, with no exception.
#[test]
fn the_ground_reads_follow_unit_in_air_in_the_contact_fixed_trace() {
    let (spawn, frames) = lift_frames("contact-fixed.log");
    let at = |rel: u64| frames.iter().find(|l| l.frame == spawn + rel);
    assert!(frames.iter().all(|l| l.dt == 0.006));
    let changes: Vec<(u64, bool)> = frames
        .windows(2)
        .filter(|w| w[1].frame == w[0].frame + 1 && w[1].reads != w[0].reads)
        .map(|w| (w[1].frame - spawn, w[1].reads))
        .collect();
    assert_eq!(
        changes,
        [
            (14, false),
            (34, true),
            (47, false),
            (284, true),
            (324, false),
            (441, true),
            (2671, false),
            (5534, true),
            (8561, false),
            (10947, true),
            (13674, false),
            (15917, true)
        ]
    );
    for &(f, _) in &changes {
        assert!(CONTACT_GRID.contains(&(f % 10)), "frame {f}");
    }

    // Alignment: each line on a frame's step start gives that frame's height to the
    // 4 decimals the script prints.
    let lines = in_air_lines();
    let mut aligned = 0;
    for &(t, _, agl) in &lines {
        let since = t - SCRIPT_LEAD_MS;
        if since.is_multiple_of(6)
            && let Some(l) = at(since / 6 + 1)
        {
            assert!(
                (l.height - agl).abs() < 6e-5,
                "t {t}: {} vs {agl}",
                l.height
            );
            aligned += 1;
        }
    }
    assert!(aligned >= 40, "{aligned}");

    // Each change of `inAir()`, in the frame whose 6 ms step holds it.
    let flips: Vec<(u64, bool)> = lines
        .windows(2)
        .filter(|w| w[1].1 != w[0].1)
        .map(|w| ((w[1].0 - SCRIPT_LEAD_MS) / 6 + 1, w[1].1))
        .collect();
    let want: Vec<(u64, bool)> = changes.iter().map(|&(f, reads)| (f, !reads)).collect();
    assert_eq!(flips, want);
    // From 4 ms into each frame's step, `inAir()` is the opposite of the reads.
    for &(t, air, _) in &lines {
        let since = t - SCRIPT_LEAD_MS;
        if since % 6 >= 4
            && let Some(l) = at(since / 6 + 1)
        {
            assert_eq!(l.reads, !air, "t {t}");
        }
    }
}

/// The closest rule on the push and the post loads: at each check (1, 4 or 7 mod
/// 10), DCS reads [`GROUND_TAIL`] if the ground pushes on, or a post reports a
/// force in, the step of the frame before, the frame itself or the frame after.
/// It fits every check of the `MI-24W` traces, the air start's contact and the
/// lift-off and touchdown of `hot-lift.log`, but misses five checks of
/// `hot-steps.log`: 1694, 1697 and 1701 read with no push from 1689 to 1710, and
/// the touchdowns at 4271 and 6524 read 4 frames before the first pushed step. So
/// it is not DCS's rule.
#[test]
fn no_push_or_post_load_rule_fits_every_trace() {
    for (name, misses) in [
        ("contact-fixed.log", &[][..]),
        ("contact.log", &[][..]),
        ("fixed-hot.log", &[][..]),
        ("hot-lift.log", &[][..]),
        ("air-contact.log", &[][..]),
        ("hot-steps.log", &[1694u64, 1697, 1701, 4271, 6524][..]),
    ] {
        let (spawn, frames) = lift_frames(name);
        let mut checked = 0;
        let mut missed = Vec::new();
        for w in frames.windows(3) {
            let f = w[1].frame;
            if w[0].frame + 1 != f || w[2].frame != f + 1 {
                continue;
            }
            if !CONTACT_GRID.contains(&((f - spawn) % 10)) {
                continue;
            }
            checked += 1;
            if w[1].reads != w.iter().any(|l| l.pushed() || l.loaded) {
                missed.push(f - spawn);
            }
        }
        assert!(checked >= 20, "{name}: {checked}");
        assert_eq!(missed, misses, "{name}");
    }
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

/// The calls of the `nth` spawn (from 0) of a fixture, from its `ed_fm_configure`
/// to the end of its spawn frame, with only the first call of each export from
/// another thread, as in [`fixture`]; and that frame's `ed_fm_set_command` calls.
fn spawn_frame(name: &str, nth: usize) -> (Vec<Export>, Vec<(i32, f32)>) {
    let log = std::fs::read_to_string(Path::new(FIXTURES).join(name)).unwrap();
    let calls: Vec<Call> = parse(&log)
        .unwrap()
        .into_iter()
        .filter_map(|l| match l {
            Line::Call(c) => Some(c),
            _ => None,
        })
        .collect();
    let start = calls
        .iter()
        .enumerate()
        .filter(|(_, c)| c.export == Export::Configure)
        .nth(nth)
        .unwrap_or_else(|| panic!("{name}: no spawn {nth}"))
        .0;
    let (main, frame) = (calls[start].thread, calls[start].frame);
    let mut out = Vec::new();
    let mut commands = Vec::new();
    let mut other_seen = Vec::new();
    for c in &calls[start..] {
        if c.thread != main {
            if other_seen.contains(&c.export) {
                continue;
            }
            other_seen.push(c.export);
        }
        out.push(c.export);
        if c.export == Export::SetCommand {
            commands.push((
                c.arg("command").unwrap().i32().unwrap(),
                c.arg("value").unwrap().f32().unwrap(),
            ));
        }
        if c.export == Export::Simulate {
            assert_eq!(c.frame, frame, "{name}: spawn {nth} frame");
            return (out, commands);
        }
    }
    panic!("{name}: spawn {nth} has no ed_fm_simulate");
}

/// With input devices connected, DCS sends the moving pedal axis in each spawn
/// frame between `1609 = 0` and `2035 = 0`, and no other axis: `FakeDcs` sends its
/// `spawn_axes` at that point.
#[test]
fn a_spawn_with_devices_sends_the_moving_axes_among_the_spawn_commands() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for (nth, (kind, _)) in KINDS.into_iter().enumerate() {
        let (want, commands) = spawn_frame("device-spawn.log", nth);
        let axes: Vec<(i32, f32)> = commands
            .iter()
            .copied()
            .filter(|&(id, _)| ![1609, 2035, 2659].contains(&id))
            .collect();
        assert!(
            (12..=16).contains(&axes.len()) && axes.iter().all(|&(id, _)| id == 2003),
            "spawn {nth}: {axes:?}"
        );
        let at = commands.iter().position(|&(id, _)| id == 2003).unwrap();
        assert_eq!(&commands[..at], &[(1609, 1.0), (1609, 0.0)]);
        assert_eq!(commands[at + axes.len()], (2035, 0.0));

        // Test values, as many as DCS sent.
        let snap = probe_snapshot(kind);
        let mut dcs = FakeDcs::new(&HOST);
        dcs.spawn_axes = vec![(2003, 0.25); axes.len()];
        take();
        dcs.spawn(c"C:\\Mods\\T", kind, &snap, 200.0);
        let seen = take();
        dcs.release();
        let from = seen.iter().position(|&e| e == Export::Configure).unwrap();
        assert_eq!(
            fold(seen[from..].iter().copied()),
            fold(want),
            "spawn {nth}"
        );
    }
}

/// The stick axes of the same spawns come later, when the untouched force-feedback
/// stick moved by itself: roll 34, 198 and 119 frames after the spawn's
/// `ed_fm_configure`, pitch only in the air spawn, 503 frames after it. Why it
/// moved (the base drifting, or DCS's force on it) is [unverified]. The cut
/// holds each spawn's first 3 frames and, for each of these commands, its frame and
/// the frame before; the raw log has no earlier roll or pitch command in these
/// spawns. So these are the first in the fixture, and the first DCS sent.
#[test]
fn untouched_stick_axes_first_come_after_the_spawn_frame() {
    let log = std::fs::read_to_string(Path::new(FIXTURES).join("device-spawn.log")).unwrap();
    let mut spawn = None;
    let mut first: Vec<(u64, i32, u64, f32)> = Vec::new();
    for l in parse(&log).unwrap() {
        let Line::Call(c) = l else { continue };
        if c.export == Export::Configure {
            spawn = Some(c.frame);
        }
        if c.export != Export::SetCommand {
            continue;
        }
        let id = c.arg("command").unwrap().i32().unwrap();
        let s = spawn.unwrap();
        if [2001, 2002].contains(&id) && !first.iter().any(|f| f.0 == s && f.1 == id) {
            let value = c.arg("value").unwrap().f32().unwrap();
            first.push((s, id, c.frame - s, value));
        }
    }
    assert_eq!(
        first,
        [
            (0, 2002, 34, -0.053_253_174),
            // The cold spawn last sent 0.085998535: the stick moved between spawns.
            (6200, 2002, 198, 0.085_845_95),
            (12397, 2002, 119, 0.085_968_02),
            // Near full deflection while the probe fell.
            (12397, 2001, 503, 0.998_718_26)
        ]
    );
}

/// Each `ed_fm_suspension_feedback` call of a fixture as `(frame, idx, nine values)`.
fn posts(name: &str) -> Vec<(u64, i32, [f64; 9])> {
    let log = std::fs::read_to_string(Path::new(FIXTURES).join(name)).unwrap();
    parse(&log)
        .unwrap()
        .into_iter()
        .filter_map(|l| match l {
            Line::Call(c) if c.export == Export::SuspensionFeedback => Some(c),
            _ => None,
        })
        .map(|c| {
            let idx = c.arg("idx").unwrap().i32().unwrap();
            let v = c.args[1..].iter().map(|(_, v)| v.f64().unwrap());
            let mut out = [0.0; 9];
            for (o, x) in out.iter_mut().zip(v) {
                *o = x;
            }
            (c.frame, idx, out)
        })
        .collect()
}

#[test]
fn at_rest_posts_report_what_dcs_reports_at_rest() {
    let rest = &DcsSnapshot::AT_REST.posts[0];
    let at_rest = [
        rest.acting_force[0],
        rest.acting_force[1],
        rest.acting_force[2],
        rest.acting_force_point[0],
        rest.acting_force_point[1],
        rest.acting_force_point[2],
        rest.integrity_factor,
        rest.struct_compression,
        rest.wheel_speed_x,
    ];
    assert!(DcsSnapshot::AT_REST.posts.iter().all(|p| p == rest));

    // Every post report in every fixture of the probe on DCS's `uh-60a` shape,
    // whose collision shell has no wheel cells (`UH60A_FIXTURES`), among
    // them: level rests in `hot-lift.log` (frames 2120-2267) and `hot-steps.log`;
    // an air start that falls to the ground (`air-contact.log`); a touchdown, its
    // bounces and a rest of the tipped probe (`posts.log`, frames 39,840-40,650);
    // damage bursts (`damage.log`).
    let mut names: Vec<String> = std::fs::read_dir(FIXTURES)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.ends_with(".log"))
        .collect();
    names.sort();
    // Each fixture is classified by the shape the probe flew.
    for n in &names {
        assert!(
            UH60A_FIXTURES.contains(&n.as_str()) || MI24W_FIXTURES.contains(&n.as_str()),
            "{n}: add it to UH60A_FIXTURES or MI24W_FIXTURES"
        );
    }
    names.retain(|n| UH60A_FIXTURES.contains(&n.as_str()));
    assert_eq!(names.len(), UH60A_FIXTURES.len(), "{names:?}");
    let mut n = 0;
    for name in &names {
        let p = posts(name);
        assert!(!p.is_empty(), "{name}");
        for (frame, idx, v) in &p {
            assert_eq!(*v, at_rest, "{name}: frame {frame}, post {idx}");
        }
        n += p.len();
    }
    assert!(n >= 7_000, "{n}");
    assert!(posts("posts.log").iter().any(|p| p.0 >= 40_640));
}

/// The fixtures of the probe on DCS's `uh-60a` shape, whose collision shell has no
/// wheel cells.
const UH60A_FIXTURES: [&str; 20] = [
    "air-contact.log",
    "air-wind.log",
    "air.log",
    "axis-commands.log",
    "cockpit.log",
    "cold.log",
    "damage.log",
    "device-axes.log",
    "device-forward.log",
    "device-push.log",
    "device-spawn.log",
    "draw.log",
    "hot-lift.log",
    "hot-steps.log",
    "hot.log",
    "key-commands.log",
    "posts.log",
    "refuel.log",
    "replay-flight.log",
    "replay-track.log",
];

/// The fixtures of the probe on DCS's `MI-24W` shape, whose collision shell has
/// the wheel cells its posts name.
const MI24W_FIXTURES: [&str; 18] = [
    "air-inertia-neg.log",
    "air-inertia.log",
    "cockpit-noshape.log",
    "contact-fixed.log",
    "contact.log",
    "detach-fixed.log",
    "detach.log",
    "device-hold-ffb-off.log",
    "device-hold.log",
    "device-noinvert.log",
    "ffb-center-pitch.log",
    "ffb-center-roll.log",
    "ffb-shake-fast.log",
    "ffb-shake-slow.log",
    "fixed-hot.log",
    "refuel-half-scaled.log",
    "refuel-half.log",
    "refuel-stop.log",
];

#[test]
fn on_the_mi_24w_shape_only_the_nose_post_reports_a_load() {
    // Parked level, engines off: in the first frame after the spawn frame (3,001)
    // every post reports all nine values 0. The nose post (post 0) then takes a
    // spawn transient (about 100 kN at frame 3,002, falling to 0 by 3,012, in the
    // raw log) and settles by about frame 3,800; in every kept frame from 4,946 it
    // carries about a third of the 1000 kg weight. Posts 1 and 2 report all nine
    // values 0 in every kept frame. What carries the rest of the weight is not in
    // the log.
    let p = posts("refuel-stop.log");
    assert_eq!(p.len(), 3 * 19);
    assert_eq!(p[0].0, 3001);
    for (frame, idx, v) in &p {
        if *idx == 0 && *frame > 3001 {
            assert_eq!(v[1], 3285.7447083930397, "frame {frame}");
            assert_eq!(&v[3..5], [2.4152888153663787, -1.2502498865058311]);
            assert_eq!(&v[6..], [0.0, 0.17292872536269932, 0.0]);
        } else {
            assert_eq!(*v, [0.0; 9], "frame {frame}, post {idx}");
        }
    }
}

/// Each draw call's entries that differ from the array the call before left, as the
/// probe's `D` lines list them, by frame after `ed_fm_configure`.
type DrawChanges = Vec<(u64, Vec<(usize, f32)>)>;

static DRAWN: Mutex<(u64, Vec<f32>, DrawChanges)> = Mutex::new((0, Vec::new(), Vec::new()));

struct Drawn;

impl Efm for Drawn {
    fn configure(_cfg: &DcsConfig<'_>) -> Self {
        Drawn
    }
    fn trace(rec: &CallRecord<'_>) {
        if rec.export == Export::Simulate {
            DRAWN.lock().unwrap().0 += 1;
        }
    }
    fn draw_args(&self, out: &mut dcs_efm::DrawArgs<'_>) {
        let mut d = DRAWN.lock().unwrap();
        let (frame, last, lines) = &mut *d;
        let now: Vec<f32> = (0..out.len()).map(|i| out.get(i).unwrap()).collect();
        if last.is_empty() {
            last.resize(now.len(), 0.0);
        }
        let changed: Vec<(usize, f32)> = (0..now.len())
            .filter(|&i| now[i].to_bits() != last[i].to_bits())
            .map(|i| (i, now[i]))
            .collect();
        if !changed.is_empty() {
            lines.push((*frame, changed));
        }
        *last = now;
    }
}

static DRAWN_HOST: Host<Drawn> = Host::new();

#[test]
fn fake_dcs_writes_the_draw_args_dcs_writes() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // The neutral spawn of `draw.log`: its `D` lines, by frame after the configure,
    // over the first 12 frames, which the cut keeps in full. `FakeDcs` writes that
    // spawn's 324 and 325.
    let log = std::fs::read_to_string(Path::new(FIXTURES).join("draw.log")).unwrap();
    let mut start = None;
    let mut want: DrawChanges = Vec::new();
    for l in parse(&log).unwrap() {
        match l {
            Line::Call(c) if c.export == Export::Configure => {
                if start.is_some() {
                    break;
                }
                start = Some(c.frame);
            }
            Line::DrawArgs { frame, entries, .. } => {
                let f = frame - start.unwrap();
                let e = entries;
                if f <= 11 && !e.is_empty() {
                    want.push((f, e));
                }
            }
            _ => {}
        }
    }
    assert!(want.len() >= 5, "{want:?}");

    // A spawn after another passes a fresh array, as in DCS: the second spawn's
    // calls list the same changes as the first's.
    let snap = probe_snapshot(StartKind::Hot);
    let mut dcs = FakeDcs::new(&DRAWN_HOST);
    let mut runs = Vec::new();
    for _ in 0..2 {
        *DRAWN.lock().unwrap() = (0, Vec::new(), Vec::new());
        dcs.spawn(c"C:\\Mods\\T", StartKind::Hot, &snap, 200.0);
        for _ in 0..11 {
            dcs.frame(&snap, 0.006);
        }
        dcs.release();
        runs.push(std::mem::take(&mut DRAWN.lock().unwrap().2));
    }
    assert_eq!(runs[0], runs[1]);
    let got = runs.swap_remove(0);
    // The ramp of 523 is DCS's `float` sums; `FakeDcs` computes each value anew.
    assert_eq!(got.len(), want.len(), "{got:?}\n{want:?}");
    for ((gf, ge), (wf, we)) in got.iter().zip(&want) {
        assert_eq!(gf, wf);
        assert_eq!(ge.len(), we.len(), "frame {gf}: {ge:?} vs {we:?}");
        for (g, w) in ge.iter().zip(we) {
            assert_eq!(g.0, w.0, "frame {gf}");
            assert!((g.1 - w.1).abs() < 1e-6, "frame {gf}: {g:?} vs {w:?}");
        }
    }
}

static COCKPIT: Mutex<Vec<(bool, usize)>> = Mutex::new(Vec::new());

struct Cockpit;

impl Efm for Cockpit {
    fn configure(_cfg: &DcsConfig<'_>) -> Self {
        Cockpit
    }
    fn trace(rec: &CallRecord<'_>) {
        if rec.export == Export::SetFc3CockpitDrawArgsV2
            && let [(_, array), (_, Arg::Usize(size))] = rec.args
        {
            COCKPIT
                .lock()
                .unwrap()
                .push((matches!(array, Arg::Ptr), *size));
        }
    }
    fn fc3_cockpit_draw_args(&self, out: &mut dcs_efm::DrawArgs<'_>) {
        out.set(0, 0.5);
    }
}

static COCKPIT_HOST: Host<Cockpit> = Host::new();

#[test]
fn fake_dcs_passes_the_cockpit_array_dcs_passes() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // `cockpit.log`: the probe with a cockpit shape gets an array of 1024 at every
    // cockpit call.
    let log = std::fs::read_to_string(Path::new(FIXTURES).join("cockpit.log")).unwrap();
    let traced: std::collections::BTreeSet<(bool, usize)> = parse(&log)
        .unwrap()
        .into_iter()
        .filter_map(|l| match l {
            Line::Call(c) if c.export == Export::SetFc3CockpitDrawArgsV2 => Some((
                matches!(c.arg("array"), Some(dcs_efm::replay::Value::Ptr)),
                c.arg("size").unwrap().usize().unwrap(),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(traced, [(true, 1024)].into());

    COCKPIT.lock().unwrap().clear();
    let snap = probe_snapshot(StartKind::Hot);
    let mut dcs = FakeDcs::new(&COCKPIT_HOST);
    dcs.spawn(c"C:\\Mods\\T", StartKind::Hot, &snap, 200.0);
    let got: std::collections::BTreeSet<_> = COCKPIT.lock().unwrap().iter().copied().collect();
    assert_eq!(got, traced);
    // The aircraft's write stays in the array.
    assert_eq!(dcs.cockpit_draw_arg(0), Some(0.5));
    dcs.release();
}
