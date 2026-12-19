//! What DCS 2.9.34 passes an EFM through `ed_fm_on_damage` when explosions hit
//! the aircraft: `fixtures/dcs/damage.log`, a `probe-hot-damage` spawn of the
//! probe, cut to the frames around each frame with `ed_fm_on_damage` calls; and
//! `fixtures/dcs/detach.log`, a `probe-hot-detach` spawn in which the tail cell
//! fails and the probe lives; and `fixtures/dcs/detach-fixed.log` with
//! `detach-fixed-tail.txt`, a `probe-hot-detach-fixed` spawn of a type with no
//! damage-model errors, in which the tail detaches and the probe lives.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use dcs_efm::Export;
use dcs_efm::replay::{Call, Line, Value, parse};

fn calls(name: &str) -> Vec<Call> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/dcs")
        .join(name);
    let log = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    parse(&log)
        .unwrap()
        .into_iter()
        .filter_map(|l| match l {
            Line::Call(c) => Some(c),
            _ => None,
        })
        .collect()
}

/// `(frame, element, element_integrity_factor)` of each `ed_fm_on_damage` call.
fn damage(calls: &[Call]) -> Vec<(u64, i32, f64)> {
    calls
        .iter()
        .filter(|c| c.export == Export::OnDamage)
        .map(|c| {
            (
                c.frame,
                c.arg("element").and_then(Value::i32).unwrap(),
                c.arg("element_integrity_factor")
                    .and_then(Value::f64)
                    .unwrap(),
            )
        })
        .collect()
}

#[test]
fn dcs_sends_damage_as_element_and_factor_in_three_frames() {
    let all = calls("damage.log");
    let d = damage(&all);
    assert_eq!(d.len(), 44);

    // Three frames, 366 and 367 frames apart (2.2 s at dt 0.006), all on the main
    // thread. Which of the mission's explosions each frame answers is not in the log.
    let mut per_frame: BTreeMap<u64, usize> = BTreeMap::new();
    for &(f, _, _) in &d {
        *per_frame.entry(f).or_default() += 1;
    }
    assert_eq!(
        per_frame.into_iter().collect::<Vec<_>>(),
        [(51572, 14), (51938, 16), (52305, 14)]
    );
    assert!(
        all.iter()
            .filter(|c| c.export == Export::OnDamage)
            .all(|c| c.thread == 1)
    );

    // The elements: DCS's cell ids, all below 136. Some are not in the probe's
    // `Damage` table (4, 5, 10, 12, 45, 46, 56, 57, 82), and some cells of the
    // table never came (0, 65, 83, 84, 85).
    let elements: BTreeSet<i32> = d.iter().map(|&(_, e, _)| e).collect();
    assert_eq!(
        elements.into_iter().collect::<Vec<_>>(),
        [3, 4, 5, 9, 10, 11, 12, 45, 46, 55, 56, 57, 63, 82]
    );

    // The factor runs from 0 to 7, with fractions and values above 1. Each value
    // is a `float` widened to `double`.
    let (lo, hi) = d.iter().fold((f64::MAX, f64::MIN), |(lo, hi), &(_, _, v)| {
        (lo.min(v), hi.max(v))
    });
    assert_eq!((lo, hi), (0.0, 7.0));
    assert!(d.iter().any(|&(_, _, v)| v.fract() != 0.0));
    assert!(d.iter().any(|&(_, _, v)| v > 1.0));
    assert!(d.iter().all(|&(_, _, v)| f64::from(v as f32) == v));

    // Every value is a multiple of 1/160, to `float` precision.
    assert!(d.iter().all(|&(_, _, v)| {
        let n = v * 160.0;
        (n - n.round()).abs() < 1e-4
    }));

    // The cells of the probe's `Damage` table (3, 9, 11, 55, 63) stay in 0..=1,
    // never rise, and end at 0. Some of the other elements rise above 1.
    let table = [3, 9, 11, 55, 63];
    assert!(
        d.iter()
            .filter(|(_, e, _)| table.contains(e))
            .all(|&(_, _, v)| (0.0..=1.0).contains(&v))
    );
    for e in table {
        let v: Vec<f64> = d.iter().filter(|x| x.1 == e).map(|x| x.2).collect();
        assert!(v.windows(2).all(|w| w[1] <= w[0]), "{e}: {v:?}");
        assert_eq!(*v.last().unwrap(), 0.0, "{e}");
    }
    assert!(
        d.iter()
            .filter(|(_, e, _)| !table.contains(e))
            .any(|&(_, _, v)| v > 1.0)
    );

    // Outside the table, a factor can rise between frames: element 10 goes from
    // 2.6 to 6.925 to 7 (the only one to reach 7), element 45 from 2.6 to 4.075 to
    // 0.5625. A cell can arrive twice in one frame with the same value.
    // Rounded to 1e-6: the values are not the nearest `float` to these decimals.
    let of = |e: i32| -> Vec<f64> {
        d.iter()
            .filter(|&&(_, el, _)| el == e)
            .map(|&(_, _, v)| (v * 1e6).round() / 1e6)
            .collect()
    };
    assert_eq!(of(10), [2.6, 6.925, 7.0]);
    assert_eq!(of(45), [2.6, 4.075, 0.5625]);
    assert_eq!(of(63), [0.48125, 0.0, 0.0]);

    // The third frame destroyed the probe: DCS called `ed_fm_release` in that
    // frame, with no `ed_fm_simulate` after the last damage call.
    let last = all
        .iter()
        .rposition(|c| c.export == Export::OnDamage)
        .unwrap();
    assert_eq!(
        all[last + 1..].iter().map(|c| c.export).collect::<Vec<_>>(),
        [Export::Release]
    );
    assert_eq!(all[last + 1].frame, 52305);
}

