//! The probe's lift mode, driven through `FakeDcs`: the test integrates the vertical
//! force the probe returns, with the ground as a floor at the rest height.

use std::ffi::CString;
use std::sync::Mutex;

use dcs_efm::axes::G;
use dcs_efm::fake::{DcsSnapshot, FakeDcs, SPAWN_DT};
use dcs_efm::{Host, StartKind};
use efm_probe::Probe;
use efm_probe::lift::{
    CONTACT_FUEL_KG, CONTACT_LOG_FRAMES, LIFT_FUEL_KG, LIFTOFF_ACCEL, STEP_FUEL_KG, STEP_LOG_FRAMES,
};

static HOST: Host<Probe> = Host::new();
static LOCK: Mutex<()> = Mutex::new(());

/// Terrain height under the aircraft, m. Test value.
const TERRAIN: f64 = 20.0;
/// Model-origin height above the terrain at rest, m. Test value.
const REST: f64 = 1.0;
/// Frames flown after the spawn frame for the lift profile: 18 s of model time.
const FRAMES: usize = 3_000;
/// Frames flown after the spawn frame for the step profile: 45 s of model time.
const STEP_FRAMES: usize = 7_500;
/// Frames flown after the spawn frame for the contact profile: 111 s of model time.
const CONTACT_FRAMES: usize = 18_500;

/// One flown frame: model time after the start, height above the rest height,
/// vertical speed (up positive), and the loads read in that frame.
struct Sample {
    t: f64,
    height: f64,
    up_speed: f64,
    force: [f64; 6],
    moment: [f64; 3],
}

fn fly(kind: StartKind, fuel: f64, frames: usize) -> Vec<Sample> {
    fly_on(kind, fuel, frames, None)
}

/// A soft ground: the ground pushes up with `SOFT_K * depth^SOFT_EXP` N at a depth
/// below the height where the probe leaves it, plus `SOFT_DAMPING` N s/m against
/// the vertical speed while it touches. The law is a fit of DCS's ground push on the
/// tipped probe of the fifth session's contact spawn, 6.8e5 (1.309 - h_cg)^2.19 N [seen in DCS
/// 2.9.34.31370: the raw log of the fifth session's contact spawn, frames 700-995 after its
/// `ed_fm_configure`; that DCS follows this law is [unverified]]; the damping is a test value. It goes soft as it unloads, so a
/// fast ramp of the push lifts the probe before the climb starts.
#[derive(Clone, Copy)]
struct Soft;

const SOFT_K: f64 = 6.8e5;
const SOFT_EXP: f64 = 2.19;
const SOFT_DAMPING: f64 = 2.0e4;

