//! How DCS 2.9.34.31370 uses the fourth `moment_of_inertia` value of a type's Lua,
//! read from two air starts, each in its own DCS session of that build:
//!
//! - `fixtures/dcs/air-inertia.log`: `efm-probe-inertia`, whose Lua sets
//!   `moment_of_inertia = {2000, 10000, 10000, 1000}`.
//! - `fixtures/dcs/air-inertia-neg.log`: `efm-probe-inertia-neg`, whose Lua sets
//!   `moment_of_inertia = {2000, 10000, 10000, -500}`.
//!
//! All are test values: forward, up and right axes, then the fourth value. In
//! each flight the probe adds a roll moment of 500 N m about the forward axis,
//! right side down, in frames 334-416 and no load in any other frame. It falls
//! free from frame 1 to ground contact in frame 1,645.
//!
//! What these two flights, one build and two Lua values show:
//!
//! - DCS's rotation uses the fourth value. The mass call never carries it.
//! - The Lua value 1000 gives the entry -1000 between DCS's forward and up axes
//!   in the inertia tensor DCS uses, and the Lua value -500 gives the entry +500.
//!
//! That a Lua value `L` gives the entry `-L` for other sizes or another DCS build
//! is \[unverified\]. For the two values that flew, it follows from the axes that
//! in the binding's body axes (x forward, y right, z down) the tensor entry
//! between x and z is `+L`, and the product of inertia `Ixz = sum(m x z)` is `-L`
//! (the tensor holds `-Ixz`). A model with product of inertia `Ixz` in the
//! binding's axes writes `L = -Ixz`, and one with `Pxy = sum(m x y)` in DCS's
//! axes writes `L = Pxy`. A model with a positive `Ixz` needs a negative `L`, as
//! `efm-probe-inertia-neg` flew.
//!
//! [`the_lua_value_maps_to_the_binding_axes`] checks the axis mapping with point
//! masses. Frames count from the spawn's `ed_fm_configure`, which is frame 0 of
//! each log. Step `n` goes from the state DCS reports in frame `n - 1` to the one
//! in frame `n`.

use std::ops::RangeInclusive;
use std::path::Path;

use dcs_efm::axes::{from_dcs, inertia_from_dcs, quat_from_dcs};
use dcs_efm::replay::{Call, Line, parse};
use dcs_efm::{Export, Quat, Vec3};

/// DCS's step in both fixtures, s.
const DT: f64 = 0.006;

/// The frames in which DCS reads the probe's roll moment, in both flights.
const MOMENT: RangeInclusive<u64> = 334..=416;

/// The steps each fixture holds both states of: from before the moment to 1 s
/// after it.
const STEPS: RangeInclusive<u64> = 327..=590;

/// One air start of a probe type under the roll moment, and what was measured
/// from it.
struct Flight {
    /// The fixture's file name in `fixtures/dcs/`.
    file: &'static str,
    /// The Lua's fourth `moment_of_inertia` value, kg m2. Test value, as in
    /// `examples/probe/mod/probe_vehicle.lua`.
    lua_fourth: f64,
    /// The roll rate at the moment's end (frame 417) and 1 s later (frame 583),
    /// rad/s, within 1e-5 (measured).
    roll: f64,
    /// The least yaw rate, in size, at those frames, rad/s (measured, rounded
    /// down).
    yaw_min: f64,
    /// The least miss, rad/s2, in any moment step, with the entry 0 and with the
    /// entry of the opposite sign (measured, rounded down).
    zero_miss: f64,
    flipped_miss: f64,
}

impl Flight {
    /// The tensor entry between the binding's x (forward) and z (down) axes that
    /// the Lua's fourth value gives, kg m2: `+L`. In DCS's axes the entry between
    /// forward and up is `-L`.
    fn entry_xz(&self) -> f64 {
        self.lua_fourth
    }
}

