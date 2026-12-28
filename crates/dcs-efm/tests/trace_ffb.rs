//! What DCS 2.9.34.31370 reads of the stick-force ids and how one force-feedback
//! stick base moved under them, read from the probe's force-feedback scripts:
//!
//! - `fixtures/dcs/ffb-center-pitch.log` and `ffb-center-roll.log`: one spawn of
//!   the center script, hands off the stick, cut in two: the pitch moves and the
//!   roll moves. The base's vendor inverts were on, as normally (owner's
//!   statement).
//! - `fixtures/dcs/ffb-shake-slow.log` and `ffb-shake-fast.log`: one spawn of the
//!   shake script, hand on the stick, cut to the shakes at their full amplitude:
//!   10 Hz at 0.25 and 0.5, 4 and 8 Hz at 0.25 in the first; 16, 24 and 32 Hz at
//!   0.25 and the two roll shakes in the second.
//!
//! The scripts flew as the probe's tables stood then. Those tables differ from
//! today's (`examples/probe/src/ffb.rs`), so the values each test expects are
//! written here. Every script value is a test value.
//!
//! One stick base, one DCS build, one spawn per script. The axis values are the
//! stick's position as DCS reports it under a hand or none, not a force.
//!
//! DCS hands the DLL axis values in bursts, one burst per rendered frame, at 60
//! frames per second here, all of a burst's values with nearly the same time.
//! That a burst holds every value the device reported since the burst before is
//! \[unverified\]: the log shows only what DCS delivered. The frequencies
//! recovered under that reading match the commanded ones within 2 to 5 %.
//! [`spread`] puts each burst's values back, evenly, over the time since the
//! burst before. With one value per frame,
//! a line above 30 Hz folds back below it: 30.3 Hz and 29.7 Hz give the same
//! samples, so one value per frame cannot place the 32 Hz shake
//! ([`one_value_per_frame_cannot_place_the_32_hz_shake`]).

use std::path::Path;

use dcs_efm::Export;
use dcs_efm::replay::{Call, Line, parse};

/// DCS's pitch and roll axis commands.
const PITCH: i32 = 2001;
const ROLL: i32 = 2002;

/// The stick-force ids, pitch then roll: center, stiffness, shake amplitude,
/// shake frequency.
const CENTER_PITCH: u32 = 2123;
const STIFFNESS_PITCH: u32 = 2124;
const SHAKE_PITCH: u32 = 2125;
const SHAKE_HZ_PITCH: u32 = 2126;
const CENTER_ROLL: u32 = 2127;
const STIFFNESS_ROLL: u32 = 2128;
const SHAKE_ROLL: u32 = 2129;
const SHAKE_HZ_ROLL: u32 = 2130;

/// The order in which DCS reads the force-feedback ids once per step, before the
/// step's `ed_fm_simulate`.
const STEP_ORDER: [u32; 12] = [
    2127, 2123, 2128, 2124, 2129, 2130, 2125, 2126, 2136, 2137, 2134, 2135,
];

/// The order of DCS's other read, which comes once per rendered frame, after the
/// step's read and before its `ed_fm_simulate`. Only the pedal ids differ.
const FRAME_ORDER: [u32; 12] = [
    2127, 2123, 2128, 2124, 2129, 2130, 2125, 2126, 2134, 2135, 2136, 2137,
];

/// The centers the script held for 5 s each on one axis, in order, after the
/// first hold at 0. Test values.
const CENTERS: [f64; 13] = [
    0.0, 0.1, 0.0, -0.1, 0.0, 0.25, 0.0, -0.25, 0.0, 0.5, 0.0, -0.5, 0.0,
];

/// The stiffness of the center and shake scripts on both axes. Test value.
const STIFFNESS: f64 = 0.25;

/// A hold: shortest time one answer stands, s. Holds were 5 s or more; ramps
/// lasted at most 2 s.
const MIN_HOLD_S: f64 = 4.0;

/// How long each hold of the script lasted, s.
const HOLD_S: f64 = 5.0;

struct Log {
    /// Axis values: time (s), id, value.
    axes: Vec<(f64, i32, f64)>,
    /// Force-feedback reads: time (s), frame, id, answer.
    reads: Vec<(f64, u64, u32, f64)>,
    /// Frames with an `ed_fm_simulate` call: those the probe logged in full.
    full_frames: Vec<u64>,
    calls: Vec<Call>,
}

