//! The probe's inertia mode, driven through `FakeDcs`: one roll moment in a short
//! window after an air start with the marker fuel, neutral answers otherwise, and
//! a moment large enough that the yaw it causes shows the sign of the tensor
//! entry between DCS's forward and up axes.

use std::ffi::CString;
use std::path::Path;
use std::sync::Mutex;

use dcs_efm::fake::{DcsSnapshot, FakeDcs, FrameOut, SPAWN_DT};
use dcs_efm::{Host, StartKind, axes};
use efm_probe::Probe;
use efm_probe::inertia::{INERTIA_FUEL_KG, Inertia, MOMENT_OFF_S, MOMENT_ON_S, ROLL_MOMENT_NM};
use efm_probe::lift::{ARM_TOLERANCE_KG, CONTACT_FUEL_KG, LIFT_FUEL_KG, STEP_FUEL_KG};

/// Removes a folder when dropped, so a failed assert leaves nothing behind.
struct TempDir(std::path::PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

static HOST: Host<Probe> = Host::new();
/// The tests share [`HOST`], so they run one at a time.
static LOCK: Mutex<()> = Mutex::new(());

/// Frames flown after the spawn frame: 1 s past the moment's end.
const FRAMES: usize = ((MOMENT_OFF_S + 1.0) / SPAWN_DT) as usize;

/// The diagonal inertias of `efm-probe-inertia`'s Lua, DCS body axes (forward,
/// up, right), kg m2. Test values, as in `probe_vehicle.lua`.
const LUA_DIAGONAL: [f64; 3] = [2000.0, 10000.0, 10000.0];
/// The fourth `moment_of_inertia` value of `efm-probe-inertia`'s Lua, kg m2. Test
/// value, as in `probe_vehicle.lua`.
const LUA_FOURTH: f64 = 1000.0;
/// The fourth `moment_of_inertia` value of `efm-probe-inertia-neg`'s Lua, kg m2.
/// Test value, as in `probe_vehicle.lua`.
const LUA_FOURTH_NEG: f64 = -500.0;

fn install(root: &Path) -> CString {
    let install = root.join("Saved Games/DCS/Mods/aircraft/Probe");
    std::fs::create_dir_all(&install).unwrap();
    CString::new(install.to_str().unwrap()).unwrap()
}

/// An air-started probe: off the ground, flying forward at 30 m/s, as in the
/// probe's air missions. Test values.
fn in_air() -> DcsSnapshot {
    let mut s = DcsSnapshot::AT_REST;
    s.on_ground = false;
    s.world[1] = [30.0, 0.0, 0.0];
    s.world[2] = [0.0, 500.0, 0.0];
    s
}

/// Spawns one probe and flies `frames` frames after the spawn frame. Returns, per
/// frame, the model time of the step whose loads DCS read in it, and the loads:
/// DCS reads the loads of the step before [seen in DCS 2.9.33: `cold.log`
/// frame 2], so frame `k` after the spawn frame reads the loads of step `k`, the
/// spawn frame's `ed_fm_simulate` being step 1.
fn fly(
    dcs: &mut FakeDcs<'_, Probe>,
    root: &Path,
    kind: StartKind,
    fuel: f64,
    frames: usize,
) -> Vec<(f64, FrameOut)> {
    let snap = in_air();
    dcs.spawn(&install(root), kind, &snap, fuel);
    let mut t = SPAWN_DT;
    let mut out = Vec::with_capacity(frames);
    for _ in 0..frames {
        out.push((t, dcs.frame(&snap, SPAWN_DT)));
        t += SPAWN_DT;
    }
    out
}

fn in_window(t: f64) -> bool {
    (MOMENT_ON_S..MOMENT_OFF_S).contains(&t)
}

/// Asserts that every frame reads the roll moment, right side down, in the window
/// and zero loads outside it, and that the window holds as many steps as its
/// length. Returns the number of frames with the moment.
fn assert_moment_window(run: &[(f64, FrameOut)]) -> usize {
    let mut n = 0;
    for (t, f) in run {
        assert_eq!(f.force, [0.0; 6], "force at {t}");
        if in_window(*t) {
            // DCS body axes: x forward, y up, z right. A positive moment about the
            // forward axis turns up toward right: right side down.
            assert_eq!(f.moment, [ROLL_MOMENT_NM, 0.0, 0.0], "moment at {t}");
            n += 1;
        } else {
            assert_eq!(f.moment, [0.0; 3], "moment at {t}");
        }
    }
    let want = (MOMENT_OFF_S - MOMENT_ON_S) / SPAWN_DT;
    assert!(
        (n as f64 - want).abs() <= 1.0,
        "{n} steps, not about {want}"
    );
    n
}

#[test]
fn an_air_start_with_the_marker_fuel_gets_one_roll_moment_in_its_window() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = std::env::temp_dir().join(format!("efm-probe-inertia-{}", std::process::id()));
    let _root = TempDir(root.clone());
    for fuel in [
        INERTIA_FUEL_KG,
        INERTIA_FUEL_KG + ARM_TOLERANCE_KG,
        INERTIA_FUEL_KG - ARM_TOLERANCE_KG,
    ] {
        let mut dcs = FakeDcs::new(&HOST);
        let run = fly(&mut dcs, &root, StartKind::HotInAir, fuel, FRAMES);
        assert_moment_window(&run);
        // Frames on each side of the window read zero loads.
        assert!(run.first().unwrap().0 < MOMENT_ON_S - 1.0);
        assert!(run.last().unwrap().0 >= MOMENT_OFF_S + 0.9);
        dcs.release();
    }
}

