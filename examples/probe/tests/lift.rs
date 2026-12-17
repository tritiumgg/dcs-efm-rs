//! The probe's lift mode, driven through `FakeDcs`: the test integrates the vertical
//! force the probe returns, with the ground as a floor at the rest height.

use std::ffi::CString;
use std::sync::Mutex;

use dcs_efm::axes::G;
use dcs_efm::fake::{DcsSnapshot, FakeDcs, SPAWN_DT};
use dcs_efm::{Host, StartKind};
use efm_probe::Probe;
use efm_probe::lift::LIFT_FUEL_KG;

static HOST: Host<Probe> = Host::new();
static LOCK: Mutex<()> = Mutex::new(());

/// Terrain height under the aircraft, m. Test value.
const TERRAIN: f64 = 20.0;
/// Model-origin height above the terrain at rest, m. Test value.
const REST: f64 = 1.0;
/// Frames flown after the spawn frame: 18 s of model time.
const FRAMES: usize = 3_000;

/// One flown frame: model time after the start, height above the rest height,
/// vertical speed (up positive), and the loads read in that frame.
struct Sample {
    t: f64,
    height: f64,
    up_speed: f64,
    force: [f64; 6],
    moment: [f64; 3],
}

fn fly(kind: StartKind, fuel: f64) -> Vec<Sample> {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = std::env::temp_dir().join(format!("efm-probe-lift-{}", std::process::id()));
    let install = root.join("Saved Games/DCS/Mods/aircraft/Probe");
    std::fs::create_dir_all(&install).unwrap();
    let install_c = CString::new(install.to_str().unwrap()).unwrap();

    let mut dcs = FakeDcs::new(&HOST);
    let mut snap = DcsSnapshot::AT_REST;
    snap.surface.0 = TERRAIN;
    snap.surface.1 = TERRAIN;
    let mass = snap.mass.0;
    let (mut h, mut v) = (0.0f64, 0.0f64);
    let set = |snap: &mut DcsSnapshot, h: f64, v: f64| {
        snap.world[2][1] = TERRAIN + REST + h;
        snap.world[1][1] = v;
        snap.on_ground = h <= 0.0;
    };
    set(&mut snap, h, v);
    dcs.spawn(&install_c, kind, &snap, fuel);
    let mut t = SPAWN_DT;
    let mut out = Vec::with_capacity(FRAMES);
    for _ in 0..FRAMES {
        let f = dcs.frame(&snap, SPAWN_DT);
        // Level attitude: DCS body y is up.
        let a = f.force[1] / mass - G;
        v += a * SPAWN_DT;
        h += v * SPAWN_DT;
        if h <= 0.0 {
            h = 0.0;
            v = v.max(0.0);
        }
        out.push(Sample {
            t,
            height: h,
            up_speed: v,
            force: f.force,
            moment: f.moment,
        });
        t += SPAWN_DT;
        set(&mut snap, h, v);
    }
    dcs.release();
    let _ = std::fs::remove_dir_all(&root);
    out
}

fn zero(s: &Sample) -> bool {
    s.force.iter().chain(&s.moment).all(|&x| x == 0.0)
}

#[test]
fn an_armed_ground_start_climbs_holds_and_lands_inside_the_logged_window() {
    let run = fly(StartKind::Hot, LIFT_FUEL_KG);
    let top = run.iter().map(|s| s.height).fold(0.0, f64::max);
    assert!(top > 4.0, "highest {top}");
    let first_up = run.iter().position(|s| s.height > 0.0).unwrap();
    assert!(run[first_up].t > 1.9, "lifted at {}", run[first_up].t);
    // A hold: some 2 s stretch stays within 0.5 m of rest + 5 m.
    let hold = (2.0 / SPAWN_DT) as usize;
    assert!(
        run.windows(hold)
            .any(|w| w.iter().all(|s| (s.height - 5.0).abs() < 0.5)),
        "no hold"
    );
    let max_up = run.iter().map(|s| s.up_speed).fold(0.0, f64::max);
    assert!(max_up <= 2.1, "climb speed {max_up}");
    // Touchdown: the first frame within 0.1 m of the rest height after the top. The
    // probe lets go there; the last 0.1 m is a fall onto the gear, not tested here.
    let top_i = run.iter().position(|s| s.height == top).unwrap();
    let down = top_i + run[top_i..].iter().position(|s| s.height <= 0.1).unwrap();
    let touchdown_speed = -run[down].up_speed;
    assert!(touchdown_speed <= 1.1, "touchdown speed {touchdown_speed}");
    let quiet = run.iter().position(|s| s.t > 15.0).unwrap();
    assert!(
        run[down..quiet].iter().any(zero),
        "zero loads after touchdown"
    );
    let first_zero = down + run[down..].iter().position(zero).unwrap();
    assert!(run[first_zero].t < 15.0, "{}", run[first_zero].t);
    assert!(run[first_zero..].iter().all(zero), "loads after touchdown");
    assert!(run[first_zero..].iter().all(|s| s.height <= 0.1));
    assert!(run[first_up..first_zero].iter().any(|s| !zero(s)));
    assert!(
        run.iter().all(|s| s.moment.iter().all(|m| m.abs() < 1e-6)),
        "a level, still aircraft needs no moment"
    );
}

#[test]
fn a_ground_start_with_other_fuel_stays_neutral() {
    let run = fly(StartKind::Hot, 200.0);
    assert!(run.iter().all(zero));
    assert!(run.iter().all(|s| s.height == 0.0));
}

#[test]
fn an_air_start_with_the_marker_fuel_stays_neutral() {
    let run = fly(StartKind::HotInAir, LIFT_FUEL_KG);
    assert!(run.iter().all(zero));
}
