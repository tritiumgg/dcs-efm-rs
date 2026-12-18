//! What DCS 2.9.33 passes an EFM when it plays a track, against the flight that
//! recorded the track: `fixtures/dcs/replay-flight.log` (a `probe-hot-lift` flight)
//! and `fixtures/dcs/replay-track.log` (DCS playing that flight's track), cut to the
//! same frames after each spawn's `ed_fm_configure`.

use std::collections::BTreeMap;
use std::path::Path;

use dcs_efm::Export;
use dcs_efm::replay::{Call, Line, Value, parse};

fn fixture(name: &str) -> Vec<Line> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/dcs")
        .join(name);
    let log = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    parse(&log).unwrap()
}

/// The calls DCS makes from its cockpit, on either thread, in a count per frame
/// that follows the cockpit thread's timing.
fn cockpit(e: Export) -> bool {
    e == Export::SetFc3CockpitDrawArgsV2
}

/// One call with everything but its timing: export, thread, inputs, outputs.
type Logged = (Export, u32, Vec<String>);

fn logged(c: &Call) -> Logged {
    let vals = c
        .args
        .iter()
        .chain(&c.out)
        .map(|(n, v)| format!("{n}={v:?}"))
        .collect();
    (c.export, c.thread, vals)
}

/// A spawn's calls by frame after its `ed_fm_configure`, and the frames of its
/// `S` lines, also after the configure.
fn frames(name: &str) -> (BTreeMap<u64, Vec<Call>>, Vec<u64>) {
    let mut by_frame: BTreeMap<u64, Vec<Call>> = BTreeMap::new();
    let mut skipped = Vec::new();
    let mut start = None;
    for l in fixture(name) {
        match l {
            Line::Call(c) => {
                if c.export == Export::Configure {
                    assert!(start.is_none(), "{name}: one spawn");
                    start = Some(c.frame);
                }
                let Some(s) = start else { continue };
                by_frame.entry(c.frame - s).or_default().push(c);
            }
            Line::Skipped { frame, .. } => skipped.push(frame - start.unwrap()),
            _ => {}
        }
    }
    (by_frame, skipped)
}

/// The calls of `e` in a frame, in order.
fn of(frame: &[Call], e: Export) -> Vec<Logged> {
    frame.iter().filter(|c| c.export == e).map(logged).collect()
}

#[test]
fn a_track_replay_passes_the_flight_s_inputs_and_takes_the_same_outputs() {
    let (mut flight, flight_skipped) = frames("replay-flight.log");
    let (mut track, track_skipped) = frames("replay-track.log");

    // Each spawn ends with `ed_fm_release`, which the probe always writes. The
    // flight ended by `DCS.stopMission()`, the track on its own 2 frames later.
    let release = |m: &mut BTreeMap<u64, Vec<Call>>| {
        let (n, last) = m.pop_last().unwrap();
        assert_eq!(
            last.iter().map(|c| c.export).collect::<Vec<_>>(),
            [Export::Release]
        );
        n
    };
    assert_eq!((release(&mut flight), release(&mut track)), (7032, 7034));

    // The cuts keep the same frames: the spawn frame, liftoff and touchdown.
    let kept: Vec<u64> = flight.keys().copied().collect();
    assert_eq!(kept, track.keys().copied().collect::<Vec<_>>());
    let want: Vec<u64> = [0]
        .into_iter()
        .chain(300..=420)
        .chain(2140..=2260)
        .collect();
    assert_eq!(kept, want);

    // DCS's briefing-screen frame before a track plays held more calls than the
    // probe writes per frame, so the probe wrote an `S` line for the spawn frame of
    // the track only. That frame keeps only the calls the probe always writes.
    assert_eq!(flight_skipped, Vec::<u64>::new());
    assert_eq!(track_skipped, vec![0]);
    for e in [Export::Configure, Export::HotStart, Export::SetCommand] {
        let (f, t) = (of(&flight[&0], e), of(&track[&0], e));
        assert!(!f.is_empty(), "{e:?}");
        assert_eq!(f, t, "spawn frame: {e:?}");
    }

    let mut first_difference = None;
    let mut cockpit_calls = (0, 0);
    let mut lifted = false;
    for (&n, f) in flight.iter().filter(|(n, _)| **n > 0) {
        let t = &track[&n];
        // Every export but the cockpit's and `ed_fm_get_param` takes the same calls,
        // inputs and outputs, in the same order.
        for &e in Export::ALL {
            if cockpit(e) || e == Export::GetParam {
                continue;
            }
            assert_eq!(of(f, e), of(t, e), "frame {n}: {e:?}");
        }
        // The step sizes are equal: the replay is not on another clock.
        let dt = of(f, Export::Simulate);
        assert_eq!(dt.len(), 1, "frame {n}");
        // The probe's own loads ran: it lifted off between the cut's ranges.
        lifted |= f.iter().any(|c| {
            c.export == Export::AddLocalForce && c.out("y").and_then(Value::f64) != Some(0.0)
        });

        // The cockpit's draw-argument calls fall in other frames; each one is
        // followed on the main thread by its own `ed_fm_get_param` reads, so the
        // reads match whenever the cockpit calls do.
        let (fc, tc) = (
            f.iter().filter(|c| cockpit(c.export)).count(),
            t.iter().filter(|c| cockpit(c.export)).count(),
        );
        cockpit_calls.0 += fc;
        cockpit_calls.1 += tc;
        let reads = |frame: &[Call]| {
            let mut v: Vec<(u32, f64)> = frame
                .iter()
                .filter(|c| c.export == Export::GetParam)
                .map(|c| {
                    let id = c.arg("param_enum").and_then(Value::u32).unwrap();
                    (id, c.out("ret").and_then(Value::f64).unwrap())
                })
                .collect();
            v.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
            v
        };
        if fc == tc {
            assert_eq!(reads(f), reads(t), "frame {n}: get_param ids and answers");
        } else if first_difference.is_none() {
            first_difference = Some(n);
        }
    }
    assert!(lifted, "the probe's lift loads are in the cut");
    // In frames 1-2,999 of the raw log, frame 34 is the first whose cockpit calls
    // come in another order, and frame 90 the first with another count of them; in
    // the cut, frame 2140 is the first with another count.
    assert_eq!(first_difference, Some(2140));
    // Over the cut's ranges the counts of cockpit calls are equal (194 each); over
    // frames 1-2,999 of the raw log they are not (2,378 and 2,385).
    assert_eq!(cockpit_calls, (194, 194));
}