fn load(file: &str) -> Log {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/dcs")
        .join(file);
    let log = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    let calls: Vec<Call> = parse(&log)
        .unwrap()
        .into_iter()
        .filter_map(|l| match l {
            Line::Call(c) => Some(c),
            _ => None,
        })
        .collect();
    let t = |c: &Call| c.t_ns as f64 * 1e-9;
    let mut out = Log {
        axes: Vec::new(),
        reads: Vec::new(),
        full_frames: Vec::new(),
        calls: Vec::new(),
    };
    // The configure's frame holds DCS's calls from before the spawn; the cuts keep
    // it, and the script's reads start after it.
    let spawn = calls
        .iter()
        .find(|c| c.export == Export::Configure)
        .unwrap()
        .frame;
    for c in calls.iter().filter(|c| c.frame != spawn) {
        match c.export {
            Export::SetCommand => out.axes.push((
                t(c),
                c.arg("command").and_then(|v| v.i32()).unwrap(),
                c.arg("value").and_then(|v| v.f64()).unwrap(),
            )),
            Export::GetParam => {
                let id = c.arg("param_enum").and_then(|v| v.u32()).unwrap();
                if STEP_ORDER.contains(&id) {
                    let ret = c.out("ret").and_then(|v| v.f64()).unwrap();
                    out.reads.push((t(c), c.frame, id, ret));
                }
            }
            Export::Simulate => out.full_frames.push(c.frame),
            _ => {}
        }
    }
    out.calls = calls;
    out
}

/// The answers to `id`, in order: time and value.
fn answers(log: &Log, id: u32) -> Vec<(f64, f64)> {
    log.reads
        .iter()
        .filter(|r| r.2 == id)
        .map(|r| (r.0, r.3))
        .collect()
}

/// A run of one answer that stood at least [`MIN_HOLD_S`]: its value, the time of
/// its first answer and the time of the next different answer, if any.
#[derive(Debug)]
struct Hold {
    value: f64,
    start: f64,
    next: Option<f64>,
}

fn holds(log: &Log, id: u32) -> Vec<Hold> {
    let a = answers(log, id);
    let mut out = Vec::new();
    let mut i = 0;
    while i < a.len() {
        let mut j = i;
        while j + 1 < a.len() && a[j + 1].1 == a[i].1 {
            j += 1;
        }
        if a[j].0 - a[i].0 >= MIN_HOLD_S {
            out.push(Hold {
                value: a[i].1,
                start: a[i].0,
                next: a.get(j + 1).map(|x| x.0),
            });
        }
        i = j + 1;
    }
    out
}

/// The last value of axis `axis` at or before `t`.
fn axis_at(log: &Log, axis: i32, t: f64) -> f64 {
    log.axes
        .iter()
        .rev()
        .find(|a| a.1 == axis && a.0 <= t)
        .unwrap_or_else(|| panic!("no value of {axis} before {t}"))
        .2
}

// ---- What DCS reads ----

/// The groups of force-feedback reads in each fully logged frame but the
/// spawn's first, split where any other call comes between them.
fn groups(file: &str) -> Vec<(u64, Vec<Vec<u32>>)> {
    let log = load(file);
    let mut out: Vec<(u64, Vec<Vec<u32>>)> =
        log.full_frames.iter().map(|&f| (f, Vec::new())).collect();
    let mut cur: Vec<u32> = Vec::new();
    let mut k = 0;
    for c in &log.calls {
        while k < out.len() && out[k].0 < c.frame {
            k += 1;
        }
        let id = (c.export == Export::GetParam)
            .then(|| c.arg("param_enum").and_then(|v| v.u32()).unwrap())
            .filter(|id| STEP_ORDER.contains(id));
        match id {
            Some(id) if k < out.len() && out[k].0 == c.frame => cur.push(id),
            _ if !cur.is_empty() => out[k].1.push(std::mem::take(&mut cur)),
            _ => {}
        }
    }
    out
}

