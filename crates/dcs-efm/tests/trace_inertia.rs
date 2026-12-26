//! How DCS 2.9.34.31370 uses the fourth `moment_of_inertia` value of a type's Lua,
//! read from `fixtures/dcs/air-inertia.log`: one air start of `efm-probe-inertia`,
//! whose Lua sets `moment_of_inertia = {2000, 10000, 10000, 1000}` (test values;
//! forward, up and right axes, then the fourth value). The probe adds a roll moment
//! of 500 N m about the forward axis, right side down, in frames 334-416 and no
//! load in any other frame. It falls free from frame 1 to ground contact in frame
//! 1,645.
//!
//! What this one flight, one build and one Lua value show:
//!
//! - DCS's rotation uses the fourth value. The mass call never carries it.
//! - The Lua value 1000 gives the entry -1000 between DCS's forward and up axes
//!   in the inertia tensor DCS uses.
//!
//! That a Lua value `L` gives the entry `-L` for a negative `L`, another size or
//! another DCS build is \[unverified\]. If it does, it follows from the axes that
//! in the binding's body axes (x forward, y right, z down) the tensor entry
//! between x and z is `+L`, and the product of inertia `Ixz = sum(m x z)` is `-L`
//! (the tensor holds `-Ixz`). A model with product of inertia `Ixz` in the
//! binding's axes then writes `L = -Ixz`, and one with `Pxy = sum(m x y)` in DCS's
//! axes writes `L = Pxy`. A model with a positive `Ixz` needs a negative `L`,
//! which has not flown.
//!
//! [`the_lua_value_maps_to_the_binding_axes`] checks the axis mapping with point
//! masses. Frames count from the spawn's `ed_fm_configure`, which is frame 0 of
//! this log. Step `n` goes from the state DCS reports in frame `n - 1` to the one
//! in frame `n`.

use std::ops::RangeInclusive;
use std::path::Path;

use dcs_efm::axes::{from_dcs, inertia_from_dcs, quat_from_dcs};
use dcs_efm::replay::{Call, Line, parse};
use dcs_efm::{Export, Quat, Vec3};

/// DCS's step in this fixture, s.
const DT: f64 = 0.006;

/// The frames in which DCS reads the probe's roll moment.
const MOMENT: RangeInclusive<u64> = 334..=416;

/// The steps the fixture holds both states of: from before the moment to 1 s
/// after it.
const STEPS: RangeInclusive<u64> = 327..=590;

/// The Lua's fourth `moment_of_inertia` value, kg m2. Test value, as in
/// `examples/probe/mod/probe_vehicle.lua`.
const LUA_FOURTH: f64 = 1000.0;

/// The tensor entry between the binding's x (forward) and z (down) axes that
/// the Lua's fourth value of 1000 gives, kg m2. In DCS's axes the entry between
/// forward and up is -1000.
const ENTRY_XZ: f64 = LUA_FOURTH;

type Mat = [[f64; 3]; 3];

fn calls() -> Vec<Call> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/dcs/air-inertia.log");
    let log = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    let all: Vec<Call> = parse(&log)
        .unwrap()
        .into_iter()
        .filter_map(|l| match l {
            Line::Call(c) => Some(c),
            _ => None,
        })
        .collect();
    let configure = all.iter().find(|c| c.export == Export::Configure).unwrap();
    assert_eq!(configure.frame, 0);
    let thread = configure.thread;
    all.into_iter().filter(|c| c.thread == thread).collect()
}

fn arg(c: &Call, name: &str) -> f64 {
    c.arg(name).and_then(|v| v.f64()).unwrap()
}

fn out(c: &Call, name: &str) -> f64 {
    c.out(name).and_then(|v| v.f64()).unwrap()
}

/// One `ed_fm_set_current_state` in the binding's axes. `w` is the world angular
/// rate; `q` rotates body axes to world axes.
#[derive(Clone, Copy)]
struct State {
    w: Vec3,
    q: Quat,
}

impl State {
    /// The body angular rate.
    fn wb(&self) -> Vec3 {
        self.q.conj().rotate(self.w)
    }
}

struct Trace {
    /// The state of each frame, indexed by frame.
    states: Vec<Option<State>>,
    /// The moment DCS read from the probe in each frame, body axes, indexed by
    /// frame.
    moments: Vec<Option<Vec3>>,
}

