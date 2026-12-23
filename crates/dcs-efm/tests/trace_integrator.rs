//! How DCS 2.9.34.31370 advances a rigid body by one step, read from
//! `fixtures/dcs/fixed-hot.log`: a hot start of `efm-probe-fixed`, which adds no
//! force or moment. The ground throws the probe up at the spawn and sets it
//! turning; it then flies free until its hull strikes the ground.
//!
//! Step `n` goes from the state DCS reports in frame `n - 1` to the one in frame
//! `n`. Frames count from the spawn's `ed_fm_configure`. Each test works in the
//! binding's aerospace axes, through `dcs_efm::axes`.

use std::ops::RangeInclusive;
use std::path::Path;

use dcs_efm::axes::{G, from_dcs, inertia_from_dcs, quat_from_dcs};
use dcs_efm::replay::{Call, Line, parse};
use dcs_efm::{Export, Quat, Vec3};

/// DCS's step in this fixture, s.
const DT: f64 = 0.006;

/// The steps with no load from the ground: the nose post's push ends in frame 12,
/// and the hull strikes the ground in step 28.
const FREE: RangeInclusive<u64> = 13..=27;

/// The steps from the spawn's first motion to the end of the free flight. In steps
/// 2-12 the nose post pushes the probe up and turns it fast.
const ALL: RangeInclusive<u64> = 2..=27;

/// The fixture's calls on the configure's thread, with frames counted from the
/// configure.
fn calls(name: &str) -> Vec<Call> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/dcs")
        .join(name);
    let log = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    let all: Vec<Call> = parse(&log)
        .unwrap()
        .into_iter()
        .filter_map(|l| match l {
            Line::Call(c) => Some(c),
            _ => None,
        })
        .collect();
    let configure = all
        .iter()
        .find(|c| c.export == Export::Configure)
        .unwrap()
        .clone();
    all.into_iter()
        .filter(|c| c.thread == configure.thread && c.frame >= configure.frame)
        .map(|mut c| {
            c.frame -= configure.frame;
            c
        })
        .collect()
}

fn num(c: &Call, name: &str) -> f64 {
    c.arg(name)
        .or_else(|| c.out(name))
        .and_then(|v| v.f64())
        .unwrap()
}

fn vec(c: &Call, x: &str, y: &str, z: &str) -> Vec3 {
    from_dcs(num(c, x), num(c, y), num(c, z))
}

/// One `ed_fm_set_current_state` in aerospace axes. `w` is the world angular
/// rate; `q` rotates body axes to world axes.
#[derive(Clone, Copy)]
struct State {
    v: Vec3,
    p: Vec3,
    w: Vec3,
    q: Quat,
}

/// The state DCS reports in each frame from 1 on, indexed by frame.
fn states(calls: &[Call]) -> Vec<Option<State>> {
    let mut out = vec![None; 64];
    for c in calls
        .iter()
        .filter(|c| c.export == Export::SetCurrentState && (1..64).contains(&c.frame))
    {
        let slot = &mut out[c.frame as usize];
        assert!(slot.is_none(), "frame {}: two states", c.frame);
        *slot = Some(State {
            v: vec(c, "vx", "vy", "vz"),
            p: vec(c, "px", "py", "pz"),
            w: vec(c, "omegax", "omegay", "omegaz"),
            q: quat_from_dcs(
                num(c, "quaternion_x"),
                num(c, "quaternion_y"),
                num(c, "quaternion_z"),
                num(c, "quaternion_w"),
            ),
        });
    }
    out
}

/// The states before and after step `n`.
fn step(s: &[Option<State>], n: u64) -> (State, State) {
    let n = n as usize;
    (s[n - 1].unwrap(), s[n].unwrap())
}

fn max_abs(v: Vec3) -> f64 {
    v.x.abs().max(v.y.abs()).max(v.z.abs())
}

/// The probe's diagonal inertia in aerospace body axes, kg m2, the same in every
/// frame of `ALL`.
fn inertia(calls: &[Call]) -> Vec3 {
    let all: Vec<Vec3> = calls
        .iter()
        .filter(|c| c.export == Export::SetCurrentMassState && ALL.contains(&c.frame))
        .map(|c| {
            inertia_from_dcs(
                num(c, "moment_of_inertia_x"),
                num(c, "moment_of_inertia_y"),
                num(c, "moment_of_inertia_z"),
            )
        })
        .collect();
    assert_eq!(all.len(), ALL.count());
    assert!(all.iter().all(|i| *i == all[0]));
    // Test values of the probe's Lua: far from a sphere, so the gyroscopic term
    // is large.
    assert_eq!(all[0], inertia_from_dcs(2000.0, 10000.0, 10000.0));
    all[0]
}

