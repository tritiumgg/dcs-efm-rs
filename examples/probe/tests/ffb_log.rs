//! The probe logs a force-feedback id's answer whenever it changes, and otherwise
//! only in the sampled frames, past the window in which it logs every call. The
//! log is opened once per process, so this test has its own binary.

use std::collections::BTreeMap;
use std::ffi::CString;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use dcs_efm::fake::{DcsSnapshot, FakeDcs, SPAWN_DT};
use dcs_efm::replay::{self, Line};
use dcs_efm::{Export, FmParam, Host, StartKind};
use efm_probe::ffb::{Ffb, STIFFNESS_FUEL_KG};
use efm_probe::{FFB_IDS, FULL_FRAMES, Probe, SAMPLE_EVERY};

mod common;

static HOST: Host<Probe> = Host::new();

/// Real time as the test sets it, from a fixed start, so the script runs at
/// model time however fast the test runs.
static FAKE_NS: AtomicU64 = AtomicU64::new(0);
static FAKE_BASE: OnceLock<Instant> = OnceLock::new();

fn fake_now() -> Instant {
    *FAKE_BASE.get_or_init(Instant::now) + Duration::from_nanos(FAKE_NS.load(Ordering::Relaxed))
}

fn use_fake_clock() {
    HOST.with_instance(|p| {
        if let Some(p) = p {
            p.set_clock(fake_now);
        }
    });
}

/// Frames flown after the spawn frame: 24 s, through the stiffness script's
/// second ramp (20 s to 23 s of model time), past the 18 s window.
const FRAMES: u64 = 4_000;

#[test]
fn a_changed_answer_is_logged_outside_the_sample() {
    let root = std::env::temp_dir().join(format!("efm-probe-ffb-log-{}", std::process::id()));
    let _root = common::TempDir(root.clone());
    let snap = DcsSnapshot::AT_REST;
    let mut dcs = FakeDcs::new(&HOST);
    dcs.after_configure = use_fake_clock;
    let install = root.join("Saved Games/DCS/Mods/aircraft/Probe");
    std::fs::create_dir_all(&install).unwrap();
    let install_c = CString::new(install.to_str().unwrap()).unwrap();
    dcs.spawn(&install_c, StartKind::Hot, &snap, STIFFNESS_FUEL_KG);
    for i in 0..FRAMES {
        FAKE_NS.fetch_add((SPAWN_DT * 1e9) as u64, Ordering::Relaxed);
        dcs.frame(&snap, SPAWN_DT);
        // Gives the writer time to empty the buffer, so no line is dropped.
        if i % 100 == 99 {
            std::thread::sleep(Duration::from_millis(25));
        }
    }
    dcs.release();

    // The answers DCS reads in frame k: those after the spawn frame's step, with
    // no real time before it, and k - 1 steps after it.
    let mut m = Ffb::NEUTRAL;
    m.start(STIFFNESS_FUEL_KG, StartKind::Hot);
    m.step(SPAWN_DT, 0.0);
    let mut want = vec![[0.0; 12], FFB_IDS.map(|id| m.param(FmParam(id)))];
    for _ in 1..FRAMES {
        m.step(SPAWN_DT, SPAWN_DT);
        want.push(FFB_IDS.map(|id| m.param(FmParam(id))));
    }

    let text = common::read_log(&root.join("Saved Games/DCS/Logs"), 1);
    assert!(
        !text.contains("\nX,") && !text.contains("\nS,"),
        "lines were dropped or skipped"
    );
    let calls: Vec<_> = replay::parse(&text)
        .unwrap()
        .into_iter()
        .filter_map(|l| match l {
            Line::Call(c) => Some(c),
            _ => None,
        })
        .collect();
    let configure = calls
        .iter()
        .find(|c| c.export == Export::Configure)
        .unwrap()
        .frame;
    // Per frame after the configure, per id, the values logged.
    let mut logged: BTreeMap<(u64, u32), Vec<f64>> = BTreeMap::new();
    for c in &calls {
        if c.export != Export::GetParam {
            continue;
        }
        let id = c.arg("param_enum").and_then(|v| v.u32()).unwrap();
        if FFB_IDS.contains(&id) {
            let v = c.out("ret").and_then(|v| v.f64()).unwrap();
            logged.entry((c.frame - configure, id)).or_default().push(v);
        }
    }
    let mut changes = 0;
    for k in FULL_FRAMES..=FRAMES {
        let sampled = (k + configure).is_multiple_of(SAMPLE_EVERY);
        for (i, id) in FFB_IDS.iter().enumerate() {
            let now = want[k as usize][i];
            let changed = now.to_bits() != want[k as usize - 1][i].to_bits();
            let got = logged.get(&(k, *id));
            if changed {
                changes += 1;
                // The first read of the frame is written, with the new answer.
                assert_eq!(got.and_then(|v| v.first()), Some(&now), "frame {k} id {id}");
            }
            if !changed && !sampled {
                assert_eq!(got, None, "frame {k} id {id}");
            }
            if let Some(v) = got {
                assert!(v.iter().all(|x| *x == now), "frame {k} id {id}: {v:?}");
            }
        }
    }
    // The pitch stiffness ramps from 0.1 to 0.25 over 3 s, all past the window.
    assert!(changes >= 499, "{changes} changes");
}