fn fly_on(kind: StartKind, fuel: f64, frames: usize, soft: Option<Soft>) -> Vec<Sample> {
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
    // On the soft ground, h is the height above where the probe leaves the ground,
    // and the probe starts at its rest depth under its full weight.
    let (mut h, mut v) = match soft {
        Some(_) => (-(mass * G / SOFT_K).powf(1.0 / SOFT_EXP), 0.0f64),
        None => (0.0f64, 0.0f64),
    };
    let set = |snap: &mut DcsSnapshot, h: f64, v: f64| {
        snap.world[2][1] = TERRAIN + REST + h;
        snap.world[1][1] = v;
        snap.on_ground = h <= 0.0;
    };
    set(&mut snap, h, v);
    dcs.spawn(&install_c, kind, &snap, fuel);
    let mut t = SPAWN_DT;
    let mut out = Vec::with_capacity(frames);
    for _ in 0..frames {
        let f = dcs.frame(&snap, SPAWN_DT);
        // Level attitude: DCS body y is up.
        let ground = match soft {
            Some(_) if h < 0.0 => SOFT_K * (-h).powf(SOFT_EXP) - SOFT_DAMPING * v,
            _ => 0.0,
        };
        let a = (f.force[1] + ground.max(0.0)) / mass - G;
        v += a * SPAWN_DT;
        h += v * SPAWN_DT;
        if soft.is_none() && h <= 0.0 {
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

/// The `before` frames up to frame `ground`, the last on the ground before a
/// lift-off, and the `after` frames from it. Panics with a message, not an overflow,
/// if the run has fewer frames on either side, as when a ramp is too fast and the
/// lift-off comes early.
fn ramp_frames(run: &[Sample], ground: usize, before: usize, after: usize) -> &[Sample] {
    assert!(
        ground >= before,
        "lift-off ground frame {ground} has fewer than the {before} frames of the ramp before it"
    );
    assert!(
        ground + after <= run.len(),
        "lift-off ground frame {ground} has fewer than {after} frames after it in a run of {}",
        run.len()
    );
    &run[ground - before..ground + after]
}

#[test]
#[should_panic(expected = "fewer than the 2000 frames of the ramp before it")]
fn a_lift_off_before_the_ramp_could_end_fails_an_assert() {
    // A 2 s ramp from the profile's start at 4 s puts the ground frame near 1000,
    // before the 2000 frames a 12 s ramp needs.
    let run: Vec<Sample> = (0..3000)
        .map(|i| Sample {
            t: i as f64 * SPAWN_DT,
            height: 0.0,
            up_speed: 0.0,
            force: [0.0; 6],
            moment: [0.0; 3],
        })
        .collect();
    ramp_frames(&run, 1000, (12.0 / SPAWN_DT) as usize, 83);
}

fn zero(s: &Sample) -> bool {
    s.force.iter().chain(&s.moment).all(|&x| x == 0.0)
}

#[test]
fn an_armed_ground_start_climbs_holds_and_lands_inside_the_logged_window() {
    let run = fly(StartKind::Hot, LIFT_FUEL_KG, FRAMES);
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
    let run = fly(StartKind::Hot, 200.0, FRAMES);
    assert!(run.iter().all(zero));
    assert!(run.iter().all(|s| s.height == 0.0));
}

#[test]
fn an_air_start_with_the_marker_fuel_stays_neutral() {
    let run = fly(StartKind::HotInAir, LIFT_FUEL_KG, FRAMES);
    assert!(run.iter().all(zero));
}

#[test]
fn a_step_start_climbs_through_the_holds_then_climbs_fast() {
    let run = fly(StartKind::Hot, STEP_FUEL_KG, STEP_FRAMES);
    let hold = (2.0 / SPAWN_DT) as usize;
    for want in [0.05, 0.1, 0.2, 0.5] {
        assert!(
            run.windows(hold)
                .any(|w| w.iter().all(|s| (s.height - want).abs() < 0.01)),
            "no hold at {want}"
        );
    }
    // The settle: the longest stretch on the ground between the 0.5 m hold and the
    // fast climb.
    let high = run.iter().position(|s| s.height > 0.45).unwrap();
    let fast_high = run.iter().position(|s| s.height > 1.0).unwrap();
    let (mut settle, mut settle_len, mut i) = (0, 0, high);
    while i < fast_high {
        let n = run[i..].iter().take_while(|s| s.height == 0.0).count();
        if n > settle_len {
            (settle, settle_len) = (i, n);
        }
        i += n.max(1);
    }
    assert!(
        settle_len as f64 * SPAWN_DT > 2.5,
        "settle {settle_len} frames"
    );
    let slow = run[..settle].iter().map(|s| s.up_speed).fold(0.0, f64::max);
    assert!(slow < 0.07, "slow climb speed {slow}");
    let first_up = run.iter().position(|s| s.height > 0.0).unwrap();
    assert!(run[first_up].t > 4.0, "lifted at {}", run[first_up].t);
    let fast_start = settle + settle_len;
    let fast = run[fast_start..]
        .iter()
        .map(|s| s.up_speed)
        .fold(0.0, f64::max);
    assert!((0.9..=1.1).contains(&fast), "fast climb speed {fast}");
    let top = run[fast_start..]
        .iter()
        .map(|s| s.height)
        .fold(0.0, f64::max);
    assert!((top - 2.0).abs() < 0.1, "top {top}");
    // Touchdown: the first frame within 0.1 m of the rest height after the top.
    let top_i = fast_start
        + run[fast_start..]
            .iter()
            .position(|s| s.height == top)
            .unwrap();
    let down = top_i + run[top_i..].iter().position(|s| s.height <= 0.1).unwrap();
    let first_zero = down + run[down..].iter().position(zero).unwrap();
    assert!(
        (first_zero as u64) < STEP_LOG_FRAMES,
        "loads end at frame {first_zero}"
    );
    assert!(run[first_zero..].iter().all(zero), "loads after touchdown");
    assert!(run[first_zero..].iter().all(|s| s.height <= 0.1));
    assert!(run[..first_zero].iter().all(|s| !zero(s)), "loads before");
    assert!(
        run.iter().all(|s| s.moment.iter().all(|m| m.abs() < 1e-6)),
        "a level, still aircraft needs no moment"
    );
}

#[test]
fn a_contact_start_lifts_off_and_touches_down_three_times_at_its_descent_speeds() {
    let run = fly(StartKind::Hot, CONTACT_FUEL_KG, CONTACT_FRAMES);
    // Lift-offs: frames that rise past AIRBORNE_M. Touchdowns: frames that reach
    // the ground after one, with the vertical speed of the frame before. The test's
    // floor lets the probe bounce less than AIRBORNE_M at a touchdown, as the loads
    // it reads are a frame old.
    const AIRBORNE_M: f64 = 0.001;
    let mut lifts = Vec::new();
    let mut touchdowns = Vec::new();
    let mut airborne = false;
    for (i, w) in run.windows(2).enumerate() {
        if !airborne && w[1].height > AIRBORNE_M {
            airborne = true;
            lifts.push(i + 1);
        }
        if airborne && w[1].height == 0.0 {
            airborne = false;
            touchdowns.push((i + 1, -w[0].up_speed));
        }
    }
    assert_eq!(lifts.len(), 3, "lift-offs at {lifts:?}");
    assert_eq!(touchdowns.len(), 3, "touchdowns {touchdowns:?}");
    for ((_, speed), want) in touchdowns.iter().zip([0.1, 0.25, 0.5]) {
        assert!(
            (speed - want).abs() < 0.01,
            "touchdown speed {speed}, want {want}"
        );
    }
    // Before each lift-off the push rises from half the weight to 0.95 of it over
    // 2 s and on to the full weight over 10 s, and from there through the lift-off
    // no frame's push differs from the one before by more than the lift-off's
    // largest acceleration, LIFTOFF_ACCEL (0.02 of the weight). The fifth session's contact spawn stepped from 0.9985 to 1.064 of the weight at the
    // switch from the ramp to the climb [seen in DCS 2.9.34.31370: the raw log of
    // the fifth session's contact spawn, frame 1000 of the spawn].
    let weight = DcsSnapshot::AT_REST.mass.0 * G;
    let ramp = (12.0 / SPAWN_DT) as usize;
    let slow = (10.0 / SPAWN_DT) as usize;
    let after = (0.5 / SPAWN_DT) as usize;
    for &lift in &lifts {
        let ground = lift
            - run[..lift]
                .iter()
                .rev()
                .take_while(|s| s.height > 0.0)
                .count();
        let push: Vec<f64> = ramp_frames(&run, ground, ramp, after)
            .iter()
            .map(|s| s.force[1] / weight)
            .collect();
        assert!(push[0] < 0.55, "push at the ramp's start {}", push[0]);
        let p = push[ramp - slow];
        assert!(
            (0.94..0.96).contains(&p),
            "push at the slow part's start {p}"
        );
        let step = push[ramp - slow..]
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f64::max);
        assert!(
            step <= LIFTOFF_ACCEL / G + 1e-3,
            "a step of {step} of the weight in the push"
        );
        assert!(
            run[lift].up_speed < 0.06,
            "lift-off speed {}",
            run[lift].up_speed
        );
    }
    // From each lift-off until the probe is 0.15 m up, the up speed stays at most
    // 0.06 m/s.
    for &lift in &lifts {
        let fastest = run[lift..]
            .iter()
            .take_while(|s| s.height < 0.15)
            .map(|s| s.up_speed)
            .fold(0.0, f64::max);
        assert!(fastest <= 0.06, "up speed {fastest} below 0.15 m");
    }
    // Each lift-off follows a settle of at least 2.5 s on the ground, counted back
    // from the last frame on the ground before it.
    for &lift in &lifts {
        let settle = run[..lift]
            .iter()
            .rev()
            .skip_while(|s| s.height > 0.0)
            .take_while(|s| s.height <= AIRBORNE_M)
            .count();
        assert!(settle as f64 * SPAWN_DT > 2.5, "settle {settle} frames");
    }
    let climb = run.iter().map(|s| s.up_speed).fold(0.0, f64::max);
    assert!(climb < 0.07, "climb speed {climb}");
    let top = run.iter().map(|s| s.height).fold(0.0, f64::max);
    assert!((top - 0.5).abs() < 0.02, "top {top}");
    // The loads end on the ground after the last settle, inside the logged window.
    let first_zero = touchdowns[2].0 + run[touchdowns[2].0..].iter().position(zero).unwrap();
    assert!(run[first_zero..].iter().all(zero), "loads after the end");
    assert!(run[first_zero..].iter().all(|s| s.height <= AIRBORNE_M));
    assert!(
        (first_zero as u64) < CONTACT_LOG_FRAMES,
        "loads end at frame {first_zero}"
    );
    assert!(run[..first_zero].iter().all(|s| !zero(s)), "loads before");
}

#[test]
fn on_a_ground_that_goes_soft_as_it_unloads_each_lift_off_stays_slow() {
    // In the fifth session's contact spawn the ramp lifted the probe on the soft ground, a step
    // in the push followed at the climb, and the probe left the ground at 0.55 m/s
    // [seen in DCS 2.9.34.31370: the raw log of the fifth session's contact spawn]. Here, from
    // each start of a lift-off to the frame the probe leaves the ground (h > 0), and
    // on to 0.15 m above that height, the up speed stays at most 0.06 m/s.
    // On this ground either the slow end of each ramp or the step-free lift-off
    // alone keeps the lift-off slow, so the test fails only with both gone, as in
    // the fifth session. The contact test above and the unit tests in
    // `src/lift.rs` catch each one alone.
    let run = fly_on(StartKind::Hot, CONTACT_FUEL_KG, CONTACT_FRAMES, Some(Soft));
    let mut offs = Vec::new();
    for (i, w) in run.windows(2).enumerate() {
        if w[0].height <= 0.0 && w[1].height > 0.0 && w[1].up_speed > 0.0 {
            offs.push(i + 1);
        }
    }
    assert!(offs.len() >= 3, "contact off at {offs:?}");
    for &off in &offs {
        let from = off.saturating_sub((2.0 / SPAWN_DT) as usize);
        let fastest = run[from..]
            .iter()
            .take_while(|s| s.height < 0.15)
            .map(|s| s.up_speed)
            .fold(0.0, f64::max);
        assert!(fastest <= 0.06, "frame {off}: up speed {fastest}");
    }
    let top = run.iter().map(|s| s.height).fold(f64::MIN, f64::max);
    assert!(top > 0.3, "top {top}");
}
