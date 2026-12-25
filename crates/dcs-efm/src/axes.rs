//! The one conversion between DCS axes and aerospace axes.
//!
//! DCS body axes are x forward, y up, z right; DCS world axes are x north, y up,
//! z east [ED header]. Aerospace body axes are x forward, y right, z down; world axes
//! are north, east, down.
//!
//! Both changes are the same proper rotation, -90 degrees about x:
//! `(a, b, c)_DCS -> (a, c, -b)`. Because it is a rotation, it holds for angular
//! rates and accelerations too, and it maps a quaternion's vector part the same way.
//! No other module handles DCS axes.

use crate::types::{Quat, Vec3};

/// DCS's gravity, in m/s2: 9.81, not standard gravity (9.80665). DCS reports
/// (0, -g, 0) in free fall with g = 9.81 [seen in DCS 2.9.34:
/// `fixtures/dcs/fixed-hot.log`; `tests/trace_integrator.rs`].
pub const G: f64 = 9.81;

/// Converts a DCS body or world vector to aerospace axes: `(a, b, c) -> (a, c, -b)`.
#[inline]
pub const fn from_dcs(a: f64, b: f64, c: f64) -> Vec3 {
    Vec3::new(a, c, -b)
}

/// Converts an aerospace body or world vector to DCS axes: `(x, y, z) -> (x, -z, y)`.
#[inline]
pub const fn to_dcs(v: Vec3) -> [f64; 3] {
    [v.x, -v.z, v.y]
}

/// Converts DCS's attitude quaternion, which rotates DCS body axes to DCS world axes
/// as `q v q*` [seen in DCS], to the quaternion that rotates aerospace body axes to
/// NED: `(w, x, y, z) -> (w, x, z, -y)`.
#[inline]
pub const fn quat_from_dcs(x: f64, y: f64, z: f64, w: f64) -> Quat {
    Quat::new(w, x, z, -y)
}

/// The inverse of [`quat_from_dcs`], as DCS orders the components: `[x, y, z, w]`.
#[inline]
pub const fn quat_to_dcs(q: Quat) -> [f64; 4] {
    [q.x, -q.z, q.y, q.w]
}

/// Converts diagonal inertias: `(Ixx, Iyy, Izz)_DCS -> (Ixx, Izz, Iyy)`.
#[inline]
pub const fn inertia_from_dcs(ixx: f64, iyy: f64, izz: f64) -> Vec3 {
    Vec3::new(ixx, izz, iyy)
}

/// The inverse of [`inertia_from_dcs`].
#[inline]
pub const fn inertia_to_dcs(i: Vec3) -> [f64; 3] {
    [i.x, i.z, i.y]
}

/// Converts DCS's yaw angle to an aerospace heading. DCS yaw is a right-hand turn
/// about DCS's up axis, so heading = -yaw [seen in DCS 2.9.33:
/// `fixtures/dcs/air.log`, `cold.log`].
#[inline]
pub const fn heading_from_dcs_yaw(yaw: f64) -> f64 {
    -yaw
}

