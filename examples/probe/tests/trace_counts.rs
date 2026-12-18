//! Per-frame call counts in the DCS traces under `fixtures/`, checked against the
//! probe's sampling rule: the per-frame cap has room, and no export in `ALWAYS` comes
//! every frame.
//!
//! A frame is the `C` lines with one frame number. A run is a stretch of consecutive
//! frame numbers each with its `ed_fm_simulate` written, so every call of each frame
//! in it is in the fixture.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use dcs_efm::replay::{Line, parse};
use dcs_efm::{EXPORTS, Export};
use efm_probe::{ALWAYS, MAX_SAMPLED_PER_FRAME};

/// Runs shorter than this are too short to show a call that comes every frame.
const MIN_RUN: usize = 10;

/// Exports whose calls per frame are printed.
const PRINTED: [Export; 4] = [
    Export::SetDrawArgs,
    Export::SetDrawArgsV2,
    Export::WindVectorFieldUpdateRequest,
    Export::WindVectorFieldDone,
];

/// Every `.log` file under the repository's `fixtures/`, sorted.
fn fixtures() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let mut out = Vec::new();
    let mut dirs = vec![root];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x == "log") {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// Calls per export in one frame, by [`Export::index`].
type Frame = [u64; EXPORTS.len()];

/// The one frame of a fixture that passed the probe's per-frame cap: the spawn
/// frame of `replay-track.log`. Before DCS plays a track, its briefing frame made
/// about 22,000 calls, 12,304 more than the cap of 10,000 sampled calls, so the
/// probe wrote an `S` line [seen in DCS 2.9.33.31054]. That frame is left out of
/// the `S` line and cap checks.
const OVER_CAP: (&str, u64) = ("replay-track.log", 53_277);

/// The fixture's frames by frame number, and its `S` line count, both without
/// the frame `skip`.
fn frames(log: &str, skip: Option<u64>) -> (BTreeMap<u64, Frame>, usize) {
    let mut out: BTreeMap<u64, Frame> = BTreeMap::new();
    let mut skipped = 0;
    for l in parse(log).unwrap() {
        match l {
            Line::Call(c) if Some(c.frame) == skip => {}
            Line::Skipped { frame, .. } if Some(frame) == skip => {}
            Line::Call(c) => {
                out.entry(c.frame).or_insert([0; EXPORTS.len()])[c.export.index()] += 1;
            }
            Line::Skipped { .. } => skipped += 1,
            _ => {}
        }
    }
    (out, skipped)
}

/// Calls in `f` the cap applies to: sampled exports other than `ed_fm_simulate`.
fn sampled(f: &Frame) -> u64 {
    Export::ALL
        .iter()
        .filter(|e| !ALWAYS.contains(e) && **e != Export::Simulate)
        .map(|e| f[e.index()])
        .sum()
}

fn always(f: &Frame) -> u64 {
    ALWAYS.iter().map(|e| f[e.index()]).sum()
}

/// Runs of consecutive frame numbers whose `ed_fm_simulate` is written.
fn runs(frames: &BTreeMap<u64, Frame>) -> Vec<Vec<u64>> {
    let mut out: Vec<Vec<u64>> = Vec::new();
    for (&n, f) in frames {
        if f[Export::Simulate.index()] == 0 {
            continue;
        }
        match out.last_mut() {
            Some(r) if r.last() == Some(&(n - 1)) => r.push(n),
            _ => out.push(vec![n]),
        }
    }
    out
}

/// `n` frames per count, as `count:frames`.
fn histogram(frames: &BTreeMap<u64, Frame>, run: &[u64], e: Export) -> String {
    let mut h: BTreeMap<u64, usize> = BTreeMap::new();
    for n in run {
        *h.entry(frames[n][e.index()]).or_default() += 1;
    }
    h.iter()
        .map(|(c, n)| format!("{c}:{n}"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn the_per_frame_cap_has_room_and_no_always_export_comes_every_frame() {
    let files = fixtures();
    assert!(files.len() >= 4, "{files:?}");
    let mut most_sampled = (0, String::new());
    let mut most_always = (0, String::new());
    for path in files {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let skip = (name == OVER_CAP.0).then_some(OVER_CAP.1);
        let log = std::fs::read_to_string(&path).unwrap();
        if let Some(f) = skip {
            let (_, all) = frames(&log, None);
            assert_eq!(all, 1, "{name}: one S line, in frame {f}");
        }
        let (frames, skipped) = frames(&log, skip);
        assert_eq!(skipped, 0, "{name}: S lines");

        let (s, sf) = frames.iter().map(|(n, f)| (sampled(f), *n)).max().unwrap();
        let (a, af) = frames.iter().map(|(n, f)| (always(f), *n)).max().unwrap();
        println!(
            "{name}: most sampled calls in a frame {s} (frame {sf}), ALWAYS calls {a} (frame {af})"
        );
        if s > most_sampled.0 {
            most_sampled = (s, format!("{name} frame {sf}"));
        }
        if a > most_always.0 {
            most_always = (a, format!("{name} frame {af}"));
        }

        for run in runs(&frames).iter().filter(|r| r.len() >= MIN_RUN) {
            println!("  run of {} frames from {}:", run.len(), run[0]);
            for e in PRINTED {
                println!("    {}: {}", e.name(), histogram(&frames, run, e));
            }
            for e in ALWAYS {
                let with = run.iter().filter(|n| frames[n][e.index()] > 0).count();
                if with > 0 {
                    println!("    {}: in {with} of {} frames", e.name(), run.len());
                }
                assert!(
                    with < run.len(),
                    "{name}: {} in every frame of the run from {}",
                    e.name(),
                    run[0]
                );
            }
        }
    }
    println!(
        "most sampled calls in a frame: {} ({})",
        most_sampled.0, most_sampled.1
    );
    println!(
        "most ALWAYS calls in a frame: {} ({})",
        most_always.0, most_always.1
    );
    assert!(
        2 * most_sampled.0 <= MAX_SAMPLED_PER_FRAME,
        "{} sampled calls in {}; cap {MAX_SAMPLED_PER_FRAME}",
        most_sampled.0,
        most_sampled.1
    );
}

#[test]
fn the_fixtures_name_their_dcs_build_in_one_line_of_dotted_numbers() {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/dcs/dcs-version.txt");
    let text = std::fs::read_to_string(&p).unwrap();
    let line = text.strip_suffix('\n').unwrap_or(&text);
    assert!(!line.contains('\n'), "{text:?}");
    let parts: Vec<&str> = line.split('.').collect();
    assert!(parts.len() >= 2, "{line:?}");
    assert!(
        parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())),
        "{line:?}"
    );
}