/// Body angular acceleration with no moment: `-I^-1 (w x I w)`.
fn gyro(i: Vec3, w: Vec3) -> Vec3 {
    let l = Vec3::new(i.x * w.x, i.y * w.y, i.z * w.z);
    let t = -w.cross(l);
    Vec3::new(t.x / i.x, t.y / i.y, t.z / i.z)
}

fn qmul(a: Quat, b: Quat) -> Quat {
    Quat::new(
        a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
        a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
        a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
        a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
    )
}

/// The rotation by the vector `r`, rad.
fn qexp(r: Vec3) -> Quat {
    let a = r.dot(r).sqrt();
    if a == 0.0 {
        return Quat::IDENTITY;
    }
    let k = (a / 2.0).sin() / a;
    Quat::new((a / 2.0).cos(), r.x * k, r.y * k, r.z * k)
}

/// The largest component of `a - b`, with `-b` taken when it is closer: both
/// stand for one rotation.
fn qdist(a: Quat, b: Quat) -> f64 {
    let n = (a.w * a.w + a.x * a.x + a.y * a.y + a.z * a.z).sqrt();
    let d = |s: f64| {
        (a.w / n - s * b.w)
            .abs()
            .max((a.x / n - s * b.x).abs())
            .max((a.y / n - s * b.y).abs())
            .max((a.z / n - s * b.z).abs())
    };
    d(1.0).min(d(-1.0))
}

#[test]
fn the_free_steps_have_no_load_but_gravity() {
    let all = calls("fixed-hot.log");
    let s = states(&all);

    // The probe adds no force or moment in any frame of the run's start.
    let adds = [
        Export::AddLocalForce,
        Export::AddLocalMoment,
        Export::AddGlobalForce,
        Export::AddGlobalMoment,
        Export::AddLocalForceComponent,
        Export::AddLocalMomentComponent,
        Export::AddGlobalForceComponent,
        Export::AddGlobalMomentComponent,
    ];
    let mut n_adds = 0;
    for c in all
        .iter()
        .filter(|c| adds.contains(&c.export) && ALL.contains(&c.frame))
    {
        for (name, v) in &c.out {
            assert_eq!(v.f64(), Some(0.0), "frame {}: {name}", c.frame);
        }
        n_adds += 1;
    }
    assert_eq!(n_adds, adds.len() * ALL.count());

    // No post reports a force from frame 12 on.
    let mut posts = 0;
    for c in all
        .iter()
        .filter(|c| c.export == Export::SuspensionFeedback && (12..=*FREE.end()).contains(&c.frame))
    {
        for (_, v) in &c.args[1..4] {
            assert_eq!(v.f64(), Some(0.0), "frame {}", c.frame);
        }
        posts += 1;
    }
    assert_eq!(posts, 3 * 16);

    // In the free steps the velocity changes by gravity alone, to 2e-6 m/s2: the
    // measured worst is 5.6e-7 m/s2. The trace holds f64 velocities, whose rounding
    // gives only 7e-14 m/s2; the miss is about single-precision rounding of the
    // acceleration (half a float's spacing at 9.81 is 4.8e-7), so DCS likely
    // forms the acceleration as a float [inferred]. The steps on each side miss by 0.82 and 16.9 m/s2, so `FREE` is
    // the whole free flight.
    let free_fall = |n| {
        let (a, b) = step(&s, n);
        max_abs((b.v - a.v) * (1.0 / DT) - Vec3::new(0.0, 0.0, G))
    };
    for n in FREE {
        assert!(free_fall(n) < 2e-6, "step {n}: {}", free_fall(n));
    }
    assert!(free_fall(12) > 0.5, "{}", free_fall(12));
    assert!(free_fall(28) > 10.0, "{}", free_fall(28));
}