/// DCS reads all twelve ids once per step, and once more per rendered frame with
/// the pedal ids in another order. In each fully logged frame the step's group
/// comes first, then the frame's group, if any. With DCS's force-feedback option
/// off, the frame's group is gone (`device-hold-ffb-off.log`); with no input
/// device at all it stays (`cold.log`, `hot.log`, `air.log`, DCS 2.9.33), where
/// it comes in 69 of the 199 frames after the spawn frame, every 2 or 3 steps.
///
/// In the `ffb-*.log` cuts every logged frame holds both groups. The cuts keep
/// the probe's every-100th frames, and 100 steps of 6 ms are 36 rendered frames
/// at 60 frames a second (25 steps are 9), so those samples are likely
/// phase-locked to the rendered frames \[unverified: inferred; in the raw log of
/// the center flight, whether a frame holds both groups repeats 25 frames later
/// in 2,973 of 2,974 frames of the first 18 s\].
#[test]
fn dcs_reads_the_force_feedback_ids_once_per_step_and_once_per_frame() {
    // Fixture; frames with two groups: all, some, every 2 or 3 steps, or none.
    #[derive(PartialEq)]
    enum Second {
        All,
        Some,
        Every2Or3,
        None,
    }
    for (file, want) in [
        ("ffb-center-pitch.log", Second::All),
        ("ffb-center-roll.log", Second::All),
        ("ffb-shake-slow.log", Second::All),
        ("ffb-shake-fast.log", Second::All),
        ("device-hold.log", Second::Some),
        ("cold.log", Second::Every2Or3),
        ("hot.log", Second::Every2Or3),
        ("air.log", Second::Every2Or3),
        ("device-hold-ffb-off.log", Second::None),
    ] {
        let mut frames = Vec::new();
        let mut twice = Vec::new();
        for (f, g) in groups(file) {
            assert!(!g.is_empty(), "{file} frame {f}");
            assert_eq!(g[0], STEP_ORDER, "{file} frame {f}");
            if g.len() == 2 {
                assert_eq!(g[1], FRAME_ORDER, "{file} frame {f}");
                twice.push(f);
            }
            assert!(g.len() <= 2, "{file} frame {f}: {}", g.len());
            frames.push(f);
        }
        let (n, t) = (frames.len(), twice.len());
        assert!(n >= 30, "{file}: {n} frames");
        match want {
            Second::All => assert_eq!(t, n, "{file}"),
            Second::Some => assert!(t > 0 && t < n, "{file}: {t} of {n}"),
            Second::None => assert_eq!(t, 0, "{file}"),
            Second::Every2Or3 => {
                assert_eq!((t, n), (69, 199), "{file}");
                for w in twice.windows(2) {
                    assert!((2..=3).contains(&(w[1] - w[0])), "{file}: {w:?}");
                }
            }
        }
    }
}

#[test]
fn dcs_reads_the_center_script_s_answers() {
    for (file, center) in [
        ("ffb-center-pitch.log", CENTER_PITCH),
        ("ffb-center-roll.log", CENTER_ROLL),
    ] {
        let log = load(file);
        let got: Vec<f64> = holds(&log, center).iter().map(|h| h.value).collect();
        assert_eq!(got, CENTERS, "{file}");
        // Both springs stand at the script's stiffness from the first hold to the
        // start of the last.
        let h = holds(&log, center);
        let (a, b) = (h[0].start, h[h.len() - 1].start);
        for id in [STIFFNESS_PITCH, STIFFNESS_ROLL] {
            for (t, v) in answers(&log, id) {
                if (a..=b).contains(&t) {
                    assert_eq!(v, STIFFNESS, "{file} {id} at {t}");
                }
            }
        }
        for id in [SHAKE_PITCH, SHAKE_HZ_PITCH, SHAKE_ROLL, SHAKE_HZ_ROLL] {
            assert!(answers(&log, id).iter().all(|a| a.1 == 0.0), "{file} {id}");
        }
        // Every answer between holds lies between the two centers it joins.
        for w in h.windows(2) {
            let (lo, hi) = (w[0].value.min(w[1].value), w[0].value.max(w[1].value));
            for (t, v) in answers(&log, center) {
                if t > w[0].start && t < w[1].start {
                    assert!((lo..=hi).contains(&v), "{file} at {t}: {v}");
                }
            }
        }
    }
    // The roll center stands at 0 through the pitch moves.
    let log = load("ffb-center-pitch.log");
    let got: Vec<f64> = holds(&log, CENTER_ROLL).iter().map(|h| h.value).collect();
    assert_eq!(got, [0.0]);
    // The roll cut starts in the pitch moves: the pitch center goes from -0.5
    // back to 0 and stays there.
    let log = load("ffb-center-roll.log");
    let got: Vec<f64> = holds(&log, CENTER_PITCH).iter().map(|h| h.value).collect();
    assert_eq!(got, [-0.5, 0.0]);
}

