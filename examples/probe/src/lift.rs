//! The probe's lift mode: a ground-started probe climbs a few meters, holds, and
//! lands again, so a log shows DCS's calls around liftoff and touchdown.
//!
//! The mode is armed by an internal fuel within [`ARM_TOLERANCE_KG`] of a marker
//! fuel before a cold or hot start: [`LIFT_FUEL_KG`] arms the lift profile,
//! [`STEP_FUEL_KG`] the step profile, [`CONTACT_FUEL_KG`] the contact profile. DCS sends the mission's fuel through
//! `ed_fm_set_internal_fuel` before the start call [seen in DCS 2.9.33.31054:
//! `fixtures/dcs/cold.log`, `hot.log`]. Any other fuel, and any air start, keeps the
//! probe's neutral answers. Every number here is a made-up round test value.
//!
//! Every profile runs on model time, the sum of `ed_fm_simulate`'s `dt` from the
//! start. The height is `-position_ned.z - surface.height`.
//!
//! The lift profile: rest on the ground until [`T_LIFT_S`], take the rest height
//! there, climb at [`CLIMB_RATE`] to [`HOLD_HEIGHT_M`] above it, hold for [`HOLD_S`],
//! descend at [`DESCENT_RATE`], and once the height is within [`LANDED_M`] of the
//! rest height return zero loads for the rest of the spawn. At [`T_END_S`] the loads
//! go to zero whatever the phase.
//!
//! The step profile lifts the probe in small steps, then fast, so a log shows where
//! ground contact ends for each. Until [`STEP_T_LIFT_S`] it pushes up with
//! [`GROUND_SHARE`] of the weight and levels the probe, which stays on the ground;
//! the rest height is taken there, under that share of the weight. It then follows
//! [`STEP_SEGMENTS`] from the rest height: a slow climb with holds, a descent to the rest height, a settle on the
//! ground, a fast climb, a hold and a descent. Each move speeds up and slows down at
//! [`STEP_ACCEL`]. In the last descent, once the height is within [`LANDED_M`] of the
//! rest height, the loads are zero for the rest of the spawn. At [`STEP_T_END_S`]
//! the loads go to zero whatever the phase. While this profile is armed, the probe
//! logs every call for [`STEP_LOG_FRAMES`] frames ([`Lift::log_frames`]).
//!
//! The contact profile works as the step profile, with [`CONTACT_SEGMENTS`] in place
//! of [`STEP_SEGMENTS`], so a log shows three slow lift-offs and three touchdowns at
//! fixed descent speeds. Before each climb the push rises from [`GROUND_SHARE`] of
//! the weight to [`RAMP_SHARE`] over 2 s and on to all of it over [`SLOW_RAMP_S`].
//! A 2 s ramp to the full weight lifted the probe at 0.09 m/s before the climb, a
//! step to 1.064 of the weight at the climb's start followed, and the probe left
//! the ground at 0.55 m/s [seen in DCS 2.9.34.31370: the raw log of the contact spawn
//! of the fifth session (`probe-hot-contact`)]; a fit of the ground push there says the ground goes soft as it unloads
//! \[unverified\]. So each lift-off starts from
//! the measured height and speed, with no acceleration feedforward: under speed
//! control alone, at most [`LIFTOFF_ACCEL`], it climbs at [`LIFTOFF_RATE`] until the
//! probe is [`LIFTOFF_CLEAR_M`] above the rest height, or for at most
//! [`LIFTOFF_MAX_S`]. A climb at the same speed to 0.5 m follows, so the command has
//! no step there. Whether the probe then leaves the ground at the lift-off speed in
//! DCS is \[unverified\]. Each
//! descent aims [`CONTACT_BELOW_M`] below the rest height, so the probe meets the
//! ground at its full descent speed, and a settle on the ground follows it. A
//! ground or ramp segment makes the next move start from the rest height. The rest
//! height is taken again through each ramp, so each climb and descent is measured
//! from where the probe sits under its own push at the ramp's end. At [`CONTACT_T_END_S`] the loads go to zero whatever the phase. While
//! this profile is armed, the probe logs every call for [`CONTACT_LOG_FRAMES`]
//! frames.
//!
//! Limit: the rest height is taken with the wheels carrying only part of the
//! weight, so it sits below the height at which the probe rests on its wheels under
//! its full weight. In DCS 2.9.33.31054 the rest height was 1.219 m and the probe
//! sat at about 1.37 m on its wheels, so the 0.05 and 0.1 m holds stayed on the
//! ground, the probe left it only near the 0.2 m hold, and the last descent never
//! came within [`LANDED_M`] of the rest height: the loads ran until
//! [`STEP_T_END_S`] [seen in DCS 2.9.33.31054: `fixtures/dcs/hot-steps.log`].
//! The contact profile takes its first rest height the same way, but takes it again
//! at the end of each ramp, with the push at the full weight. Whether the probe
//! then rests on its wheels or floats just above them is \[unverified\]; if the posts
//! still carry part of the weight, its lift-offs come later than commanded, and the
//! loads may run until [`CONTACT_T_END_S`].

use dcs_efm::axes::G;
use dcs_efm::{Loads, MassState, StartKind, Surface, Vec3, WorldState};

/// The internal fuel that arms the lift mode, kg. Test value.
pub const LIFT_FUEL_KG: f64 = 123.0;
/// The internal fuel that arms the step profile, kg. Test value.
pub const STEP_FUEL_KG: f64 = 130.0;
/// How close the fuel must be to a marker fuel, kg. Test value.
pub const ARM_TOLERANCE_KG: f64 = 0.5;
/// Model time on the ground before the climb, s. Test value.
pub const T_LIFT_S: f64 = 2.0;
/// Commanded climb speed, m/s. Test value.
pub const CLIMB_RATE: f64 = 1.5;
/// Hold height above the rest height, m. Test value.
pub const HOLD_HEIGHT_M: f64 = 5.0;
/// Hold time, s. Test value.
pub const HOLD_S: f64 = 3.0;
/// Commanded descent speed, m/s. Test value.
pub const DESCENT_RATE: f64 = 1.0;
/// Height above the rest height that counts as landed, m. Test value.
pub const LANDED_M: f64 = 0.1;
/// Model time after which the loads are zero in any phase, s. Test value.
pub const T_END_S: f64 = 14.5;
/// Step profile: model time on the ground before the first climb, s. Test value.
pub const STEP_T_LIFT_S: f64 = 4.0;
/// Step profile: share of the weight the probe carries while on the ground. Test
/// value.
pub const GROUND_SHARE: f64 = 0.5;
/// Step profile: acceleration at the start and end of each move, m/s2. Test value.
pub const STEP_ACCEL: f64 = 1.0;
/// Step profile: model time after which the loads are zero in any phase, s. Test
/// value.
pub const STEP_T_END_S: f64 = 45.0;
/// Frames after the spawn's `ed_fm_configure` in which the probe logs every call
/// while the step profile is armed: 48 s at a 0.006 s step. Test value.
pub const STEP_LOG_FRAMES: u64 = 8_000;

