//! The probe's force-feedback mode: scripted answers to the stick-force ids of
//! `ed_fm_get_param`, so a pilot with a force-feedback stick can feel, and a log
//! can show, what DCS plays for each value.
//!
//! Three scripts, each armed by its own internal fuel at a hot start
//! ([`StartKind::Hot`]), within [`ARM_TOLERANCE_KG`] of [`CENTER_FUEL_KG`],
//! [`STIFFNESS_FUEL_KG`] or [`SHAKE_FUEL_KG`]. Any other fuel, and any cold or air
//! start, arms none. Each script is a table of [`Step`]s ([`CENTER_STEPS`],
//! [`STIFFNESS_STEPS`], [`SHAKE_STEPS`]) and a pure function of script time
//! ([`Script::at`]): all 0 for [`QUIET_S`], then from all 0 a ramp to each step's
//! values and a hold for the step's `hold_s`. The last step is all 0, and the
//! script ends after its hold ([`Script::end_s`]).
//!
//! Script time is bounded by real time. Each `ed_fm_simulate` counts a step `h`:
//! its `dt`, taken as 0 if not finite or negative and at most [`MAX_STEP_S`], and
//! at most a real-time budget ([`Ffb::step`]). The budget grows by the real time
//! that passed since the previous call and is capped at [`MAX_STEP_S`], so a pause
//! or a loading screen banks no more than that; each call spends its `h`. A new
//! instance starts with an empty budget, and a start call does not refill it.
//! Script time is the sum of `h` from the start call, and every value moves by at
//! most its rate times `h`. So under time acceleration, or when DCS runs steps
//! back to back after a stall, the script runs slower than model time, never
//! faster than real time: over any span of real time `T`, a value moves at most
//! its rate times `T` plus [`MAX_STEP_S`]. At the usual step of 0.006 s, DCS runs
//! two or three steps per rendered frame [seen in DCS 2.9.34 at 60 frames a
//! second: `fixtures/dcs/ffb-*.log`]; the budget covers that
//! as long as a frame takes less than [`MAX_STEP_S`] (more than 20 frames per
//! second).
//!
//! Every answer comes from [`limit`], whatever the script asks. The stick may be
//! strong and may rest far from center when its spring comes on, so the limits
//! keep every value continuous from one `ed_fm_simulate` to the next:
//!
//! - Each value is clamped to its range; a non-finite value becomes 0.
//! - The target is all 0 when not armed, before [`QUIET_S`], from the script's end
//!   on, and at a non-finite time. The answers then move to 0 under the rules
//!   below; they never jump there.
//! - Each value moves at most its rate times the call's `h`.
//! - A stiffness below [`SPRING_ON_STIFFNESS`] rises at most at
//!   [`SPRING_ON_RATE`], so a spring comes on slowly on each axis.
//! - The center moves toward its target only while the stiffness is at least
//!   [`SPRING_ON_STIFFNESS`]; otherwise it moves toward 0. The stiffness does not
//!   fall while the center is off 0, so at the end the center reaches 0 before the
//!   spring goes.
//! - A shake frequency changes only in a call that starts or ends with that
//!   axis's shake amplitude at 0.
//!
//! The pedal ids (2134-2137) and the ids between the stick and pedal ids
//! (2131-2133, not force feedback) always answer 0. Each start call starts its
//! script again at script time 0 from the answers it finds, so a second start in
//! one spawn brings them to 0 under the same rules within [`QUIET_S`]. A new
//! instance (`ed_fm_configure`) starts at all 0, and after `ed_fm_release` the
//! binding answers 0.
//!
//! ED's header names the ids and calls the center the "trimmered position where
//! force felt by pilot is zero" and the factor the spring stiffness [ED header]. It
//! gives no units, signs or ranges. On one force-feedback base with its vendor
//! inverts on, at stiffness 0.25, a positive center moved the stick aft and
//! right, and a larger center moved it further, up to the ±0.5 flown; the shake
//! frequency is in Hz, played 2 to 5 % slow (32 Hz as 30.3 Hz); and doubling the
//! shake amplitude from 0.25 to 0.5 doubled the stick's movement [seen in DCS
//! 2.9.34: `fixtures/dcs/ffb-*.log`; `crates/dcs-efm/tests/trace_ffb.rs`]. That
//! the center spans the stick's travel from -1 to 1, and that the stiffness and
//! shake amplitude run from 0 to 1, are \[unverified\]. The force in newtons at
//! any value is unknown. The center ([`MAX_CENTER`]) and the shake amplitude
//! ([`MAX_SHAKE`]) are kept to half of those ranges on purpose; the stiffness may
//! reach the full 1.
//!
//! Every number here is a made-up round test value.

