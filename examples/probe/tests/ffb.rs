//! The probe's force-feedback mode: each script's values at the middle of each
//! hold; its limits and rates at every step, at the probe's step and at irregular
//! steps; the limiter against bad inputs; the spring coming on slowly with the
//! center at 0; the center reaching 0 before the spring goes; the largest change
//! of each id between two reads; and neutral answers at other fuels, other start
//! kinds, after release and at a new start.

use std::ffi::CString;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use dcs_efm::fake::{DcsSnapshot, FakeDcs, SPAWN_DT};
use dcs_efm::{FmParam, Host, StartKind};
use efm_probe::Probe;
use efm_probe::ffb::{
    Answers, Axis, CENTER, CENTER_FIRST_HOLD_S, CENTER_FUEL_KG, CENTER_RATE, END_HOLD_S, Ffb,
    MAX_CENTER, MAX_SHAKE, MAX_SHAKE_HZ, MAX_STEP_S, MAX_STIFFNESS, QUIET_S, SCRIPTS, SHAKE,
    SHAKE_FUEL_KG, SHAKE_RATE, SPRING_ON_RATE, SPRING_ON_STIFFNESS, STIFFNESS, STIFFNESS_FUEL_KG,
    STIFFNESS_RATE, Script, limit,
};
use efm_probe::lift::{ARM_TOLERANCE_KG, CONTACT_FUEL_KG, LIFT_FUEL_KG, STEP_FUEL_KG};