/// The internal fuel that arms the contact profile, kg. Test value, away from the
/// other markers.
pub const CONTACT_FUEL_KG: f64 = 150.0;
/// Contact profile: height below the rest height each descent aims at, m. Test
/// value.
pub const CONTACT_BELOW_M: f64 = 0.3;
/// Contact profile: model time after which the loads are zero in any phase, s.
/// Test value.
pub const CONTACT_T_END_S: f64 = 110.0;
/// Frames after the spawn's `ed_fm_configure` in which the probe logs every call
/// while the contact profile is armed: 114 s at a 0.006 s step. Test value.
pub const CONTACT_LOG_FRAMES: u64 = 19_000;
/// Contact profile: height above the rest height a lift-off climbs to under speed
/// control alone, m. Test value, chosen to lie past the height at which ground
/// contact ends \[unverified\].
pub const LIFTOFF_CLEAR_M: f64 = 0.15;
/// Contact profile: lift-off climb speed, m/s. Test value.
pub const LIFTOFF_RATE: f64 = 0.05;
/// Contact profile: largest vertical acceleration a lift-off commands, m/s2, so
/// the push stays within 2% of the weight of what holds the probe. Test value.
pub const LIFTOFF_ACCEL: f64 = 0.2;
/// Contact profile: longest a lift-off waits to clear [`LIFTOFF_CLEAR_M`] before
/// the profile goes on, s. Test value, twice the time the climb takes.
pub const LIFTOFF_MAX_S: f64 = 6.0;

/// One part of the step and contact profiles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Segment {
    /// Move to this height above the rest height, m, at most at this speed, m/s.
    Move(f64, f64),
    /// Hold the last height, s.
    Hold(f64),
    /// Push up with [`GROUND_SHARE`] of the weight and level the probe, s.
    Ground(f64),
    /// Change the push from one share of the weight to another, at a steady rate,
    /// and level the probe: from, to, s.
    Ramp(f64, f64, f64),
    /// Lift off: climb at this speed, m/s, under speed control alone, from the
    /// height and speed the probe has, until it is this height above the rest
    /// height, m, or for at most this long, s. Then the next segment starts.
    Liftoff(f64, f64, f64),
    /// Climb from the last height to this height, m, starting at this speed, m/s,
    /// and slowing down at [`STEP_ACCEL`]; it follows a [`Segment::Liftoff`] of the
    /// same speed, so the climb has no acceleration step.
    Climb(f64, f64),
}

/// The step profile after [`STEP_T_LIFT_S`]. Test values.
pub const STEP_SEGMENTS: [Segment; 13] = [
    Segment::Move(0.05, 0.05),
    Segment::Hold(2.0),
    Segment::Move(0.1, 0.05),
    Segment::Hold(2.0),
    Segment::Move(0.2, 0.05),
    Segment::Hold(2.0),
    Segment::Move(0.5, 0.05),
    Segment::Hold(2.0),
    Segment::Move(0.0, 0.1),
    Segment::Ground(3.0),
    Segment::Move(2.0, 1.0),
    Segment::Hold(1.0),
    Segment::Move(0.0, 0.5),
];

/// Contact profile: the push's share of the weight at the end of the fast part of
/// each ramp. Test value.
pub const RAMP_SHARE: f64 = 0.95;
/// Contact profile: length of the slow part of each ramp, from [`RAMP_SHARE`] to the
/// full weight, s. Test value.
pub const SLOW_RAMP_S: f64 = 10.0;

/// The contact profile after [`STEP_T_LIFT_S`]: three times a ramp of the push from
/// [`GROUND_SHARE`] to [`RAMP_SHARE`] of the weight over 2 s and on to the full
/// weight over [`SLOW_RAMP_S`], a lift-off at [`LIFTOFF_RATE`] to
/// [`LIFTOFF_CLEAR_M`], a climb at the same speed to 0.5 m, a hold, a descent at
/// 0.1, 0.25 and then 0.5 m/s to [`CONTACT_BELOW_M`] below the rest height, and a
/// settle on the ground. Test values.
pub const CONTACT_SEGMENTS: [Segment; 21] = [
    Segment::Ramp(GROUND_SHARE, RAMP_SHARE, 2.0),
    Segment::Ramp(RAMP_SHARE, 1.0, SLOW_RAMP_S),
    Segment::Liftoff(LIFTOFF_CLEAR_M, LIFTOFF_RATE, LIFTOFF_MAX_S),
    Segment::Climb(0.5, LIFTOFF_RATE),
    Segment::Hold(2.0),
    Segment::Move(-CONTACT_BELOW_M, 0.1),
    Segment::Ground(3.0),
    Segment::Ramp(GROUND_SHARE, RAMP_SHARE, 2.0),
    Segment::Ramp(RAMP_SHARE, 1.0, SLOW_RAMP_S),
    Segment::Liftoff(LIFTOFF_CLEAR_M, LIFTOFF_RATE, LIFTOFF_MAX_S),
    Segment::Climb(0.5, LIFTOFF_RATE),
    Segment::Hold(2.0),
    Segment::Move(-CONTACT_BELOW_M, 0.25),
    Segment::Ground(3.0),
    Segment::Ramp(GROUND_SHARE, RAMP_SHARE, 2.0),
    Segment::Ramp(RAMP_SHARE, 1.0, SLOW_RAMP_S),
    Segment::Liftoff(LIFTOFF_CLEAR_M, LIFTOFF_RATE, LIFTOFF_MAX_S),
    Segment::Climb(0.5, LIFTOFF_RATE),
    Segment::Hold(2.0),
    Segment::Move(-CONTACT_BELOW_M, 0.5),
    Segment::Ground(3.0),
];