use dcs_efm::{FmParam, StartKind};

use crate::lift::ARM_TOLERANCE_KG;

/// The internal fuel that arms the center script, kg. Test value.
pub const CENTER_FUEL_KG: f64 = 160.0;
/// The internal fuel that arms the stiffness script, kg. Test value.
pub const STIFFNESS_FUEL_KG: f64 = 170.0;
/// The internal fuel that arms the shake script, kg. Test value.
pub const SHAKE_FUEL_KG: f64 = 180.0;

/// Script time from the start call during which the target is all 0, s. Test
/// value.
pub const QUIET_S: f64 = 30.0;
/// Largest spring center either way. Test value.
pub const MAX_CENTER: f64 = 0.5;
/// Largest spring stiffness. Test value.
pub const MAX_STIFFNESS: f64 = 1.0;
/// Largest shake amplitude. Test value.
pub const MAX_SHAKE: f64 = 0.5;
/// Largest shake frequency, Hz. Test value.
pub const MAX_SHAKE_HZ: f64 = 32.0;
/// Fastest the spring center moves, per second of script time. Test value.
pub const CENTER_RATE: f64 = 0.25;
/// Fastest the spring stiffness moves from [`SPRING_ON_STIFFNESS`] up, and
/// downward, per second of script time. Test value.
pub const STIFFNESS_RATE: f64 = 0.25;
/// The stiffness at which a spring counts as on: below it, the stiffness rises at
/// most at [`SPRING_ON_RATE`] and the center moves only toward 0. Test value.
pub const SPRING_ON_STIFFNESS: f64 = 0.25;
/// Fastest the spring stiffness rises below [`SPRING_ON_STIFFNESS`], per second
/// of script time. Test value.
pub const SPRING_ON_RATE: f64 = 0.05;
/// Fastest the shake amplitude moves, per second of script time. Test value.
pub const SHAKE_RATE: f64 = 0.25;
/// Longest step one call counts, s, in script time and in how far a value
/// moves, and the most real time the budget banks ([`Ffb::step`]). Test value.
pub const MAX_STEP_S: f64 = 0.05;
/// Slack below [`SPRING_ON_STIFFNESS`] that still counts as on, for rounding.
const SPRING_ON_SLACK: f64 = 1e-12;

/// One axis's answers: spring center, spring stiffness, shake amplitude and shake
/// frequency.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Axis {
    /// The spring center: the ids 2123 (pitch) and 2127 (roll).
    pub center: f64,
    /// The spring stiffness: 2124 and 2128.
    pub stiffness: f64,
    /// The shake amplitude: 2125 and 2129.
    pub shake: f64,
    /// The shake frequency, Hz: 2126 and 2130.
    pub shake_hz: f64,
}

impl Axis {
    /// All 0.
    pub const ZERO: Self = Self {
        center: 0.0,
        stiffness: 0.0,
        shake: 0.0,
        shake_hz: 0.0,
    };
}

/// The stick's answers. The pedal ids have no field: they always answer 0.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Answers {
    /// Pitch: ids 2123-2126.
    pub pitch: Axis,
    /// Roll: ids 2127-2130.
    pub roll: Axis,
}