/// Removes a folder when dropped, so a failed assert leaves nothing behind.
struct TempDir(std::path::PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

static HOST: Host<Probe> = Host::new();
/// The tests that use [`HOST`] run one at a time.
static LOCK: Mutex<()> = Mutex::new(());

/// Every id from 2123 to 2137: the stick, 2131-2133 and the pedals.
const IDS: std::ops::RangeInclusive<u32> = 2123..=2137;
/// Slack for rounding.
const EPS: f64 = 1e-9;

/// The value `a` holds for id `id`, written out per id, apart from
/// [`Answers::param`].
fn expected(a: &Answers, id: u32) -> f64 {
    let ax = |x: &Axis, k: u32| [x.center, x.stiffness, x.shake, x.shake_hz][k as usize];
    match id {
        2123..=2126 => ax(&a.pitch, id - 2123),
        2127..=2130 => ax(&a.roll, id - 2127),
        _ => 0.0,
    }
}

type Ids = [f64; 15];

fn answers(p: impl Fn(FmParam) -> f64) -> Ids {
    core::array::from_fn(|i| p(FmParam(2123 + i as u32)))
}

fn at(a: &Ids, id: u32) -> f64 {
    a[(id - 2123) as usize]
}

/// Steps `m` by each `(dt, real time since the previous call)` and returns, per
/// call, the script time and the answers to ids 2123-2137.
fn steps(m: &mut Ffb, calls: impl Iterator<Item = (f64, f64)>) -> Vec<(f64, Ids)> {
    calls
        .map(|(dt, real)| {
            m.step(dt, real);
            (m.time(), answers(|p| m.param(p)))
        })
        .collect()
}

/// `n` calls at the probe's step, as many seconds apart in real time.
fn even(n: usize) -> impl Iterator<Item = (f64, f64)> {
    std::iter::repeat_n((SPAWN_DT, SPAWN_DT), n)
}

/// Flies `script` in an [`Ffb`] at the probe's step to 1 s past its end.
fn run(script: Script) -> Vec<(f64, Ids)> {
    let mut m = Ffb::NEUTRAL;
    m.start(script.fuel_kg, StartKind::Hot);
    assert_eq!(m.script(), Some(script));
    let n = ((script.end_s() + 1.0) / SPAWN_DT) as usize;
    steps(&mut m, even(n))
}

/// A fixed list of irregular steps and real times between calls: long, zero,
/// negative, non-finite and short, repeated, as a pause or a stall might give.
fn irregular() -> impl Iterator<Item = (f64, f64)> {
    let odd = [
        SPAWN_DT,
        0.0,
        1.0,
        f64::NAN,
        0.2,
        -0.5,
        f64::INFINITY,
        1e9,
        0.001,
        MAX_STEP_S,
        f64::NEG_INFINITY,
        0.03,
    ];
    let real = [SPAWN_DT, 0.0, 0.1, f64::NAN, 0.02, -1.0, SPAWN_DT];
    odd.into_iter().cycle().zip(real.into_iter().cycle())
}

/// Asserts the limits, the rates per call and the ordering rules between two
/// consecutive answers `p` and `a`, after a call of model-time length at most
/// `h`.
fn assert_step(name: &str, t: f64, p: &Ids, a: &Ids, h: f64) {
    for base in [2123, 2127] {
        let (c, k, sh, hz) = (
            at(a, base),
            at(a, base + 1),
            at(a, base + 2),
            at(a, base + 3),
        );
        let (pc, pk, psh, phz) = (
            at(p, base),
            at(p, base + 1),
            at(p, base + 2),
            at(p, base + 3),
        );
        assert!(
            (-MAX_CENTER..=MAX_CENTER).contains(&c),
            "{name} {t} center {c}"
        );
        assert!(
            (0.0..=MAX_STIFFNESS).contains(&k),
            "{name} {t} stiffness {k}"
        );
        assert!((0.0..=MAX_SHAKE).contains(&sh), "{name} {t} shake {sh}");
        assert!((0.0..=MAX_SHAKE_HZ).contains(&hz), "{name} {t} hz {hz}");
        assert!(
            (c - pc).abs() <= CENTER_RATE * h + EPS,
            "{name} {t} id {base} {pc} -> {c}"
        );
        let k_rate = if k > pk && pk < SPRING_ON_STIFFNESS {
            SPRING_ON_RATE
        } else {
            STIFFNESS_RATE
        };
        assert!(
            (k - pk).abs() <= k_rate * h + EPS,
            "{name} {t} id {} {pk} -> {k}",
            base + 1
        );
        assert!(
            (sh - psh).abs() <= SHAKE_RATE * h + EPS,
            "{name} {t} id {}",
            base + 2
        );
        // The center moves off 0, or away from 0, only with the spring on.
        if c.abs() > pc.abs() {
            assert!(
                pk >= SPRING_ON_STIFFNESS - EPS,
                "{name} {t} center moved at stiffness {pk}"
            );
        }
        // The spring does not weaken while the center is off 0.
        if k < pk {
            assert_eq!(pc, 0.0, "{name} {t} stiffness fell at center {pc}");
        }
        if hz != phz {
            assert!(
                psh == 0.0 || sh == 0.0,
                "{name} {t} frequency moved while shaking"
            );
        }
    }
    for id in 2131..=2137 {
        assert_eq!(at(a, id), 0.0, "{name} {t} id {id}");
    }
}

fn pitch(center: f64, stiffness: f64, shake: f64, hz: f64) -> Answers {
    Answers {
        pitch: Axis {
            center,
            stiffness,
            shake,
            shake_hz: hz,
        },
        roll: Axis::ZERO,
    }
}

fn swap(a: Answers) -> Answers {
    Answers {
        pitch: a.roll,
        roll: a.pitch,
    }
}

fn both_k(mut a: Answers, k: f64) -> Answers {
    a.pitch.stiffness = k;
    a.roll.stiffness = k;
    a
}

/// What each script holds, step by step, written out from the values the scripts
/// are meant to play.
fn meant(script: Script) -> Vec<Answers> {
    let mut v = Vec::new();
    match script.name {
        "center" => {
            let centers = [
                0.0, 0.1, 0.0, -0.1, 0.0, 0.25, 0.0, -0.25, 0.0, 0.5, 0.0, -0.5, 0.0,
            ];
            for c in centers {
                v.push(both_k(pitch(c, 0.0, 0.0, 0.0), 0.25));
            }
            for c in &centers[1..] {
                v.push(swap(both_k(pitch(*c, 0.0, 0.0, 0.0), 0.25)));
            }
        }
        "stiffness" => {
            let ks = [0.1, 0.25, 0.5, 0.75, 1.0];
            for k in ks {
                v.push(pitch(0.0, k, 0.0, 0.0));
                v.push(pitch(0.0, k, 0.0, 0.0));
            }
            v.push(Answers::ZERO);
            for k in ks {
                v.push(swap(pitch(0.0, k, 0.0, 0.0)));
                v.push(swap(pitch(0.0, k, 0.0, 0.0)));
            }
        }
        "shake" => {
            let gap = both_k(Answers::ZERO, 0.25);
            let shakes = [
                (0.1, 10.0),
                (0.25, 10.0),
                (0.5, 10.0),
                (0.25, 4.0),
                (0.25, 8.0),
                (0.25, 16.0),
                (0.25, 24.0),
                (0.25, 32.0),
            ];
            for (a, hz) in shakes {
                v.push(gap);
                v.push(both_k(pitch(0.0, 0.0, a, hz), 0.25));
            }
            for hz in [10.0, 20.0] {
                v.push(gap);
                v.push(swap(both_k(pitch(0.0, 0.0, 0.25, hz), 0.25)));
            }
            v.push(gap);
        }
        n => panic!("no script {n}"),
    }
    v.push(Answers::ZERO);
    v
}

#[test]
fn the_tables_hold_the_values_meant_and_end_at_0() {
    for s in SCRIPTS {
        let got: Vec<_> = s
            .steps
            .iter()
            .map(|st| Answers {
                pitch: st.pitch,
                roll: st.roll,
            })
            .collect();
        assert_eq!(got, meant(s), "{}", s.name);
        assert_eq!(s.steps.last().map(|st| st.hold_s), Some(END_HOLD_S));
    }
    // Hold lengths: 10 s for the first center, 5 s per center and shake, 8 s per
    // stiffness then 4 s more at the same value, 2 s between the stiffness axes,
    // 4 s per shake gap.
    assert_eq!(QUIET_S, 30.0);
    assert_eq!(CENTER.steps[0].hold_s, CENTER_FIRST_HOLD_S);
    assert_eq!(CENTER_FIRST_HOLD_S, 10.0);
    assert!(CENTER.steps[1..25].iter().all(|st| st.hold_s == 5.0));
    for (i, st) in STIFFNESS.steps[..21].iter().enumerate() {
        let want = match i {
            10 => 2.0,
            i if i % 2 == (i < 10) as usize => 4.0,
            _ => 8.0,
        };
        assert_eq!(st.hold_s, want, "stiffness step {i}");
    }
    for st in &SHAKE.steps[..21] {
        let gap = st.pitch.shake == 0.0 && st.roll.shake == 0.0;
        assert_eq!(st.hold_s, if gap { 4.0 } else { 5.0 });
    }
}

#[test]
fn each_id_holds_its_value_at_the_middle_of_every_hold() {
    for s in SCRIPTS {
        let run = run(s);
        for (start, end, st) in s.holds() {
            let mid = 0.5 * (start + end);
            let Some((t, got)) = run.iter().find(|(t, _)| *t >= mid) else {
                panic!("{} ends before {mid}", s.name);
            };
            let want = Answers {
                pitch: st.pitch,
                roll: st.roll,
            };
            for (id, v) in IDS.zip(got) {
                assert!(
                    (v - expected(&want, id)).abs() < EPS,
                    "{} at {t}: id {id} {v}, not {}",
                    s.name,
                    expected(&want, id)
                );
            }
        }
    }
}

#[test]
fn every_step_keeps_the_limits_and_rates_and_follows_the_script() {
    for s in SCRIPTS {
        let mut prev = [0.0; 15];
        for (t, a) in &run(s) {
            assert_step(s.name, *t, &prev, a, SPAWN_DT);
            // The limiter never has to cut the script: the answers are the script's.
            let want = s.at(*t);
            for id in IDS {
                assert!(
                    (at(a, id) - expected(&want, id)).abs() < EPS,
                    "{} {t} id {id}",
                    s.name
                );
            }
            prev = *a;
        }
    }
}

#[test]
fn irregular_steps_keep_the_limits_per_call_and_end_at_0() {
    for s in SCRIPTS {
        let mut m = Ffb::NEUTRAL;
        m.start(s.fuel_kg, StartKind::Hot);
        // Enough calls to pass the end with every irregular step counted short.
        let n = 4 * ((s.end_s() + 5.0) / 0.001) as usize;
        let run = steps(&mut m, irregular().take(n));
        let mut prev = [0.0; 15];
        for (t, a) in &run {
            assert_step(s.name, *t, &prev, a, MAX_STEP_S);
            prev = *a;
        }
        let (t, last) = run.last().map_or((0.0, [1.0; 15]), |x| *x);
        assert!(t > s.end_s() + 1.0, "{} at {t}", s.name);
        assert_eq!(last, [0.0; 15], "{}", s.name);
    }
}

#[test]
fn the_largest_change_of_each_id_between_two_steps() {
    // Printed for the owner's review.
    for s in SCRIPTS {
        let mut prev = [0.0; 15];
        let mut max = [0.0f64; 15];
        for (_, a) in run(s) {
            for i in 0..15 {
                max[i] = max[i].max((a[i] - prev[i]).abs());
            }
            prev = a;
        }
        println!("{}: {:?}", s.name, max);
        for base in [2123, 2127] {
            assert!(at(&max, base) <= CENTER_RATE * SPAWN_DT + EPS);
            assert!(at(&max, base + 1) <= STIFFNESS_RATE * SPAWN_DT + EPS);
            assert!(at(&max, base + 2) <= SHAKE_RATE * SPAWN_DT + EPS);
        }
    }
}

#[test]
fn the_spring_comes_on_slowly_with_the_center_at_0() {
    for s in SCRIPTS {
        let run = run(s);
        // Until each axis's stiffness first reaches the spring-on value, it rises
        // no faster than the spring-on rate and the center stays 0.
        for base in [2123, 2127] {
            let mut prev = 0.0;
            for (t, a) in &run {
                let k = at(a, base + 1);
                if prev >= SPRING_ON_STIFFNESS - EPS {
                    break;
                }
                assert!(
                    k - prev <= SPRING_ON_RATE * SPAWN_DT + EPS,
                    "{} {t}",
                    s.name
                );
                assert_eq!(at(a, base), 0.0, "{} {t}", s.name);
                prev = k;
            }
        }
    }
    // The center script holds the spring at center 0 for 10 s before the first
    // center move.
    let run = run(CENTER);
    let on = run
        .iter()
        .find(|(_, a)| at(a, 2124) >= SPRING_ON_STIFFNESS && at(a, 2128) >= SPRING_ON_STIFFNESS)
        .map_or(f64::NAN, |x| x.0);
    let moved = run
        .iter()
        .find(|(_, a)| at(a, 2123) != 0.0 || at(a, 2127) != 0.0)
        .map_or(f64::NAN, |x| x.0);
    // Less one step: the probe's steps meet the ramp's end only to rounding.
    assert!(
        moved - on >= CENTER_FIRST_HOLD_S - SPAWN_DT,
        "on {on}, moved {moved}"
    );
    // The spring takes 5 s to come on: 0.25 at 0.05 per second.
    assert!((on - QUIET_S - 5.0).abs() < 2.0 * SPAWN_DT, "on {on}");
}

#[test]
fn the_spring_on_one_axis_comes_on_slowly_after_the_other() {
    // In the stiffness script the roll spring comes on from 0 after the pitch
    // spring has gone: still at most the spring-on rate below 0.25.
    let run = run(STIFFNESS);
    let mut prev = 0.0;
    let mut rising = 0;
    for (t, a) in &run {
        let k = at(a, 2128);
        if k > prev && prev < SPRING_ON_STIFFNESS {
            assert!(k - prev <= SPRING_ON_RATE * SPAWN_DT + EPS, "{t}");
            rising += 1;
        }
        prev = k;
    }
    assert!(rising > 0);
}

#[test]
fn the_center_reaches_0_before_the_spring_goes() {
    let full = Answers {
        pitch: Axis {
            center: 0.5,
            stiffness: 1.0,
            shake: 0.5,
            shake_hz: 32.0,
        },
        roll: Axis {
            center: -0.5,
            stiffness: 1.0,
            shake: 0.0,
            shake_hz: 0.0,
        },
    };
    // Not armed, and past a script's end: the target is all 0.
    for (armed, t) in [(false, QUIET_S + 1.0), (true, 200.0), (true, f64::NAN)] {
        let mut a = full;
        let mut n = 0;
        while a != Answers::ZERO {
            let b = limit(armed, t, 100.0, SPAWN_DT, &a, &full);
            for (x, y) in [(a.pitch, b.pitch), (a.roll, b.roll)] {
                if x.center != 0.0 {
                    assert_eq!(y.stiffness, x.stiffness, "{armed} {t} step {n}");
                }
                assert!((y.center - x.center).abs() <= CENTER_RATE * SPAWN_DT + EPS);
                assert!((y.stiffness - x.stiffness).abs() <= STIFFNESS_RATE * SPAWN_DT + EPS);
            }
            a = b;
            n += 1;
            assert!(n < 10_000, "{armed} {t} never reaches 0");
        }
        // 2 s for the center, then 4 s for the stiffness.
        let s = n as f64 * SPAWN_DT;
        assert!((s - 6.0).abs() < 2.0 * SPAWN_DT, "{armed} {t} took {s} s");
    }
    // Each script's last center is 0 before its spring goes.
    for s in SCRIPTS {
        for (t, a) in run(s) {
            if t > s.end_s() - END_HOLD_S - 1.0 {
                assert_eq!((at(&a, 2123), at(&a, 2127)), (0.0, 0.0), "{} {t}", s.name);
            }
        }
    }
}

#[test]
fn each_script_starts_and_ends_at_0() {
    for s in SCRIPTS {
        let run = run(s);
        let end = s.end_s();
        for (t, a) in &run {
            if *t < QUIET_S || *t >= end - END_HOLD_S {
                assert_eq!(*a, [0.0; 15], "{} at {t}", s.name);
            }
        }
        assert!(run.iter().any(|(_, a)| a.iter().any(|v| *v != 0.0)));
        assert!(run.last().map_or(0.0, |x| x.0) > end + 0.9);
    }
}

#[test]
fn the_script_lengths() {
    // Printed for the owner's review; asserted so a table change shows here.
    let want = [("center", 195.2), ("stiffness", 178.0), ("shake", 152.8)];
    for (s, (n, w)) in SCRIPTS.iter().zip(want) {
        println!("{}: {} s", s.name, s.end_s());
        assert_eq!(s.name, n);
        assert!(
            (s.end_s() - w).abs() < EPS,
            "{n} lasts {} s, not {w}",
            s.end_s()
        );
    }
}

#[test]
fn the_limiter_holds_against_bad_inputs() {
    let full = Answers {
        pitch: Axis {
            center: 0.4,
            stiffness: 0.8,
            shake: 0.3,
            shake_hz: 10.0,
        },
        roll: Axis {
            center: -0.4,
            stiffness: 0.1,
            shake: 0.0,
            shake_hz: 0.0,
        },
    };
    let t = QUIET_S + 1.0;
    let end = 100.0;
    let bad = [
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        1e9,
        -1e9,
        2.0,
        -2.0,
        f64::MAX,
        f64::MIN_POSITIVE,
        -0.0,
    ];
    let axis = |v: f64| Axis {
        center: v,
        stiffness: v,
        shake: v,
        shake_hz: v,
    };
    let to_ids = |a: &Answers| answers(|p| a.param(p));
    let dts = [SPAWN_DT, 0.0, -1.0, 1.0, 1e9, f64::NAN, f64::INFINITY];
    for prev in [Answers::ZERO, full] {
        for v in bad {
            let target = Answers {
                pitch: axis(v),
                roll: axis(v),
            };
            for dt in dts {
                for (armed, t) in [(true, t), (false, t), (true, f64::NAN), (true, end)] {
                    let o = limit(armed, t, end, dt, &prev, &target);
                    let h = if dt.is_finite() {
                        dt.clamp(0.0, MAX_STEP_S)
                    } else {
                        0.0
                    };
                    assert_step(&format!("{v} {dt}"), t, &to_ids(&prev), &to_ids(&o), h);
                }
            }
        }
    }
    // A bad previous answer is clamped before it moves.
    let wild = Answers {
        pitch: axis(f64::NAN),
        roll: axis(5.0),
    };
    let o = limit(true, t, end, SPAWN_DT, &wild, &wild);
    assert_eq!(o.pitch, Axis::ZERO);
    assert_eq!(
        o.roll,
        Axis {
            center: MAX_CENTER,
            stiffness: MAX_STIFFNESS,
            shake: MAX_SHAKE,
            shake_hz: 5.0
        }
    );
    // The pedal ids and 2131-2133 answer 0 whatever the answers.
    for id in 2131..=2137 {
        assert_eq!(full.param(FmParam(id)), 0.0);
    }
}

#[test]
fn a_non_finite_or_long_step_does_not_skip_the_script() {
    let mut a = Ffb::NEUTRAL;
    let mut b = Ffb::NEUTRAL;
    a.start(STIFFNESS_FUEL_KG, StartKind::Hot);
    b.start(STIFFNESS_FUEL_KG, StartKind::Hot);
    // Past the quiet start, into the first stiffness.
    for _ in 0..((QUIET_S / SPAWN_DT) as usize + 2000) {
        a.step(SPAWN_DT, SPAWN_DT);
        b.step(SPAWN_DT, SPAWN_DT);
    }
    // A non-finite, negative or zero step spends nothing and moves nothing.
    for dt in [f64::NAN, f64::INFINITY, -1.0, 0.0] {
        a.step(dt, 0.0);
    }
    for _ in 0..200 {
        a.step(SPAWN_DT, SPAWN_DT);
        b.step(SPAWN_DT, SPAWN_DT);
    }
    assert_eq!(a.answers(), b.answers());
    assert_eq!(a.time(), b.time());
    assert!(a.answers().pitch.stiffness > 0.0);
    // A step of 1000 s after 1000 s of real time counts as one of MAX_STEP_S.
    let before = a.answers();
    a.step(1000.0, 1000.0);
    b.step(MAX_STEP_S, MAX_STEP_S);
    assert_eq!(a.answers(), b.answers());
    assert_eq!(a.time(), b.time());
    assert!((a.answers().pitch.stiffness - before.pitch.stiffness).abs() <= 0.25 * MAX_STEP_S);
}

#[test]
fn a_second_start_call_brings_the_answers_to_0_in_order_then_starts_again() {
    let mut m = Ffb::NEUTRAL;
    m.start(CENTER_FUEL_KG, StartKind::Hot);
    // To the middle of the +0.5 pitch hold.
    let (start, end, st) = CENTER.holds().nth(9).unwrap_or((0.0, 0.0, CENTER.steps[0]));
    assert_eq!(st.pitch.center, 0.5);
    let n = (0.5 * (start + end) / SPAWN_DT) as usize;
    let run = steps(&mut m, even(n));
    let held = run.last().map_or([0.0; 15], |x| x.1);
    assert_eq!(at(&held, 2123), 0.5);
    // A new hot start with the same marker, then with another fuel.
    for fuel in [CENTER_FUEL_KG, 200.0] {
        let mut m = m;
        m.start(fuel, StartKind::Hot);
        // 3 s past the quiet time: the new spring is still coming on.
        let n = (QUIET_S / SPAWN_DT) as usize + 500;
        let run = steps(&mut m, even(n));
        let mut prev = held;
        for (t, a) in &run {
            assert_step("restart", *t, &prev, a, SPAWN_DT);
            if *t < QUIET_S && *t > 6.0 + 2.0 * SPAWN_DT {
                assert_eq!(*a, [0.0; 15], "{t}");
            }
            prev = *a;
        }
        // The new script comes on from stiffness 0, slowly.
        if fuel == CENTER_FUEL_KG {
            let k = at(&prev, 2124);
            let want = SPRING_ON_RATE * ((n as f64) * SPAWN_DT - QUIET_S);
            assert!(
                (k - want).abs() < 2.0 * SPRING_ON_RATE * SPAWN_DT,
                "{k} {want}"
            );
        } else {
            assert_eq!(prev, [0.0; 15]);
        }
    }
}

#[test]
fn the_markers_are_clear_of_every_other_marker_and_mission_fuel() {
    let used = [
        LIFT_FUEL_KG,
        STEP_FUEL_KG,
        CONTACT_FUEL_KG,
        efm_probe::draw::DRAW_FUEL_KG,
        efm_probe::inertia::INERTIA_FUEL_KG,
        efm_probe::REFUEL_HALF_FUEL_KG,
        50.0,
        80.0,
        200.0,
    ];
    let ours = [CENTER_FUEL_KG, STIFFNESS_FUEL_KG, SHAKE_FUEL_KG];
    for (i, m) in ours.iter().enumerate() {
        for f in used.iter().chain(&ours[i + 1..]) {
            assert!((f - m).abs() > 2.0 * ARM_TOLERANCE_KG, "{m} {f}");
        }
    }
}

#[test]
fn only_a_hot_start_with_a_marker_arms_a_script() {
    for s in SCRIPTS {
        for fuel in [
            s.fuel_kg,
            s.fuel_kg + ARM_TOLERANCE_KG,
            s.fuel_kg - ARM_TOLERANCE_KG,
        ] {
            assert_eq!(Script::armed_by(fuel, StartKind::Hot), Some(s), "{fuel}");
            for kind in [StartKind::Cold, StartKind::HotInAir] {
                assert_eq!(Script::armed_by(fuel, kind), None, "{fuel} {kind:?}");
            }
        }
    }
    let mut others = vec![
        200.0,
        0.0,
        f64::NAN,
        LIFT_FUEL_KG,
        STEP_FUEL_KG,
        CONTACT_FUEL_KG,
        efm_probe::inertia::INERTIA_FUEL_KG,
        efm_probe::draw::DRAW_FUEL_KG,
        efm_probe::REFUEL_HALF_FUEL_KG,
    ];
    for s in SCRIPTS {
        others.push(s.fuel_kg + 0.6);
        others.push(s.fuel_kg - 0.6);
    }
    // Past the quiet time and into every script's first hold.
    let until = SCRIPTS.iter().map(|s| first_mid(*s)).fold(0.0, f64::max);
    for fuel in others {
        for kind in [StartKind::Cold, StartKind::Hot, StartKind::HotInAir] {
            assert_eq!(Script::armed_by(fuel, kind), None, "{fuel} {kind:?}");
            let mut m = Ffb::NEUTRAL;
            m.start(fuel, kind);
            let run = steps(&mut m, even((until / SPAWN_DT) as usize));
            assert!(run.iter().all(|(_, a)| *a == [0.0; 15]), "{fuel} {kind:?}");
        }
    }
}

/// Model time at the middle of a script's first hold, s.
fn first_mid(s: Script) -> f64 {
    s.holds().next().map_or(f64::NAN, |(a, b, _)| 0.5 * (a + b))
}

// Real time.

/// Asserts that over every span of real time between two calls, no center,
/// stiffness or shake amplitude moves more than its rate times the span plus
/// [`MAX_STEP_S`]. `run` holds, per call, the real time and the answers, from
/// real time 0 at all 0. For each id, `|v_j - v_i| <= r (R_j - R_i + cap)` for all
/// `i < j` holds if `v_j - r R_j <= min(v_i - r R_i) + r cap` and
/// `v_j + r R_j >= max(v_i + r R_i) - r cap`; both are kept as running extremes.
fn assert_real_rate(name: &str, run: &[(f64, Ids)]) {
    let rated = [
        (2123, CENTER_RATE),
        (2124, STIFFNESS_RATE),
        (2125, SHAKE_RATE),
        (2127, CENTER_RATE),
        (2128, STIFFNESS_RATE),
        (2129, SHAKE_RATE),
    ];
    for (id, r) in rated {
        let (mut lo, mut hi) = (0.0f64, 0.0f64);
        for (real, a) in run {
            let v = at(a, id);
            assert!(
                v - r * real <= lo + r * MAX_STEP_S + EPS,
                "{name}: id {id} rose too fast by real time {real}"
            );
            assert!(
                v + r * real >= hi - r * MAX_STEP_S - EPS,
                "{name}: id {id} fell too fast by real time {real}"
            );
            lo = lo.min(v - r * real);
            hi = hi.max(v + r * real);
        }
    }
}

/// Runs `script` through `calls` of `(dt, real time since the previous call)`.
/// Returns, per call, the real time so far and the answers, and the script time
/// at the end.
fn run_real(script: Script, calls: &[(f64, f64)]) -> (Vec<(f64, Ids)>, f64) {
    let mut m = Ffb::NEUTRAL;
    m.start(script.fuel_kg, StartKind::Hot);
    let mut real = 0.0;
    let run = calls
        .iter()
        .map(|&(dt, r)| {
            m.step(dt, r);
            if r.is_finite() && r > 0.0 {
                real += r;
            }
            (real, answers(|p| m.param(p)))
        })
        .collect();
    (run, m.time())
}

/// Frames of `steps` calls of the probe's step each, `frame_s` of real time apart,
/// the calls of a frame back to back, for `real_s` of real time.
fn frames(steps: &[usize], frame_s: f64, real_s: f64) -> Vec<(f64, f64)> {
    let mut calls = Vec::new();
    let mut real = 0.0;
    for &n in steps.iter().cycle() {
        if real >= real_s {
            break;
        }
        real += frame_s;
        calls.push((SPAWN_DT, frame_s));
        calls.extend(std::iter::repeat_n((SPAWN_DT, 0.0), n - 1));
    }
    calls
}

/// Calls at the probe's step, one per `SPAWN_DT` of real time, with a stall of
/// `stall_s` every `every_s` of real time, after which DCS runs the steps it
/// missed back to back, for `real_s` of real time.
fn stalls(stall_s: f64, every_s: f64, real_s: f64) -> Vec<(f64, f64)> {
    let mut calls = Vec::new();
    let mut real = 0.0;
    let mut next = every_s;
    while real < real_s {
        if real >= next {
            next += every_s;
            real += stall_s;
            calls.push((SPAWN_DT, stall_s));
            let missed = (stall_s / SPAWN_DT) as usize;
            calls.extend(std::iter::repeat_n((SPAWN_DT, 0.0), missed));
        } else {
            real += SPAWN_DT;
            calls.push((SPAWN_DT, SPAWN_DT));
        }
    }
    calls
}

#[test]
fn every_script_keeps_its_rates_in_real_time() {
    for s in SCRIPTS {
        let real_s = 2.0 * s.end_s() + 20.0;
        let cases = [
            // Normal speed, 2 or 3 steps per rendered frame (72 frames per second).
            (
                "x1, 2-3 steps per frame",
                frames(&[2, 3, 2], 1.0 / 72.0, real_s),
            ),
            // Time accelerated 8 times at 72 frames per second: 19 steps a frame.
            ("x8", frames(&[19], 1.0 / 72.0, real_s)),
            // A 1 s stall each 20 s, then the missed steps back to back.
            ("1 s catch-up", stalls(1.0, 20.0, real_s)),
            // A 60 s pause each 100 s, then a burst of the steps DCS counts as
            // missed.
            ("pause then burst", stalls(60.0, 100.0, real_s + 60.0)),
            // Frames longer than the cap: 10 frames per second, 17 steps each.
            ("10 frames per second", frames(&[17], 0.1, real_s)),
        ];
        for (name, calls) in cases {
            let name = format!("{} {name}", s.name);
            let (run, t) = run_real(s, &calls);
            assert_real_rate(&name, &run);
            // Script time never runs ahead of real time.
            let real = run.last().map_or(0.0, |x| x.0);
            assert!(
                t <= real + EPS,
                "{name}: script time {t} past real time {real}"
            );
            // The quiet start lasts `QUIET_S` of real time at least.
            for (r, a) in &run {
                if *r < QUIET_S {
                    assert_eq!(*a, [0.0; 15], "{name} at real {r}");
                }
            }
            // Every case runs the whole script and ends at 0.
            assert!(t > s.end_s(), "{name}: script time {t}");
            assert_eq!(run.last().map(|x| x.1), Some([0.0; 15]), "{name}");
        }
    }
}

#[test]
fn a_clock_that_does_not_move_holds_the_script() {
    for s in SCRIPTS {
        for stuck in [0.0, -1.0, f64::NAN, f64::NEG_INFINITY] {
            let mut m = Ffb::NEUTRAL;
            m.start(s.fuel_kg, StartKind::Hot);
            // 10,000 steps with no real time: nothing moves.
            for _ in 0..10_000 {
                m.step(SPAWN_DT, stuck);
            }
            assert_eq!(m.time(), 0.0, "{} {stuck}", s.name);
            assert_eq!(m.answers(), Answers::ZERO);
            // Once the clock moves again, the script runs as usual.
            let mut b = Ffb::NEUTRAL;
            b.start(s.fuel_kg, StartKind::Hot);
            let n = (first_mid(s) / SPAWN_DT) as usize;
            let run_a = steps(&mut m, even(n));
            let run_b = steps(&mut b, even(n));
            assert_eq!(run_a, run_b, "{} {stuck}", s.name);
        }
        // A clock stuck in the middle of the script holds the answers there.
        let mut m = Ffb::NEUTRAL;
        m.start(s.fuel_kg, StartKind::Hot);
        steps(&mut m, even((first_mid(s) / SPAWN_DT) as usize));
        let held = m.answers();
        for _ in 0..10_000 {
            m.step(SPAWN_DT, 0.0);
        }
        assert_eq!(m.answers(), held, "{}", s.name);
    }
}

#[test]
fn a_new_instance_starts_with_no_budget_and_a_start_call_adds_none() {
    let mut m = Ffb::NEUTRAL;
    m.start(CENTER_FUEL_KG, StartKind::Hot);
    m.step(SPAWN_DT, 0.0);
    assert_eq!(m.time(), 0.0);
    // Bank the most, then start again: the bank stays, no more.
    m.step(0.0, 100.0);
    m.start(CENTER_FUEL_KG, StartKind::Hot);
    m.step(1.0, 0.0);
    assert_eq!(m.time(), MAX_STEP_S);
    m.step(1.0, 0.0);
    assert_eq!(m.time(), MAX_STEP_S);
}

// Through `FakeDcs`, the binding and the probe's clock.

/// Real time as the test sets it, from a fixed start.
static FAKE_NS: AtomicU64 = AtomicU64::new(0);
static FAKE_BASE: OnceLock<Instant> = OnceLock::new();

fn fake_now() -> Instant {
    *FAKE_BASE.get_or_init(Instant::now) + Duration::from_nanos(FAKE_NS.load(Ordering::Relaxed))
}

/// Gives the new instance the test's clock: `FakeDcs::after_configure`.
fn use_fake_clock() {
    HOST.with_instance(|p| {
        if let Some(p) = p {
            p.set_clock(fake_now);
        }
    });
}

fn install(root: &Path) -> CString {
    let install = root.join("Saved Games/DCS/Mods/aircraft/Probe");
    std::fs::create_dir_all(&install).unwrap_or_else(|e| panic!("{e}"));
    CString::new(install.to_str().unwrap_or("")).unwrap_or_default()
}

fn read(dcs: &FakeDcs<'_, Probe>) -> Ids {
    answers(|p| dcs.host().ed_fm_get_param(p.0))
}

/// Spawns one probe and flies until model time `until_s`, with real time passing
/// as fast as model time. Returns the answers read after the spawn frame and
/// after each frame.
fn fly(
    dcs: &mut FakeDcs<'_, Probe>,
    root: &Path,
    kind: StartKind,
    fuel: f64,
    until_s: f64,
) -> Vec<Ids> {
    let snap = DcsSnapshot::AT_REST;
    dcs.after_configure = use_fake_clock;
    dcs.spawn(&install(root), kind, &snap, fuel);
    let mut out = vec![read(dcs)];
    let mut t = SPAWN_DT;
    while t < until_s {
        FAKE_NS.fetch_add((SPAWN_DT * 1e9) as u64, Ordering::Relaxed);
        dcs.frame(&snap, SPAWN_DT);
        t += SPAWN_DT;
        out.push(read(dcs));
    }
    out
}

fn temp_root(name: &str) -> TempDir {
    TempDir(std::env::temp_dir().join(format!("efm-probe-ffb-{name}-{}", std::process::id())))
}

#[test]
fn a_hot_start_with_a_marker_arms_its_script_through_dcs() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = temp_root("arm");
    let s = STIFFNESS;
    let mut dcs = FakeDcs::new(&HOST);
    let run = fly(&mut dcs, &root.0, StartKind::Hot, s.fuel_kg, first_mid(s));
    let n_quiet = (QUIET_S / SPAWN_DT) as usize;
    assert!(run[..n_quiet].iter().all(|a| *a == [0.0; 15]));
    // The spawn frame's step has no real time before it, so script time is one
    // step behind model time.
    let want = s.at(first_mid(s) - SPAWN_DT);
    let last = run.last().copied().unwrap_or([f64::NAN; 15]);
    for (id, v) in IDS.zip(last) {
        assert!((v - expected(&want, id)).abs() < 1e-3, "id {id} {v}");
    }
    assert!(at(&last, 2124) > 0.0);
    dcs.release();
    assert_eq!(read(&dcs), [0.0; 15]);
}