#[test]
fn dcs_removes_no_mass_through_the_damage_and_the_tail_falls_only_at_the_end() {
    let all = calls("damage.log");
    let d = damage(&all);

    // The probe pushes no mass change: every `ed_fm_change_mass` returns false.
    assert!(
        all.iter()
            .filter(|c| c.export == Export::ChangeMass)
            .all(|c| c.out("ret").and_then(Value::bool_byte) == Some(0))
    );

    // DCS reports the same mass in every `ed_fm_set_current_mass_state` of the cut,
    // before and after the first two bursts; the last report is in the frame before
    // the third.
    let mass: Vec<(u64, f64)> = all
        .iter()
        .filter(|c| c.export == Export::SetCurrentMassState)
        .map(|c| (c.frame, c.arg("mass").and_then(Value::f64).unwrap()))
        .collect();
    assert!(mass.iter().all(|&(_, m)| m == 1000.0), "{mass:?}");
    assert_eq!(mass.last().map(|m| m.0), Some(52304));

    // The tail cell (55), the probe's only droppable cell, reached 0 only in the
    // last burst, and no mass report follows that burst: the spawn ended in the
    // same frame. So the trace cannot show whether a detach removes mass.
    let tail: Vec<(u64, f64)> = d.iter().filter(|x| x.1 == 55).map(|x| (x.0, x.2)).collect();
    assert_eq!(tail.first(), Some(&(51572, 1.0)));
    assert!(tail.iter().filter(|x| x.1 == 0.0).all(|x| x.0 == 52305));
    assert!(tail.contains(&(52305, 0.0)));
    let last_damage = all
        .iter()
        .rposition(|c| c.export == Export::OnDamage)
        .unwrap();
    assert!(
        all[last_damage..]
            .iter()
            .all(|c| c.export != Export::SetCurrentMassState)
    );
}