/// `efm-probe-inertia`: Lua value 1000. DCS reports body rates (x forward, y up,
/// z right) (0.131053, +0.013106, 0.000055) rad/s in frame 417 and (0.131050,
/// +0.013129, 0.000379) in frame 583. In every moment step the entry 0 misses by
/// at least 0.0262 rad/s2 and the entry of the opposite sign (+1000 between DCS's
/// forward and up axes) by at least 0.0525 (measured).
const POSITIVE: Flight = Flight {
    file: "air-inertia.log",
    lua_fourth: 1000.0,
    roll: 0.13105,
    yaw_min: 0.013,
    zero_miss: 0.02,
    flipped_miss: 0.05,
};

/// `efm-probe-inertia-neg`: Lua value -500. DCS reports body rates (x forward,
/// y up, z right) (0.126076, -0.006304, -0.000027) rad/s in frame 417 and
/// (0.126075, -0.006315, -0.000182) in frame 583. In every moment step the entry
/// 0 misses by at least 0.0126 rad/s2 and the entry of the opposite sign (-500
/// between DCS's forward and up axes) by at least 0.0252 (measured).
const NEGATIVE: Flight = Flight {
    file: "air-inertia-neg.log",
    lua_fourth: -500.0,
    roll: 0.126075,
    yaw_min: 0.0063,
    zero_miss: 0.012,
    flipped_miss: 0.025,
};

const FLIGHTS: [&Flight; 2] = [&POSITIVE, &NEGATIVE];

type Mat = [[f64; 3]; 3];

fn calls(file: &str) -> Vec<Call> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/dcs")
        .join(file);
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
    assert_eq!(configure.frame, 0, "{file}");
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

fn trace(flight: &Flight) -> Trace {
    let file = flight.file;
    let all = calls(file);
    let last = all.iter().map(|c| c.frame).max().unwrap() as usize;
    let mut states = vec![None; last + 1];
    let mut moments = vec![None; last + 1];
    for c in &all {
        let f = c.frame as usize;
        match c.export {
            // The spawn frame passes two states; the steps start later.
            Export::SetCurrentState if f > 0 => {
                assert!(states[f].is_none(), "{file}: frame {f}: two states");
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
                assert!(moments[f].is_none(), "{file}: frame {f}: two moments");
                moments[f] = Some(from_dcs(out(c, "x"), out(c, "y"), out(c, "z")));
            }
            Export::SetCurrentMassState => {
                // The mass call carries only the diagonal, the same in every frame.
                assert_eq!(arg(c, "mass"), 1000.0, "{file}");
                let i = inertia_from_dcs(
                    arg(c, "moment_of_inertia_x"),
                    arg(c, "moment_of_inertia_y"),
                    arg(c, "moment_of_inertia_z"),
                );
                assert_eq!(i, diagonal(), "{file}: frame {f}");
            }
            _ => {}
        }
    }
    Trace { states, moments }
}

/// The Lua's diagonal inertias in the binding's axes: forward 2000, right 10000,
/// down 10000, kg m2. Both types share them.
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
fn the_roll_moment_yaws_the_nose_against_the_sign_of_the_lua_value() {
    for flight in FLIGHTS {
        let file = flight.file;
        let t = trace(flight);
        // DCS reads 500 N m about the forward axis in frames 334-416 and nothing
        // in any other frame of the fixture.
        let mut n = 0;
        for (f, m) in t.moments.iter().enumerate() {
            let Some(m) = m else { continue };
            if MOMENT.contains(&(f as u64)) {
                assert_eq!(*m, Vec3::new(500.0, 0.0, 0.0), "{file}: frame {f}");
                n += 1;
            } else {
                assert_eq!(max_abs(*m), 0.0, "{file}: frame {f}");
            }
        }
        assert_eq!(n, MOMENT.count(), "{file}");

        // At rest before the moment, then roll right (p > 0) at its end (frame
        // 417) and 1 s later (frame 583). In the binding's axes a positive yaw
        // rate r turns the nose right; in DCS's axes (x forward, y up, z right) a
        // positive rate about up turns it left. The Lua value 1000 yaws the nose
        // left (r < 0) and -500 right (r > 0). The yaw rate is `-L / Iyy_DCS` of
        // the roll rate: -0.1 for 1000 and +0.05 for -500.
        assert_eq!(max_abs(t.state(333).w), 0.0, "{file}");
        for f in [417, 583] {
            let w = t.state(f).wb();
            assert!((w.x - flight.roll).abs() < 1e-5, "{file}: frame {f}: {w:?}");
            assert!(
                -w.z * flight.lua_fourth.signum() > flight.yaw_min,
                "{file}: frame {f}: {w:?}"
            );
            assert!(
                (w.z / w.x + flight.lua_fourth / 10000.0).abs() < 2e-4,
                "{file}: frame {f}: {w:?}"
            );
        }
    }
}