#[test]
fn the_world_rate_takes_a_forward_euler_step_with_the_gyroscopic_term_at_the_old_rate() {
    let all = calls("fixed-hot.log");
    let s = states(&all);
    let i = inertia(&all);

    // Each scheme's miss on the new world rate, rad/s2, worst and best over the
    // free steps.
    let (mut world, mut world_new, mut new_new, mut body, mut no_gyro) =
        (0f64, f64::MAX, f64::MAX, f64::MAX, f64::MAX);
    for n in FREE {
        let (a, b) = step(&s, n);
        let wb0 = a.q.conj().rotate(a.w);
        let wb1 = b.q.conj().rotate(b.w);
        let miss = |x: Vec3, y: Vec3| max_abs(x - y) / DT;
        // DCS: the body acceleration at the old body rate, turned to world axes by
        // the old attitude, added to the old world rate.
        world = world.max(miss(a.w + a.q.rotate(gyro(i, wb0)) * DT, b.w));
        // The same with the gyroscopic term at the new rate.
        world_new = world_new.min(miss(a.w + a.q.rotate(gyro(i, wb1)) * DT, b.w));
        // The new rate, turned to world axes by the new attitude.
        new_new = new_new.min(miss(a.w + b.q.rotate(gyro(i, wb1)) * DT, b.w));
        // The step taken on the body rate, compared in body axes.
        body = body.min(miss(wb0 + gyro(i, wb0) * DT, wb1));
        // No gyroscopic term: the world rate stays.
        no_gyro = no_gyro.min(miss(a.w, b.w));
    }
    // Measured: DCS's scheme misses by at most 9.7e-9 rad/s2. The trace holds f64
    // rates, whose rounding gives only 4e-14 rad/s2; the miss is about
    // single-precision rounding of the angular acceleration (half a float's
    // spacing at its largest component, 0.19 rad/s2, is 7.5e-9), so DCS likely
    // forms it as a float [inferred]. The bound is 5e-8. The gyroscopic term at
    // the new rate misses by at least 2.0e-4 rad/s2, 4,000 times the bound; with
    // the new attitude as well, 1.28e-3. The body-axis step misses by 1.30e-3 and
    // no gyroscopic term by 0.19.
    assert!(world < 5e-8, "world, old rate: {world}");
    assert!(world_new > 1e-4, "world, new rate: {world_new}");
    assert!(new_new > 1e-3, "world, new rate and attitude: {new_new}");
    assert!(body > 1e-3, "body axes: {body}");
    assert!(no_gyro > 0.1, "no gyroscopic term: {no_gyro}");
}

#[test]
fn position_advances_by_the_mean_of_the_old_and_new_velocity() {
    let s = states(&calls("fixed-hot.log"));
    // Over the free steps, and over the steps the nose post pushes, where the
    // velocity changes most.
    let (mut mean, mut old, mut new, mut n_steps) = (0f64, f64::MAX, f64::MAX, 0);
    for n in ALL {
        let (a, b) = step(&s, n);
        let d = b.p - a.p;
        mean = mean.max(max_abs(d - (a.v + b.v) * (DT / 2.0)));
        old = old.min(max_abs(d - a.v * DT));
        new = new.min(max_abs(d - b.v * DT));
        n_steps += 1;
    }
    assert_eq!(n_steps, 26);
    // Measured: the mean misses by at most 5.8e-11 m, the rounding of positions
    // near 6.4e5 m (1.2e-10 m apart). The bound is 1e-9 m. The old or the new
    // velocity alone misses by at least 1.6e-4 m (step 12, where the ground still
    // pushes); in the free steps by half of g dt2, 1.8e-4 m.
    assert!(mean < 1e-9, "mean velocity: {mean}");
    assert!(old > 1e-4, "old velocity: {old}");
    assert!(new > 1e-4, "new velocity: {new}");
}

#[test]
fn attitude_advances_by_the_old_rate() {
    let s = states(&calls("fixed-hot.log"));
    // Rotating the old attitude by the old body rate times dt, against the new or
    // the mean rate, over every step of `ALL`.
    let (mut old, mut mean, mut new, mut n_steps) = (0f64, f64::MAX, f64::MAX, 0);
    for n in ALL {
        let (a, b) = step(&s, n);
        let wb0 = a.q.conj().rotate(a.w);
        let wb1 = b.q.conj().rotate(b.w);
        for c in [b.q.w, b.q.x, b.q.y, b.q.z] {
            assert_eq!(f64::from(c as f32), c, "step {n}: a float");
        }
        let by = |w: Vec3| qdist(qmul(a.q, qexp(w * DT)), b.q);
        old = old.max(by(wb0));
        mean = mean.min(by((wb0 + wb1) * 0.5));
        new = new.min(by(wb1));
        n_steps += 1;
    }
    assert_eq!(n_steps, 26);
    // DCS passes each quaternion component as a float, so the quaternion differs
    // from unit length by up to 8.2e-8. Measured: the old rate misses by at most
    // 8.3e-8, that rounding. The bound is 3e-7. The mean rate misses by at least 1.7e-6 (in the free steps;
    // 1.2e-4 while the post pushes), the new rate by at least 3.5e-6.
    assert!(old < 3e-7, "old rate: {old}");
    assert!(mean > 1.5e-6, "mean rate: {mean}");
    assert!(new > 3e-6, "new rate: {new}");
}
