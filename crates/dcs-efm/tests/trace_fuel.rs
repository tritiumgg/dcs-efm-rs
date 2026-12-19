//! What DCS 2.9.34 passes `ed_fm_refueling_add_fuel` when the ground crew refuels
//! the aircraft, in four `probe-cold-refuel` and `probe-cold-refuel-half` spawns
//! (parked at Kutaisi, engines off, tank 200 kg), each with a refuel requested by
//! script through the ground-crew menu. The fuel slider is a percent of the tank,
//! and the dialog sends `slider / 100 * MaxFuelWeight` kg (ED's
//! `Scripts/UI/MissionResourcesDialog.lua`, read from ED's files):
//!
//! - `fixtures/dcs/refuel.log`: slider 100 % (200 kg), mission fuel 50 kg, a probe
//!   tipped about 0.7 rad in bank that answered `ed_fm_get_internal_fuel` with 0;
//! - `fixtures/dcs/refuel-stop.log`: slider 100 % (200 kg), mission fuel 50 kg, a
//!   level probe that answered with the mission's fuel plus every amount refueled;
//! - `fixtures/dcs/refuel-half.log`: slider 50 % (100 kg), mission fuel 50 kg, the
//!   same answer;
//! - `fixtures/dcs/refuel-half-scaled.log`: slider 50 % (100 kg), mission fuel
//!   60 kg, a probe that answered with the mission's fuel plus half of every amount.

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

fn f(c: &Call, name: &str) -> f64 {
    c.arg(name)
        .or_else(|| c.out(name))
        .and_then(Value::f64)
        .unwrap()
}

#[test]
fn dcs_adds_fuel_in_steps_of_two_while_the_dll_reports_none() {
    let all = calls("refuel.log");
    let start = all.iter().find(|c| c.export == Export::Configure).unwrap();

    // The mission's fuel arrives once, before the start.
    let set: Vec<f64> = all
        .iter()
        .filter(|c| c.export == Export::SetInternalFuel)
        .map(|c| f(c, "fuel"))
        .collect();
    assert_eq!(set, [50.0]);

    // The request: the radio menu (179), F8 ground crew (973), F1 rearm and refuel
    // (966), as key commands, 2,030, 2,661 and 3,291 frames after the configure.
    let menu: Vec<(u64, i32)> = all
        .iter()
        .filter(|c| c.export == Export::SetCommand)
        .filter_map(|c| {
            let id = c.arg("command").and_then(Value::i32).unwrap();
            [179, 973, 966]
                .contains(&id)
                .then_some((c.frame - start.frame, id))
        })
        .collect();
    assert_eq!(menu, [(2030, 179), (2661, 973), (3291, 966)]);

    // 1,169 calls of 2.0 each, one per 16 or 17 frames, from 6,230 frames after
    // the configure to the end of the spawn: 2,338 in all, against the 150 kg
    // needed to fill the 200 kg tank.
    let add: Vec<(u64, f64)> = all
        .iter()
        .filter(|c| c.export == Export::RefuelingAddFuel)
        .map(|c| (c.frame - start.frame, f(c, "fuel")))
        .collect();
    assert_eq!(add.len(), 1169);
    assert!(add.iter().all(|&(_, v)| v == 2.0));
    assert_eq!(add.iter().map(|a| a.1).sum::<f64>(), 2338.0);
    assert_eq!(add[0].0, 6230);
    assert!(add.windows(2).all(|w| matches!(w[1].0 - w[0].0, 16 | 17)));
    let release = all.iter().find(|c| c.export == Export::Release).unwrap();
    assert!(release.frame - start.frame - add.last().unwrap().0 <= 17);

    // The probe of this recording, built from commit cff7e5f, answered
    // `ed_fm_get_internal_fuel` with 0 (the default), so DCS saw
    // no fuel rise; and DCS's own mass did not change. Both rest on the frames the
    // cut keeps (the raw log samples the rest).
    let fuel: Vec<f64> = all
        .iter()
        .filter(|c| c.export == Export::GetInternalFuel)
        .map(|c| f(c, "ret"))
        .collect();
    assert_eq!(fuel, [0.0; 3]);
    let mass: Vec<f64> = all
        .iter()
        .filter(|c| c.export == Export::SetCurrentMassState)
        .map(|c| f(c, "mass"))
        .collect();
    assert_eq!(mass, [1000.0; 5]);
}