#[test]
fn other_fuels_and_ground_starts_get_neutral_answers() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root =
        std::env::temp_dir().join(format!("efm-probe-inertia-neutral-{}", std::process::id()));
    let _root = TempDir(root.clone());
    let cases = [
        (INERTIA_FUEL_KG, StartKind::Cold),
        (INERTIA_FUEL_KG, StartKind::Hot),
        (INERTIA_FUEL_KG + 0.6, StartKind::HotInAir),
        (INERTIA_FUEL_KG - 0.6, StartKind::HotInAir),
        (200.0, StartKind::HotInAir),
        (LIFT_FUEL_KG, StartKind::HotInAir),
        (STEP_FUEL_KG, StartKind::HotInAir),
        (CONTACT_FUEL_KG, StartKind::HotInAir),
    ];
    for (fuel, kind) in cases {
        let mut dcs = FakeDcs::new(&HOST);
        let run = fly(&mut dcs, &root, kind, fuel, FRAMES);
        for (t, f) in &run {
            assert_eq!(
                (f.force, f.moment),
                ([0.0; 6], [0.0; 3]),
                "fuel {fuel} {kind:?} at {t}"
            );
        }
        dcs.release();
    }
}

#[test]
fn a_respawn_rearms_or_resets_the_mode() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root =
        std::env::temp_dir().join(format!("efm-probe-inertia-respawn-{}", std::process::id()));
    let _root = TempDir(root.clone());
    let half = ((MOMENT_ON_S + MOMENT_OFF_S) / 2.0 / SPAWN_DT) as usize;
    // Released halfway through the window.
    let mut dcs = FakeDcs::new(&HOST);
    let run = fly(&mut dcs, &root, StartKind::HotInAir, INERTIA_FUEL_KG, half);
    assert_eq!(run.last().unwrap().1.moment[0], ROLL_MOMENT_NM);
    dcs.release();
    // A new air start with the marker fuel starts the window from its own start.
    let mut dcs = FakeDcs::new(&HOST);
    assert_moment_window(&fly(
        &mut dcs,
        &root,
        StartKind::HotInAir,
        INERTIA_FUEL_KG,
        FRAMES,
    ));
    dcs.release();
    // Respawned halfway again, then with another fuel or on the ground: neutral.
    for (fuel, kind) in [
        (200.0, StartKind::HotInAir),
        (INERTIA_FUEL_KG, StartKind::Hot),
    ] {
        let mut dcs = FakeDcs::new(&HOST);
        fly(&mut dcs, &root, StartKind::HotInAir, INERTIA_FUEL_KG, half);
        dcs.release();
        let mut dcs = FakeDcs::new(&HOST);
        let run = fly(&mut dcs, &root, kind, fuel, FRAMES);
        assert!(
            run.iter().all(|(_, f)| f.moment == [0.0; 3]),
            "{fuel} {kind:?}"
        );
        dcs.release();
    }
    // A second start call in one spawn, as at a respawn without a new configure,
    // starts the window again.
    let snap = in_air();
    let mut dcs = FakeDcs::new(&HOST);
    fly(&mut dcs, &root, StartKind::HotInAir, INERTIA_FUEL_KG, half);
    dcs.host().ed_fm_hot_start_in_air();
    let mut run = Vec::new();
    // Frame k after the start call reads step k after it, at model time k dt.
    let mut t = 0.0;
    for _ in 0..=FRAMES {
        run.push((t, dcs.frame(&snap, SPAWN_DT)));
        t += SPAWN_DT;
    }
    // The first frame after the start call reads the step before it.
    assert_eq!(run[0].1.moment[0], ROLL_MOMENT_NM);
    assert_moment_window(&run[1..]);
    dcs.release();
    // A ground start call halfway through the window disarms the mode.
    let mut dcs = FakeDcs::new(&HOST);
    fly(&mut dcs, &root, StartKind::HotInAir, INERTIA_FUEL_KG, half);
    dcs.host().ed_fm_hot_start();
    // The first frame after the start call reads the step before it.
    assert_eq!(dcs.frame(&snap, SPAWN_DT).moment[0], ROLL_MOMENT_NM);
    for _ in 0..FRAMES {
        assert_eq!(dcs.frame(&snap, SPAWN_DT).moment, [0.0; 3]);
    }
    dcs.release();
}