impl Trace {
    fn state(&self, n: u64) -> State {
        self.states[n as usize].unwrap_or_else(|| panic!("frame {n}: no state"))
    }

    fn moment(&self, n: u64) -> Vec3 {
        self.moments[n as usize].unwrap_or_else(|| panic!("frame {n}: no moment"))
    }
}

fn trace() -> Trace {
    let all = calls();
    let last = all.iter().map(|c| c.frame).max().unwrap() as usize;
    let mut states = vec![None; last + 1];
    let mut moments = vec![None; last + 1];
    for c in &all {
        let f = c.frame as usize;
        match c.export {
            // The spawn frame passes two states; the steps start later.
            Export::SetCurrentState if f > 0 => {
                assert!(states[f].is_none(), "frame {f}: two states");
                states[f] = Some(State {
                    w: from_dcs(arg(c, "omegax"), arg(c, "omegay"), arg(c, "omegaz")),
                    q: quat_from_dcs(
                        arg(c, "quaternion_x"),
                        arg(c, "quaternion_y"),
                        arg(c, "quaternion_z"),
                        arg(c, "quaternion_w"),
                    ),
                });
            }
            Export::AddLocalMoment => {
                assert!(moments[f].is_none(), "frame {f}: two moments");
                moments[f] = Some(from_dcs(out(c, "x"), out(c, "y"), out(c, "z")));
            }
            Export::SetCurrentMassState => {
                // The mass call carries only the diagonal, the same in every frame.
                assert_eq!(arg(c, "mass"), 1000.0);
                let i = inertia_from_dcs(
                    arg(c, "moment_of_inertia_x"),
                    arg(c, "moment_of_inertia_y"),
                    arg(c, "moment_of_inertia_z"),
                );
                assert_eq!(i, diagonal(), "frame {f}");
            }
            _ => {}
        }
    }
    Trace { states, moments }
}

/// The Lua's diagonal inertias in the binding's axes: forward 2000, right 10000,
/// down 10000, kg m2.
fn diagonal() -> Vec3 {
    inertia_from_dcs(2000.0, 10000.0, 10000.0)
}

/// The body inertia tensor in the binding's axes with `entry` between x and z.
fn tensor(entry: f64) -> Mat {
    let d = diagonal();
    [[d.x, 0.0, entry], [0.0, d.y, 0.0], [entry, 0.0, d.z]]
}

fn mul(m: &Mat, v: Vec3) -> Vec3 {
    let r = |k: usize| m[k][0] * v.x + m[k][1] * v.y + m[k][2] * v.z;
    Vec3::new(r(0), r(1), r(2))
}

fn solve(m: &Mat, b: Vec3) -> Vec3 {
    let det = |a: &Mat| {
        a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1])
            - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0])
            + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0])
    };
    let d = det(m);
    let col = |k: usize| {
        let mut a = *m;
        for (i, x) in [b.x, b.y, b.z].into_iter().enumerate() {
            a[i][k] = x;
        }
        det(&a) / d
    };
    Vec3::new(col(0), col(1), col(2))
}

fn max_abs(v: Vec3) -> f64 {
    v.x.abs().max(v.y.abs()).max(v.z.abs())
}

/// The miss on the new world rate of step `n`, rad/s2, with the tensor entry
/// `entry` and the moment DCS read in frame `n + lag`. DCS's step:
/// `w1 = w0 + R0 I^-1 (M - wb0 x I wb0) dt` (`trace_integrator.rs`).
fn miss(t: &Trace, n: u64, entry: f64, lag: i64) -> f64 {
    let (a, b) = (t.state(n - 1), t.state(n));
    let m = t.moment(n.checked_add_signed(lag).unwrap());
    let i = tensor(entry);
    let wb0 = a.wb();
    let alpha = solve(&i, m - wb0.cross(mul(&i, wb0)));
    max_abs(a.w + a.q.rotate(alpha) * DT - b.w) / DT
}