#[test]
fn the_rates_fit_a_tensor_entry_of_minus_the_lua_value_in_dcs_axes() {
    for flight in FLIGHTS {
        let file = flight.file;
        let t = trace(flight);
        // A least-squares fit of the x-z entry to DCS's step, one per step of the
        // moment and one over every step, in the binding's axes. With
        // `I = D + e S`, `S` the unit x-z entry and `a` the body acceleration,
        // each step gives `e (S a + wb0 x S wb0) = M - D a - wb0 x D wb0`.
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
        // Measured: with 1000, each moment step fits within 3.1e-4 kg m2 of
        // +1000 and the fit over every step within 1.4e-4; with -500, each
        // moment step fits within 2.1e-4 of -500 and the fit over every step
        // within 9e-5. The residual on the rate is up to 2.8e-8 rad/s2 (below),
        // which moves one step's fit by up to 2.8e-8 * 10000 / 0.253, about 1.1e-3.
        // The bound is 2e-3, far below the gap of 500 to the entry 0.
        let mut worst = 0f64;
        for n in MOMENT {
            let e = fit(&mut std::iter::once(n));
            worst = worst.max((e - flight.entry_xz()).abs());
        }
        let all = fit(&mut STEPS.clone());
        assert!(worst < 2e-3, "{file}: per step: {worst}");
        assert!(
            (all - flight.entry_xz()).abs() < 2e-3,
            "{file}: all steps: {all}"
        );
        println!("{file}: entry x-z: all steps {all}, worst step off by {worst}");
    }
}