/// Largest commanded vertical or horizontal acceleration, m/s2. Test value.
pub const MAX_ACCEL: f64 = 3.0;
/// Largest commanded angular acceleration, rad/s2. Test value.
pub const MAX_ANGULAR_ACCEL: f64 = 2.0;
/// Height gain, 1/s2. Test value.
pub const KP_HEIGHT: f64 = 4.0;
/// Vertical speed gain, 1/s. Test value.
pub const KD_HEIGHT: f64 = 4.0;
/// Horizontal speed damping gain, 1/s. Test value.
pub const KD_HORIZONTAL: f64 = 1.0;
/// Roll and pitch angle gain, 1/s2. Test value.
pub const KP_ATTITUDE: f64 = 4.0;
/// Body rate damping gain, 1/s. Test value.
pub const KD_RATE: f64 = 4.0;

/// The lift mode's state for one spawn. [`Lift::NEUTRAL`] until armed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lift {
    fuel: f64,
    profile: Profile,
    t: f64,
    rest: Option<f64>,
    /// Profile time skipped by lift-offs that cleared early, s.
    skipped: f64,
    /// In a lift-off: its clear height above the rest height, m.
    lifting: Option<f64>,
    landed: bool,
    world: Option<WorldState>,
    surface: Option<Surface>,
    mass: Option<MassState>,
}

impl Default for Lift {
    fn default() -> Self {
        Self::NEUTRAL
    }
}

/// The profile a spawn flies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    /// Neutral answers.
    Neutral,
    /// The lift profile, armed by [`LIFT_FUEL_KG`].
    Lift,
    /// The step profile, armed by [`STEP_FUEL_KG`].
    Steps,
    /// The contact profile, armed by [`CONTACT_FUEL_KG`].
    Contact,
}

/// What the step or contact profile commands at one time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    /// Push up with this share of the weight and level the probe.
    Ground {
        /// Share of the weight.
        share: f64,
        /// In a ramp: the rest height is taken again in each step of it, so the
        /// next move starts from where the probe sits at the ramp's end.
        ramp: bool,
    },
    /// Lift off: climb at `rate`, m/s, under speed control alone, until the probe is
    /// `clear` m above the rest height; `left` s of the segment remain.
    Liftoff {
        /// Climb speed, m/s.
        rate: f64,
        /// Height above the rest height that ends the segment, m.
        clear: f64,
        /// Time left in the segment, s.
        left: f64,
    },
    /// Track a height above the rest height, m, with its vertical speed, m/s, and
    /// acceleration, m/s2, all up positive. `last` is true in a move that is the
    /// last segment, and after the last segment.
    Track {
        /// Height above the rest height, m.
        height: f64,
        /// Vertical speed, m/s.
        up_speed: f64,
        /// Vertical acceleration, m/s2.
        accel: f64,
        /// In a move that is the last segment, or after the last segment.
        last: bool,
    },
}

/// A move of `d` m (at least 0) at most at `rate` m/s, speeding up and slowing down
/// at [`STEP_ACCEL`]: its duration, and its distance, speed and acceleration `s`
/// seconds after it starts.
fn ramp(d: f64, rate: f64, s: f64) -> (f64, [f64; 3]) {
    let mut rate = rate;
    let mut ta = rate / STEP_ACCEL;
    if d < rate * ta {
        ta = (d / STEP_ACCEL).sqrt();
        rate = STEP_ACCEL * ta;
    }
    let cruise = if rate > 0.0 {
        (d - rate * ta) / rate
    } else {
        0.0
    };
    let total = 2.0 * ta + cruise;
    let at = if s < ta {
        [0.5 * STEP_ACCEL * s * s, STEP_ACCEL * s, STEP_ACCEL]
    } else if s < ta + cruise {
        [0.5 * STEP_ACCEL * ta * ta + rate * (s - ta), rate, 0.0]
    } else if s < total {
        let u = total - s;
        [d - 0.5 * STEP_ACCEL * u * u, STEP_ACCEL * u, -STEP_ACCEL]
    } else {
        [d, 0.0, 0.0]
    };
    (total, at)
}

/// A climb of `d` m (at least `rate^2 / (2 STEP_ACCEL)`) that starts at `rate` m/s
/// and slows down at [`STEP_ACCEL`]: its duration, and its distance, speed and
/// acceleration `s` seconds after it starts.
fn climb(d: f64, rate: f64, s: f64) -> (f64, [f64; 3]) {
    let brake = rate / STEP_ACCEL;
    let cruise = ((d - 0.5 * rate * brake) / rate).max(0.0);
    let total = cruise + brake;
    let at = if s < cruise {
        [rate * s, rate, 0.0]
    } else if s < total {
        let u = total - s;
        [d - 0.5 * STEP_ACCEL * u * u, STEP_ACCEL * u, -STEP_ACCEL]
    } else {
        [d, 0.0, 0.0]
    };
    (total, at)
}

/// The step profile's command at time `tau` after [`STEP_T_LIFT_S`]. After the last
/// segment it holds the rest height.
pub fn step_reference(tau: f64) -> Command {
    segment_reference(&STEP_SEGMENTS, tau)
}

/// The contact profile's command at time `tau` after [`STEP_T_LIFT_S`].
pub fn contact_reference(tau: f64) -> Command {
    segment_reference(&CONTACT_SEGMENTS, tau)
}