// Prediction: DCS's rotation step, in DCS axes.

type V3 = [f64; 3];

fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn mul(m: &[[f64; 3]; 3], v: V3) -> V3 {
    core::array::from_fn(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2])
}

fn inverse(m: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let c = |i: usize, j: usize| {
        let (r0, r1) = ((i + 1) % 3, (i + 2) % 3);
        let (c0, c1) = ((j + 1) % 3, (j + 2) % 3);
        m[r0][c0] * m[r1][c1] - m[r0][c1] * m[r1][c0]
    };
    let det: f64 = (0..3).map(|j| m[0][j] * c(0, j)).sum();
    core::array::from_fn(|i| core::array::from_fn(|j| c(j, i) / det))
}

/// A quaternion `[w, x, y, z]` that rotates body to world as `q v q*`.
type Q = [f64; 4];

fn qmul(a: Q, b: Q) -> Q {
    [
        a[0] * b[0] - a[1] * b[1] - a[2] * b[2] - a[3] * b[3],
        a[0] * b[1] + a[1] * b[0] + a[2] * b[3] - a[3] * b[2],
        a[0] * b[2] - a[1] * b[3] + a[2] * b[0] + a[3] * b[1],
        a[0] * b[3] + a[1] * b[2] - a[2] * b[1] + a[3] * b[0],
    ]
}

fn rotate(q: Q, v: V3) -> V3 {
    let r = qmul(
        qmul(q, [0.0, v[0], v[1], v[2]]),
        [q[0], -q[1], -q[2], -q[3]],
    );
    [r[1], r[2], r[3]]
}

fn unrotate(q: Q, v: V3) -> V3 {
    rotate([q[0], -q[1], -q[2], -q[3]], v)
}

/// The body rates, DCS body axes, at each step of an air start that gets the
/// probe's moments, with DCS's step: the world rate takes a forward Euler step
/// with the gyroscopic term at the old rate, `w1 = w0 + R0 I^-1 (M - wb0 x I wb0)
/// dt`, and the attitude turns by the old body rate, `q1 = q0 exp(wb0 dt)` [seen
/// in DCS 2.9.34.31370: `fixtures/dcs/fixed-hot.log`;
/// `crates/dcs-efm/tests/trace_integrator.rs`], with the DLL's moment as `M`
/// [seen in DCS 2.9.34.31370: `fixtures/dcs/air-inertia.log`;
/// `crates/dcs-efm/tests/trace_inertia.rs`]. `entry` is the tensor entry between
/// the forward and up axes. Each step applies the moment the probe returned in the
/// step before.
fn predict(entry: f64, gyroscopic: bool, steps: usize) -> Vec<(f64, V3)> {
    let [ixx, iyy, izz] = LUA_DIAGONAL;
    let i = [[ixx, entry, 0.0], [entry, iyy, 0.0], [0.0, 0.0, izz]];
    let i_inv = inverse(&i);
    let mut mode = Inertia::NEUTRAL;
    mode.start(INERTIA_FUEL_KG, StartKind::HotInAir);
    let mut w: V3 = [0.0; 3];
    let mut q: Q = [1.0, 0.0, 0.0, 0.0];
    let mut moment: V3 = [0.0; 3];
    let mut t = 0.0;
    let mut out = Vec::with_capacity(steps);
    for _ in 0..steps {
        let wb = unrotate(q, w);
        let gyro = if gyroscopic {
            cross(wb, mul(&i, wb))
        } else {
            [0.0; 3]
        };
        let alpha = mul(&i_inv, core::array::from_fn(|k| moment[k] - gyro[k]));
        let dw = rotate(q, alpha);
        w = core::array::from_fn(|k| w[k] + dw[k] * SPAWN_DT);
        let angle = (wb[0] * wb[0] + wb[1] * wb[1] + wb[2] * wb[2]).sqrt() * SPAWN_DT;
        if angle > 0.0 {
            let s = (angle / 2.0).sin() / angle * SPAWN_DT;
            q = qmul(q, [(angle / 2.0).cos(), wb[0] * s, wb[1] * s, wb[2] * s]);
        }
        t += SPAWN_DT;
        out.push((t, unrotate(q, w)));
        moment = axes::to_dcs(mode.step(SPAWN_DT).moment);
    }
    out
}

