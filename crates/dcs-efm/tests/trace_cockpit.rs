//! What DCS 2.9.34 passes the cockpit's draw-argument export when the aircraft's
//! cockpit names a shape, and which parameters it reads when the aircraft's Lua has
//! sound tables (whether DCS loaded them is not shown): `fixtures/dcs/cockpit.log`, a `probe-hot-lift` spawn of the probe
//! (cockpit shape `Cockpit_Su-25T`, silent rotor and engine sounds), in cockpit
//! view, tipped about 0.7 rad in bank.

use std::collections::BTreeSet;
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

/// The `(array, size)` of each cockpit draw call, as logged.
fn cockpit_arrays(calls: &[Call]) -> BTreeSet<(String, usize)> {
    calls
        .iter()
        .filter(|c| c.export == Export::SetFc3CockpitDrawArgsV2)
        .map(|c| {
            let array = match c.arg("array").unwrap() {
                Value::Null => "~".to_string(),
                Value::Ptr => "*".to_string(),
                v => panic!("{v:?}"),
            };
            (array, c.arg("size").and_then(Value::usize).unwrap())
        })
        .collect()
}

#[test]
fn a_cockpit_shape_gets_an_array_and_the_same_64_param_ids_with_sound_tables() {
    let all = calls("cockpit.log");

    // With a cockpit shape, every cockpit call gets an array of 1024, on both
    // threads. With none, in DCS 2.9.33 (`hot-lift.log`), every call got a null
    // array of 0; whether the shape or the build makes the difference is not shown.
    let cockpit: Vec<&Call> = all
        .iter()
        .filter(|c| c.export == Export::SetFc3CockpitDrawArgsV2)
        .collect();
    assert!(cockpit.len() > 100);
    assert_eq!(
        cockpit_arrays(&all),
        BTreeSet::from([("*".to_string(), 1024)])
    );
    let threads: BTreeSet<u32> = cockpit.iter().map(|c| c.thread).collect();
    assert_eq!(threads, BTreeSet::from([1, 2]));
    assert_eq!(
        cockpit_arrays(&calls("hot-lift.log")),
        BTreeSet::from([("~".to_string(), 0)])
    );

    // DCS writes nothing into the cockpit array: in the marker spawn of `draw.log`
    // (the second spawn), where the probe writes 0.25 to every entry after each
    // call, no cockpit call finds an entry changed.
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/dcs/draw.log");
    let draw = parse(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let (mut spawn, mut marker_calls, mut cockpit_d) = (0, 0, 0);
    for l in &draw {
        match l {
            Line::Header(_) => spawn += 1,
            Line::Call(c) if spawn == 2 && c.export == Export::SetFc3CockpitDrawArgsV2 => {
                assert!(matches!(c.arg("array"), Some(Value::Ptr)));
                marker_calls += 1;
            }
            Line::DrawArgs { export, .. } if *export == Export::SetFc3CockpitDrawArgsV2 => {
                cockpit_d += 1;
            }
            _ => {}
        }
    }
    assert_eq!((marker_calls, cockpit_d), (174, 0));

    // The parameter ids read are the same 64 as in `hot-lift.log` (DCS 2.9.33, no
    // sound tables), in another build, so this does not show that sound tables add
    // no reads in one build.
    let ids = |calls: &[Call]| -> BTreeSet<u32> {
        calls
            .iter()
            .filter(|c| c.export == Export::GetParam)
            .map(|c| c.arg("param_enum").and_then(Value::u32).unwrap())
            .collect()
    };
    let got = ids(&all);
    assert_eq!(got.len(), 64);
    assert_eq!(got, ids(&calls("hot-lift.log")));
}
