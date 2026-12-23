//! The binding's axis conversions against DCS's own two views of one state. In
//! each frame DCS calls `ed_fm_set_current_state` (world axes), then
//! `ed_fm_set_current_state_body_axis` (body axes). Converted by the binding, the
//! world velocity and angular rate, rotated to body axes by the converted attitude,
//! equal the converted body values.
//!
//! - `fixtures/dcs/fixed-hot.log`: DCS 2.9.34, a hot start of `efm-probe-fixed`,
//!   which DCS throws up at the spawn.
//! - `fixtures/dcs/hot-lift.log`: DCS 2.9.33, `probe-hot-lift`, which climbs 5 m,
//!   holds, and lands.

use std::path::Path;
use std::sync::Mutex;

use dcs_efm::replay::{self, Call, Line, parse};
use dcs_efm::{BodyState, DcsConfig, Efm, Host, Vec3, WorldState};

fn fixture(name: &str) -> Vec<Call> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/dcs")
        .join(name);
    let log = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    parse(&log)
        .unwrap()
        .into_iter()
        .filter_map(|l| match l {
            Line::Call(c) => Some(c),
            _ => None,
        })
        .collect()
}

// ---- What the binding hands the aircraft during a replay ----

#[derive(Clone, Copy, Debug)]
enum Seen {
    World(WorldState),
    Body(BodyState),
}

static SEEN: Mutex<Vec<Seen>> = Mutex::new(Vec::new());

struct Rec;

impl Efm for Rec {
    fn configure(_cfg: &DcsConfig<'_>) -> Self {
        Rec
    }
    fn set_world_state(&mut self, s: &WorldState) {
        SEEN.lock().unwrap().push(Seen::World(*s));
    }
    fn set_body_state(&mut self, s: &BodyState) {
        SEEN.lock().unwrap().push(Seen::Body(*s));
    }
}

static HOST: Host<Rec> = Host::new();
/// One replay at a time: `HOST` and `SEEN` are shared.
static REPLAY: Mutex<()> = Mutex::new(());

/// One frame's two states, as the binding hands them to the aircraft.
struct Pair {
    frame: u64,
    world: WorldState,
    body: BodyState,
}

/// Replays `name` through the binding and pairs each body state with the world
/// state DCS passed just before it, on the same thread in the same frame.
fn pairs(name: &str) -> Vec<Pair> {
    let _g = REPLAY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    SEEN.lock().unwrap().clear();
    let mut last_world: Option<(u64, u32, WorldState)> = None;
    let mut out = Vec::new();
    for c in fixture(name) {
        replay::call(&HOST, &c).unwrap_or_else(|e| panic!("{name}: {e}"));
        for s in std::mem::take(&mut *SEEN.lock().unwrap()) {
            match s {
                Seen::World(w) => last_world = Some((c.frame, c.thread, w)),
                Seen::Body(body) => {
                    if let Some((frame, thread, world)) = last_world.take()
                        && (frame, thread) == (c.frame, c.thread)
                    {
                        out.push(Pair { frame, world, body });
                    }
                }
            }
        }
    }
    out
}

fn norm(v: Vec3) -> f64 {
    v.dot(v).sqrt()
}

/// How far `got` may be from `want`. The largest residual in both fixtures is
/// 5.9e-8 of the value's size, about half of `f32::EPSILON`, as if DCS computes one
/// of the two views in single precision [unverified]. One `f32::EPSILON` leaves twice
/// that margin. The absolute term only lets a zero rate equal zero.
fn close(got: Vec3, want: Vec3) -> bool {
    norm(got - want) <= f64::from(f32::EPSILON) * norm(want) + 1e-12
}

#[test]
fn world_states_rotated_to_body_axes_equal_the_body_states() {
    // (fixture, matched frames, frames at rest, largest speed m/s, largest rate rad/s)
    for (name, n, n_rest, speed, rate) in [
        ("fixed-hot.log", 151, 66, 3.0, 1.0),
        ("hot-lift.log", 364, 2, 1.5, 0.5),
    ] {
        let pairs = pairs(name);
        assert_eq!(pairs.len(), n, "{name}: frames with both states");
        let (mut rest, mut max_speed, mut max_rate) = (0, 0.0_f64, 0.0_f64);
        for p in &pairs {
            let to_body = p.world.attitude.conj();
            let v = to_body.rotate(p.world.velocity_ned);
            let w = to_body.rotate(p.world.angular_rate_ned);
            let at = format!("{name} frame {}", p.frame);
            assert!(
                close(w, p.body.rate),
                "{at}: rate {w:?} vs {:?}",
                p.body.rate
            );
            if p.world.velocity_ned == Vec3::ZERO {
                // At rest DCS reports a body velocity of 1e-5 m/s forward, not zero.
                assert_eq!(p.body.velocity, Vec3::new(1e-5, 0.0, 0.0), "{at}");
                rest += 1;
                continue;
            }
            assert!(
                close(v, p.body.velocity),
                "{at}: velocity {v:?} vs {:?}",
                p.body.velocity
            );
            max_speed = max_speed.max(norm(p.body.velocity));
            max_rate = max_rate.max(norm(p.body.rate));
        }
        assert_eq!(rest, n_rest, "{name}: frames at rest");
        // The craft moves and turns enough that a wrong sign shows.
        assert!(max_speed > speed, "{name}: largest speed {max_speed}");
        assert!(max_rate > rate, "{name}: largest rate {max_rate}");
    }
}