#[test]
fn dcs_reads_the_shake_script_s_answers() {
    // Each pitch shake's amplitude and its frequency in Hz. Test values. The
    // spring stands at the script's stiffness and center 0 on both axes.
    for (file, want) in [
        (
            "ffb-shake-slow.log",
            &[(0.25, 10.0), (0.5, 10.0), (0.25, 4.0), (0.25, 8.0)][..],
        ),
        (
            "ffb-shake-fast.log",
            &[(0.25, 16.0), (0.25, 24.0), (0.25, 32.0)][..],
        ),
    ] {
        let log = load(file);
        let got: Vec<(f64, f64)> = shakes(&log, SHAKE_PITCH, SHAKE_HZ_PITCH)
            .iter()
            .map(|s| (s.amp, s.hz))
            .collect();
        assert_eq!(got, want, "{file}");
        for id in [STIFFNESS_PITCH, STIFFNESS_ROLL] {
            assert!(
                answers(&log, id).iter().all(|a| a.1 == STIFFNESS),
                "{file} {id}"
            );
        }
        for id in [CENTER_PITCH, CENTER_ROLL] {
            assert!(answers(&log, id).iter().all(|a| a.1 == 0.0), "{file} {id}");
        }
    }
    // No roll shake comes in the first cut.
    let log = load("ffb-shake-slow.log");
    for id in [SHAKE_ROLL, SHAKE_HZ_ROLL] {
        assert!(answers(&log, id).iter().all(|a| a.1 == 0.0), "{id}");
    }
    // The roll shakes come with the pitch shake and its frequency at 0.
    let log = load("ffb-shake-fast.log");
    let roll: Vec<(f64, f64)> = shakes(&log, SHAKE_ROLL, SHAKE_HZ_ROLL)
        .iter()
        .map(|s| (s.amp, s.hz))
        .collect();
    assert_eq!(roll, [(0.25, 10.0), (0.25, 20.0)]);
    for s in shakes(&log, SHAKE_ROLL, SHAKE_HZ_ROLL) {
        for id in [SHAKE_PITCH, SHAKE_HZ_PITCH] {
            for (t, v) in answers(&log, id) {
                if t >= s.from && t <= s.to {
                    assert_eq!(v, 0.0, "{id} at {t}");
                }
            }
        }
    }
}

// ---- The center ----

/// The rest of one axis at the end of each center hold: the hold's center and the
/// last axis value before the next center's ramp starts (5 s for the last hold).
fn rests(file: &str, center: u32, axis: i32) -> Vec<(f64, f64)> {
    let log = load(file);
    holds(&log, center)
        .iter()
        .map(|h| {
            let end = h.next.unwrap_or(h.start + HOLD_S);
            (h.value, axis_at(&log, axis, end))
        })
        .collect()
}

/// Center 0.25, hands off. Measured from the fixtures: pitch rests -0.1638,
/// -0.1290, -0.1329, -0.1411, -0.1371, +0.0469, +0.0286, -0.1143, -0.0854,
/// +0.2717, +0.1535, -0.2627, -0.1568; roll rests -0.0217, -0.0096, -0.0153,
/// -0.0313, -0.0254, +0.0872, +0.0492, -0.1081, -0.0654, +0.2886, +0.1183,
/// -0.3091, -0.1251. Each move of the center moves the stick the same
/// way, by 0.0039 at the least.
#[test]
fn each_center_move_moves_the_stick_the_same_way() {
    for (file, center, axis) in [
        ("ffb-center-pitch.log", CENTER_PITCH, PITCH),
        ("ffb-center-roll.log", CENTER_ROLL, ROLL),
    ] {
        let r = rests(file, center, axis);
        assert_eq!(r.len(), CENTERS.len(), "{file}");
        for w in r.windows(2) {
            let (dc, dx) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
            assert!(
                dc * dx > 0.0,
                "{file}: center {:+} -> {:+}: {dx:+}",
                w[0].0,
                w[1].0
            );
            assert!(dx.abs() > 0.003, "{file}: {} -> {}: {dx:+}", w[0].0, w[1].0);
        }
    }
}

#[test]
fn a_larger_center_move_moves_the_stick_further() {
    for (file, center, axis) in [
        ("ffb-center-pitch.log", CENTER_PITCH, PITCH),
        ("ffb-center-roll.log", CENTER_ROLL, ROLL),
    ] {
        let r = rests(file, center, axis);
        // The moves out from 0 and back to 0, by the size of the center, for each
        // side: [0.1, 0.25, 0.5].
        for side in [1.0, -1.0] {
            let mut out = Vec::new();
            let mut back = Vec::new();
            for size in [0.1, 0.25, 0.5] {
                let k = r.iter().position(|x| x.0 == side * size).unwrap();
                out.push((r[k].1 - r[k - 1].1).abs());
                back.push((r[k + 1].1 - r[k].1).abs());
            }
            for m in [&out, &back] {
                assert!(m[0] < m[1] && m[1] < m[2], "{file} side {side}: {m:?}");
            }
        }
    }
}

