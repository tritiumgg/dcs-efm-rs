//! `FakeDcs`: drives a [`Host`] through its raw entry points, in DCS axes, the way
//! DCS does. Scripted only; [`crate::replay`] replays a probe log on the same entry
//! points.
//!
//! The call orders follow probe runs [seen in DCS]. `FakeDcs` allocates nothing after
//! [`FakeDcs::spawn`]'s `ed_fm_configure`, so it can run under a counting allocator.

#![allow(unsafe_code)]

use core::ffi::CStr;

use crate::abi::{EdDrawArgument, EdFmSimulationEvent, EdFmSuspensionInfo};
use crate::efm::Efm;
use crate::host::Host;
use crate::types::StartKind;

/// What DCS tells the aircraft in one frame, in DCS's raw values and axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DcsSnapshot {
    /// `ed_fm_set_surface`: h, h_obj, surface_type, normal.
    pub surface: (f64, f64, u32, [f64; 3]),
    /// `ed_fm_set_current_mass_state`: mass, CG, diagonal inertias.
    pub mass: (f64, [f64; 3], [f64; 3]),
    /// `ed_fm_set_current_state`: accel, velocity, position, angular accel, angular
    /// rate. The quaternion is in [`Self::quat`].
    pub world: [[f64; 3]; 5],
    /// `ed_fm_set_current_state`'s quaternion, `[x, y, z, w]`.
    pub quat: [f64; 4],
    /// `ed_fm_set_current_state_body_axis`: accel, velocity, wind, angular accel,
    /// angular rate.
    pub body: [[f64; 3]; 5],
    /// `ed_fm_set_current_state_body_axis`: yaw, pitch, roll, AoA, AoS.
    pub body_angles: [f64; 5],
    /// `ed_fm_set_atmosphere`: h, t, a, ro, p, wind.
    pub atmosphere: (f64, f64, f64, f64, f64, [f64; 3]),
    /// Suspension posts reported per frame.
    pub posts: [EdFmSuspensionInfo; 4],
    /// Number of posts DCS reports.
    pub post_count: usize,
}

impl DcsSnapshot {
    /// An aircraft at rest on flat ground at sea level, level, facing north, in
    /// standard atmosphere, with made-up round test values for mass.
    pub const AT_REST: Self = Self {
        surface: (0.0, 0.0, 1, [0.0, 1.0, 0.0]),
        mass: (1000.0, [0.0, 0.0, 0.0], [1000.0, 2000.0, 3000.0]),
        world: [[0.0; 3]; 5],
        quat: [0.0, 0.0, 0.0, 1.0],
        body: [[0.0; 3]; 5],
        body_angles: [0.0; 5],
        atmosphere: (0.0, 288.15, 340.294, 1.225, 101_325.0, [0.0; 3]),
        posts: [EdFmSuspensionInfo {
            acting_force: [0.0; 3],
            acting_force_point: [0.0; 3],
            integrity_factor: 1.0,
            struct_compression: 0.0,
            wheel_speed_x: 0.0,
        }; 4],
        post_count: 4,
    };
}

/// What the aircraft answered in one frame, in DCS axes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameOut {
    /// `ed_fm_add_local_force`: force then position.
    pub force: [f64; 6],
    /// `ed_fm_add_local_moment`.
    pub moment: [f64; 3],
    /// Mass changes taken in `ed_fm_change_mass`, at most 8 per frame.
    pub mass_changes: [[f64; 7]; 8],
    /// Number of mass changes DCS took, including any past the first 8.
    pub mass_change_count: usize,
    /// `ed_fm_get_shake_amplitude`.
    pub shake: f64,
    /// Events popped through `ed_fm_pop_simulation_event`.
    pub events: usize,
}

/// A scripted DCS.
pub struct FakeDcs<'h, T: Efm> {
    host: &'h Host<T>,
    draw_args: [EdDrawArgument; 1106],
    /// Parameter ids read per frame.
    pub params: &'static [u32],
    /// Loop guard: the most `true` answers DCS takes from one loop in a frame.
    pub loop_limit: usize,
}