#[test]
fn dcs_removes_no_mass_when_the_tail_cell_fails_and_the_aircraft_lives() {
    // `fixtures/dcs/detach.log`: a `probe-hot-detach` spawn of `efm-probe-detach`
    // on DCS's `MI-24W` shape, level, with a weak TAIL cell (55) and five blasts
    // of rising power at a zone meant for the tail boom.
    let all = calls("detach.log");
    let d = damage(&all);
    let start = all.iter().find(|c| c.export == Export::Configure).unwrap();

    // `ed_fm_on_damage` in eight frames: three before the first blast, then one
    // per blast, about 2.2 s apart.
    let mut per_frame: BTreeMap<u64, usize> = BTreeMap::new();
    for &(f, _, _) in &d {
        *per_frame.entry(f - start.frame).or_default() += 1;
    }
    assert_eq!(
        per_frame.into_iter().collect::<Vec<_>>(),
        [
            (31, 2),
            (134, 1),
            (171, 1),
            (997, 20),
            (1364, 20),
            (1731, 21),
            (2097, 19),
            (2464, 19)
        ]
    );

    // The TAIL cell is 1 after the first two blasts and 0, twice, at the third
    // (1,731 frames, 10.4 s, after the configure); later calls do not list it.
    let tail: Vec<(u64, f64)> = d
        .iter()
        .filter(|x| x.1 == 55)
        .map(|x| (x.0 - start.frame, x.2))
        .collect();
    assert_eq!(tail, [(997, 1.0), (1364, 1.0), (1731, 0.0), (1731, 0.0)]);

    // The probe lives: DCS keeps calling `ed_fm_simulate` to the frame before its
    // `ed_fm_release`, 6,802 frames (40.8 s) after the configure, and the probe is
    // still level (bank 0.016 rad) at the last kept frame before it.
    let release = all.iter().find(|c| c.export == Export::Release).unwrap();
    assert_eq!(release.frame - start.frame, 6802);
    let last_sim = all
        .iter()
        .rev()
        .find(|c| c.export == Export::Simulate)
        .unwrap();
    assert_eq!(last_sim.frame - start.frame, 6790);
    let last_body = all
        .iter()
        .rev()
        .find(|c| c.export == Export::SetCurrentStateBodyAxis)
        .unwrap();
    let roll = last_body.arg("roll").and_then(Value::f64).unwrap();
    assert!((roll - 0.016).abs() < 0.001, "{roll}");

    // DCS reports 1000 kg in every `ed_fm_set_current_mass_state` of the cut,
    // before and after the tail cell fails, to the end; the probe pushes no mass
    // change.
    let mass: Vec<(u64, f64)> = all
        .iter()
        .filter(|c| c.export == Export::SetCurrentMassState)
        .map(|c| {
            (
                c.frame - start.frame,
                c.arg("mass").and_then(Value::f64).unwrap(),
            )
        })
        .collect();
    assert_eq!(mass.len(), 38);
    assert!(mass.iter().all(|&(_, m)| m == 1000.0), "{mass:?}");
    assert!(mass.iter().any(|&(f, _)| f > 1731 + 1000));
    assert!(
        all.iter()
            .filter(|c| c.export == Export::ChangeMass)
            .all(|c| c.out("ret").and_then(Value::bool_byte) == Some(0)
                && c.arg("delta_mass").and_then(Value::f64) == Some(0.0))
    );
}

/// The `EFMPROBE TAIL` lines of `detach-fixed-tail.txt` as (script time in ms,
/// draw argument 81, `Unit:getLife()`).
fn tail_lines() -> Vec<(u64, f64, f64)> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/dcs/detach-fixed-tail.txt");
    let text = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    text.lines()
        .map(|l| {
            let field = |key: &str| -> f64 {
                l.split_whitespace()
                    .find_map(|w| w.strip_prefix(key))
                    .unwrap_or_else(|| panic!("{key} in {l}"))
                    .parse()
                    .unwrap()
            };
            (
                (field("t=") * 1000.0).round() as u64,
                field("arg81="),
                field("life="),
            )
        })
        .collect()
}