#[test]
fn dcs_adds_148_in_steps_of_two_and_stops_when_the_dll_reports_198() {
    let all = calls("refuel-stop.log");
    let start = all.iter().find(|c| c.export == Export::Configure).unwrap();
    let rel = |c: &Call| c.frame - start.frame;

    let set: Vec<f64> = all
        .iter()
        .filter(|c| c.export == Export::SetInternalFuel)
        .map(|c| f(c, "fuel"))
        .collect();
    assert_eq!(set, [50.0]);

    // The same request as in `refuel.log`, 1,946, 2,579 and 3,212 frames after
    // the configure.
    let menu: Vec<(u64, i32)> = all
        .iter()
        .filter(|c| c.export == Export::SetCommand)
        .filter_map(|c| {
            let id = c.arg("command").and_then(Value::i32).unwrap();
            [179, 973, 966].contains(&id).then_some((rel(c), id))
        })
        .collect();
    assert_eq!(menu, [(1946, 179), (2579, 973), (3212, 966)]);

    // 74 calls of 2.0 each, one per 16 or 17 frames, 6,154 to 7,370 frames after
    // the configure: 148 in all, against the 150 kg needed to fill the 200 kg tank.
    let add: Vec<(u64, f64)> = all
        .iter()
        .filter(|c| c.export == Export::RefuelingAddFuel)
        .map(|c| (rel(c), f(c, "fuel")))
        .collect();
    assert_eq!(add.len(), 74);
    assert!(add.iter().all(|&(_, v)| v == 2.0));
    assert_eq!(add.iter().map(|a| a.1).sum::<f64>(), 148.0);
    assert_eq!((add[0].0, add[73].0), (6154, 7370));
    assert!(add.windows(2).all(|w| matches!(w[1].0 - w[0].0, 16 | 17)));

    // The probe's answer, in the kept frames: 50 until the first call, then 12
    // more per 100 frames, and 198 (50 + 148) from the first kept frame after the
    // last call to the end of the spawn, 28,300 frames later, with no call. So DCS
    // stopped once the reported fuel reached 198 of a 200 kg maximum.
    let fuel: Vec<(u64, f64)> = all
        .iter()
        .filter(|c| c.export == Export::GetInternalFuel)
        .map(|c| (rel(c), f(c, "ret")))
        .collect();
    assert_eq!(fuel.first(), Some(&(1, 50.0)));
    assert!(fuel.iter().filter(|x| x.0 < add[0].0).all(|x| x.1 == 50.0));
    let after: Vec<(u64, f64)> = fuel.iter().copied().filter(|x| x.0 > add[73].0).collect();
    assert_eq!(after, [(7400, 198.0), (7500, 198.0), (35700, 198.0)]);
    let release = all.iter().find(|c| c.export == Export::Release).unwrap();
    assert_eq!(rel(release), 35707);

    // DCS's mass stayed 1000 kg, and the probe pushed no mass change.
    assert!(
        all.iter()
            .filter(|c| c.export == Export::SetCurrentMassState)
            .all(|c| f(c, "mass") == 1000.0)
    );
    assert!(
        all.iter()
            .filter(|c| c.export == Export::ChangeMass)
            .all(|c| c.out("ret").and_then(Value::bool_byte) == Some(0))
    );
}

/// From a spawn with one refuel request: the `ed_fm_set_internal_fuel` amounts
/// (`set`), and, in frames after the configure, the menu commands 179, 973 and
/// 966 (`menu`), the `ed_fm_refueling_add_fuel` calls (`add`), the probe's fuel
/// reports in the kept frames (`fuel`) and the `ed_fm_release` (`release`).
struct Refuel {
    set: Vec<f64>,
    menu: Vec<(u64, i32)>,
    add: Vec<(u64, f64)>,
    fuel: Vec<(u64, f64)>,
    release: u64,
}

fn refuel(name: &str) -> Refuel {
    let all = calls(name);
    let start = all.iter().find(|c| c.export == Export::Configure).unwrap();
    let rel = |c: &Call| c.frame - start.frame;
    let of = |e: Export, arg: &str| -> Vec<(u64, f64)> {
        all.iter()
            .filter(|c| c.export == e)
            .map(|c| (rel(c), f(c, arg)))
            .collect()
    };
    Refuel {
        set: of(Export::SetInternalFuel, "fuel")
            .into_iter()
            .map(|x| x.1)
            .collect(),
        menu: all
            .iter()
            .filter(|c| c.export == Export::SetCommand)
            .filter_map(|c| {
                let id = c.arg("command").and_then(Value::i32).unwrap();
                [179, 973, 966].contains(&id).then_some((rel(c), id))
            })
            .collect(),
        add: of(Export::RefuelingAddFuel, "fuel"),
        fuel: of(Export::GetInternalFuel, "ret"),
        release: rel(all.iter().find(|c| c.export == Export::Release).unwrap()),
    }
}