/// The body rates at the moment's end and 1 s after it, for each tensor entry
/// between the forward and up axes in `entries`, with or without the gyroscopic
/// term.
fn predictions_for(entries: [f64; 3], gyroscopic: bool) -> [[V3; 2]; 3] {
    let steps = ((MOMENT_OFF_S + 1.0) / SPAWN_DT) as usize + 1;
    entries.map(|e| {
        let run = predict(e, gyroscopic, steps);
        let at = |time: f64| run.iter().find(|(t, _)| *t >= time).unwrap().1;
        [at(MOMENT_OFF_S + SPAWN_DT), at(MOMENT_OFF_S + 1.0)]
    })
}

/// [`predictions_for`] the tensor entries `-LUA_FOURTH`, 0 and `+LUA_FOURTH`.
fn predictions(gyroscopic: bool) -> [[V3; 2]; 3] {
    predictions_for([-LUA_FOURTH, 0.0, LUA_FOURTH], gyroscopic)
}

#[test]
fn the_three_tensor_entries_give_yaw_rates_far_apart() {
    let p = predictions(true);
    let no_gyro = predictions(false);
    for (e, [end, later]) in [-LUA_FOURTH, 0.0, LUA_FOURTH].iter().zip(p) {
        println!("entry {e:+}: body rates at the end {end:?}, 1 s later {later:?}");
    }
    // DCS passes rates as doubles; even a float's rounding, 1.5e-8 rad/s at
    // 0.2 rad/s, is far below the gaps.
    const ROUNDING: f64 = 1.5e-8;
    for k in 0..2 {
        let yaw = |c: usize| p[c][k][1];
        // A negative entry yaws about up (nose left), a positive one the other way,
        // and no entry gives no yaw at all.
        assert!(yaw(0) > 0.01 && yaw(2) < -0.01, "{p:?}");
        assert_eq!(yaw(1), 0.0);
        assert!((yaw(0) - yaw(1)).min(yaw(1) - yaw(2)) > 1e5 * ROUNDING);
        // The gyroscopic term moves the yaw rate by under 1 % of the gap.
        for c in 0..3 {
            assert!(
                (p[c][k][1] - no_gyro[c][k][1]).abs() < 0.01 * 0.01,
                "{p:?} {no_gyro:?}"
            );
        }
        // The roll rate stays small.
        assert!(p[1][k][0] > 0.1 && p[1][k][0] < 0.2, "{p:?}");
    }
}

/// The tensor entries for `efm-probe-inertia-neg`'s Lua: +500 if DCS negates the
/// fourth value as it did 1000, 0 if it ignores it, and -500 if it keeps its sign.
/// This predicts each. DCS used +500 [seen in DCS 2.9.34.31370:
/// `fixtures/dcs/air-inertia-neg.log`; `crates/dcs-efm/tests/trace_inertia.rs`].
#[test]
fn the_tensor_entries_for_the_negative_value_give_yaw_rates_far_apart() {
    let entries = [-LUA_FOURTH_NEG, 0.0, LUA_FOURTH_NEG];
    let p = predictions_for(entries, true);
    let no_gyro = predictions_for(entries, false);
    let big = predictions(true);
    for (e, [end, later]) in entries.iter().zip(p) {
        println!("entry {e:+}: body rates at the end {end:?}, 1 s later {later:?}");
    }
    // DCS passes rates as doubles; even a float's rounding, 1.5e-8 rad/s at
    // 0.2 rad/s, is far below the gaps.
    const ROUNDING: f64 = 1.5e-8;
    for k in 0..2 {
        let yaw = |c: usize| p[c][k][1];
        // A positive entry gives a negative rate about up (nose right), a negative
        // one a positive rate (nose left), and no entry gives no yaw at all.
        assert!(yaw(0) < -0.005 && yaw(2) > 0.005, "{p:?}");
        assert_eq!(yaw(1), 0.0);
        assert!((yaw(1) - yaw(0)).min(yaw(2) - yaw(1)) > 1e5 * ROUNDING);
        // The entries of size 500 yaw less than those of size 1000, by more than
        // a float's rounding, so the two flights also tell the sizes apart.
        assert!(big[2][k][1] - yaw(0) < -1e5 * ROUNDING, "{p:?} {big:?}");
        assert!(big[0][k][1] - yaw(2) > 1e5 * ROUNDING, "{p:?} {big:?}");
        // The gyroscopic term moves the yaw rate by under 1 % of the gap.
        for c in 0..3 {
            assert!(
                (p[c][k][1] - no_gyro[c][k][1]).abs() < 0.01 * 0.005,
                "{p:?} {no_gyro:?}"
            );
        }
        // The roll rate stays small.
        assert!(p[1][k][0] > 0.1 && p[1][k][0] < 0.2, "{p:?}");
    }
}