impl Answers {
    /// All 0.
    pub const ZERO: Self = Self {
        pitch: Axis::ZERO,
        roll: Axis::ZERO,
    };

    /// The answer to `ed_fm_get_param(p)`: a stick-force id's value, 0 for any
    /// other id, the pedal ids among them.
    pub fn param(&self, p: FmParam) -> f64 {
        match p {
            FmParam::STICK_FORCE_CENTRAL_PITCH => self.pitch.center,
            FmParam::STICK_FORCE_FACTOR_PITCH => self.pitch.stiffness,
            FmParam::STICK_FORCE_SHAKE_AMPLITUDE_PITCH => self.pitch.shake,
            FmParam::STICK_FORCE_SHAKE_FREQUENCY_PITCH => self.pitch.shake_hz,
            FmParam::STICK_FORCE_CENTRAL_ROLL => self.roll.center,
            FmParam::STICK_FORCE_FACTOR_ROLL => self.roll.stiffness,
            FmParam::STICK_FORCE_SHAKE_AMPLITUDE_ROLL => self.roll.shake,
            FmParam::STICK_FORCE_SHAKE_FREQUENCY_ROLL => self.roll.shake_hz,
            _ => 0.0,
        }
    }
}

/// One step of a script: the values it ramps to, then holds for `hold_s`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    /// Pitch values.
    pub pitch: Axis,
    /// Roll values.
    pub roll: Axis,
    /// How long the values hold after the ramp, s.
    pub hold_s: f64,
}

const fn axis(center: f64, stiffness: f64, shake: f64, shake_hz: f64) -> Axis {
    Axis {
        center,
        stiffness,
        shake,
        shake_hz,
    }
}

const fn step(pitch: Axis, roll: Axis, hold_s: f64) -> Step {
    Step {
        pitch,
        roll,
        hold_s,
    }
}

/// The last step of every script: all 0, held this long, s. Test value.
pub const END_HOLD_S: f64 = 2.0;
const END: Step = step(Axis::ZERO, Axis::ZERO, END_HOLD_S);

/// The center script's spring stiffness on both axes. Test value.
pub const CENTER_STIFFNESS: f64 = 0.25;
/// How long each center holds, s. Test value.
pub const CENTER_HOLD_S: f64 = 5.0;
/// How long the spring holds at center 0 once it is on, before the first center
/// move, so the pilot can guide the stick to center and let go, s. Test value.
pub const CENTER_FIRST_HOLD_S: f64 = 10.0;
const fn center(pitch: f64, roll: f64) -> Step {
    step(
        axis(pitch, CENTER_STIFFNESS, 0.0, 0.0),
        axis(roll, CENTER_STIFFNESS, 0.0, 0.0),
        CENTER_HOLD_S,
    )
}

/// The center script, hands off the stick: the stiffness ramps to
/// [`CENTER_STIFFNESS`] on both axes and holds for [`CENTER_FIRST_HOLD_S`], then
/// the pitch center steps to each value and back to 0, then the roll center does
/// the same. Arguments: pitch center, roll center. Test values.
pub const CENTER_STEPS: [Step; 26] = [
    step(
        axis(0.0, CENTER_STIFFNESS, 0.0, 0.0),
        axis(0.0, CENTER_STIFFNESS, 0.0, 0.0),
        CENTER_FIRST_HOLD_S,
    ),
    center(0.1, 0.0),
    center(0.0, 0.0),
    center(-0.1, 0.0),
    center(0.0, 0.0),
    center(0.25, 0.0),
    center(0.0, 0.0),
    center(-0.25, 0.0),
    center(0.0, 0.0),
    center(0.5, 0.0),
    center(0.0, 0.0),
    center(-0.5, 0.0),
    center(0.0, 0.0),
    center(0.0, 0.1),
    center(0.0, 0.0),
    center(0.0, -0.1),
    center(0.0, 0.0),
    center(0.0, 0.25),
    center(0.0, 0.0),
    center(0.0, -0.25),
    center(0.0, 0.0),
    center(0.0, 0.5),
    center(0.0, 0.0),
    center(0.0, -0.5),
    center(0.0, 0.0),
    END,
];