/// The inverse of [`heading_from_dcs_yaw`].
#[inline]
pub const fn heading_to_dcs_yaw(heading: f64) -> f64 {
    -heading
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::WorldState;

    const SAMPLES: [[f64; 3]; 5] = [
        [1.0, 2.0, 3.0],
        [-0.5, 1e-9, 7.25],
        [0.0, -0.0, 0.0],
        [123.456, -654.321, 0.001],
        [f64::MAX, f64::MIN_POSITIVE, -1.0],
    ];

    #[test]
    fn vector_round_trips_are_exact() {
        for [a, b, c] in SAMPLES {
            let back = to_dcs(from_dcs(a, b, c));
            assert_eq!(back.map(f64::to_bits), [a, b, c].map(f64::to_bits));
            let v = Vec3::new(a, b, c);
            let [x, y, z] = to_dcs(v);
            assert_eq!(from_dcs(x, y, z), v);
        }
    }

    #[test]
    fn quaternion_and_inertia_round_trips_are_exact() {
        let q = [0.1, -0.2, 0.3, 0.927_361_849_549_570_3];
        let back = quat_to_dcs(quat_from_dcs(q[0], q[1], q[2], q[3]));
        assert_eq!(back.map(f64::to_bits), q.map(f64::to_bits));
        let i = inertia_to_dcs(inertia_from_dcs(1.0, 2.0, 3.0));
        assert_eq!(i, [1.0, 2.0, 3.0]);
        assert_eq!(heading_to_dcs_yaw(heading_from_dcs_yaw(0.7)), 0.7);
    }

    #[test]
    fn known_body_vectors() {
        // DCS up is aerospace -z, DCS right is aerospace +y.
        assert_eq!(from_dcs(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, -1.0));
        assert_eq!(from_dcs(0.0, 0.0, 1.0), Vec3::new(0.0, 1.0, 0.0));
        assert_eq!(from_dcs(1.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0));
    }

    #[test]
    fn known_world_vectors() {
        // DCS world x north, y up, z east; NED.
        assert_eq!(from_dcs(5.0, 0.0, 0.0), Vec3::new(5.0, 0.0, 0.0));
        assert_eq!(from_dcs(0.0, 0.0, 5.0), Vec3::new(0.0, 5.0, 0.0));
        assert_eq!(from_dcs(0.0, 5.0, 0.0), Vec3::new(0.0, 0.0, -5.0));
    }

    #[test]
    fn nose_up_pitch_rate_in_dcs_gives_positive_q() {
        // A positive rate about DCS body z (right) raises the nose.
        let rate = from_dcs(0.0, 0.0, 0.3);
        assert_eq!(rate.y, 0.3, "q");
        assert_eq!(rate.x, 0.0, "p");
        assert_eq!(rate.z, 0.0, "r");
        // A positive rate about DCS body y (up) turns the nose left: negative r.
        assert_eq!(from_dcs(0.0, 0.2, 0.0).z, -0.2);
    }

    #[test]
    fn level_north_facing_dcs_quaternion_gives_zero_euler_angles() {
        let q = quat_from_dcs(0.0, 0.0, 0.0, 1.0);
        let e = q.euler();
        assert_eq!((e.roll, e.pitch, e.yaw), (0.0, 0.0, 0.0));
    }

    #[test]
    fn gravity_at_rest_gives_specific_force_down_minus_g() {
        let s = WorldState {
            attitude: quat_from_dcs(0.0, 0.0, 0.0, 1.0),
            ..WorldState::ZERO
        };
        assert_eq!(s.specific_force_body(), Vec3::new(0.0, 0.0, -G));
    }

    #[test]
    fn free_fall_gives_zero_specific_force() {
        // DCS reports (0, -g, 0) in free fall [seen in DCS].
        let s = WorldState {
            accel_ned: from_dcs(0.0, -G, 0.0),
            attitude: Quat::IDENTITY,
            ..WorldState::ZERO
        };
        let f = s.specific_force_body();
        assert!(f.x.abs() < 1e-12 && f.y.abs() < 1e-12 && f.z.abs() < 1e-12);
    }

    #[test]
    fn dcs_quaternion_rotates_the_same_vector_in_both_axis_sets() {
        // A DCS quaternion for 30 degrees nose up: rotation about DCS body z.
        let half = 15f64.to_radians();
        let (s, c) = half.sin_cos();
        let q_dcs = [0.0, 0.0, s, c];
        let q = quat_from_dcs(q_dcs[0], q_dcs[1], q_dcs[2], q_dcs[3]);
        let e = q.euler();
        assert!((e.pitch - 30f64.to_radians()).abs() < 1e-12);
        assert!(e.roll.abs() < 1e-12 && e.yaw.abs() < 1e-12);

        // Body forward rotated by DCS's quaternion, then converted, equals body forward
        // converted, then rotated by the aerospace quaternion.
        let fwd_dcs = rotate_dcs(q_dcs, [1.0, 0.0, 0.0]);
        let via_dcs = from_dcs(fwd_dcs[0], fwd_dcs[1], fwd_dcs[2]);
        let via_aero = q.rotate(Vec3::new(1.0, 0.0, 0.0));
        assert!((via_dcs.x - via_aero.x).abs() < 1e-12);
        assert!((via_dcs.y - via_aero.y).abs() < 1e-12);
        assert!((via_dcs.z - via_aero.z).abs() < 1e-12);
        assert!(
            via_aero.z < 0.0,
            "nose up points the body x axis up (negative down)"
        );
    }

    #[test]
    fn dcs_right_bank_gives_positive_roll() {
        // Right wing down: rotation about DCS body x by a positive angle moves DCS
        // body z (right) toward -y (down).
        let half = 10f64.to_radians();
        let (s, c) = half.sin_cos();
        let right_dcs = rotate_dcs([s, 0.0, 0.0, c], [0.0, 0.0, 1.0]);
        assert!(right_dcs[1] < 0.0, "right wing goes down");
        let e = quat_from_dcs(s, 0.0, 0.0, c).euler();
        assert!((e.roll - 20f64.to_radians()).abs() < 1e-12);
    }

    fn rotate_dcs(q: [f64; 4], v: [f64; 3]) -> [f64; 3] {
        let r = Quat::new(q[3], q[0], q[1], q[2]).rotate(Vec3::new(v[0], v[1], v[2]));
        [r.x, r.y, r.z]
    }
}