/// At stiffness 0.25 the stick rests short of the center, by 0.24 at the most
/// in this spawn, and stays out on the same side when a center of ±0.5 returns to
/// 0. A stick that followed half the center would come back near 0. Friction in
/// the base, which stops the stick where the spring's pull no longer moves it,
/// fits both \[unverified\].
#[test]
fn the_stick_stops_short_of_the_center_and_stays_out_when_it_returns() {
    for (file, center, axis) in [
        ("ffb-center-pitch.log", CENTER_PITCH, PITCH),
        ("ffb-center-roll.log", CENTER_ROLL, ROLL),
    ] {
        let r = rests(file, center, axis);
        let worst = r.iter().map(|x| (x.0 - x.1).abs()).fold(0.0, f64::max);
        assert!((0.2..0.25).contains(&worst), "{file}: {worst}");
        for (k, &(c, x)) in r.iter().enumerate() {
            if c.abs() == 0.5 {
                assert!(x * c > 0.0 && x.abs() < c.abs(), "{file}: {c} -> {x}");
                assert!(x.abs() > 0.25, "{file}: {c} -> {x}");
                let back = r[k + 1].1;
                assert!(
                    back * c > 0.0 && back.abs() > 0.1,
                    "{file}: {c} -> 0: {back}"
                );
            }
        }
    }
}

// ---- The shake ----

/// One shake at its full amplitude: the amplitude, the frequency answered, and
/// the time span analyzed: from 0.2 s after the amplitude reached its value to
/// 0.05 s before it started to fall.
#[derive(Debug)]
struct Shake {
    amp: f64,
    hz: f64,
    from: f64,
    to: f64,
}

fn shakes(log: &Log, amp: u32, hz: u32) -> Vec<Shake> {
    let freq = answers(log, hz);
    holds(log, amp)
        .into_iter()
        .filter(|h| h.value > 0.0)
        .map(|h| Shake {
            amp: h.value,
            hz: freq_in(&freq, h.start, h.next.unwrap()),
            from: h.start + 0.2,
            to: h.next.unwrap() - 0.05,
        })
        .collect()
}

/// The one frequency answered from `from` to `to`.
fn freq_in(freq: &[(f64, f64)], from: f64, to: f64) -> f64 {
    let v: Vec<f64> = freq
        .iter()
        .filter(|f| f.0 >= from && f.0 < to)
        .map(|f| f.1)
        .collect();
    assert!(
        !v.is_empty() && v.iter().all(|&x| x == v[0]),
        "{from}: {v:?}"
    );
    v[0]
}

/// The times of `axis`'s values with each burst spread evenly back over the time
/// since the burst before (at most 20 ms): a burst's `n` values get the times
/// `t0 - w + w k / n`, `k` = 1..n, where `t0` is the burst's first time and `w`
/// the gap. A burst is values less than 2 ms apart.
fn spread(log: &Log, axis: i32) -> Vec<(f64, f64)> {
    let v: Vec<(f64, f64)> = log
        .axes
        .iter()
        .filter(|a| a.1 == axis)
        .map(|a| (a.0, a.2))
        .collect();
    let mut out = Vec::with_capacity(v.len());
    let mut i = 0;
    while i < v.len() {
        let mut j = i + 1;
        while j < v.len() && v[j].0 - v[j - 1].0 <= 0.002 {
            j += 1;
        }
        let w = if i == 0 { 0.0167 } else { v[i].0 - v[i - 1].0 }.min(0.020);
        let n = (j - i) as f64;
        for (k, x) in v[i..j].iter().enumerate() {
            out.push((v[i].0 - w + w * (k + 1) as f64 / n, x.1));
        }
        i = j;
    }
    out
}

/// One value per burst, the last, at its own time.
fn per_frame(log: &Log, axis: i32) -> Vec<(f64, f64)> {
    let v: Vec<(f64, f64)> = log
        .axes
        .iter()
        .filter(|a| a.1 == axis)
        .map(|a| (a.0, a.2))
        .collect();
    (0..v.len())
        .filter(|&i| i + 1 == v.len() || v[i + 1].0 - v[i].0 > 0.002)
        .map(|i| v[i])
        .collect()
}

/// Least-squares sine fits to points with a degree-5 trend removed.
struct Fit {
    u: Vec<f64>,
    r: Vec<f64>,
}

