//! The probe's inertia mode: an air-started probe falls with no load, gets one
//! known roll moment for a short time, then falls with no load again, so a log
//! shows how DCS turns a roll moment into yaw.
//!
//! Why: `ed_fm_set_current_mass_state` carries only the three diagonal inertias,
//! never a product of inertia [seen in DCS 2.9.33.31054 and 2.9.34.31370: the
//! call's fields in every log in `fixtures/dcs/`]. A roll moment about the forward
//! axis gives a yaw acceleration only through a tensor entry between the forward
//! and up axes, so the yaw rate after the moment shows that entry's sign, or that
//! DCS uses none. With the fourth `moment_of_inertia` value 1000 in the type's
//! Lua, DCS's rotation used the entry -1000, and with -500 the entry +500 [seen
//! in DCS 2.9.34.31370: one flight each, `fixtures/dcs/air-inertia.log` and
//! `air-inertia-neg.log`; `crates/dcs-efm/tests/trace_inertia.rs`]; for other
//! sizes and builds the entry is \[unverified\]. The type
//! `efm-probe-inertia` sets that fourth value, `efm-probe-inertia-neg` sets -500
//! (a test value), and every other probe type sets 0.
//!
//! The mode is armed by an internal fuel within
//! [`ARM_TOLERANCE_KG`] of [`INERTIA_FUEL_KG`] at the start call, in an air
//! start only. Any other fuel, and any ground start, keeps the probe's neutral
//! answers. The mode runs on model time, the sum of `ed_fm_simulate`'s `dt` from
//! the start call: zero loads before [`MOMENT_ON_S`], the moment
//! [`ROLL_MOMENT_NM`] about the body's forward axis, right side down, while the
//! model time is in `[MOMENT_ON_S, MOMENT_OFF_S)`, and zero loads after. The moment
//! does not depend on any state DCS passes. The probe logs every call for the
//! usual window ([`FULL_FRAMES`](crate::FULL_FRAMES), 18 s at a 0.006 s step),
//! which holds the whole moment window and several seconds on each side. Every
//! number here is a made-up round test value.

use dcs_efm::{Loads, StartKind, Vec3};

use crate::lift::ARM_TOLERANCE_KG;

/// The internal fuel that arms the inertia mode, kg. Test value, more than
/// [`ARM_TOLERANCE_KG`] from every other marker fuel and from the fuels the
/// probe's missions set.
pub const INERTIA_FUEL_KG: f64 = 110.0;
/// Model time at which the moment starts, s. Test value.
pub const MOMENT_ON_S: f64 = 2.0;
/// Model time at which the moment ends, s. Test value.
pub const MOMENT_OFF_S: f64 = 2.5;
/// The roll moment about the body's forward axis, N m, right side down. Test
/// value.
pub const ROLL_MOMENT_NM: f64 = 500.0;

/// The inertia mode's state for one spawn. [`Inertia::NEUTRAL`] until armed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Inertia {
    armed: bool,
    t: f64,
}

impl Default for Inertia {
    fn default() -> Self {
        Self::NEUTRAL
    }
}

impl Inertia {
    /// Not armed, model time 0.
    pub const NEUTRAL: Self = Self {
        armed: false,
        t: 0.0,
    };

    /// The start call: arms the mode for an air start with `fuel_kg` near
    /// [`INERTIA_FUEL_KG`], disarms it otherwise, and sets the model time to 0.
    pub fn start(&mut self, fuel_kg: f64, kind: StartKind) {
        self.armed =
            kind == StartKind::HotInAir && (fuel_kg - INERTIA_FUEL_KG).abs() <= ARM_TOLERANCE_KG;
        self.t = 0.0;
    }

    /// Whether the mode is armed.
    pub fn armed(&self) -> bool {
        self.armed
    }

    /// `ed_fm_simulate`: one step of `dt` seconds. The roll moment while the model
    /// time is in the window, else zero loads; zero loads when not armed or on a
    /// non-finite `dt`.
    pub fn step(&mut self, dt: f64) -> Loads {
        if !self.armed || !dt.is_finite() {
            return Loads::ZERO;
        }
        self.t += dt;
        if (MOMENT_ON_S..MOMENT_OFF_S).contains(&self.t) {
            Loads {
                force: Vec3::ZERO,
                moment: Vec3::new(ROLL_MOMENT_NM, 0.0, 0.0),
            }
        } else {
            Loads::ZERO
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_marker_is_clear_of_every_other_marker_and_mission_fuel() {
        // The lift, step, contact, draw and half-report markers, and the fuels of
        // the probe's missions and tests.
        let used = [
            crate::lift::LIFT_FUEL_KG,
            crate::lift::STEP_FUEL_KG,
            crate::lift::CONTACT_FUEL_KG,
            crate::draw::DRAW_FUEL_KG,
            crate::REFUEL_HALF_FUEL_KG,
            50.0,
            80.0,
            200.0,
        ];
        for f in used {
            assert!((f - INERTIA_FUEL_KG).abs() > 2.0 * ARM_TOLERANCE_KG, "{f}");
        }
    }

    #[test]
    fn a_non_finite_step_gives_zero_loads_and_keeps_the_time() {
        let mut m = Inertia::NEUTRAL;
        m.start(INERTIA_FUEL_KG, StartKind::HotInAir);
        assert_eq!(m.step(f64::NAN), Loads::ZERO);
        assert_eq!(m.step(MOMENT_ON_S).moment.x, ROLL_MOMENT_NM);
    }
}
