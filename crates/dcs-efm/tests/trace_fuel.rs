//! What DCS 2.9.34 passes `ed_fm_refueling_add_fuel` when the ground crew refuels
//! the aircraft: `fixtures/dcs/refuel.log`, a `probe-cold-refuel` spawn (parked at
//! Kutaisi, engines off, mission fuel 50 kg, a probe tipped about 0.7 rad in bank),
//! with a refuel requested by script through the ground-crew menu.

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
    // the configure to the end of the spawn: 2,338 in all, against a request of
    // about 150 kg to the 200 kg the probe holds at most.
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
