//! A probe log replayed into a second `Host<Probe>` logs the same calls.
//!
//! The probe's counters and log file are per process, so the replay runs in a child
//! process: this test binary run again, with `REPLAY_LOG` naming the log to replay.

use std::ffi::CString;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use dcs_efm::fake::{DcsSnapshot, FakeDcs};
use dcs_efm::{Host, StartKind};
use efm_probe::Probe;

static HOST: Host<Probe> = Host::new();

const SPAWNS: [StartKind; 3] = [StartKind::Cold, StartKind::Hot, StartKind::HotInAir];
const FRAMES: usize = 50;
const ENV: &str = "REPLAY_LOG";
const TEST: &str = "a_replayed_log_logs_the_same_calls";

/// Waits for the probe's log in `logs` to end with the `K` line written after the
/// `releases`th `ed_fm_release`.
fn read_log(logs: &Path, releases: usize) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    let done = format!("ed_fm_release={releases}");
    loop {
        let text = std::fs::read_dir(logs)
            .ok()
            .and_then(|mut d| d.next())
            .and_then(|e| std::fs::read_to_string(e.ok()?.path()).ok())
            .unwrap_or_default();
        let last = text.lines().last().unwrap_or("");
        if (last.starts_with("K,") && last.contains(&done)) || Instant::now() > deadline {
            return text;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The `C` lines with `seq` and `t_ns` taken out.
fn calls(log: &str) -> Vec<String> {
    log.lines()
        .filter(|l| l.starts_with("C,"))
        .map(|l| {
            let f: Vec<&str> = l.split(',').collect();
            format!("C,{}", f[3..].join(","))
        })
        .collect()
}

fn child(log: &Path) {
    let text = std::fs::read_to_string(log).unwrap();
    let n = dcs_efm::replay::replay(&HOST, &text).unwrap();
    assert_eq!(n, calls(&text).len());
}

#[test]
fn a_replayed_log_logs_the_same_calls() {
    if let Some(log) = std::env::var_os(ENV) {
        return child(Path::new(&log));
    }
    let base = std::env::temp_dir().join(format!("efm-probe-replay-{}", std::process::id()));
    let first = base.join("first");
    let second = base.join("second");
    std::fs::create_dir_all(&second).unwrap();
    let install = first.join("Mods/aircraft/Probe");
    std::fs::create_dir_all(&install).unwrap();
    let install_c = CString::new(install.to_str().unwrap()).unwrap();

    let mut dcs = FakeDcs::new(&HOST);
    let mut snap = DcsSnapshot::AT_REST;
    for (k, kind) in SPAWNS.into_iter().enumerate() {
        snap.world[1] = [30.0, -0.5, 1e-7];
        snap.body_angles = [0.1, -0.0, f64::NAN, 0.02, -0.03];
        dcs.spawn(&install_c, kind, &snap, 100.0 + k as f64);
        for i in 0..FRAMES {
            if i % 10 == 0 {
                dcs.command(2001 + k as i32, i as f32 / 50.0);
            }
            snap.world[2][0] = i as f64 * 0.1;
            dcs.frame(&snap, 0.006);
        }
        dcs.release();
    }
    let original = read_log(&first.join("Logs"), SPAWNS.len());
    let log_file = base.join("original.log");
    std::fs::write(&log_file, &original).unwrap();

    // The first install path came before the first configure and is not in the log,
    // so the child's probe writes to its `%USERPROFILE%` fallback.
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", TEST, "--test-threads=1"])
        .env(ENV, &log_file)
        .env("USERPROFILE", &second)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let replayed = read_log(&second.join("Saved Games/DCS/Logs"), SPAWNS.len());
    std::fs::remove_dir_all(&base).unwrap();

    let (a, b) = (calls(&original), calls(&replayed));
    assert_eq!(
        a.iter().filter(|l| l.contains(",ed_fm_simulate,")).count(),
        SPAWNS.len() * FRAMES
    );
    for e in [
        "ed_fm_cold_start",
        "ed_fm_hot_start",
        "ed_fm_hot_start_in_air",
    ] {
        assert_eq!(
            a.iter().filter(|l| l.contains(&format!(",{e},"))).count(),
            1
        );
    }
    assert_eq!(a.len(), b.len());
    for (x, y) in a.iter().zip(&b) {
        assert_eq!(x, y);
    }
}