impl Fit {
    fn new(pts: &[(f64, f64)], from: f64, to: f64) -> Self {
        let p: Vec<(f64, f64)> = pts
            .iter()
            .copied()
            .filter(|p| p.0 >= from && p.0 <= to)
            .collect();
        assert!(p.len() > 100, "{} points", p.len());
        let mean = p.iter().map(|p| p.0).sum::<f64>() / p.len() as f64;
        let u: Vec<f64> = p.iter().map(|p| p.0 - mean).collect();
        let s = u.iter().fold(0.0f64, |m, x| m.max(x.abs()));
        const D: usize = 6;
        let mut a = [[0.0; D + 1]; D];
        for (k, &(_, x)) in p.iter().enumerate() {
            let z = u[k] / s;
            let mut pw = [1.0; D];
            for j in 1..D {
                pw[j] = pw[j - 1] * z;
            }
            for i in 0..D {
                for j in 0..D {
                    a[i][j] += pw[i] * pw[j];
                }
                a[i][D] += pw[i] * x;
            }
        }
        let c = solve(a);
        let r = p
            .iter()
            .enumerate()
            .map(|(k, &(_, x))| {
                let z = u[k] / s;
                x - c.iter().rev().fold(0.0, |acc, &cj| acc * z + cj)
            })
            .collect();
        Self { u, r }
    }

    /// The amplitude of the best sine at `hz`.
    fn amp(&self, hz: f64) -> f64 {
        let w = std::f64::consts::TAU * hz;
        let (mut cc, mut cs, mut ss, mut cr, mut sr) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for (u, r) in self.u.iter().zip(&self.r) {
            let (s, c) = (w * u).sin_cos();
            cc += c * c;
            cs += c * s;
            ss += s * s;
            cr += c * r;
            sr += s * r;
        }
        let det = cc * ss - cs * cs;
        let a = (cr * ss - sr * cs) / det;
        let b = (sr * cc - cr * cs) / det;
        a.hypot(b)
    }

    /// The frequency with the largest amplitude in `lo..=hi` on a grid of `step`,
    /// and that amplitude.
    fn peak(&self, lo: f64, hi: f64, step: f64) -> (f64, f64) {
        let n = ((hi - lo) / step).round() as usize;
        (0..=n)
            .map(|k| lo + step * k as f64)
            .map(|f| (f, self.amp(f)))
            .fold((0.0, 0.0), |m, x| if x.1 > m.1 { x } else { m })
    }

    /// The median amplitude from 2 to 40 Hz, every 0.25 Hz: the floor a line
    /// stands on.
    fn floor(&self) -> f64 {
        let mut a: Vec<f64> = (0..=152).map(|k| self.amp(2.0 + 0.25 * k as f64)).collect();
        a.sort_by(f64::total_cmp);
        a[a.len() / 2]
    }
}

/// Gaussian elimination with partial pivoting on an augmented `D` x `D + 1`
/// matrix.
fn solve<const D: usize, const E: usize>(mut a: [[f64; E]; D]) -> [f64; D] {
    for i in 0..D {
        let p = (i..D)
            .max_by(|&x, &y| a[x][i].abs().total_cmp(&a[y][i].abs()))
            .unwrap();
        a.swap(i, p);
        for k in i + 1..D {
            let f = a[k][i] / a[i][i];
            for j in i..E {
                a[k][j] -= f * a[i][j];
            }
        }
    }
    let mut x = [0.0; D];
    for i in (0..D).rev() {
        let s: f64 = (i + 1..D).map(|j| a[i][j] * x[j]).sum();
        x[i] = (a[i][D] - s) / a[i][i];
    }
    x
}

/// A line: the largest amplitude between 0.9 and 1.0 of the commanded frequency,
/// against the floor.
fn line(fit: &Fit, hz: f64) -> (f64, f64, f64) {
    let (f, a) = fit.peak(0.9 * hz, hz, 0.01);
    (f, a, a / fit.floor())
}

