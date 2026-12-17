//! The sign conventions DCS 2.9.33 shows in the probe traces under
//! `fixtures/dcs/`, checked against the binding's conversions.

use std::f64::consts::{PI, TAU};
use std::path::Path;
use std::sync::Mutex;

use dcs_efm::axes::{heading_from_dcs_yaw, quat_from_dcs};
use dcs_efm::replay::{self, Call, Line, parse};
use dcs_efm::{BalanceState, BodyState, Command, DcsConfig, Efm, Euler, Export, Host, WorldState};

fn fixture(name: &str) -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/dcs")
        .join(name);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn calls(log: &str) -> Vec<Call> {
    parse(log)
        .unwrap()
        .into_iter()
        .filter_map(|l| match l {
            Line::Call(c) => Some(c),
            _ => None,
        })
        .collect()
}

fn f(c: &Call, n: &str) -> f64 {
    c.arg(n).and_then(replay::Value::f64).unwrap()
}

/// `a - b`, wrapped to (-pi, pi].
fn angle_diff(a: f64, b: f64) -> f64 {
    let d = (a - b).rem_euclid(TAU);
    if d > PI { d - TAU } else { d }
}

/// The Euler angles of a raw `ed_fm_set_current_state` call's quaternion.
fn euler_of_state(c: &Call) -> Euler {
    quat_from_dcs(
        f(c, "quaternion_x"),
        f(c, "quaternion_y"),
        f(c, "quaternion_z"),
        f(c, "quaternion_w"),
    )
    .euler()
}

// ---- What the binding hands the aircraft during a replay ----

#[derive(Clone, Copy, Debug)]
enum Seen {
    Balance(BalanceState),
    World(WorldState),
    Body(BodyState),
    Command(Command),
}

static SEEN: Mutex<Vec<Seen>> = Mutex::new(Vec::new());

struct Rec;

impl Efm for Rec {
    fn configure(_cfg: &DcsConfig<'_>) -> Self {
        Rec
    }
    fn balance(&mut self, s: &mut BalanceState) -> bool {
        SEEN.lock().unwrap().push(Seen::Balance(*s));
        false
    }
    fn set_world_state(&mut self, s: &WorldState) {
        SEEN.lock().unwrap().push(Seen::World(*s));
    }
    fn set_body_state(&mut self, s: &BodyState) {
        SEEN.lock().unwrap().push(Seen::Body(*s));
    }
    fn command(&mut self, c: Command) {
        SEEN.lock().unwrap().push(Seen::Command(c));
    }
}

static HOST: Host<Rec> = Host::new();
/// One replay at a time: `HOST` and `SEEN` are shared.
static REPLAY: Mutex<()> = Mutex::new(());