#[test]
fn release_and_a_new_spawn_answer_0() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = temp_root("release");
    let mut dcs = FakeDcs::new(&HOST);
    let run = fly(
        &mut dcs,
        &root.0,
        StartKind::Hot,
        STIFFNESS_FUEL_KG,
        first_mid(STIFFNESS),
    );
    assert_ne!(run.last().copied().unwrap_or([0.0; 15]), [0.0; 15]);
    dcs.release();
    assert_eq!(read(&dcs), [0.0; 15]);
    // A new spawn with the marker starts at all 0 and keeps the quiet time.
    let run = fly(
        &mut dcs,
        &root.0,
        StartKind::Hot,
        STIFFNESS_FUEL_KG,
        QUIET_S - 0.1,
    );
    assert!(run.iter().all(|a| *a == [0.0; 15]));
    dcs.release();
    // A cold start with the marker stays at 0.
    let run = fly(
        &mut dcs,
        &root.0,
        StartKind::Cold,
        STIFFNESS_FUEL_KG,
        first_mid(STIFFNESS),
    );
    assert!(run.iter().all(|a| *a == [0.0; 15]));
    dcs.release();
    assert_eq!(read(&dcs), [0.0; 15]);
}

/// The path of the Lua table of each script's step times, which the missions'
/// Lua tests read to check the times of the missions' texts.
const TIMES_LUA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/mod-tests/ffb_times.lua");