/// The pitch shake plays at each commanded frequency, 2 to 5 % slow. Measured
/// from the fixtures (commanded, played, amplitude of the pitch axis): 10 Hz at
/// 0.25, 9.79 Hz, 0.0100; 10 Hz at 0.5, 9.80 Hz, 0.0203; 4 Hz, 3.94 Hz, 0.0995;
/// 8 Hz, 7.86 Hz, 0.0172; 16 Hz, 15.60 Hz, 0.0011; 24 Hz, 23.26 Hz, 0.0051;
/// 32 Hz, 30.30 Hz, 0.0017. Each line stands 8.9 or more times above the floor;
/// the weakest, 16 Hz, stands on a floor of 0.00012.
/// The amplitudes are the stick's movement under a hand at each frequency; they
/// do not compare across frequencies.
#[test]
fn the_pitch_shake_plays_at_each_commanded_frequency() {
    let mut amp10 = Vec::new();
    for (file, played) in [
        ("ffb-shake-slow.log", &[9.79, 9.80, 3.94, 7.86][..]),
        ("ffb-shake-fast.log", &[15.60, 23.26, 30.30][..]),
    ] {
        let log = load(file);
        let pts = spread(&log, PITCH);
        let s = shakes(&log, SHAKE_PITCH, SHAKE_HZ_PITCH);
        assert_eq!(s.len(), played.len(), "{file}");
        for (s, &want) in s.iter().zip(played) {
            let fit = Fit::new(&pts, s.from, s.to);
            let (f, a, snr) = line(&fit, s.hz);
            assert!((f - want).abs() <= 0.03, "{file} {} Hz: {f}", s.hz);
            assert!(
                f < 0.99 * s.hz && f > 0.94 * s.hz,
                "{file} {} Hz: {f}",
                s.hz
            );
            assert!(snr >= 6.0, "{file} {} Hz: {snr}", s.hz);
            if s.hz == 10.0 {
                amp10.push(a);
            }
        }
    }
    // Twice the amplitude, twice the movement: 0.0100 at 0.25, 0.0203 at 0.5.
    let ratio = amp10[1] / amp10[0];
    assert!((1.8..2.2).contains(&ratio), "{ratio}");
}

/// The 32 Hz shake plays at 30.3 Hz. One value per frame, at 60 frames a second,
/// gives the same amplitude at 30.3 and 29.7 Hz (0.0019 at each), so it cannot
/// tell the line from its fold. Spread over their frames, the values put the
/// line at 30.3 Hz: 0.0017 there, 0.00006 at 29.7 Hz.
#[test]
fn one_value_per_frame_cannot_place_the_32_hz_shake() {
    let log = load("ffb-shake-fast.log");
    let s = shakes(&log, SHAKE_PITCH, SHAKE_HZ_PITCH);
    let s = s.iter().find(|s| s.hz == 32.0).unwrap();
    let frames = per_frame(&log, PITCH);
    let gaps: Vec<f64> = frames
        .windows(2)
        .filter(|w| w[0].0 >= s.from && w[1].0 <= s.to)
        .map(|w| w[1].0 - w[0].0)
        .collect();
    let mut g = gaps.clone();
    g.sort_by(f64::total_cmp);
    let median = g[g.len() / 2];
    assert!((0.0165..0.0168).contains(&median), "{median}");

    let one = Fit::new(&frames, s.from, s.to);
    let (hi, lo) = (one.amp(30.3), one.amp(29.7));
    assert!((hi / lo - 1.0).abs() < 0.1, "one per frame: {hi} {lo}");

    let all = Fit::new(&spread(&log, PITCH), s.from, s.to);
    let (hi, lo) = (all.amp(30.3), all.amp(29.7));
    assert!(hi > 3.0 * lo, "spread: {hi} {lo}");
}

/// The smallest line, in axis units, that [`line`] finds at 4 or more times the
/// floor when it is added to each roll shake's values, at any of 8 phases and at
/// 0.9, 0.95, 0.98 and 1.0 of the commanded frequency, rounded up (measured, a
/// search over the amplitude): roll shake frequency, then the limit on the pitch
/// axis and on the roll axis. The added line keeps the values' own times; a
/// stick that moved more would also report more values.
const ROLL_SHAKE_LIMITS: [(f64, f64, f64); 2] = [(10.0, 0.0031, 0.0051), (20.0, 0.013, 0.0165)];