#[test]
fn the_roll_moment_yaws_the_nose_left() {
    let t = trace();
    // DCS reads 500 N m about the forward axis in frames 334-416 and nothing in
    // any other frame of the fixture.
    let mut n = 0;
    for (f, m) in t.moments.iter().enumerate() {
        let Some(m) = m else { continue };
        if MOMENT.contains(&(f as u64)) {
            assert_eq!(*m, Vec3::new(500.0, 0.0, 0.0), "frame {f}");
            n += 1;
        } else {
            assert_eq!(max_abs(*m), 0.0, "frame {f}");
        }
    }
    assert_eq!(n, MOMENT.count());

    // At rest before the moment, then roll right (p > 0) and yaw left (r < 0) at
    // its end (frame 417) and 1 s later (frame 583). DCS reports body rates
    // (0.131053, +0.013106, 0.000055) and (0.131050, +0.013129, 0.000379) in its
    // axes (x forward, y up, z right): a positive rate about up turns the nose
    // left. The yaw rate is 0.1 of the roll rate, the ratio `L / Iyy_DCS`
    // = 1000 / 10000 gives.
    assert_eq!(max_abs(t.state(333).w), 0.0);
    for f in [417, 583] {
        let w = t.state(f).wb();
        assert!((w.x - 0.13105).abs() < 1e-5, "frame {f}: {w:?}");
        assert!(w.z < -0.013, "frame {f}: {w:?}");
        assert!((w.z / w.x + 0.1).abs() < 2e-4, "frame {f}: {w:?}");
    }
}

#[test]
fn the_rates_fit_a_tensor_entry_of_minus_the_lua_value_in_dcs_axes() {
    let t = trace();
    // A least-squares fit of the x-z entry to DCS's step, one per step of the
    // moment and one over every step, in the binding's axes. With `I = D + e S`,
    // `S` the unit x-z entry and `a` the body acceleration, each step gives
    // `e (S a + wb0 x S wb0) = M - D a - wb0 x D wb0`.
    let d = tensor(0.0);
    let s: Mat = [[0.0, 0.0, 1.0], [0.0; 3], [1.0, 0.0, 0.0]];
    let terms = |n: u64| {
        let (a, b) = (t.state(n - 1), t.state(n));
        let wb0 = a.wb();
        let acc = a.q.conj().rotate((b.w - a.w) * (1.0 / DT));
        let r = t.moment(n) - mul(&d, acc) - wb0.cross(mul(&d, wb0));
        let k = mul(&s, acc) + wb0.cross(mul(&s, wb0));
        (k.dot(r), k.dot(k))
    };
    let fit = |steps: &mut dyn Iterator<Item = u64>| {
        let (num, den) = steps
            .map(terms)
            .fold((0.0, 0.0), |(p, q), (x, y)| (p + x, q + y));
        num / den
    };
    // Measured: each moment step fits within 3.1e-4 kg m2 of +1000; the fit over
    // every step within 1.4e-4. The residual on the rate is up to 2.5e-8 rad/s2
    // (below), which moves one step's fit by up to 2.5e-8 * 10000 / 0.263, about
    // 1e-3. The bound is 2e-3.
    let mut worst = 0f64;
    for n in MOMENT {
        let e = fit(&mut std::iter::once(n));
        worst = worst.max((e - ENTRY_XZ).abs());
    }
    let all = fit(&mut STEPS.clone());
    assert!(worst < 2e-3, "per step: {worst}");
    assert!((all - ENTRY_XZ).abs() < 2e-3, "all steps: {all}");
    println!("entry x-z: all steps {all}, worst step off by {worst}");
}

#[test]
fn the_step_fits_with_the_entry_and_the_moment_dcs_read_in_the_same_frame() {
    let t = trace();
    // The moment DCS reads in frame `n`, after the DLL's `ed_fm_simulate` of
    // frame `n - 1`, acts on step `n`: the state DCS reports in frame `n` already
    // holds it. With the entry +1000 the world-rate step of `trace_integrator.rs`
    // fits every step from before the moment to 1 s after it within 2.5e-8
    // rad/s2 (measured), about a float's rounding of the largest angular
    // acceleration, 0.263 rad/s2. The bound is 1e-7.
    let fit = STEPS.map(|n| miss(&t, n, ENTRY_XZ, 0)).fold(0f64, f64::max);
    assert!(fit < 1e-7, "entry {ENTRY_XZ}: {fit}");

    // In every moment step, no entry misses by at least 0.0262 rad/s2, and the
    // opposite sign by at least 0.0525 (measured).
    let best = |entry: f64| {
        MOMENT
            .map(|n| miss(&t, n, entry, 0))
            .fold(f64::MAX, f64::min)
    };
    assert!(best(0.0) > 0.02, "entry 0: {}", best(0.0));
    assert!(
        best(-ENTRY_XZ) > 0.05,
        "entry {}: {}",
        -ENTRY_XZ,
        best(-ENTRY_XZ)
    );

    // The moment of the frame before or after misses by the whole roll
    // acceleration, 0.263 rad/s2, at the window's edges.
    for lag in [-1, 1] {
        let worst = STEPS
            .filter(|n| (STEPS.start() + 1..*STEPS.end()).contains(n))
            .map(|n| miss(&t, n, ENTRY_XZ, lag))
            .fold(0f64, f64::max);
        assert!(worst > 0.25, "lag {lag}: {worst}");
    }
}

