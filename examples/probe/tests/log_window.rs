//! The probe logs every call for a longer window when the start call arms the lift
//! mode's step profile, and for the usual window otherwise.

use std::ffi::CString;
use std::time::{Duration, Instant};

use dcs_efm::fake::{DcsSnapshot, FakeDcs, SPAWN_DT};
use dcs_efm::replay::{self, Line};
use dcs_efm::{Export, Host, StartKind};
use efm_probe::Probe;
use efm_probe::lift::{LIFT_FUEL_KG, STEP_FUEL_KG};

static HOST: Host<Probe> = Host::new();

/// Frames flown after each spawn frame: past the usual window of 3,000 frames.
const FRAMES: u64 = 3_100;
/// Frames after the spawn's `ed_fm_configure`: past the usual window, and not on a
/// multiple of the sampling step in either spawn.
const LATE: u64 = 3_050;

#[test]
fn the_step_profile_widens_the_logged_window() {
    let root = std::env::temp_dir().join(format!("efm-probe-window-{}", std::process::id()));
    let install = root.join("Saved Games/DCS/Mods/aircraft/Probe");
    std::fs::create_dir_all(&install).unwrap();
    let install_c = CString::new(install.to_str().unwrap()).unwrap();
    let snap = DcsSnapshot::AT_REST;
    // The log is opened once per process, so both spawns write to one log.
    for fuel in [STEP_FUEL_KG, LIFT_FUEL_KG] {
        let mut dcs = FakeDcs::new(&HOST);
        dcs.spawn(&install_c, StartKind::Hot, &snap, fuel);
        for i in 0..FRAMES {
            dcs.frame(&snap, SPAWN_DT);
            // Gives the writer time to empty the buffer, so no line is dropped.
            if i % 100 == 99 {
                std::thread::sleep(Duration::from_millis(25));
            }
        }
        dcs.release();
    }

    let logs = root.join("Saved Games/DCS/Logs");
    let deadline = Instant::now() + Duration::from_secs(10);
    let text = loop {
        let text = std::fs::read_dir(&logs)
            .ok()
            .and_then(|mut d| d.next())
            .and_then(|e| std::fs::read_to_string(e.ok()?.path()).ok())
            .unwrap_or_default();
        // The writer ends each batch after a release with a K line.
        let last = text.lines().last().unwrap_or("");
        if (last.starts_with("K,") && last.contains("ed_fm_release=2")) || Instant::now() > deadline
        {
            break text;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    std::fs::remove_dir_all(&root).unwrap();
    assert!(!text.contains("\nX,"), "lines were dropped");

    // Per spawn: the frame of its configure, then its get_param calls in frame LATE
    // after it.
    let mut spawns: Vec<(u64, usize)> = Vec::new();
    for line in replay::parse(&text).unwrap() {
        let Line::Call(c) = line else { continue };
        if c.export == Export::Configure {
            spawns.push((c.frame, 0));
        } else if let Some((configure, n)) = spawns.last_mut()
            && c.export == Export::GetParam
            && c.frame == *configure + LATE
        {
            *n += 1;
        }
    }
    assert_eq!(spawns.len(), 2, "{spawns:?}");
    for (configure, _) in &spawns {
        assert_ne!((configure + LATE) % efm_probe::SAMPLE_EVERY, 0);
    }
    assert!(spawns[0].1 > 0, "step profile: {spawns:?}");
    assert_eq!(spawns[1].1, 0, "lift profile: {spawns:?}");
}
