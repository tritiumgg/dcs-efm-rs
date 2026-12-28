//! The sign conventions DCS 2.9.33 and 2.9.34 show in the probe traces under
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

// ---- (e) Axis commands with input devices connected ----

/// The `ed_fm_set_command` calls of a fixture: frame, id and value.
fn commands(name: &str) -> Vec<(u64, i32, f32)> {
    calls(&fixture(name))
        .iter()
        .filter(|c| c.export == Export::SetCommand)
        .map(|c| {
            (
                c.frame,
                c.arg("command").and_then(replay::Value::i32).unwrap(),
                c.arg("value").and_then(replay::Value::f32).unwrap(),
            )
        })
        .collect()
}

/// The frame DCS sent `1609 = 1` three times in: the owner left the mission for
/// DCS's controls screen there and set an invert and a curve on the pitch axis.
const SHAPING_FRAME: u64 = 32_998;

/// The device commands of `id` after the scripted command at `frame`.
fn after(cmds: &[(u64, i32, f32)], frame: u64, id: i32) -> Option<(u64, f32)> {
    let i = cmds
        .iter()
        .position(|&(f, i, v)| f == frame && i == id && [0.3125, -0.6875].contains(&v))
        .unwrap_or_else(|| panic!("no scripted {id} in frame {frame}"));
    cmds[i + 1..]
        .iter()
        .find(|c| c.1 == id)
        .map(|&(f, _, v)| (f, v))
}

#[test]
fn scripted_axis_values_arrive_unchanged_with_devices_and_shaping() {
    let cmds = commands("device-axes.log");
    let pauses: Vec<u64> = cmds
        .iter()
        .filter(|c| (c.1, c.2) == (1609, 1.0))
        .map(|c| c.0)
        .collect();
    assert_eq!(pauses, [19_356, SHAPING_FRAME, SHAPING_FRAME]);

    // Before the shaping: one pitch hold. After it: the five axes, as sent.
    let scripted: Vec<(u64, i32, f32)> = cmds
        .iter()
        .copied()
        .filter(|c| [0.3125, -0.6875].contains(&c.2))
        .collect();
    let mut want = vec![(20_935, 2001, 0.3125)];
    for (i, id) in [2001, 2002, 2003, 2004, 2087].into_iter().enumerate() {
        let f = [34_562, 35_110, 35_675, 36_246, 36_811][i];
        let g = [34_836, 35_390, 35_961, 36_528, 37_093][i];
        want.extend([(f, id, 0.3125), (g, id, -0.6875)]);
    }
    assert_eq!(scripted, want);
}

#[test]
fn the_next_device_value_replaces_a_held_value() {
    let cmds = commands("device-axes.log");
    // The pedals send a new value in almost every input poll: the next one
    // replaces the held value 2-3 frames later.
    assert_eq!(after(&cmds, 35_675, 2003).unwrap().0, 35_678);
    assert_eq!(after(&cmds, 35_961, 2003).unwrap().0, 35_963);
    // A hold lasts until the device next sends that axis. The owner's nudge ended
    // the first pitch hold. The untouched force-feedback base ended the second
    // (pitch moved by 3e-5); the owner's moves to the stops ended the roll hold.
    assert_eq!(after(&cmds, 20_935, 2001).map(|a| a.0), Some(30_477));
    let (f, v) = after(&cmds, 34_836, 2001).unwrap();
    assert_eq!((f, v), (36_472, -0.004_180_908));
    let (f, v) = after(&cmds, 35_390, 2002).unwrap();
    assert_eq!((f, v), (39_588, -0.023_590_088));
    // No device is bound to the throttle or the collective: those holds last.
    assert_eq!(after(&cmds, 36_528, 2004), None);
    assert_eq!(after(&cmds, 37_093, 2087), None);
}