/// The full inertia tensor of point masses `(m, r)`: `sum m (|r|2 E - r rT)`.
fn point_tensor(points: &[(f64, [f64; 3])]) -> Mat {
    let mut t = [[0.0; 3]; 3];
    for (m, r) in points {
        let rr = r[0] * r[0] + r[1] * r[1] + r[2] * r[2];
        for i in 0..3 {
            for j in 0..3 {
                let e = if i == j { rr } else { 0.0 };
                t[i][j] += m * (e - r[i] * r[j]);
            }
        }
    }
    t
}

#[test]
fn the_lua_value_maps_to_the_binding_axes() {
    // Two point masses of 500 kg (test values), 1 m forward and 1 m up, and 1 m
    // aft and 1 m down, in DCS's axes (x forward, y up, z right). Their product
    // sum(m x y) in DCS's axes is +1000, the Lua's fourth value here.
    let dcs = [(500.0, [1.0, 1.0, 0.0]), (500.0, [-1.0, -1.0, 0.0])];
    let p_dcs: f64 = dcs.iter().map(|(m, r)| m * r[0] * r[1]).sum();
    assert_eq!(p_dcs, LUA_FOURTH);
    let t_dcs = point_tensor(&dcs);
    // The tensor entry between forward and up is minus that product: -1000, the
    // entry DCS uses for this Lua value.
    assert_eq!(t_dcs[0][1], -LUA_FOURTH);

    // The same masses in the binding's axes (x forward, y right, z down): 1 m
    // forward and 1 m up is z = -1.
    let aero: Vec<(f64, [f64; 3])> = dcs
        .iter()
        .map(|(m, r)| {
            let v = from_dcs(r[0], r[1], r[2]);
            (*m, [v.x, v.y, v.z])
        })
        .collect();
    assert_eq!(aero[0].1, [1.0, 0.0, -1.0]);
    let ixz: f64 = aero.iter().map(|(m, r)| m * r[0] * r[2]).sum();
    let t_aero = point_tensor(&aero);
    // Product of inertia Ixz = sum(m x z) = -1000 = -L; tensor entry +1000 = +L.
    assert_eq!(ixz, -LUA_FOURTH);
    assert_eq!(t_aero[0][2], ENTRY_XZ);
    assert_eq!(t_aero[0][2], -ixz);

    // The two tensors are one: turning a rate to DCS's axes, applying the DCS
    // tensor and turning back gives the binding's tensor times the rate.
    let w = [0.3, -0.7, 1.1];
    let w_aero = from_dcs(w[0], w[1], w[2]);
    let lw = mul(&t_dcs, Vec3::new(w[0], w[1], w[2]));
    assert_eq!(from_dcs(lw.x, lw.y, lw.z), mul(&t_aero, w_aero));

    // With the diagonal of `efm-probe-inertia` and this entry, a roll moment of
    // 500 N m gives the body accelerations DCS reports in frame 334: roll
    // 500 * 10000 / (2000 * 10000 - 1000^2) = 0.263158 rad/s2, and 0.026316 rad/s2
    // about DCS's up axis, the binding's r = -0.026316.
    let alpha = solve(&tensor(ENTRY_XZ), Vec3::new(500.0, 0.0, 0.0));
    assert!((alpha.x - 5.0e6 / 19.0e6).abs() < 1e-12, "{alpha:?}");
    assert!((alpha.z + 5.0e5 / 19.0e6).abs() < 1e-12, "{alpha:?}");
    let t = trace();
    let traced = t.state(334).wb() * (1.0 / DT);
    assert!(max_abs(traced - alpha) < 1e-6, "{traced:?} vs {alpha:?}");
}
