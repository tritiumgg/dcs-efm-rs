//! The probe logs every call of an air start in the inertia mode, from its spawn
//! through the moment's window and more than a second after it. The log is opened
//! once per process, so this test has its own binary.

use std::ffi::CString;
use std::time::Duration;

use dcs_efm::fake::{DcsSnapshot, FakeDcs, SPAWN_DT};
use dcs_efm::replay::{self, Line};
use dcs_efm::{Export, Host, StartKind};
use efm_probe::inertia::{INERTIA_FUEL_KG, MOMENT_OFF_S, MOMENT_ON_S, ROLL_MOMENT_NM};
use efm_probe::{FULL_FRAMES, Probe};

mod common;

static HOST: Host<Probe> = Host::new();

/// Frames flown after the spawn frame: 1 s past the moment's end.
const FRAMES: usize = ((MOMENT_OFF_S + 1.0) / SPAWN_DT) as usize;

/// An air-started probe: off the ground, flying forward at 30 m/s. Test values.
fn in_air() -> DcsSnapshot {
    let mut s = DcsSnapshot::AT_REST;
    s.on_ground = false;
    s.world[1] = [30.0, 0.0, 0.0];
    s.world[2] = [0.0, 500.0, 0.0];
    s
}

#[test]
fn the_log_holds_every_call_through_the_window_and_after_it() {
    let root = std::env::temp_dir().join(format!("efm-probe-inertia-log-{}", std::process::id()));
    let _root = common::TempDir(root.clone());
    let snap = in_air();
    let mut dcs = FakeDcs::new(&HOST);
    let install = root.join("Saved Games/DCS/Mods/aircraft/Probe");
    std::fs::create_dir_all(&install).unwrap();
    let install_c = CString::new(install.to_str().unwrap()).unwrap();
    dcs.spawn(&install_c, StartKind::HotInAir, &snap, INERTIA_FUEL_KG);
    for i in 0..FRAMES {
        dcs.frame(&snap, SPAWN_DT);
        // Gives the writer time to empty the buffer, so no line is dropped.
        if i % 100 == 99 {
            std::thread::sleep(Duration::from_millis(25));
        }
    }
    dcs.release();
    // The usual window holds the moment's window and more than a second after it.
    assert!(MOMENT_OFF_S + 1.0 < FULL_FRAMES as f64 * SPAWN_DT);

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
    let frames_with = |e: Export| {
        let mut f: Vec<u64> = calls
            .iter()
            .filter(|c| c.export == e)
            .map(|c| c.frame - configure)
            .collect();
        f.dedup();
        f
    };
    let all: Vec<u64> = (0..=FRAMES as u64).collect();
    assert_eq!(frames_with(Export::Simulate), all);
    for e in [
        Export::SetCurrentState,
        Export::SetCurrentStateBodyAxis,
        Export::SetCurrentMassState,
    ] {
        assert_eq!(frames_with(e), all, "{e:?}");
    }
    let moments: Vec<f64> = calls
        .iter()
        .filter(|c| c.export == Export::AddLocalMoment)
        .map(|c| c.out("x").and_then(|v| v.f64()).unwrap())
        .collect();
    assert_eq!(moments.len(), FRAMES);
    let n = moments.iter().filter(|&&m| m == ROLL_MOMENT_NM).count();
    assert_eq!(n + moments.iter().filter(|&&m| m == 0.0).count(), FRAMES);
    assert!(
        ((n as f64) - (MOMENT_OFF_S - MOMENT_ON_S) / SPAWN_DT).abs() <= 1.0,
        "{n}"
    );
}