#[test]
fn device_pitch_changes_sign_across_the_shaping_and_forward_arrives_as_plus_one() {
    let cmds = commands("device-axes.log");
    let last_before = |id| {
        cmds.iter()
            .rfind(|c| c.0 < SHAPING_FRAME && c.1 == id)
            .unwrap()
            .2
    };
    let first_after = |id| {
        cmds.iter()
            .find(|c| c.0 > SHAPING_FRAME && c.1 == id)
            .unwrap()
    };
    // Across the controls screen, roll, not shaped, came back within 2e-4; pitch
    // came back with the opposite sign and about 1/20 the size. That is what an
    // invert and a curve give if the stick did not move in pitch then, which the
    // log cannot show.
    let (roll0, roll1) = (last_before(2002), first_after(2002).2);
    assert!((roll0 - roll1).abs() < 2e-4, "roll {roll0} -> {roll1}");
    let (pitch0, pitch1) = (last_before(2001), first_after(2001).2);
    assert_eq!((pitch0, pitch1), (0.094_146_73, -0.004_516_601_6));

    // In this fixture, no device pitch value repeats the one before it before the
    // settings, and many do after them; roll repeats none after them. In the whole
    // spawn: pitch 14 before and 1,872 after, roll 7 and 7 (raw log).
    let repeats = |id, after_shaping: bool| {
        let v: Vec<f32> = cmds
            .iter()
            .filter(|c| c.1 == id && (c.0 > SHAPING_FRAME) == after_shaping)
            .filter(|c| ![0.3125, -0.6875].contains(&c.2))
            .map(|c| c.2)
            .collect();
        v.windows(2).filter(|w| w[0] == w[1]).count()
    };
    assert_eq!(repeats(2001, false), 0);
    assert!(repeats(2001, true) > 50, "{}", repeats(2001, true));
    assert_eq!(repeats(2002, true), 0);

    // With the invert set, the owner pushed the stick full forward and back: pitch
    // went to +1 and stayed at or above 0. The sign of forward without the invert
    // is not shown: no earlier move has a known direction.
    let fwd: Vec<f32> = commands("device-forward.log")
        .into_iter()
        .filter(|c| c.1 == 2001)
        .map(|c| c.2)
        .collect();
    assert_eq!(fwd.iter().copied().fold(f32::MIN, f32::max), 1.0);
    assert!(fwd.iter().all(|&v| v > -1e-4), "only forward");
}

#[test]
fn device_forward_arrives_as_minus_one_with_no_dcs_invert() {
    // DCS 2.9.34.31370, no invert and no curve set in DCS. The stick base is
    // mounted reversed, and its vendor software inverted its Y axis to correct
    // for it (owner's statement). The owner pushed the stick full forward,
    // held it, brought it back by hand and left it.
    let pitch: Vec<(u64, f32)> = commands("device-push.log")
        .into_iter()
        .filter(|c| c.1 == Command::PITCH)
        .map(|c| (c.0, c.2))
        .collect();
    assert_eq!(pitch.len(), 1_864);

    // At rest before the push: -0.217.
    let rest: Vec<f32> = pitch.iter().filter(|p| p.0 < 26_620).map(|p| p.1).collect();
    assert_eq!(rest.len(), 7);
    assert!(
        rest.iter().all(|v| (-0.218..-0.217).contains(v)),
        "{rest:?}"
    );

    // Full forward arrives as exactly -1.0, in frame 26,730. Pitch is below -0.95
    // from frame 26,723 to 27,323; DCS sends no pitch in frames 26,731-27,312
    // while the stick stays at the stop (raw log).
    let min = pitch.iter().map(|p| p.1).fold(f32::MAX, f32::min);
    assert_eq!(min, -1.0);
    assert_eq!(pitch.iter().find(|p| p.1 == -1.0).unwrap().0, 26_730);
    let below: Vec<u64> = pitch.iter().filter(|p| p.1 < -0.95).map(|p| p.0).collect();
    assert_eq!((below[0], *below.last().unwrap()), (26_723, 27_323));

    // Only forward: every value is below 0. The return passes -0.0026 and settles
    // near -0.068, where the owner left the stick.
    assert!(pitch.iter().all(|p| p.1 < 0.0));
    let max = pitch.iter().map(|p| p.1).fold(f32::MIN, f32::max);
    assert!((-0.003..-0.002).contains(&max), "{max}");
    let end: Vec<f32> = pitch
        .iter()
        .filter(|p| p.0 >= 27_620)
        .map(|p| p.1)
        .collect();
    assert!(!end.is_empty());
    assert!(end.iter().all(|v| (-0.07..-0.066).contains(v)), "{end:?}");
}

