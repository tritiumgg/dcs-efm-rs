//! What DCS 2.9.34.31370 reports on the probe's three posts on the `MI-24W` shape,
//! and how it throws the probe up at a ground spawn:
//!
//! - `fixtures/dcs/fixed-hot.log`: `probe-hot-fixed`, a hot start of
//!   `efm-probe-fixed`, whose damage table lists every cell of the shape's collision
//!   shell and whose posts each name a position (`pos`) and their wheel cell
//!   (`collision_shell_name`). The probe adds no force.
//! - `fixtures/dcs/refuel-stop.log`: `probe-cold-refuel`, a parked cold start of
//!   `efm-probe`, whose posts name a wheel cell (`damage_element`) but no position
//!   or shell cell, and whose damage table lacks cell 60 (`PWD`).
//! - `fixtures/dcs/contact.log`: `probe-hot-contact`, a hot start of `efm-probe`
//!   with the probe's contact profile, which pushes up with half the weight from
//!   the first frame.
//!
//! Frames count from the spawn's `ed_fm_configure`.

use std::path::Path;

use dcs_efm::Export;
use dcs_efm::replay::{Call, Line, parse};

/// The probe's mass in every fixture, kg (a test value of its Lua).
const MASS: f64 = 1000.0;
/// DCS's step in these fixtures, s.
const DT: f64 = 0.006;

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

/// Each `ed_fm_suspension_feedback` call as `(frame, post, nine values)`.
fn posts(calls: &[Call]) -> Vec<(u64, i32, [f64; 9])> {
    calls
        .iter()
        .filter(|c| c.export == Export::SuspensionFeedback)
        .map(|c| {
            let idx = c.arg("idx").unwrap().i32().unwrap();
            let mut v = [0.0; 9];
            for (o, (_, x)) in v.iter_mut().zip(&c.args[1..]) {
                *o = x.f64().unwrap();
            }
            (c.frame, idx, v)
        })
        .collect()
}

/// The post report of one post in one frame.
fn post(p: &[(u64, i32, [f64; 9])], frame: u64, idx: i32) -> [f64; 9] {
    p.iter()
        .find(|q| q.0 == frame && q.1 == idx)
        .unwrap_or_else(|| panic!("frame {frame}, post {idx}"))
        .2
}

/// Each frame's `ed_fm_set_current_state` as `(frame, CG height above the
/// ground, up speed)`, m and m/s.
fn states(calls: &[Call]) -> Vec<(u64, f64, f64)> {
    let mut h = None;
    let mut out = Vec::new();
    for c in calls {
        match c.export {
            Export::SetSurface => h = Some(num(c, "h")),
            Export::SetCurrentState if c.frame > 0 => {
                out.push((c.frame, num(c, "py") - h.unwrap(), num(c, "vy")));
            }
            _ => {}
        }
    }
    out
}

fn state(s: &[(u64, f64, f64)], frame: u64) -> (f64, f64) {
    let x = s.iter().find(|x| x.0 == frame).unwrap();
    (x.1, x.2)
}

#[test]
fn the_fixed_type_rests_on_its_nose_post_only_as_the_old_type_did() {
    let fixed = calls("fixed-hot.log");
    let p = posts(&fixed);
    let s = states(&fixed);

    // The kept frames at rest: every 100th frame from 600 to 4,800 (3.6-28.8 s),
    // each with up speed 0.
    let rest: Vec<u64> = s.iter().filter(|x| x.0 >= 600).map(|x| x.0).collect();
    assert_eq!(rest, (600..=4800).step_by(100).collect::<Vec<_>>());
    for &f in &rest {
        assert_eq!(state(&s, f).1, 0.0, "frame {f}");
        // The nose post (post 0) carries 3,264.6 N up, about a third of the
        // weight, at a fixed point; the main posts report all nine values 0.
        let nose = post(&p, f, 0);
        assert_eq!(
            &nose[..2],
            [216.632_043_758_385_15, 3_264.562_874_791_239_7]
        );
        assert!((-24.1..-23.9).contains(&nose[2]), "frame {f}: {}", nose[2]);
        assert_eq!(
            &nose[3..],
            [
                2.436_849_437_829_934,
                -1.237_405_811_741_103_3,
                -0.000_982_662_460_967_204_1,
                0.0,
                0.172_246_999_789_217_7,
                0.0
            ]
        );
        assert_eq!(post(&p, f, 1), [0.0; 9], "frame {f}");
        assert_eq!(post(&p, f, 2), [0.0; 9], "frame {f}");
    }
    let share = 3_264.562_874_791_239_7 / (MASS * dcs_efm::axes::G);
    assert!((0.33..0.34).contains(&share), "{share}");

    // The old type, parked cold: the same split, within 1 % on the nose post.
    let old = posts(&calls("refuel-stop.log"));
    let old_nose = old.iter().find(|q| q.0 > 1 && q.1 == 0).unwrap().2[1];
    assert_eq!(old_nose, 3_285.744_708_393_039_7);
    assert!((old_nose / 3_264.562_874_791_239_7 - 1.0).abs() < 0.01);
    assert!(old.iter().all(|q| q.1 == 0 || q.2 == [0.0; 9]));
}