/// How long each stiffness holds, s. Test value.
pub const STIFFNESS_HOLD_S: f64 = 8.0;
/// How long each stiffness holds again after [`STIFFNESS_HOLD_S`], at the same
/// value, so the pilot can judge it while the text asks what to notice, s. Test
/// value.
pub const STIFFNESS_JUDGE_S: f64 = 4.0;
/// How long the stiffness holds at 0 between the axes, s. Test value.
pub const STIFFNESS_GAP_S: f64 = 2.0;
const fn pitch_k(k: f64, hold_s: f64) -> Step {
    step(axis(0.0, k, 0.0, 0.0), Axis::ZERO, hold_s)
}
const fn roll_k(k: f64, hold_s: f64) -> Step {
    step(Axis::ZERO, axis(0.0, k, 0.0, 0.0), hold_s)
}

/// The stiffness script, hand on the stick: center 0 on both axes; the pitch
/// stiffness steps up, each value held for [`STIFFNESS_HOLD_S`] and again for
/// [`STIFFNESS_JUDGE_S`], falls to 0, then the roll stiffness does the same. Test
/// values.
pub const STIFFNESS_STEPS: [Step; 22] = [
    pitch_k(0.1, STIFFNESS_HOLD_S),
    pitch_k(0.1, STIFFNESS_JUDGE_S),
    pitch_k(0.25, STIFFNESS_HOLD_S),
    pitch_k(0.25, STIFFNESS_JUDGE_S),
    pitch_k(0.5, STIFFNESS_HOLD_S),
    pitch_k(0.5, STIFFNESS_JUDGE_S),
    pitch_k(0.75, STIFFNESS_HOLD_S),
    pitch_k(0.75, STIFFNESS_JUDGE_S),
    pitch_k(1.0, STIFFNESS_HOLD_S),
    pitch_k(1.0, STIFFNESS_JUDGE_S),
    step(Axis::ZERO, Axis::ZERO, STIFFNESS_GAP_S),
    roll_k(0.1, STIFFNESS_HOLD_S),
    roll_k(0.1, STIFFNESS_JUDGE_S),
    roll_k(0.25, STIFFNESS_HOLD_S),
    roll_k(0.25, STIFFNESS_JUDGE_S),
    roll_k(0.5, STIFFNESS_HOLD_S),
    roll_k(0.5, STIFFNESS_JUDGE_S),
    roll_k(0.75, STIFFNESS_HOLD_S),
    roll_k(0.75, STIFFNESS_JUDGE_S),
    roll_k(1.0, STIFFNESS_HOLD_S),
    roll_k(1.0, STIFFNESS_JUDGE_S),
    END,
];

/// The shake script's spring stiffness on both axes. Test value.
pub const SHAKE_STIFFNESS: f64 = 0.25;
/// How long each shake holds, s. Test value.
pub const SHAKE_HOLD_S: f64 = 5.0;
/// How long the shake stays off between shakes, s. Test value.
pub const SHAKE_GAP_S: f64 = 4.0;
const SPRING: Axis = axis(0.0, SHAKE_STIFFNESS, 0.0, 0.0);
const fn pitch_shake(a: f64, hz: f64) -> Step {
    step(axis(0.0, SHAKE_STIFFNESS, a, hz), SPRING, SHAKE_HOLD_S)
}
const fn roll_shake(a: f64, hz: f64) -> Step {
    step(SPRING, axis(0.0, SHAKE_STIFFNESS, a, hz), SHAKE_HOLD_S)
}
/// No shake, with the spring on.
const GAP: Step = step(SPRING, SPRING, SHAKE_GAP_S);