// ---- (f) A stick base mounted reversed, with its vendor inverts off ----

/// The device commands of `id`: frame and value.
fn axis(cmds: &[(u64, i32, f32)], id: i32) -> Vec<(u64, f32)> {
    cmds.iter()
        .filter(|c| c.1 == id)
        .map(|c| (c.0, c.2))
        .collect()
}

/// The frames where `v` first reaches `stop` after it was last on the near side
/// of `back` (a crossing with hysteresis, so noise at the stop counts once).
fn reaches(vals: &[(u64, f32)], stop: f32, back: f32) -> Vec<u64> {
    let far = |v: f32| if stop > 0.0 { v >= stop } else { v <= stop };
    let near = |v: f32| if stop > 0.0 { v < back } else { v > back };
    let mut armed = true;
    let mut out = Vec::new();
    for &(f, v) in vals {
        if armed && far(v) {
            out.push(f);
            armed = false;
        } else if near(v) {
            armed = true;
        }
    }
    out
}

#[test]
fn a_reversed_base_with_its_vendor_inverts_off_sends_forward_as_plus_one_and_right_as_minus_one() {
    // DCS 2.9.34.31370, no invert and no curve set in DCS. The stick base is
    // mounted reversed on purpose, and its vendor software normally inverts its X
    // and Y axes to correct for it; here he had turned both off (owner's
    // statement). So the owner's forward push is the base's own aft, and his right
    // push its own left: these are not the signs of a normally mounted base. The
    // owner pushed full forward three times, then full right.
    let cmds = commands("device-noinvert.log");
    let (pitch, roll) = (axis(&cmds, Command::PITCH), axis(&cmds, Command::ROLL));
    // Every axis command of the spawn is kept (raw log).
    assert_eq!((pitch.len(), roll.len()), (9_684, 7_998));

    // At rest before the pushes, pitch is near -0.1.
    assert!(
        pitch
            .iter()
            .filter(|p| p.0 < 85_600)
            .all(|p| (-0.11..-0.08).contains(&p.1))
    );

    // Forward: pitch reaches +1.0 exactly, three times; it never goes below -0.21.
    assert_eq!(reaches(&pitch, 0.95, 0.5), [85_759, 87_457, 89_634]);
    let first_ones: Vec<u64> = reaches(&pitch, 1.0, 0.5);
    assert_eq!(first_ones, [85_765, 87_465, 89_643]);
    let min = pitch.iter().map(|p| p.1).fold(f32::MAX, f32::min);
    assert!((-0.21..-0.20).contains(&min), "{min}");
    // Roll stays small during the forward pushes.
    assert!(
        roll.iter()
            .filter(|r| (85_000..91_500).contains(&r.0))
            .all(|r| (-0.004..0.16).contains(&r.1))
    );

    // Right: roll reaches -1.0 exactly, once, and never goes above 0.16; pitch
    // stays near rest, between -0.21 and -0.17.
    assert_eq!(reaches(&roll, -0.95, -0.5), [91_753]);
    assert_eq!(reaches(&roll, -1.0, -0.5), [91_758]);
    let max = roll.iter().map(|r| r.1).fold(f32::MIN, f32::max);
    assert!((0.15..0.16).contains(&max), "{max}");
    assert!(
        pitch
            .iter()
            .filter(|p| p.0 > 91_500)
            .all(|p| (-0.21..-0.17).contains(&p.1))
    );

    // With the vendor Y invert on (owner's statement), the same base sent forward
    // as -1.0 (`device-push.log`). A normally mounted base with no invert anywhere is
    // inferred, not flown, to send the signs of the inverts-on case: forward
    // negative, right positive, as DCS's stock helicopters read +2001 as aft and
    // +2002 as right.
    let pushed = axis(&commands("device-push.log"), Command::PITCH);
    assert_eq!(pushed.iter().map(|p| p.1).fold(f32::MAX, f32::min), -1.0);
}