#[test]
fn dcs_adds_48_and_stops_when_the_dll_reports_98_of_a_100_kg_request() {
    let r = refuel("refuel-half.log");
    assert_eq!(r.set, [50.0]);
    assert_eq!(r.menu, [(1743, 179), (2534, 973), (3325, 966)]);

    // 24 calls of 2.0 each, one per 16 or 17 frames, 8,046 to 8,429 frames after
    // the configure: 48 in all, against the 50 kg that the 100 kg request needs.
    assert_eq!(r.add.len(), 24);
    assert!(r.add.iter().all(|&(_, v)| v == 2.0));
    assert_eq!(r.add.iter().map(|a| a.1).sum::<f64>(), 48.0);
    assert_eq!((r.add[0].0, r.add[23].0), (8046, 8429));
    assert!(r.add.windows(2).all(|w| matches!(w[1].0 - w[0].0, 16 | 17)));

    // The probe's answer is 50 plus every amount: 50 before the first call, 98
    // from the first kept frame after the last call to the end of the spawn,
    // 10,959 frames later, with no call.
    let last = r.add[23].0;
    assert!(
        r.fuel
            .iter()
            .filter(|x| x.0 < r.add[0].0)
            .all(|x| x.1 == 50.0)
    );
    let after: Vec<(u64, f64)> = r.fuel.iter().copied().filter(|x| x.0 > last).collect();
    assert_eq!(after, [(8500, 98.0), (8600, 98.0), (19300, 98.0)]);
    assert_eq!(r.release, 19388);
}

#[test]
fn dcs_adds_74_and_stops_when_the_dll_reports_97_of_a_100_kg_request() {
    let r = refuel("refuel-half-scaled.log");
    assert_eq!(r.set, [60.0]);
    assert_eq!(r.menu, [(1754, 179), (2545, 973), (3336, 966)]);

    // 37 calls of 2.0 each, one per 16 or 17 frames, 7,331 to 7,931 frames after
    // the configure: 74 in all, more than the 40 kg that the request needs. So
    // DCS does not stop on the sum of what it sent.
    assert_eq!(r.add.len(), 37);
    assert!(r.add.iter().all(|&(_, v)| v == 2.0));
    assert_eq!(r.add.iter().map(|a| a.1).sum::<f64>(), 74.0);
    assert_eq!((r.add[0].0, r.add[36].0), (7331, 7931));
    assert!(r.add.windows(2).all(|w| matches!(w[1].0 - w[0].0, 16 | 17)));

    // The probe's answer is 60 plus half of every amount: 60 before the first
    // call, 97 (60 + 74 / 2) from the first kept frame after the last call to the
    // end of the spawn, 11,469 frames later, with no call.
    let last = r.add[36].0;
    assert!(
        r.fuel
            .iter()
            .filter(|x| x.0 < r.add[0].0)
            .all(|x| x.1 == 60.0)
    );
    let after: Vec<(u64, f64)> = r.fuel.iter().copied().filter(|x| x.0 > last).collect();
    assert_eq!(after, [(8012, 97.0), (8112, 97.0), (19312, 97.0)]);
    assert_eq!(r.release, 19400);
}

#[test]
fn dcs_stops_once_the_report_is_3_kg_or_less_under_the_request() {
    // For each spawn that stopped: the request in kg and the share of each amount
    // the probe reported. The gap is the request minus the report, before and
    // after the last call.
    let stops = [
        ("refuel-stop.log", 200.0, 1.0),
        ("refuel-half.log", 100.0, 1.0),
        ("refuel-half-scaled.log", 100.0, 0.5),
    ];
    let gaps: Vec<(f64, f64)> = stops
        .iter()
        .map(|&(name, request, share)| {
            let r = refuel(name);
            let after = r.fuel.last().unwrap().1;
            let rise = r.add.last().unwrap().1 * share;
            (request - (after - rise), request - after)
        })
        .collect();
    assert_eq!(gaps, [(4.0, 2.0), (4.0, 2.0), (4.0, 3.0)]);

    // So DCS called again at a gap of 4 kg and stopped at 3 kg or less: a margin
    // fixed in kg. A margin that is a share of the request does not fit: it would
    // be under 2 % (4 of 200 kept the calls going) and at least 3 % (3 of 100
    // stopped them). Every call was 2.0 and every tank 200 kg, so whether the
    // margin follows the call's amount or the tank is not shown.
    let r = refuel("refuel.log");
    assert!(r.fuel.iter().all(|x| x.1 == 0.0));
    assert_eq!(r.add.len(), 1169);
}
