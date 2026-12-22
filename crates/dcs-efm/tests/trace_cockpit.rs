//! What DCS 2.9.34 passes the cockpit's draw-argument export when the aircraft's
//! cockpit names a shape, and which parameters it reads when the aircraft's Lua has
//! sound tables (no log line shows whether DCS found their waves): `fixtures/dcs/cockpit.log`, a `probe-hot-lift` spawn of the probe
//! (cockpit shape `Cockpit_Su-25T`, silent rotor and engine sounds), in cockpit
//! view, tipped about 0.7 rad in bank. And what it passes when the cockpit's
//! `mainpanel_init.lua` names no shape: `fixtures/dcs/cockpit-noshape.log`, a
//! `probe-hot-noshape` spawn, in cockpit view and then in external view.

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
    // threads. With `shape_name = ""`, in DCS 2.9.33 (`hot-lift.log`), every call
    // got a null array of 0; which cockpit shape DCS loaded then is not logged, and
    // whether a loaded shape or the build makes the difference is not shown (see
    // the test below).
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

/// Session frames of the cockpit draw calls from `thread`.
fn cockpit_frames(calls: &[Call], thread: u32) -> BTreeSet<u64> {
    calls
        .iter()
        .filter(|c| c.export == Export::SetFc3CockpitDrawArgsV2 && c.thread == thread)
        .map(|c| c.frame)
        .collect()
}

#[test]
fn a_cockpit_that_names_no_shape_gets_the_same_array() {
    // `efm-probe-noshape`: `efm-probe-fixed` whose cockpit folder's
    // `mainpanel_init.lua` sets no `shape_name`. The spawn before it in the same
    // DCS session (`fixed-hot.log`) flew `efm-probe-fixed`, which names
    // `Cockpit_Su-25T`. Both get an array of 1024 at every cockpit call, on both
    // threads, so the `shape_name` line does not decide the array. DCS's log
    // still names `Cockpit_Su-25T` at this spawn, so whether a type with no
    // cockpit shape loaded at all gets it is not shown.
    let noshape = calls("cockpit-noshape.log");
    let want = BTreeSet::from([("*".to_string(), 1024)]);
    assert_eq!(cockpit_arrays(&noshape), want);
    assert_eq!(cockpit_arrays(&calls("fixed-hot.log")), want);
    let n = noshape
        .iter()
        .filter(|c| c.export == Export::SetFc3CockpitDrawArgsV2)
        .count();
    assert!(n > 250, "{n}");

    // DCS writes no nonzero value into it: the probe, which writes nothing here,
    // logs no `D` line for the export. A zero over the probe's zero leaves no
    // trace; `draw.log`'s marker spawn shows that with the shape.
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/dcs/cockpit-noshape.log");
    let d = parse(&std::fs::read_to_string(&p).unwrap())
        .unwrap()
        .into_iter()
        .filter(|l| {
            matches!(l, Line::DrawArgs { export, .. } if *export == Export::SetFc3CockpitDrawArgsV2)
        })
        .count();
    assert_eq!(d, 0);

    // The spawn starts in cockpit view; `LoSetCommand(7)` at 6.525 s (frame 5,957)
    // keeps it, and `LoSetCommand(8)` at 12.338 s (frame 6,926) turns to external
    // view. The second thread's calls come in cockpit view (frames 6,000-6,020)
    // and stop at the switch: none from frame 6,926 on, while the main thread's
    // go on with the same array.
    let t2 = cockpit_frames(&noshape, 2);
    let t1 = cockpit_frames(&noshape, 1);
    assert!(t2.contains(&4870));
    assert_eq!(
        t2.range(6000..=6020).copied().collect::<Vec<_>>(),
        [6000, 6003, 6006, 6008, 6011, 6014, 6017, 6020]
    );
    assert_eq!(t2.last(), Some(&6924));
    assert!(t1.range(6926..).count() >= 10, "{t1:?}");
    assert!(t1.range(7500..=7510).count() >= 4, "{t1:?}");

    // The same with the shape: `detach-fixed.log` turns to external view at
    // 0.695 s (frame 24,362); its last second-thread call is at 24,278 among the
    // kept frames, and the main thread's go on to 29,600.
    let detach = calls("detach-fixed.log");
    let t2 = cockpit_frames(&detach, 2);
    assert_eq!(t2.last(), Some(&24278));
    assert!(cockpit_frames(&detach, 1).contains(&29600));
}