/// The shake script, hand on the stick: stiffness [`SHAKE_STIFFNESS`] and center 0
/// on both axes; pitch shake amplitudes at one frequency, then frequencies at one
/// amplitude, then roll shakes with no pitch shake, each after a gap with no
/// shake. Arguments: amplitude, frequency in Hz. Test values.
pub const SHAKE_STEPS: [Step; 22] = [
    GAP,
    pitch_shake(0.1, 10.0),
    GAP,
    pitch_shake(0.25, 10.0),
    GAP,
    pitch_shake(0.5, 10.0),
    GAP,
    pitch_shake(0.25, 4.0),
    GAP,
    pitch_shake(0.25, 8.0),
    GAP,
    pitch_shake(0.25, 16.0),
    GAP,
    pitch_shake(0.25, 24.0),
    GAP,
    pitch_shake(0.25, 32.0),
    GAP,
    roll_shake(0.25, 10.0),
    GAP,
    roll_shake(0.25, 20.0),
    GAP,
    END,
];

/// One of the three scripts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Script {
    /// Its name, for tests and messages.
    pub name: &'static str,
    /// The internal fuel that arms it, kg.
    pub fuel_kg: f64,
    /// Its steps.
    pub steps: &'static [Step],
}

/// The center script.
pub const CENTER: Script = Script {
    name: "center",
    fuel_kg: CENTER_FUEL_KG,
    steps: &CENTER_STEPS,
};
/// The stiffness script.
pub const STIFFNESS: Script = Script {
    name: "stiffness",
    fuel_kg: STIFFNESS_FUEL_KG,
    steps: &STIFFNESS_STEPS,
};
/// The shake script.
pub const SHAKE: Script = Script {
    name: "shake",
    fuel_kg: SHAKE_FUEL_KG,
    steps: &SHAKE_STEPS,
};
/// Every script.
pub const SCRIPTS: [Script; 3] = [CENTER, STIFFNESS, SHAKE];

/// How long a script's ramp from `a` to `b` lasts, s: long enough that each
/// value moves no faster than [`limit`] lets it, the stiffness from below
/// [`SPRING_ON_STIFFNESS`] at [`SPRING_ON_RATE`] all the way.
fn ramp_s(a: &Answers, b: &Answers) -> f64 {
    let d = |x: &Axis, y: &Axis| {
        let k_rate = if y.stiffness > x.stiffness && x.stiffness < SPRING_ON_STIFFNESS {
            SPRING_ON_RATE
        } else {
            STIFFNESS_RATE
        };
        ((x.center - y.center).abs() / CENTER_RATE)
            .max((x.stiffness - y.stiffness).abs() / k_rate)
            .max((x.shake - y.shake).abs() / SHAKE_RATE)
    };
    d(&a.pitch, &b.pitch).max(d(&a.roll, &b.roll))
}

/// The point `f` of the way from `a` to `b`. The shake frequency takes `b`'s value
/// from the ramp's start if `a`'s shake amplitude is 0, else at its end.
fn lerp_axis(a: &Axis, b: &Axis, f: f64) -> Axis {
    let l = |x: f64, y: f64| x + (y - x) * f;
    Axis {
        center: l(a.center, b.center),
        stiffness: l(a.stiffness, b.stiffness),
        shake: l(a.shake, b.shake),
        shake_hz: if a.shake == 0.0 {
            b.shake_hz
        } else {
            a.shake_hz
        },
    }
}

impl Step {
    fn answers(&self) -> Answers {
        Answers {
            pitch: self.pitch,
            roll: self.roll,
        }
    }
}

impl Script {
    /// The script that `fuel_kg` arms at a start of `kind`, if any.
    pub fn armed_by(fuel_kg: f64, kind: StartKind) -> Option<Script> {
        if kind != StartKind::Hot {
            return None;
        }
        SCRIPTS
            .into_iter()
            .find(|s| (fuel_kg - s.fuel_kg).abs() <= ARM_TOLERANCE_KG)
    }