#[test]
fn the_step_fits_with_the_entry_and_the_moment_dcs_read_in_the_same_frame() {
    for flight in FLIGHTS {
        let file = flight.file;
        let entry = flight.entry_xz();
        let t = trace(flight);
        // The moment DCS reads in frame `n`, after the DLL's `ed_fm_simulate` of
        // frame `n - 1`, acts on step `n`: the state DCS reports in frame `n`
        // already holds it. With the entry `+L` the world-rate step of
        // `trace_integrator.rs` fits every step from before the moment to 1 s
        // after it within 2.5e-8 rad/s2 for 1000 and 2.8e-8 for -500 (measured),
        // about a float's rounding of the largest angular acceleration, 0.263
        // and 0.253 rad/s2. The bound is 1e-7.
        let fit = STEPS.map(|n| miss(&t, n, entry, 0)).fold(0f64, f64::max);
        assert!(fit < 1e-7, "{file}: entry {entry}: {fit}");

        // In every moment step, the entry 0 and the opposite sign miss by far
        // more ([`Flight`]).
        let best = |entry: f64| {
            MOMENT
                .map(|n| miss(&t, n, entry, 0))
                .fold(f64::MAX, f64::min)
        };
        assert!(
            best(0.0) > flight.zero_miss,
            "{file}: entry 0: {}",
            best(0.0)
        );
        assert!(
            best(-entry) > flight.flipped_miss,
            "{file}: entry {}: {}",
            -entry,
            best(-entry)
        );

        // The moment of the frame before or after misses by the whole roll
        // acceleration, 0.263 or 0.253 rad/s2, at the window's edges.
        for lag in [-1, 1] {
            let worst = STEPS
                .filter(|n| (STEPS.start() + 1..*STEPS.end()).contains(n))
                .map(|n| miss(&t, n, entry, lag))
                .fold(0f64, f64::max);
            assert!(worst > 0.25, "{file}: lag {lag}: {worst}");
        }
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
    for flight in FLIGHTS {
        let file = flight.file;
        let lua = flight.lua_fourth;
        // Two point masses of `L / 2` kg in size (test values), 1 m forward and
        // 1 m up, and 1 m aft and 1 m down, in DCS's axes (x forward, y up,
        // z right); for a negative `L`, 1 m forward and 1 m down, and 1 m aft and
        // 1 m up. Their product sum(m x y) in DCS's axes is `L`, the Lua's fourth
        // value here.
        let m = lua.abs() / 2.0;
        let up = lua.signum();
        let dcs = [(m, [1.0, up, 0.0]), (m, [-1.0, -up, 0.0])];
        let p_dcs: f64 = dcs.iter().map(|(m, r)| m * r[0] * r[1]).sum();
        assert_eq!(p_dcs, lua, "{file}");
        let t_dcs = point_tensor(&dcs);
        // The tensor entry between forward and up is minus that product: `-L`,
        // the entry DCS uses for this Lua value.
        assert_eq!(t_dcs[0][1], -lua, "{file}");

        // The same masses in the binding's axes (x forward, y right, z down):
        // 1 m up is z = -1.
        let aero: Vec<(f64, [f64; 3])> = dcs
            .iter()
            .map(|(m, r)| {
                let v = from_dcs(r[0], r[1], r[2]);
                (*m, [v.x, v.y, v.z])
            })
            .collect();
        assert_eq!(aero[0].1, [1.0, 0.0, -up], "{file}");
        let ixz: f64 = aero.iter().map(|(m, r)| m * r[0] * r[2]).sum();
        let t_aero = point_tensor(&aero);
        // Product of inertia Ixz = sum(m x z) = -L; tensor entry +L.
        assert_eq!(ixz, -lua, "{file}");
        assert_eq!(t_aero[0][2], flight.entry_xz(), "{file}");
        assert_eq!(t_aero[0][2], -ixz, "{file}");

        // The two tensors are one: turning a rate to DCS's axes, applying the DCS
        // tensor and turning back gives the binding's tensor times the rate.
        let w = [0.3, -0.7, 1.1];
        let w_aero = from_dcs(w[0], w[1], w[2]);
        let lw = mul(&t_dcs, Vec3::new(w[0], w[1], w[2]));
        assert_eq!(from_dcs(lw.x, lw.y, lw.z), mul(&t_aero, w_aero), "{file}");

        // With the diagonal of the probe types and this entry, a roll moment of
        // 500 N m gives the body accelerations DCS reports in frame 334: roll
        // 500 * 10000 / (2000 * 10000 - L^2), and about the binding's z axis
        // -500 * L / (2000 * 10000 - L^2). For 1000 that is 0.263158 and
        // -0.026316 rad/s2; for -500, 0.253165 and +0.012658.
        let det = 2000.0 * 10000.0 - lua * lua;
        let alpha = solve(&tensor(flight.entry_xz()), Vec3::new(500.0, 0.0, 0.0));
        assert!((alpha.x - 5.0e6 / det).abs() < 1e-12, "{file}: {alpha:?}");
        assert!(
            (alpha.z + 500.0 * lua / det).abs() < 1e-12,
            "{file}: {alpha:?}"
        );
        let t = trace(flight);
        let traced = t.state(334).wb() * (1.0 / DT);
        assert!(
            max_abs(traced - alpha) < 1e-6,
            "{file}: {traced:?} vs {alpha:?}"
        );
    }
}