#[test]
fn dcs_removes_no_mass_when_the_tail_detaches_from_a_type_with_no_damage_errors() {
    // `fixtures/dcs/detach-fixed.log`: a `probe-hot-detach-fixed` spawn of
    // `efm-probe-fixed-detach` on DCS's `MI-24W` shape, whose damage table DCS
    // accepts, with the weak TAIL cell (55) of `detach.log` and `args = {81}` on it.
    // `detach-fixed-tail.txt`: the mission script's `dcs.log` lines, one per second.
    let all = calls("detach-fixed.log");
    let d = damage(&all);
    let start = all.iter().find(|c| c.export == Export::Configure).unwrap();
    let rel = |f: u64| f - start.frame;

    // `ed_fm_on_damage` in eight frames: three before the first blast, then one
    // per blast, 350-367 frames apart.
    let mut per_frame: BTreeMap<u64, usize> = BTreeMap::new();
    for &(f, _, _) in &d {
        *per_frame.entry(rel(f)).or_default() += 1;
    }
    assert_eq!(
        per_frame.into_iter().collect::<Vec<_>>(),
        [
            (31, 2),
            (134, 1),
            (171, 1),
            (997, 20),
            (1364, 20),
            (1714, 21),
            (2081, 17),
            (2447, 17)
        ]
    );

    // The TAIL cell is 1 after the first two blasts and 0, twice, at the third;
    // later calls do not list it.
    let tail: Vec<(u64, f64)> = d
        .iter()
        .filter(|x| x.1 == 55)
        .map(|x| (rel(x.0), x.2))
        .collect();
    assert_eq!(tail, [(997, 1.0), (1364, 1.0), (1714, 0.0), (1714, 0.0)]);

    // The script reads draw argument 81 as 0 and life 9 to script time 10 s, and
    // 81 as 1 and life 4 from 11 s on. The script line at time 20 + 6 (n - 1) ms
    // falls in frame n after the configure: the 20 ms lead of `contact-fixed.log`,
    // flown earlier in the same DCS run. Here the lines' `dcs.log` time stamps,
    // set against the probe's clock by that run's `EFMPROBE AIR` lines, put each
    // within 3 frames of it. So the change falls in frames 1,662-1,834 (1,665-1,831
    // widened by those 3 frames), and the only damage frame there is the third
    // blast's.
    let lines = tail_lines();
    assert_eq!(lines.len(), 32);
    let frame_of = |ms: u64| (ms - 20) / 6 + 1;
    let before: Vec<_> = lines.iter().filter(|l| l.1 == 0.0).collect();
    let after: Vec<_> = lines.iter().filter(|l| l.1 == 1.0).collect();
    assert_eq!(before.len() + after.len(), lines.len());
    assert!(before.iter().all(|l| l.0 <= 10_000 && l.2 == 9.0));
    assert!(after.iter().all(|l| l.0 >= 11_000 && l.2 == 4.0));
    let (lo, hi) = (frame_of(10_000) - 3, frame_of(11_000) + 3);
    assert_eq!((lo, hi), (1661, 1834));
    let in_window: Vec<u64> = d
        .iter()
        .map(|x| rel(x.0))
        .filter(|&f| f > lo && f <= hi)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    assert_eq!(in_window, [1714]);

    // DCS writes 81 = 1 into the `ed_fm_set_draw_args_v2` array in the frame after
    // the third blast, and in no kept frame before it.
    let log = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/dcs/detach-fixed.log"),
    )
    .unwrap();
    let arg81: Vec<(u64, f32)> = parse(&log)
        .unwrap()
        .into_iter()
        .filter_map(|l| match l {
            Line::DrawArgs { frame, entries, .. } => entries
                .iter()
                .find(|e| e.0 == 81)
                .map(|e| (rel(frame), e.1)),
            _ => None,
        })
        .collect();
    assert_eq!(arg81, [(1715, 1.0)]);

    // The probe lives: DCS releases it 5,421 frames (32.5 s) after the configure,
    // and it is level (bank 0.016 rad) at the last kept frame before that.
    let release = all.iter().find(|c| c.export == Export::Release).unwrap();
    assert_eq!(rel(release.frame), 5421);
    let last_body = all
        .iter()
        .rev()
        .find(|c| c.export == Export::SetCurrentStateBodyAxis)
        .unwrap();
    assert_eq!(rel(last_body.frame), 5353);
    let roll = last_body.arg("roll").and_then(Value::f64).unwrap();
    assert!((roll - 0.016).abs() < 0.001, "{roll}");

    // DCS reports the same mass, CG and inertia in every
    // `ed_fm_set_current_mass_state` of the cut, in the frames around the third
    // blast and to 3,639 frames (21.8 s) after it. The probe pushes no change:
    // each `ed_fm_change_mass` has a zero mass and returns false, so DCS calls it
    // once per frame.
    let mass: Vec<(u64, Vec<f64>)> = all
        .iter()
        .filter(|c| c.export == Export::SetCurrentMassState)
        .map(|c| {
            (
                rel(c.frame),
                c.args.iter().map(|(_, v)| v.f64().unwrap()).collect(),
            )
        })
        .collect();
    assert_eq!(mass.len(), 37);
    assert!(
        mass.iter()
            .all(|(_, m)| m == &[1000.0, 0.0, 0.0, 0.0, 2000.0, 10000.0, 10000.0]),
        "{mass:?}"
    );
    for f in [1712, 1713, 1714, 1715, 1716, 1717, 1718, 5353] {
        assert!(mass.iter().any(|m| m.0 == f), "{f}");
    }
    let change: Vec<&Call> = all
        .iter()
        .filter(|c| c.export == Export::ChangeMass)
        .collect();
    assert!(change.iter().all(|c| {
        c.out("ret").and_then(Value::bool_byte) == Some(0)
            && c.arg("delta_mass").and_then(Value::f64) == Some(0.0)
    }));
    let frames: BTreeSet<u64> = change.iter().map(|c| c.frame).collect();
    assert_eq!(frames.len(), change.len());
}