    /// Each step's hold: script time at its start and end, s, and the step.
    pub fn holds(&self) -> impl Iterator<Item = (f64, f64, Step)> + '_ {
        let mut t = QUIET_S;
        let mut prev = Answers::ZERO;
        self.steps.iter().map(move |s| {
            let a = s.answers();
            t += ramp_s(&prev, &a);
            let start = t;
            t += s.hold_s;
            prev = a;
            (start, t, *s)
        })
    }

    /// Script time at which the script ends: the end of its last hold, s.
    pub fn end_s(&self) -> f64 {
        self.holds().last().map_or(QUIET_S, |(_, end, _)| end)
    }

    /// The script's values at script time `t`, s: all 0 before [`QUIET_S`] and from
    /// [`Script::end_s`] on, and all 0 for a non-finite `t`.
    pub fn at(&self, t: f64) -> Answers {
        let mut s = t - QUIET_S;
        if s.is_nan() || s < 0.0 {
            return Answers::ZERO;
        }
        let mut prev = Answers::ZERO;
        for step in self.steps {
            let b = step.answers();
            let r = ramp_s(&prev, &b);
            if s < r {
                let f = s / r;
                return Answers {
                    pitch: lerp_axis(&prev.pitch, &b.pitch, f),
                    roll: lerp_axis(&prev.roll, &b.roll, f),
                };
            }
            s -= r;
            if s < step.hold_s {
                return b;
            }
            s -= step.hold_s;
            prev = b;
        }
        Answers::ZERO
    }
}

/// `v` clamped to `lo..=hi`; 0 if `v` is not finite.
fn clamp(v: f64, lo: f64, hi: f64) -> f64 {
    if v.is_finite() { v.clamp(lo, hi) } else { 0.0 }
}

/// From `from` toward `to`, at most `max` away; exactly `to` once within reach.
fn slew(from: f64, to: f64, max: f64) -> f64 {
    if (to - from).abs() <= max {
        to
    } else {
        from + (to - from).clamp(-max, max)
    }
}

fn limit_axis(prev: &Axis, target: &Axis, h: f64) -> Axis {
    let p = Axis {
        center: clamp(prev.center, -MAX_CENTER, MAX_CENTER),
        stiffness: clamp(prev.stiffness, 0.0, MAX_STIFFNESS),
        shake: clamp(prev.shake, 0.0, MAX_SHAKE),
        shake_hz: clamp(prev.shake_hz, 0.0, MAX_SHAKE_HZ),
    };
    let spring_on = p.stiffness >= SPRING_ON_STIFFNESS - SPRING_ON_SLACK;
    let center = if spring_on {
        clamp(target.center, -MAX_CENTER, MAX_CENTER)
    } else {
        0.0
    };
    let mut stiffness = clamp(target.stiffness, 0.0, MAX_STIFFNESS);
    if p.center != 0.0 && stiffness < p.stiffness {
        stiffness = p.stiffness;
    }
    let k_rate = if stiffness > p.stiffness && !spring_on {
        SPRING_ON_RATE
    } else {
        STIFFNESS_RATE
    };
    let shake = slew(p.shake, clamp(target.shake, 0.0, MAX_SHAKE), SHAKE_RATE * h);
    Axis {
        center: slew(p.center, center, CENTER_RATE * h),
        stiffness: slew(p.stiffness, stiffness, k_rate * h),
        shake,
        shake_hz: if p.shake == 0.0 || shake == 0.0 {
            clamp(target.shake_hz, 0.0, MAX_SHAKE_HZ)
        } else {
            p.shake_hz
        },
    }
}

