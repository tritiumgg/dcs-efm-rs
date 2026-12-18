//! The draw arguments DCS 2.9.34 writes itself into the `ed_fm_set_draw_args_v2`
//! array: `fixtures/dcs/draw.log`, a neutral `probe-hot-lift` spawn (the probe
//! writes nothing) and a `probe-hot-draw` spawn (the probe writes the marker 0.25 to
//! every entry after each call), both of a probe tipped about 0.7 rad in bank.

use std::collections::BTreeSet;
use std::path::Path;

use dcs_efm::Export;
use dcs_efm::fake::{DCS_COCKPIT_DRAW_ARG, DCS_DRAW_ARGS, DCS_FIRST_DRAW_ARGS, DCS_TICK_DRAW_ARGS};
use dcs_efm::replay::{Line, parse};

/// Per spawn, each `D` line as `(frame after ed_fm_configure, entries)`.
type Spawn = Vec<(u64, Vec<(usize, f32)>)>;

fn spawns() -> Vec<Spawn> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/dcs/draw.log");
    let log = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    let mut out: Vec<Spawn> = Vec::new();
    let mut start = 0;
    for l in parse(&log).unwrap() {
        match l {
            Line::Header(_) => out.push(Vec::new()),
            Line::Call(c) if c.export == Export::Configure => start = c.frame,
            Line::DrawArgs {
                frame,
                export,
                entries,
                ..
            } => {
                assert_eq!(export, Export::SetDrawArgsV2);
                out.last_mut().unwrap().push((frame - start, entries));
            }
            _ => {}
        }
    }
    out
}

fn indices<'a>(lines: impl IntoIterator<Item = &'a (u64, Vec<(usize, f32)>)>) -> Vec<usize> {
    let set: BTreeSet<usize> = lines
        .into_iter()
        .flat_map(|(_, e)| e.iter().map(|&(i, _)| i))
        .collect();
    set.into_iter().collect()
}

#[test]
fn dcs_writes_its_own_draw_args_in_both_spawns() {
    let s = spawns();
    assert_eq!(s.len(), 2);
    let (neutral, marker) = (&s[0], &s[1]);

    // 324 and 325 have another value at each spawn; DCS writes them at every call
    // (below), so the neutral spawn lists them only in its first call.
    let first = |sp: &Spawn| sp[0].1.clone();
    let val = |e: &[(usize, f32)], i: usize| e.iter().find(|x| x.0 == i).map(|x| x.1);
    assert_ne!(val(&first(neutral), 324), val(&first(marker), 324));
    assert_ne!(val(&first(neutral), 325), val(&first(marker), 325));

    // The first call lists, in both spawns, the spawn args and 324 and 325.
    for sp in [neutral, marker] {
        let mut want: Vec<(usize, f32)> = DCS_FIRST_DRAW_ARGS.to_vec();
        want.push((324, val(&first(sp), 324).unwrap()));
        want.push((325, val(&first(sp), 325).unwrap()));
        want.sort_by_key(|x| x.0);
        assert_eq!(first(sp), want);
    }

    // Neutral: the args DCS changed. Marker: the args where DCS overwrote 0.25.
    assert_eq!(
        indices(neutral),
        [
            0, 3, 5, 27, 32, 41, 76, 77, 324, 325, 445, 460, 465, 481, 482, 523
        ]
    );
    assert_eq!(
        indices(marker),
        [
            0, 1, 2, 3, 4, 5, 6, 27, 32, 41, 50, 76, 77, 134, 135, 136, 324, 325, 445, 459, 460,
            465, 481, 482, 523, 524
        ]
    );

    // Every call in the marker spawn holds DCS's 324 and 325 over the marker.
    let (v324, v325) = (val(&first(marker), 324), val(&first(marker), 325));
    for (frame, e) in marker {
        assert_eq!((val(e, 324), val(e, 325)), (v324, v325), "frame {frame}");
    }
    assert_eq!(
        neutral
            .iter()
            .filter(|(_, e)| val(e, 324).is_some())
            .count(),
        1
    );

    // Every call after the first in the marker spawn overwrites the marker in the
    // per-call args, with their values (0, 3 and 5 are 1 through frame 1; 50 from
    // frame 1).
    for (frame, e) in &marker[1..] {
        for &(i, v) in &DCS_DRAW_ARGS {
            if i == 50 && *frame == 0 {
                assert_eq!(val(e, i), None, "frame {frame}: {i}");
                continue;
            }
            let v = if [0, 3, 5].contains(&i) && *frame < 2 {
                1.0
            } else {
                v
            };
            assert_eq!(val(e, i), Some(v), "frame {frame}: {i}");
        }
    }

    // The tick args come in frames 2, 5 and 8 of every 10, in both spawns.
    for sp in [neutral, marker] {
        for (frame, e) in sp {
            let tick = matches!(frame % 10, 2 | 5 | 8);
            assert_eq!(
                val(e, DCS_TICK_DRAW_ARGS[2]).is_some(),
                tick,
                "frame {frame}"
            );
        }
    }
    // 460 sits at the marker plus one step in the marker spawn, and reaches 1 in
    // the neutral one; 459 and 524 are 0.
    assert!(
        marker
            .iter()
            .filter_map(|(_, e)| val(e, 460))
            .all(|v| v == 0.255)
    );
    assert!(neutral.iter().any(|(_, e)| val(e, 460) == Some(1.0)));
    assert!(
        marker
            .iter()
            .filter_map(|(_, e)| val(e, 459).or(val(e, 524)))
            .all(|v| v == 0.0)
    );

    // 41: once in the neutral spawn, at -1; in the marker spawn -1, then -0.75.
    let a41 = |sp: &Spawn| -> Vec<f32> { sp.iter().filter_map(|(_, e)| val(e, 41)).collect() };
    assert_eq!(a41(neutral), [DCS_COCKPIT_DRAW_ARG.1]);
    let m = a41(marker);
    assert_eq!(m[0], -1.0);
    assert!(m.len() > 1 && m[1..].iter().all(|&v| v == -0.75));
}