#[test]
fn the_fixed_type_is_thrown_up_at_the_spawn_by_its_nose_post_as_the_old_type_was() {
    let fixed = calls("fixed-hot.log");
    let p = posts(&fixed);
    let s = states(&fixed);

    // Frame 1: the CG 0.95 m above the ground, every post all nine values 0.
    let (h1, v1) = state(&s, 1);
    assert!((h1 - 0.9498).abs() < 1e-4, "{h1}");
    for idx in 0..3 {
        assert_eq!(post(&p, 1, idx), [0.0; 9]);
    }
    // Frames 2-11: the nose post, fully compressed (`struct_compression` 1),
    // pushes up from 100 kN down to 37 kN, and the probe climbs to 3.25 m/s; the
    // main posts report 0. From frame 12 the nose post reports no force.
    let mut last = f64::INFINITY;
    for f in 2..=11 {
        let nose = post(&p, f, 0);
        assert!(
            nose[1] > 37_000.0 && nose[1] < last,
            "frame {f}: {}",
            nose[1]
        );
        assert_eq!(nose[7], 1.0, "frame {f}");
        last = nose[1];
        assert_eq!(post(&p, f, 1), [0.0; 9]);
        assert_eq!(post(&p, f, 2), [0.0; 9]);
    }
    assert_eq!(&post(&p, 12, 0)[..3], [0.0; 3]);
    let peak = s
        .iter()
        .filter(|x| x.0 <= 60)
        .max_by(|a, b| a.2.total_cmp(&b.2))
        .unwrap();
    assert_eq!(peak.0, 11);
    assert_eq!(peak.2, 3.248_148_488_656_601_4);

    // The old type in `contact.log`, from the same height, peaks in the same frame
    // at 3.54 m/s. The difference, 0.264 m/s, is about the contact profile's own
    // push of half the weight over the climb (0.294 m/s over ten steps), and the
    // nose post's push in frames 10 and 11 differs by under 1.5 %. So the throw by
    // the ground is about the same with and without the fixed type's changes.
    let contact = calls("contact.log");
    let cs = states(&contact);
    let (ch1, cv1) = state(&cs, 1);
    assert!((ch1 - h1).abs() < 1e-3, "{ch1}");
    let (_, cv11) = state(&cs, 11);
    assert!((cv11 - 3.5418).abs() < 1e-4, "{cv11}");
    assert!(state(&cs, 12).1 < cv11);
    let push = contact
        .iter()
        .find(|c| c.export == Export::AddLocalForce && c.frame == 1)
        .and_then(|c| c.out("y").and_then(|v| v.f64()))
        .unwrap();
    assert_eq!(push, MASS * dcs_efm::axes::G / 2.0);
    let own = 10.0 * DT * push / MASS;
    let gap = (cv11 - cv1) - (peak.2 - v1);
    assert!(gap > 0.85 * own && gap < own, "{gap} vs {own}");
    let cp = posts(&contact);
    for f in [10, 11] {
        let (a, b) = (post(&p, f, 0)[1], post(&cp, f, 0)[1]);
        assert!((a / b - 1.0).abs() < 0.015, "frame {f}: {a} vs {b}");
    }
}