fn replay_seen(name: &str) -> Vec<Seen> {
    let _g = REPLAY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    SEEN.lock().unwrap().clear();
    replay::replay(&HOST, &fixture(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
    std::mem::take(&mut *SEEN.lock().unwrap())
}

// ---- (a) Balance angles ----

#[test]
fn balance_angles_equal_the_euler_angles_of_the_next_world_state() {
    let seen = replay_seen("air.log");
    let mut checked = 0;
    for (i, s) in seen.iter().enumerate() {
        let Seen::Balance(b) = s else { continue };
        let next = seen[i + 1..]
            .iter()
            .find_map(|s| match s {
                Seen::World(w) => Some(w.euler()),
                _ => None,
            })
            .expect("a world state after the balance call");
        // DCS gives yaw 3pi/2 for the mission's heading of 90 degrees (east).
        assert!(
            angle_diff(b.yaw, next.yaw).abs() < 1e-6,
            "heading {} vs {}",
            b.yaw,
            next.yaw
        );
        assert!(
            (b.yaw.rem_euclid(TAU) - PI / 2.0).abs() < 1e-6,
            "east: {}",
            b.yaw
        );
        assert!((b.pitch - next.pitch).abs() < 1e-6);
        assert!((b.roll - next.roll).abs() < 1e-6);
        checked += 1;
    }
    assert_eq!(checked, 1, "one balance call per air start");
}

// ---- (b) Body-axis call angles ----

#[test]
fn body_axis_angles_follow_the_world_quaternion() {
    for name in ["cold.log", "hot.log", "air.log"] {
        let mut state = None;
        let (mut n, mut max_roll, mut max_pitch, mut max_heading) = (0, 0f64, 0f64, 0f64);
        for c in calls(&fixture(name)) {
            match c.export {
                Export::SetCurrentState => state = Some(euler_of_state(&c)),
                Export::SetCurrentStateBodyAxis => {
                    let e = state.expect("world state before the body-axis call");
                    let heading = heading_from_dcs_yaw(f(&c, "yaw"));
                    let (pitch, roll) = (f(&c, "pitch"), f(&c, "roll"));
                    // DCS's body-axis angles look rounded near zero (roll steps of
                    // 2^-11 rad), so the bound is 5e-4 rad; the opposite sign misses
                    // it by twice the angle.
                    let tol = 5e-4;
                    assert!(
                        angle_diff(heading, e.yaw).abs() < tol,
                        "{name}: heading {heading} vs {}",
                        e.yaw
                    );
                    assert!((pitch - e.pitch).abs() < tol, "{name}: pitch");
                    assert!((roll - e.roll).abs() < tol, "{name}: roll");
                    max_roll = max_roll.max(roll.abs());
                    max_pitch = max_pitch.max(pitch.abs());
                    max_heading = max_heading.max(angle_diff(heading, 0.0).abs());
                    n += 1;
                }
                _ => {}
            }
        }
        assert!(n >= 200, "{name}: {n} body-axis calls");
        if name != "air.log" {
            // The ground runs tip over: each sign is tested by a large angle.
            assert!(max_roll > 0.4, "{name}: roll {max_roll}");
            assert!(max_pitch > 0.1, "{name}: pitch {max_pitch}");
            assert!(max_heading > 0.03, "{name}: heading {max_heading}");
        }
    }
}

// ---- (c) Angle of attack and sideslip ----

/// Below this airspeed DCS's aoa and aos do not follow the body velocity.
const AERO_MIN_SPEED: f64 = 1.0;

#[test]
fn aoa_and_aos_follow_the_body_velocity() {
    for name in ["cold.log", "hot.log", "air.log"] {
        let mut n = 0;
        let (mut aoa_neg, mut aoa_pos, mut aos_pos) = (false, false, false);
        for s in replay_seen(name) {
            let Seen::Body(b) = s else { continue };
            let v = b.velocity - b.wind;
            let speed = v.dot(v).sqrt();
            assert_eq!(b.wind, dcs_efm::Vec3::ZERO, "{name}: no wind in the runs");
            if speed < AERO_MIN_SPEED {
                continue;
            }
            assert!((b.aoa - v.z.atan2(v.x)).abs() < 1e-9, "{name}: aoa");
            assert!((b.aos - (v.y / speed).asin()).abs() < 1e-9, "{name}: aos");
            aoa_neg |= b.aoa < -0.3;
            aoa_pos |= b.aoa > 0.3;
            aos_pos |= b.aos > 0.3;
            n += 1;
        }
        assert!(n > 10, "{name}: {n} calls at speed");
        assert!(aoa_pos, "{name}: positive aoa tested");
        if name != "air.log" {
            assert!(aoa_neg && aos_pos, "{name}: aoa and aos signs tested");
        }
    }
}

/// `(aoa, aos, V)` of a velocity in DCS body axes: aoa = `atan2(-vy, vx)`,
/// aos = `asin(vz / V)`, with V the speed.
fn aero_angles(v: [f64; 3]) -> (f64, f64, f64) {
    let s = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    ((-v[1]).atan2(v[0]), (v[2] / s).asin(), s)
}

#[test]
fn aoa_and_aos_use_the_air_velocity() {
    let all = calls(&fixture("air-wind.log"));

    // The mission has wind, so ground and air velocity differ.
    let mut atmospheres = 0;
    for c in all.iter().filter(|c| c.export == Export::SetAtmosphere) {
        let w = [f(c, "wind_vx"), f(c, "wind_vy"), f(c, "wind_vz")];
        assert!(w[0].hypot(w[1]).hypot(w[2]) > 20.0, "wind {w:?}");
        atmospheres += 1;
    }
    assert!(atmospheres >= 200, "{atmospheres} atmosphere calls");

    let body: Vec<&Call> = all
        .iter()
        .filter(|c| c.export == Export::SetCurrentStateBodyAxis)
        .collect();
    let spawn_frame = body[0].frame;
    let wind = |c: &Call| [f(c, "wind_vx"), f(c, "wind_vy"), f(c, "wind_vz")];
    let (mut spawn, mut n, mut max_aos) = (0, 0, 0f64);
    for (i, c) in body.iter().enumerate() {
        let v = [f(c, "vx"), f(c, "vy"), f(c, "vz")];
        let (aoa, aos) = (
            f(c, "common_angle_of_attack"),
            f(c, "common_angle_of_slide"),
        );
        let (g_aoa, g_aos, _) = aero_angles(v);
        if c.frame == spawn_frame {
            // In the spawn frame, the angles ignore the wind.
            assert!((aoa - g_aoa).abs() < 1e-9 && (aos - g_aos).abs() < 1e-9);
            spawn += 1;
            continue;
        }
        // DCS subtracts this call's wind, except in the first frame after the
        // spawn, where it subtracts approximately the wind of the call before.
        let w = if c.frame == spawn_frame + 1 {
            let own = wind(c);
            let (o_aoa, o_aos, _) = aero_angles([v[0] - own[0], v[1] - own[1], v[2] - own[2]]);
            let own_err = (aoa - o_aoa).abs().max((aos - o_aos).abs());
            assert!(own_err > 1e-4, "seq {}: own wind fits ({own_err})", c.seq);
            wind(body[i - 1])
        } else {
            wind(c)
        };
        let (a_aoa, a_aos, s) = aero_angles([v[0] - w[0], v[1] - w[1], v[2] - w[2]]);
        assert!(s >= AERO_MIN_SPEED, "air speed {s}");
        let err = (aoa - a_aoa).abs().max((aos - a_aos).abs());
        assert!(err < 1e-6, "seq {}: air velocity misses by {err}", c.seq);
        assert!(
            (aos - g_aos).abs() > 0.1,
            "seq {}: ground velocity fits aos",
            c.seq
        );
        max_aos = max_aos.max(aos);
        n += 1;
    }
    assert_eq!(spawn, 2, "two body-axis calls in the spawn frame");
    assert!(n >= 199, "{n} body-axis calls after the spawn frame");
    assert!(max_aos > 0.5, "the crosswind gives a large aos: {max_aos}");
}

// ---- (d) Axis commands ----

#[test]
fn scripted_axis_values_reach_the_aircraft_unchanged() {
    // The scripted run sent 0.3125, then -0.6875, on each axis id.
    let ids = [
        Command::PITCH,
        Command::ROLL,
        Command::RUDDER,
        Command::THROTTLE,
        Command::COLLECTIVE,
    ];
    assert_eq!(ids, [2001, 2002, 2003, 2004, 2087]);
    let scripted = [0.3125f32, -0.6875];
    let raw: Vec<(i32, f32)> = calls(&fixture("axis-commands.log"))
        .iter()
        .filter(|c| c.export == Export::SetCommand)
        .map(|c| {
            (
                c.arg("command").and_then(replay::Value::i32).unwrap(),
                c.arg("value").and_then(replay::Value::f32).unwrap(),
            )
        })
        .collect();
    let got: Vec<(i32, f32)> = replay_seen("axis-commands.log")
        .into_iter()
        .filter_map(|s| match s {
            Seen::Command(c) => Some((c.id, c.value)),
            _ => None,
        })
        .collect();
    assert_eq!(got.len(), raw.len());
    for (g, r) in got.iter().zip(&raw) {
        assert_eq!((g.0, g.1.to_bits()), (r.0, r.1.to_bits()));
    }
    for id in ids {
        let vals: Vec<f32> = got
            .iter()
            .filter(|(i, v)| *i == id && scripted.contains(v))
            .map(|&(_, v)| v)
            .collect();
        assert_eq!(vals, scripted, "id {id}");
    }
}