/// The answers after one `ed_fm_simulate` of `dt` seconds that ends at script time
/// `t`, from the answers `prev` before it, toward the script's `target`, for a
/// script that ends at `end_s`. The only source of the mode's answers.
///
/// The target is all 0 if not `armed`, if `t` is before [`QUIET_S`], at or past
/// `end_s`, or not finite; else `target`, each value clamped to its range (0 if
/// not finite). `prev` is clamped the same way. With `h` the `dt` taken as 0 if
/// not finite or negative and at most [`MAX_STEP_S`], each value moves from
/// `prev`'s toward the target by at most:
///
/// - center: [`CENTER_RATE`] `h`, toward the target only if `prev`'s stiffness
///   is at least [`SPRING_ON_STIFFNESS`], else toward 0;
/// - stiffness: [`SPRING_ON_RATE`] `h` up while below [`SPRING_ON_STIFFNESS`],
///   else [`STIFFNESS_RATE`] `h`; it does not fall while `prev`'s center is off 0;
/// - shake amplitude: [`SHAKE_RATE`] `h`;
/// - shake frequency: to the target only if the shake amplitude is 0 before or
///   after the call, else it holds.
pub fn limit(
    armed: bool,
    t: f64,
    end_s: f64,
    dt: f64,
    prev: &Answers,
    target: &Answers,
) -> Answers {
    let target = if armed && (QUIET_S..end_s).contains(&t) {
        *target
    } else {
        Answers::ZERO
    };
    let h = if dt.is_finite() {
        dt.clamp(0.0, MAX_STEP_S)
    } else {
        0.0
    };
    Answers {
        pitch: limit_axis(&prev.pitch, &target.pitch, h),
        roll: limit_axis(&prev.roll, &target.roll, h),
    }
}

/// The force-feedback mode's state for one spawn. [`Ffb::NEUTRAL`] until armed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ffb {
    script: Option<Script>,
    /// Script time, s.
    t: f64,
    /// Real time not yet spent, s, at most [`MAX_STEP_S`].
    budget: f64,
    out: Answers,
}

impl Default for Ffb {
    fn default() -> Self {
        Self::NEUTRAL
    }
}

impl Ffb {
    /// Not armed, script time 0, an empty budget, all 0: a new instance.
    pub const NEUTRAL: Self = Self {
        script: None,
        t: 0.0,
        budget: 0.0,
        out: Answers::ZERO,
    };

    /// The start call: arms the script that `fuel_kg` arms at a start of `kind`,
    /// or none, and starts again from script time 0. The answers and the budget
    /// stay as they are, so [`limit`] brings the answers to 0 during [`QUIET_S`].
    pub fn start(&mut self, fuel_kg: f64, kind: StartKind) {
        self.script = Script::armed_by(fuel_kg, kind);
        self.t = 0.0;
    }

    /// The armed script, if any.
    pub fn script(&self) -> Option<Script> {
        self.script
    }

    /// Script time, s.
    pub fn time(&self) -> f64 {
        self.t
    }

    /// `ed_fm_simulate`: one step of `dt` seconds of model time, `real_s` seconds
    /// of real time after the previous call. The budget grows by `real_s` (0 if
    /// not finite or negative) up to [`MAX_STEP_S`]; the step `h` is `dt` (0 if not
    /// finite or negative) capped at [`MAX_STEP_S`] and at the budget. The call
    /// spends `h`, adds it to the script time, and the answers become [`limit`]'s
    /// for a step of `h`.
    pub fn step(&mut self, dt: f64, real_s: f64) {
        let pos = |x: f64| if x.is_finite() && x > 0.0 { x } else { 0.0 };
        self.budget = (self.budget + pos(real_s)).min(MAX_STEP_S);
        let h = pos(dt).min(MAX_STEP_S).min(self.budget);
        self.budget -= h;
        self.t += h;
        self.out = match self.script {
            Some(s) => limit(true, self.t, s.end_s(), h, &self.out, &s.at(self.t)),
            None => limit(false, self.t, 0.0, h, &self.out, &Answers::ZERO),
        };
    }

    /// The current answers.
    pub fn answers(&self) -> Answers {
        self.out
    }

    /// The answer to `ed_fm_get_param(p)` ([`Answers::param`]).
    pub fn param(&self, p: FmParam) -> f64 {
        self.out.param(p)
    }
}