/// Rotor speed ids DCS reads at the briefing screen [seen in DCS].
const BRIEFING_PARAMS: [u32; 3] = [8, 103, 203];

impl<'h, T: Efm> FakeDcs<'h, T> {
    /// A fake DCS around `host`.
    pub fn new(host: &'h Host<T>) -> Self {
        Self {
            host,
            draw_args: [EdDrawArgument { f: 0.0 }; 1106],
            params: &BRIEFING_PARAMS,
            loop_limit: 1000,
        }
    }

    /// The host this drives.
    pub fn host(&self) -> &'h Host<T> {
        self.host
    }

    /// Spawns the aircraft in the load and start order seen in probe runs
    /// [seen in DCS]: install path,
    /// configure, flags, fuel, change mass, properties, state, start (then
    /// `make_balance` for an air start), draw args and the briefing-screen params.
    /// Returns `make_balance`'s answer and the 15 values, for an air start.
    pub fn spawn(
        &mut self,
        install_path: &CStr,
        kind: StartKind,
        snap: &DcsSnapshot,
        fuel: f64,
    ) -> Option<(bool, [f64; 15])> {
        let h = self.host;
        // SAFETY: every pointer below is null or points to a live local.
        unsafe {
            h.ed_fm_set_plugin_data_install_path(install_path.as_ptr());
            h.ed_fm_configure(c"test.cfg".as_ptr());
        }
        h.ed_fm_unlimited_fuel(0);
        h.ed_fm_set_immortal(0);
        h.ed_fm_set_internal_fuel(fuel);
        self.change_mass_loop(&mut FrameOut::default());
        h.ed_fm_set_easy_flight(0);
        h.ed_fm_set_immortal(0);
        h.ed_fm_unlimited_fuel(0);
        // SAFETY: as above.
        unsafe {
            h.ed_fm_set_property_string(c"livery".as_ptr(), c"test".as_ptr());
            h.ed_fm_set_property_numeric(c"test_value".as_ptr(), 1.0);
        }
        self.state(snap);
        let balance = match kind {
            StartKind::Cold => {
                h.ed_fm_cold_start();
                None
            }
            StartKind::Hot => {
                h.ed_fm_hot_start();
                None
            }
            StartKind::HotInAir => {
                h.ed_fm_hot_start_in_air();
                let mut v = [0.0f64; 15];
                v[3..6].copy_from_slice(&snap.world[1]);
                let p: [*mut f64; 15] = core::array::from_fn(|i| &raw mut v[i]);
                // SAFETY: every pointer points into `v`, live for the call.
                let ok = unsafe {
                    h.ed_fm_make_balance(
                        p[0], p[1], p[2], p[3], p[4], p[5], p[6], p[7], p[8], p[9], p[10], p[11],
                        p[12], p[13], p[14],
                    )
                };
                Some((ok, v))
            }
        };
        self.draw();
        for &id in self.params {
            h.ed_fm_get_param(id);
        }
        balance
    }

    fn state(&self, s: &DcsSnapshot) {
        let h = self.host;
        let (sh, sho, st, n) = s.surface;
        h.ed_fm_set_surface(sh, sho, st, n[0], n[1], n[2]);
        let (m, cg, i) = s.mass;
        h.ed_fm_set_current_mass_state(m, cg[0], cg[1], cg[2], i[0], i[1], i[2]);
        let [a, v, p, wd, w] = s.world;
        let q = s.quat;
        h.ed_fm_set_current_state(
            a[0], a[1], a[2], v[0], v[1], v[2], p[0], p[1], p[2], wd[0], wd[1], wd[2], w[0], w[1],
            w[2], q[0], q[1], q[2], q[3],
        );
        let [ba, bv, bw, bwd, bww] = s.body;
        let g = s.body_angles;
        h.ed_fm_set_current_state_body_axis(
            ba[0], ba[1], ba[2], bv[0], bv[1], bv[2], bw[0], bw[1], bw[2], bwd[0], bwd[1], bwd[2],
            bww[0], bww[1], bww[2], g[0], g[1], g[2], g[3], g[4],
        );
        let (ah, at, aa, ar, ap, aw) = s.atmosphere;
        h.ed_fm_set_atmosphere(ah, at, aa, ar, ap, aw[0], aw[1], aw[2]);
    }

    fn draw(&mut self) {
        let len = self.draw_args.len();
        // SAFETY: the array is live and `len` long.
        unsafe {
            self.host
                .ed_fm_set_draw_args(self.draw_args.as_mut_ptr(), len)
        };
    }

    fn change_mass_loop(&self, out: &mut FrameOut) {
        for _ in 0..self.loop_limit {
            let mut v = [0.0f64; 7];
            let p: [*mut f64; 7] = core::array::from_fn(|i| &raw mut v[i]);
            // SAFETY: every pointer points into `v`, live for the call.
            let more = unsafe {
                self.host
                    .ed_fm_change_mass(p[0], p[1], p[2], p[3], p[4], p[5], p[6])
            };
            if !more {
                break;
            }
            if let Some(slot) = out.mass_changes.get_mut(out.mass_change_count) {
                *slot = v;
            }
            out.mass_change_count += 1;
        }
    }

    /// One frame in the per-frame order seen in probe runs [seen in DCS], ending
    /// with `ed_fm_simulate(dt)`. The loads it returns are the previous step's, read
    /// before this step [seen in DCS].
    pub fn frame(&mut self, snap: &DcsSnapshot, dt: f64) -> FrameOut {
        let h = self.host;
        let mut out = FrameOut::default();
        self.change_mass_loop(&mut out);
        for &id in self.params {
            h.ed_fm_get_param(id);
        }
        for (i, post) in snap.posts[..snap.post_count].iter().enumerate() {
            // SAFETY: `post` is live for the call.
            unsafe { h.ed_fm_suspension_feedback(i as i32, post) };
        }
        let mut f = [0.0f64; 6];
        let mut m = [0.0f64; 3];
        let mut c = [0.0f64; 6];
        {
            let fp: [*mut f64; 6] = core::array::from_fn(|i| &raw mut f[i]);
            let mp: [*mut f64; 3] = core::array::from_fn(|i| &raw mut m[i]);
            let cp: [*mut f64; 6] = core::array::from_fn(|i| &raw mut c[i]);
            // SAFETY: every pointer points into a local array, live for the call.
            unsafe {
                h.ed_fm_add_local_force(fp[0], fp[1], fp[2], fp[3], fp[4], fp[5]);
                h.ed_fm_add_local_moment(mp[0], mp[1], mp[2]);
                for _ in 0..self.loop_limit {
                    if !h.ed_fm_add_local_force_component(cp[0], cp[1], cp[2], cp[3], cp[4], cp[5])
                    {
                        break;
                    }
                }
                for _ in 0..self.loop_limit {
                    if !h.ed_fm_add_local_moment_component(cp[0], cp[1], cp[2]) {
                        break;
                    }
                }
            }
        }
        out.force = f;
        out.moment = m;
        out.shake = h.ed_fm_get_shake_amplitude();
        for _ in 0..self.loop_limit {
            let mut ev = EdFmSimulationEvent::ZERO;
            // SAFETY: `ev` is live for the call.
            if !unsafe { h.ed_fm_pop_simulation_event(&mut ev) } {
                break;
            }
            out.events += 1;
        }
        h.ed_fm_get_internal_fuel();
        h.ed_fm_get_external_fuel();
        self.draw();
        h.ed_fm_enable_debug_info();
        self.state(snap);
        h.ed_fm_simulate(dt);
        out
    }

    /// `ed_fm_set_command`.
    pub fn command(&self, id: i32, value: f32) {
        self.host.ed_fm_set_command(id, value);
    }

    /// `ed_fm_release`.
    pub fn release(&self) {
        self.host.ed_fm_release();
    }

    /// Draw argument `i` as the aircraft last wrote it through `ed_fm_set_draw_args`.
    pub fn draw_arg(&self, i: usize) -> Option<f32> {
        // SAFETY: every bit pattern of the union's first 4 bytes is a valid `f32`.
        self.draw_args.get(i).map(|a| unsafe { a.f })
    }
}
