//! The probe's lift mode: a ground-started probe climbs a few meters, holds, and
//! lands again, so a log shows DCS's calls around liftoff and touchdown.
//!
//! The mode is armed by an internal fuel within [`ARM_TOLERANCE_KG`] of
//! [`LIFT_FUEL_KG`] before a cold or hot start. DCS sends the mission's fuel through
//! `ed_fm_set_internal_fuel` before the start call [seen in DCS 2.9.33.31054:
//! `fixtures/dcs/cold.log`, `hot.log`]. Any other fuel, and any air start, keeps the
//! probe's neutral answers. Every number here is a made-up round test value.
//!
//! The profile runs on model time, the sum of `ed_fm_simulate`'s `dt` from the start:
//! rest on the ground until [`T_LIFT_S`], take the rest height there, climb at
//! [`CLIMB_RATE`] to [`HOLD_HEIGHT_M`] above it, hold for [`HOLD_S`], descend at
//! [`DESCENT_RATE`], and once the height is within [`LANDED_M`] of the rest height
//! return zero loads for the rest of the spawn. At [`T_END_S`] the loads go to zero
//! whatever the phase. The height is `-position_ned.z - surface.height`.

use dcs_efm::axes::G;
use dcs_efm::{Loads, MassState, StartKind, Surface, Vec3, WorldState};

/// The internal fuel that arms the lift mode, kg. Test value.
pub const LIFT_FUEL_KG: f64 = 123.0;
/// How close the fuel must be to [`LIFT_FUEL_KG`], kg. Test value.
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
    armed: bool,
    t: f64,
    rest: Option<f64>,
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
        armed: false,
        t: 0.0,
        rest: None,
        landed: false,
        world: None,
        surface: None,
        mass: None,
    };

    /// `ed_fm_set_internal_fuel`.
    pub fn set_fuel(&mut self, kg: f64) {
        self.fuel = kg;
    }

    /// The start call: arms the mode for a cold or hot start with the marker fuel.
    pub fn start(&mut self, kind: StartKind) {
        self.armed =
            kind != StartKind::HotInAir && (self.fuel - LIFT_FUEL_KG).abs() <= ARM_TOLERANCE_KG;
        self.t = 0.0;
        self.rest = None;
        self.landed = false;
    }

    /// Whether the mode is armed.
    pub fn armed(&self) -> bool {
        self.armed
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

    /// `ed_fm_simulate`: one step of `dt` seconds. Zero loads unless armed and in the
    /// climb, hold or descent; zero loads on any non-finite input.
    pub fn step(&mut self, dt: f64) -> Loads {
        if !self.armed || self.landed || !dt.is_finite() {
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