// ---- (g) A scripted hold with the stick untouched ----

/// The frames after a spawn's `ed_fm_configure` that show whether DCS's
/// force-feedback option was on: with it on, DCS reads the stick-force ids once
/// per simulation step and once more per rendered frame; with it off, once per
/// step. Returns how many of the frames 1 to 59 after the configure read 2123
/// twice.
fn double_reads(name: &str) -> usize {
    let all = calls(&fixture(name));
    let cfg = all
        .iter()
        .find(|c| c.export == Export::Configure)
        .unwrap()
        .frame;
    let mut per_frame = std::collections::BTreeMap::new();
    for c in &all {
        if c.export == Export::GetParam
            && c.arg("param_enum").and_then(replay::Value::u32) == Some(2123)
            && (cfg + 1..cfg + 60).contains(&c.frame)
        {
            *per_frame.entry(c.frame).or_insert(0) += 1;
        }
    }
    assert_eq!(per_frame.len(), 59, "{name}: a read in every frame");
    per_frame.values().filter(|&&n| n == 2).count()
}

#[test]
fn a_scripted_pitch_hold_stands_until_the_device_next_sends_pitch_with_the_option_on_and_off() {
    // DCS 2.9.34.31370, `efm-probe` hot start, the probe asking for no force. A
    // script sent `LoSetCommand(2001, 0.3125)` at 26.75 s (on) and 26.41 s (off)
    // after the configure; the owner kept his hands off the stick until he was
    // asked to move it, at 85 s and 90 s.
    assert_eq!(double_reads("device-hold.log"), 20);
    assert_eq!(double_reads("device-hold-ffb-off.log"), 0);

    // (fixture, hold frame, next pitch frame and value, roll frames in between)
    let cases: [(&str, u64, u64, f32, &[u64]); 2] = [
        ("device-hold.log", 49_591, 59_666, -0.047_729_492, &[]),
        (
            "device-hold-ffb-off.log",
            68_245,
            79_117,
            0.048_400_88,
            &[74_157, 74_326, 75_832, 75_999],
        ),
    ];
    for (name, hold, next, value, rolls) in cases {
        let cmds = commands(name);
        let i = cmds
            .iter()
            .position(|c| c.1 == Command::PITCH && c.2 == 0.3125)
            .unwrap_or_else(|| panic!("{name}: no hold"));
        assert_eq!(cmds[i].0, hold, "{name}");
        // The next pitch value ends the hold: 60.45 s (on) and 65.23 s (off)
        // later, at DCS's step of 0.006 s.
        let n = cmds[i + 1..]
            .iter()
            .find(|c| c.1 == Command::PITCH)
            .unwrap();
        assert_eq!((n.0, n.2), (next, value), "{name}");
        // Until then DCS sends no pitch. Roll values in between (drifts of
        // 3e-4 with the option off) leave the pitch hold standing.
        let between: Vec<&(u64, i32, f32)> =
            cmds[i + 1..].iter().take_while(|c| c.0 < next).collect();
        assert!(between.iter().all(|c| c.1 == Command::ROLL), "{name}");
        let mut frames: Vec<u64> = between.iter().map(|c| c.0).collect();
        frames.dedup();
        assert_eq!(frames, rolls, "{name}");
        assert!(
            between.iter().all(|c| (-0.027..-0.026).contains(&c.2)),
            "{name}"
        );
    }
}