/// With the pitch frequency at 0, a roll shake of 0.25 at 10 or 20 Hz shows no
/// line at its frequency on either axis larger than the limits in
/// [`ROLL_SHAKE_LIMITS`]: the largest amplitude between 0.9 and 1.0 of it stays
/// under 4 times the floor (2.6 at the most), and a line at the limit, added,
/// reaches 4. Measured limits: at 10 Hz 0.0030 of the axis on pitch and 0.0050
/// on roll; at 20 Hz 0.0128 and 0.0163. The owner's hand moved the roll axis
/// during these shakes, which raises its floor. The 10 Hz pitch shake at 0.25
/// moved the stick 0.0100, above both 10 Hz limits; the 16 and 24 Hz pitch
/// shakes moved it 0.0011 and 0.0051, below the 20 Hz limits, so a roll shake
/// of that size at 20 Hz could hide here.
#[test]
fn no_roll_shake_line_above_the_limit_with_the_pitch_frequency_at_0() {
    let log = load("ffb-shake-fast.log");
    let s = shakes(&log, SHAKE_ROLL, SHAKE_HZ_ROLL);
    assert_eq!(s.len(), 2);
    for (k, axis) in [PITCH, ROLL].into_iter().enumerate() {
        let pts = spread(&log, axis);
        for (s, lim) in s.iter().zip(ROLL_SHAKE_LIMITS) {
            assert_eq!(s.hz, lim.0);
            let (f, _, snr) = line(&Fit::new(&pts, s.from, s.to), s.hz);
            assert!(snr < 4.0, "axis {axis} at {} Hz: {f} Hz, {snr}", s.hz);
            let size = if k == 0 { lim.1 } else { lim.2 };
            for share in [0.9, 0.95, 0.98, 1.0] {
                for q in 0..8 {
                    let w = std::f64::consts::TAU * share * s.hz;
                    let ph = std::f64::consts::FRAC_PI_4 * f64::from(q);
                    let added: Vec<(f64, f64)> = pts
                        .iter()
                        .map(|&(t, x)| (t, x + size * (w * t + ph).sin()))
                        .collect();
                    let (f, _, snr) = line(&Fit::new(&added, s.from, s.to), s.hz);
                    assert!(
                        snr >= 4.0,
                        "axis {axis}, {} Hz, {share}, phase {q}: {f} Hz, {snr}",
                        s.hz
                    );
                }
            }
        }
    }
}

/// The frames of `from..=to` in which DCS sent `axis` a value: bursts of all
/// axes' values, and those of `axis`, and the longest time with no value of
/// `axis`, s.
fn frames_with_values(log: &Log, axis: i32, from: f64, to: f64) -> (usize, usize, f64) {
    let bursts = |t: &[f64]| {
        t.windows(2).filter(|w| w[1] - w[0] > 0.002).count() + usize::from(!t.is_empty())
    };
    let all: Vec<f64> = log
        .axes
        .iter()
        .filter(|a| a.0 >= from && a.0 <= to)
        .map(|a| a.0)
        .collect();
    let mut sorted = all.clone();
    sorted.sort_by(f64::total_cmp);
    let mine: Vec<f64> = log
        .axes
        .iter()
        .filter(|a| a.1 == axis && a.0 >= from && a.0 <= to)
        .map(|a| a.0)
        .collect();
    let mut edges = vec![from];
    edges.extend(&mine);
    edges.push(to);
    let gap = edges.windows(2).map(|w| w[1] - w[0]).fold(0.0, f64::max);
    (bursts(&sorted), bursts(&mine), gap)
}

/// Under each pitch shake, even the 16 Hz one that moved it 0.0011 of the axis,
/// DCS sent a pitch value in every frame of the shake (284 to 286 frames, no gap
/// of 0.034 s or more). Under the roll shakes, neither axis had a value in most
/// frames: pitch in 105 and 32 frames, roll in 136 and 72, each with a gap of
/// 0.93 s or more. If DCS sends a value only when the device's reading changes,
/// as these counts suggest but nothing here proves \[unverified\]: DCS also sent
/// values equal to the one before (`types.rs`), then neither axis moved by one
/// step of its reading for those gaps, and no roll shake moved the stick.
#[test]
fn a_shaken_axis_reports_every_frame_and_neither_axis_does_in_the_roll_shakes() {
    for file in ["ffb-shake-slow.log", "ffb-shake-fast.log"] {
        let log = load(file);
        for s in shakes(&log, SHAKE_PITCH, SHAKE_HZ_PITCH) {
            let (frames, pitch, gap) = frames_with_values(&log, PITCH, s.from, s.to);
            assert!(
                frames >= 280 && pitch == frames,
                "{file} {} Hz: {pitch} of {frames}",
                s.hz
            );
            assert!(gap < 0.034, "{file} {} Hz: {gap}", s.hz);
        }
    }
    let log = load("ffb-shake-fast.log");
    for s in shakes(&log, SHAKE_ROLL, SHAKE_HZ_ROLL) {
        for axis in [PITCH, ROLL] {
            let (_, n, gap) = frames_with_values(&log, axis, s.from, s.to);
            assert!(n < 140, "axis {axis} at {} Hz: {n} frames", s.hz);
            assert!(gap > 0.9, "axis {axis} at {} Hz: {gap}", s.hz);
        }
    }
}