/// The Lua table of each script's step times, from [`Script::holds`].
fn times_lua() -> String {
    let mut out = String::from(
        "-- Script time of each step of the probe's force-feedback scripts, s: `ramp`\n\
         -- when the step's ramp starts, `hold` when its hold starts and `ends` when\n\
         -- it ends. Written from examples/probe/src/ffb.rs by examples/probe/tests/ffb.rs,\n\
         -- which fails while this file differs; rewrite it with\n\
         -- EFM_PROBE_WRITE_FFB_TIMES=1 cargo test -p efm-probe --test ffb.\n\
         -- Every number is a test value.\n\
         return {\n",
    );
    out += &format!("\tquiet_s = {:.3},\n", QUIET_S);
    for s in SCRIPTS {
        out += &format!(
            "\t{} = {{\n\t\tend_s = {:.3},\n\t\tsteps = {{\n",
            s.name,
            s.end_s()
        );
        let mut ramp = QUIET_S;
        for (hold, ends, _) in s.holds() {
            out += &format!("\t\t\t{{ramp = {ramp:.3}, hold = {hold:.3}, ends = {ends:.3}}},\n");
            ramp = ends;
        }
        out += "\t\t},\n\t},\n";
    }
    out + "}\n"
}

#[test]
fn the_lua_table_of_step_times_matches_the_scripts() {
    let want = times_lua();
    if std::env::var_os("EFM_PROBE_WRITE_FFB_TIMES").is_some() {
        std::fs::write(TIMES_LUA, &want).expect("write the times table");
    }
    let got = std::fs::read_to_string(TIMES_LUA).unwrap_or_default();
    assert!(
        got == want,
        "{TIMES_LUA} differs from the scripts; rewrite it with \
         EFM_PROBE_WRITE_FFB_TIMES=1 cargo test -p efm-probe --test ffb"
    );
}