/// The command of `segments` at time `tau` after they start. A ground or ramp
/// segment sets the next move's start to the rest height, and a lift-off sets it to
/// its clear height. After the last segment it holds the last height.
pub fn segment_reference(segments: &[Segment], tau: f64) -> Command {
    let mut start = 0.0;
    let mut from = 0.0;
    let last = segments.len().saturating_sub(1);
    for (i, seg) in segments.iter().enumerate() {
        let s = tau - start;
        let (len, cmd) = match *seg {
            Segment::Move(to, rate) => {
                let (len, [p, v, a]) = ramp((to - from).abs(), rate, s);
                let sign = if to >= from { 1.0 } else { -1.0 };
                let cmd = Command::Track {
                    height: from + sign * p,
                    up_speed: sign * v,
                    accel: sign * a,
                    last: i == last,
                };
                from = to;
                (len, cmd)
            }
            Segment::Hold(len) => (
                len,
                Command::Track {
                    height: from,
                    up_speed: 0.0,
                    accel: 0.0,
                    last: false,
                },
            ),
            Segment::Ground(len) => {
                from = 0.0;
                (
                    len,
                    Command::Ground {
                        share: GROUND_SHARE,
                        ramp: false,
                    },
                )
            }
            Segment::Ramp(a, b, len) => {
                from = 0.0;
                let k = if len > 0.0 {
                    (s / len).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                (
                    len,
                    Command::Ground {
                        share: a + (b - a) * k,
                        ramp: true,
                    },
                )
            }
            Segment::Liftoff(clear, rate, len) => {
                from = clear;
                (
                    len,
                    Command::Liftoff {
                        rate,
                        clear,
                        left: len - s,
                    },
                )
            }
            Segment::Climb(to, rate) => {
                let (len, [p, v, a]) = climb(to - from, rate, s);
                let cmd = Command::Track {
                    height: from + p,
                    up_speed: v,
                    accel: a,
                    last: i == last,
                };
                from = to;
                (len, cmd)
            }
        };
        if s < len {
            return cmd;
        }
        start += len;
    }
    Command::Track {
        height: from,
        up_speed: 0.0,
        accel: 0.0,
        last: true,
    }
}

/// The step profile's length after [`STEP_T_LIFT_S`], s.
pub fn step_profile_s() -> f64 {
    segments_s(&STEP_SEGMENTS)
}

/// The contact profile's length after [`STEP_T_LIFT_S`], s.
pub fn contact_profile_s() -> f64 {
    segments_s(&CONTACT_SEGMENTS)
}

/// The length of `segments`, s, with each lift-off at its longest.
fn segments_s(segments: &[Segment]) -> f64 {
    let mut from = 0.0;
    segments.iter().fold(0.0, |sum, seg| {
        sum + match *seg {
            Segment::Move(to, rate) => {
                let len = ramp((to - from).abs(), rate, 0.0).0;
                from = to;
                len
            }
            Segment::Hold(len) => len,
            Segment::Ground(len) | Segment::Ramp(_, _, len) => {
                from = 0.0;
                len
            }
            Segment::Liftoff(clear, _, len) => {
                from = clear;
                len
            }
            Segment::Climb(to, rate) => {
                let len = climb(to - from, rate, 0.0).0;
                from = to;
                len
            }
        }
    })
}

/// The commanded height and vertical speed (up positive) at time `tau` after the
/// climb starts, relative to the rest height.
pub fn reference(tau: f64) -> (f64, f64) {
    let climb = HOLD_HEIGHT_M / CLIMB_RATE;
    if tau < climb {
        (CLIMB_RATE * tau, CLIMB_RATE)
    } else if tau < climb + HOLD_S {
        (HOLD_HEIGHT_M, 0.0)
    } else {
        (
            HOLD_HEIGHT_M - DESCENT_RATE * (tau - climb - HOLD_S),
            -DESCENT_RATE,
        )
    }
}

/// True once `tau` is in the descent.
fn descending(tau: f64) -> bool {
    tau >= HOLD_HEIGHT_M / CLIMB_RATE + HOLD_S
}

/// Clamps `x` to `[-limit, limit]`.
fn clamp(x: f64, limit: f64) -> f64 {
    x.clamp(-limit, limit)
}

fn finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

/// The loads that give the CG the NED acceleration `accel_ned` (gravity included
/// by the caller) and the body angular acceleration that levels roll and pitch and
/// damps the body rates, in body axes.
pub fn control(world: &WorldState, mass: &MassState, accel_ned: Vec3) -> Loads {
    let q = world.attitude;
    let force = q.conj().rotate(accel_ned * mass.mass);
    let e = q.euler();
    let rate = q.conj().rotate(world.angular_rate_ned);
    let alpha = Vec3::new(
        clamp(-KP_ATTITUDE * e.roll - KD_RATE * rate.x, MAX_ANGULAR_ACCEL),
        clamp(-KP_ATTITUDE * e.pitch - KD_RATE * rate.y, MAX_ANGULAR_ACCEL),
        clamp(-KD_RATE * rate.z, MAX_ANGULAR_ACCEL),
    );
    let i = mass.inertia;
    let moment = Vec3::new(i.x * alpha.x, i.y * alpha.y, i.z * alpha.z);
    if finite(force) && finite(moment) {
        Loads { force, moment }
    } else {
        Loads::ZERO
    }
}

impl Lift {
    /// Not armed, no state.
    pub const NEUTRAL: Self = Self {
        fuel: f64::NAN,
        profile: Profile::Neutral,
        t: 0.0,
        rest: None,
        skipped: 0.0,
        lifting: None,
        landed: false,
        world: None,
        surface: None,
        mass: None,
    };

    /// `ed_fm_set_internal_fuel`.
    pub fn set_fuel(&mut self, kg: f64) {
        self.fuel = kg;
    }

    /// The start call: arms a profile for a cold or hot start with its marker fuel.
    pub fn start(&mut self, kind: StartKind) {
        let near = |marker: f64| (self.fuel - marker).abs() <= ARM_TOLERANCE_KG;
        self.profile = if kind == StartKind::HotInAir {
            Profile::Neutral
        } else if near(LIFT_FUEL_KG) {
            Profile::Lift
        } else if near(STEP_FUEL_KG) {
            Profile::Steps
        } else if near(CONTACT_FUEL_KG) {
            Profile::Contact
        } else {
            Profile::Neutral
        };
        self.t = 0.0;
        self.rest = None;
        self.skipped = 0.0;
        self.lifting = None;
        self.landed = false;
    }

    /// Whether a profile is armed.
    pub fn armed(&self) -> bool {
        self.profile != Profile::Neutral
    }

    /// The armed profile.
    pub fn profile(&self) -> Profile {
        self.profile
    }

    /// Frames after the spawn's `ed_fm_configure` in which the probe logs every
    /// call, set at the start call:
    /// [`STEP_LOG_FRAMES`] while the step profile is armed, [`CONTACT_LOG_FRAMES`]
    /// while the contact profile is, else [`FULL_FRAMES`](crate::FULL_FRAMES).
    pub fn log_frames(&self) -> u64 {
        match self.profile {
            Profile::Steps => STEP_LOG_FRAMES,
            Profile::Contact => CONTACT_LOG_FRAMES,
            Profile::Neutral | Profile::Lift => crate::FULL_FRAMES,
        }
    }

    /// Whether the descent has reached the rest height.
    pub fn landed(&self) -> bool {
        self.landed
    }

    /// `ed_fm_set_current_state`.
    pub fn set_world(&mut self, w: &WorldState) {
        self.world = Some(*w);
    }

    /// `ed_fm_set_surface`.
    pub fn set_surface(&mut self, s: &Surface) {
        self.surface = Some(*s);
    }

    /// `ed_fm_set_current_mass_state`.
    pub fn set_mass(&mut self, m: &MassState) {
        self.mass = Some(*m);
    }

    /// `ed_fm_simulate`: one step of `dt` seconds. Zero loads unless armed and in a
    /// phase that commands loads; zero loads on any non-finite input.
    pub fn step(&mut self, dt: f64) -> Loads {
        if !self.armed() || self.landed || !dt.is_finite() {
            return Loads::ZERO;
        }
        self.t += dt;
        let (Some(w), Some(s), Some(m)) = (self.world, self.surface, self.mass) else {
            return Loads::ZERO;
        };
        let height = -w.position_ned.z - s.height;
        let up_speed = -w.velocity_ned.z;
        if !height.is_finite()
            || !up_speed.is_finite()
            || !finite(w.velocity_ned)
            || !(m.mass.is_finite() && m.mass > 0.0)
            || !finite(m.inertia)
        {
            return Loads::ZERO;
        }
        match self.profile {
            Profile::Steps => {
                return self.segment_profile(
                    &w,
                    &m,
                    height,
                    up_speed,
                    step_reference,
                    STEP_T_END_S,
                );
            }
            Profile::Contact => {
                return self.segment_profile(
                    &w,
                    &m,
                    height,
                    up_speed,
                    contact_reference,
                    CONTACT_T_END_S,
                );
            }
            Profile::Neutral | Profile::Lift => {}
        }
        if self.t < T_LIFT_S {
            return Loads::ZERO;
        }
        if self.t >= T_END_S {
            self.landed = true;
            return Loads::ZERO;
        }
        let rest = *self.rest.get_or_insert(height);
        let tau = self.t - T_LIFT_S;
        if descending(tau) && height - rest <= LANDED_M {
            self.landed = true;
            return Loads::ZERO;
        }
        let (h_ref, v_ref) = reference(tau);
        let a_up = clamp(
            KP_HEIGHT * (rest + h_ref - height) + KD_HEIGHT * (v_ref - up_speed),
            MAX_ACCEL,
        );
        let a_n = clamp(-KD_HORIZONTAL * w.velocity_ned.x, MAX_ACCEL);
        let a_e = clamp(-KD_HORIZONTAL * w.velocity_ned.y, MAX_ACCEL);
        // The force cancels gravity and adds the commanded acceleration; NED down is +z.
        control(&w, &m, Vec3::new(a_n, a_e, -(G + a_up)))
    }

    /// One step of the step or contact profile, with checked inputs: `reference`
    /// gives the command after [`STEP_T_LIFT_S`], and the loads end at `t_end` s.
    fn segment_profile(
        &mut self,
        w: &WorldState,
        m: &MassState,
        height: f64,
        up: f64,
        reference: fn(f64) -> Command,
        t_end: f64,
    ) -> Loads {
        let ground = |share: f64| control(w, m, Vec3::new(0.0, 0.0, -share * G));
        if self.t >= t_end {
            self.landed = true;
            return Loads::ZERO;
        }
        if self.t < STEP_T_LIFT_S {
            return ground(GROUND_SHARE);
        }
        let mut rest = *self.rest.get_or_insert(height);
        let tau = self.t - STEP_T_LIFT_S + self.skipped;
        let mut cmd = reference(tau);
        if let Command::Liftoff { clear, left, .. } = cmd
            && height - rest >= clear
        {
            // Cleared: the next segment starts now. The small margin puts its start
            // inside it, not at the end of the lift-off.
            self.skipped += left + 1e-9;
            cmd = reference(tau + left + 1e-9);
        }
        if let Command::Liftoff { clear, .. } = cmd {
            self.lifting = Some(clear);
        } else if let Some(clear) = self.lifting.take() {
            // The lift-off ended, cleared or timed out: the next segment starts at
            // the clear height, so move the rest height to put that at the measured
            // height, and the command does not jump.
            rest = height - clear;
            self.rest = Some(rest);
        }
        match cmd {
            Command::Liftoff { rate, .. } => {
                let a_up = clamp(KD_HEIGHT * (rate - up), LIFTOFF_ACCEL);
                let a_n = clamp(-KD_HORIZONTAL * w.velocity_ned.x, MAX_ACCEL);
                let a_e = clamp(-KD_HORIZONTAL * w.velocity_ned.y, MAX_ACCEL);
                control(w, m, Vec3::new(a_n, a_e, -(G + a_up)))
            }
            Command::Ground { share, ramp } => {
                if ramp {
                    self.rest = Some(height);
                }
                ground(share)
            }
            Command::Track {
                height: h_ref,
                up_speed: v_ref,
                accel,
                last,
            } => {
                if last && height - rest <= LANDED_M {
                    self.landed = true;
                    return Loads::ZERO;
                }
                let a_up = clamp(
                    accel + KP_HEIGHT * (rest + h_ref - height) + KD_HEIGHT * (v_ref - up),
                    MAX_ACCEL,
                );
                let a_n = clamp(-KD_HORIZONTAL * w.velocity_ned.x, MAX_ACCEL);
                let a_e = clamp(-KD_HORIZONTAL * w.velocity_ned.y, MAX_ACCEL);
                control(w, m, Vec3::new(a_n, a_e, -(G + a_up)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcs_efm::Quat;

    const MASS: MassState = MassState {
        mass: 1000.0,
        cg_body: Vec3::ZERO,
        inertia: Vec3::new(1000.0, 2000.0, 3000.0),
    };

    fn armed() -> Lift {
        let mut l = Lift::NEUTRAL;
        l.set_fuel(LIFT_FUEL_KG);
        l.start(StartKind::Hot);
        l.set_world(&WorldState::ZERO);
        l.set_surface(&Surface::default());
        l.set_mass(&MASS);
        l
    }

    #[test]
    fn arming_needs_the_marker_fuel_and_a_ground_start() {
        assert!(armed().armed());
        for (fuel, kind, want) in [
            (LIFT_FUEL_KG + 0.5, StartKind::Cold, true),
            (LIFT_FUEL_KG - 0.6, StartKind::Hot, false),
            (200.0, StartKind::Hot, false),
            (LIFT_FUEL_KG, StartKind::HotInAir, false),
            (f64::NAN, StartKind::Hot, false),
        ] {
            let mut l = Lift::NEUTRAL;
            l.set_fuel(fuel);
            l.start(kind);
            assert_eq!(l.armed(), want, "{fuel} {kind:?}");
        }
        let mut l = Lift::NEUTRAL;
        l.start(StartKind::Hot);
        assert!(!l.armed(), "no fuel sent");
    }

    #[test]
    fn each_marker_fuel_arms_its_profile() {
        for (fuel, kind, want) in [
            (LIFT_FUEL_KG, StartKind::Hot, Profile::Lift),
            (STEP_FUEL_KG, StartKind::Hot, Profile::Steps),
            (STEP_FUEL_KG + 0.5, StartKind::Cold, Profile::Steps),
            (STEP_FUEL_KG - 0.5, StartKind::Hot, Profile::Steps),
            (STEP_FUEL_KG + 0.6, StartKind::Hot, Profile::Neutral),
            (STEP_FUEL_KG, StartKind::HotInAir, Profile::Neutral),
            (126.5, StartKind::Hot, Profile::Neutral),
            (CONTACT_FUEL_KG, StartKind::Hot, Profile::Contact),
            (CONTACT_FUEL_KG - 0.5, StartKind::Cold, Profile::Contact),
            (CONTACT_FUEL_KG, StartKind::HotInAir, Profile::Neutral),
        ] {
            let mut l = Lift::NEUTRAL;
            l.set_fuel(fuel);
            l.start(kind);
            assert_eq!(l.profile(), want, "{fuel} {kind:?}");
        }
    }

    #[test]
    fn the_log_window_follows_the_armed_profile() {
        for (fuel, want) in [
            (LIFT_FUEL_KG, crate::FULL_FRAMES),
            (STEP_FUEL_KG, STEP_LOG_FRAMES),
            (CONTACT_FUEL_KG, CONTACT_LOG_FRAMES),
            (200.0, crate::FULL_FRAMES),
        ] {
            let mut l = Lift::NEUTRAL;
            l.set_fuel(fuel);
            l.start(StartKind::Hot);
            assert_eq!(l.log_frames(), want, "{fuel}");
        }
        assert_eq!(Lift::NEUTRAL.log_frames(), crate::FULL_FRAMES);
        let window_s = STEP_LOG_FRAMES as f64 * 0.006;
        assert!(STEP_T_END_S < window_s, "{window_s}");
        let window_s = CONTACT_LOG_FRAMES as f64 * 0.006;
        assert!(CONTACT_T_END_S < window_s, "{window_s}");
        assert!(STEP_T_LIFT_S + contact_profile_s() < CONTACT_T_END_S);
    }

    fn steps() -> Lift {
        let mut l = Lift::NEUTRAL;
        l.set_fuel(STEP_FUEL_KG);
        l.start(StartKind::Hot);
        l.set_world(&WorldState::ZERO);
        l.set_surface(&Surface::default());
        l.set_mass(&MASS);
        l
    }

    #[test]
    fn the_ground_phase_carries_half_the_weight_and_levels_the_probe() {
        let mut l = steps();
        let f = l.step(0.006);
        assert!(
            (f.force.z + GROUND_SHARE * MASS.mass * G).abs() < 1e-9,
            "{f:?}"
        );
        assert_eq!((f.force.x, f.force.y), (0.0, 0.0));
        assert_eq!(f.moment, Vec3::ZERO);
        let tilted = Quat::from_euler(dcs_efm::Euler {
            roll: 0.1,
            pitch: 0.1,
            yaw: 0.0,
        });
        l.set_world(&WorldState {
            attitude: tilted,
            ..WorldState::ZERO
        });
        let f = l.step(0.006);
        assert!(f.moment.x < 0.0 && f.moment.y < 0.0, "{f:?}");
        // The force stays vertical in the world.
        let up = tilted.rotate(f.force);
        assert!((up.z + GROUND_SHARE * MASS.mass * G).abs() < 1e-9, "{up:?}");
        assert!(up.x.abs() < 1e-9 && up.y.abs() < 1e-9, "{up:?}");
    }

    #[test]
    fn the_step_reference_climbs_in_steps_then_fast() {
        let track = |tau: f64| match step_reference(tau) {
            Command::Track {
                height, up_speed, ..
            } => Some((height, up_speed)),
            Command::Ground { .. } => None,
            Command::Liftoff { .. } => panic!("no lift-off in the step profile"),
        };
        assert_eq!(track(0.0), Some((0.0, 0.0)));
        let mut heights = Vec::new();
        let mut tau = 0.0;
        let mut max_slow: f64 = 0.0;
        let mut max_fast: f64 = 0.0;
        let mut ground = false;
        while tau < step_profile_s() {
            match track(tau) {
                Some((h, v)) if !ground => {
                    max_slow = max_slow.max(v.abs());
                    heights.push(h);
                }
                Some((_, v)) => max_fast = max_fast.max(v),
                None => ground = true,
            }
            tau += 0.006;
        }
        assert!(ground);
        assert!(max_slow <= 0.1 + 1e-9, "{max_slow}");
        assert!((max_fast - 1.0).abs() < 1e-9, "{max_fast}");
        let top = heights.iter().copied().fold(0.0, f64::max);
        assert!((top - 0.5).abs() < 1e-9, "{top}");
        assert!(STEP_T_LIFT_S + step_profile_s() < STEP_T_END_S);
        assert_eq!(
            step_reference(step_profile_s() + 1.0),
            Command::Track {
                height: 0.0,
                up_speed: 0.0,
                accel: 0.0,
                last: true
            }
        );
    }

    #[test]
    fn the_contact_reference_lifts_and_descends_three_times() {
        // The fastest commanded descent before each ground phase, and the fastest
        // climb overall.
        let mut descents = vec![0.0f64];
        let mut climb: f64 = 0.0;
        let mut tau = 0.0;
        while tau < contact_profile_s() {
            match contact_reference(tau) {
                Command::Track {
                    height, up_speed, ..
                } => {
                    assert!((-CONTACT_BELOW_M - 1e-9..=0.5 + 1e-9).contains(&height));
                    climb = climb.max(up_speed);
                    let d = descents.last_mut().unwrap();
                    *d = d.max(-up_speed);
                }
                Command::Liftoff { rate, clear, .. } => {
                    assert_eq!((rate, clear), (LIFTOFF_RATE, LIFTOFF_CLEAR_M));
                    climb = climb.max(rate);
                }
                Command::Ground { .. } if *descents.last().unwrap() > 0.0 => descents.push(0.0),
                Command::Ground { .. } => {}
            }
            tau += 0.006;
        }
        assert_eq!(descents.pop(), Some(0.0), "the profile ends on the ground");
        assert_eq!(descents.len(), 3, "{descents:?}");
        for (d, want) in descents.iter().zip([0.1, 0.25, 0.5]) {
            assert!((d - want).abs() < 1e-9, "{descents:?}");
        }
        assert!((climb - 0.05).abs() < 1e-9, "{climb}");
    }

    fn contact() -> Lift {
        let mut l = Lift::NEUTRAL;
        l.set_fuel(CONTACT_FUEL_KG);
        l.start(StartKind::Hot);
        l.set_surface(&Surface::default());
        l.set_mass(&MASS);
        l.set_world(&WorldState::ZERO);
        l
    }

    /// A world state `h` m up, climbing at `up` m/s.
    fn at(h: f64, up: f64) -> WorldState {
        WorldState {
            position_ned: Vec3::new(0.0, 0.0, -h),
            velocity_ned: Vec3::new(0.0, 0.0, -up),
            ..WorldState::ZERO
        }
    }

    /// The commanded vertical acceleration of loads on a level probe, m/s2.
    fn a_up(f: Loads) -> f64 {
        -f.force.z / MASS.mass - G
    }

    #[test]
    fn each_ramp_ends_slowly_at_the_full_weight() {
        let share = |tau: f64| match contact_reference(tau) {
            Command::Ground { share, ramp: true } => Some(share),
            _ => None,
        };
        assert_eq!(share(0.0), Some(GROUND_SHARE));
        assert!((share(2.0).unwrap() - RAMP_SHARE).abs() < 1e-9);
        // The slow part: 0.95 to 1.0 over 10 s, 0.005 of the weight per second.
        let rate = (share(2.0 + SLOW_RAMP_S / 2.0).unwrap() - RAMP_SHARE) / (SLOW_RAMP_S / 2.0);
        assert!((rate - 0.005).abs() < 1e-9, "{rate}");
        const { assert!(SLOW_RAMP_S >= 10.0) };
        assert!((share(2.0 + SLOW_RAMP_S - 1e-6).unwrap() - 1.0).abs() < 1e-6);
        assert!(matches!(
            contact_reference(2.0 + SLOW_RAMP_S),
            Command::Liftoff { .. }
        ));
    }

    #[test]
    fn a_lift_off_climbs_from_the_measured_state_with_no_step() {
        let mut l = contact();
        // The first step after STEP_T_LIFT_S takes the rest height at 0 m.
        l.step(STEP_T_LIFT_S);
        // The probe rises 0.1 m during the ramp and leaves it at 0.09 m/s, as in the fifth session.
        l.set_world(&at(0.1, 0.09));
        let dt = 0.006;
        let mut last = 0.0;
        while matches!(
            contact_reference(l.t + dt - STEP_T_LIFT_S),
            Command::Ground { ramp: true, .. }
        ) {
            last = a_up(l.step(dt));
        }
        // The last ramp step is one step short of the full weight.
        assert!(last.abs() < 1e-3, "the ramp ends at the weight: {last}");
        // The first lift-off step slows the probe toward 0.05 m/s: no feedforward,
        // no height error for the 0.1 m it rose, and at most LIFTOFF_ACCEL.
        let a = a_up(l.step(dt));
        assert!((a - KD_HEIGHT * (LIFTOFF_RATE - 0.09)).abs() < 1e-9, "{a}");
        l.set_world(&at(0.1, 0.0));
        assert!((a_up(l.step(dt)) - LIFTOFF_ACCEL).abs() < 1e-9);
        l.set_world(&at(0.1, -1.0));
        assert!((a_up(l.step(dt)) - LIFTOFF_ACCEL).abs() < 1e-9);
        // The rest height was taken again at the ramp's end, 0.1 m: at 0.24 m the
        // lift-off goes on, ...
        l.set_world(&at(0.24, LIFTOFF_RATE));
        assert!(a_up(l.step(dt)).abs() < 1e-9);
        // ... and at 0.25 m, LIFTOFF_CLEAR_M above it, the climb starts at the
        // lift-off speed and height, so the command does not jump.
        l.set_world(&at(0.1 + LIFTOFF_CLEAR_M, LIFTOFF_RATE));
        let a = a_up(l.step(dt));
        assert!(a.abs() < 1e-3, "{a}");
        assert!(l.skipped > 0.0);
    }

    #[test]
    fn a_lift_off_that_does_not_clear_ends_after_its_longest_time() {
        let mut l = contact();
        l.step(STEP_T_LIFT_S);
        let dt = 0.006;
        while l.t - STEP_T_LIFT_S < 2.0 + SLOW_RAMP_S + LIFTOFF_MAX_S + dt {
            l.step(dt);
        }
        assert_eq!(l.skipped, 0.0);
        assert!(matches!(
            contact_reference(l.t - STEP_T_LIFT_S),
            Command::Track { .. }
        ));
        // The probe never left the rest height. The lift-off's last step pushed at
        // LIFTOFF_ACCEL; the climb that follows starts from the measured height, so
        // its push does not step past that.
        let mut l = contact();
        l.step(STEP_T_LIFT_S);
        let mut before = 0.0;
        while matches!(
            contact_reference(l.t + dt - STEP_T_LIFT_S),
            Command::Ground { .. } | Command::Liftoff { .. }
        ) {
            before = a_up(l.step(dt));
        }
        assert!((before - LIFTOFF_ACCEL).abs() < 1e-9, "{before}");
        let after = a_up(l.step(dt));
        assert!(after <= LIFTOFF_ACCEL + 1e-9, "{after}");
        assert!(
            (after - before).abs() <= LIFTOFF_ACCEL,
            "{before} -> {after}"
        );
    }

    #[test]
    fn the_loads_are_zero_on_the_ground_before_the_climb() {
        let mut l = armed();
        assert_eq!(l.step(T_LIFT_S - 0.1), Loads::ZERO);
        assert_ne!(l.step(0.2), Loads::ZERO);
    }

    #[test]
    fn the_commanded_accelerations_are_clamped() {
        let mut l = armed();
        l.step(T_LIFT_S);
        // Far below the reference and moving sideways fast.
        l.set_world(&WorldState {
            position_ned: Vec3::new(0.0, 0.0, 100.0),
            velocity_ned: Vec3::new(50.0, -50.0, 50.0),
            ..WorldState::ZERO
        });
        let f = l.step(0.006).force;
        assert!((f.z + MASS.mass * (G + MAX_ACCEL)).abs() < 1e-9, "{f:?}");
        assert!((f.x + MASS.mass * MAX_ACCEL).abs() < 1e-9, "{f:?}");
        assert!((f.y - MASS.mass * MAX_ACCEL).abs() < 1e-9, "{f:?}");
        // Far above it.
        l.set_world(&WorldState {
            position_ned: Vec3::new(0.0, 0.0, -100.0),
            ..WorldState::ZERO
        });
        let f = l.step(0.006).force;
        assert!((f.z + MASS.mass * (G - MAX_ACCEL)).abs() < 1e-9, "{f:?}");
    }

    #[test]
    fn the_moments_level_the_aircraft_within_their_clamp() {
        let mut l = armed();
        l.step(T_LIFT_S);
        let tilted = Quat::from_euler(dcs_efm::Euler {
            roll: 0.2,
            pitch: -1.0,
            yaw: 0.5,
        });
        l.set_world(&WorldState {
            attitude: tilted,
            angular_rate_ned: tilted.rotate(Vec3::new(0.0, 0.0, 10.0)),
            ..WorldState::ZERO
        });
        let m = l.step(0.006).moment;
        assert!(m.x < 0.0, "roll right gives a left moment: {m:?}");
        assert!(
            (m.y - MASS.inertia.y * MAX_ANGULAR_ACCEL).abs() < 1e-9,
            "{m:?}"
        );
        assert!(
            (m.z + MASS.inertia.z * MAX_ANGULAR_ACCEL).abs() < 1e-9,
            "{m:?}"
        );
    }

    #[test]
    fn a_non_finite_input_gives_zero_loads() {
        let cases: [fn(&mut Lift); 6] = [
            |l| {
                l.set_world(&WorldState {
                    position_ned: Vec3::new(0.0, 0.0, f64::NAN),
                    ..WorldState::ZERO
                })
            },
            |l| {
                l.set_world(&WorldState {
                    velocity_ned: Vec3::new(f64::INFINITY, 0.0, 0.0),
                    ..WorldState::ZERO
                })
            },
            |l| {
                l.set_world(&WorldState {
                    attitude: Quat::new(f64::NAN, 0.0, 0.0, 0.0),
                    ..WorldState::ZERO
                })
            },
            |l| {
                l.set_surface(&Surface {
                    height: f64::NAN,
                    ..Surface::default()
                })
            },
            |l| {
                l.set_mass(&MassState {
                    mass: f64::INFINITY,
                    ..MASS
                })
            },
            |l| {
                l.set_mass(&MassState {
                    inertia: Vec3::new(f64::NAN, 1.0, 1.0),
                    ..MASS
                })
            },
        ];
        for (i, set) in cases.into_iter().enumerate() {
            let mut l = armed();
            l.step(T_LIFT_S);
            set(&mut l);
            assert_eq!(l.step(0.006), Loads::ZERO, "case {i}");
        }
        let mut l = armed();
        assert_eq!(l.step(f64::NAN), Loads::ZERO);
        assert_ne!(l.step(T_LIFT_S), Loads::ZERO, "a NaN dt is not counted");
    }

    #[test]
    fn the_loads_are_zero_after_the_end_time() {
        let mut l = armed();
        l.step(T_LIFT_S);
        // Held far above the rest height, so it never lands.
        l.set_world(&WorldState {
            position_ned: Vec3::new(0.0, 0.0, -50.0),
            ..WorldState::ZERO
        });
        assert_ne!(l.step(0.006), Loads::ZERO);
        assert_eq!(l.step(T_END_S), Loads::ZERO);
        assert!(l.landed());
        l.set_world(&WorldState::ZERO);
        assert_eq!(l.step(0.006), Loads::ZERO);
    }

    #[test]
    fn the_reference_climbs_holds_and_descends() {
        assert_eq!(reference(0.0), (0.0, CLIMB_RATE));
        let climb = HOLD_HEIGHT_M / CLIMB_RATE;
        assert_eq!(reference(climb + 1.0), (HOLD_HEIGHT_M, 0.0));
        assert_eq!(
            reference(climb + HOLD_S + 2.0),
            (HOLD_HEIGHT_M - 2.0 * DESCENT_RATE, -DESCENT_RATE)
        );
        let end = T_LIFT_S + climb + HOLD_S + HOLD_HEIGHT_M / DESCENT_RATE;
        assert!(end < T_END_S, "{end}");
    }
}
