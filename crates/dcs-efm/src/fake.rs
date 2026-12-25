//! `FakeDcs`: drives a [`Host`] through its raw entry points, in DCS axes, the way
//! DCS does. Scripted only; [`crate::replay`] replays a probe log on the same entry
//! points.
//!
//! The call orders, parameter ids, commands and buffer sizes follow the probe traces
//! of DCS 2.9.33 in `fixtures/dcs/` (`cold.log`, `hot.log`, `air.log`)
//! [seen in DCS 2.9.33]. `FakeDcs` allocates nothing after [`FakeDcs::spawn`]'s
//! `ed_fm_configure`, so it can run under a counting allocator.

#![allow(unsafe_code)]

use core::ffi::CStr;
use core::ptr::null_mut;

use crate::abi::{
    AtmoCloudsAndPrecipitation, EdFmSimulationEvent, EdFmSuspensionInfo, LerxVortex,
    WindVectorField, WndvfSpace,
};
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
    /// `ed_fm_set_clouds_density`: density, precipitation; negative is invalid.
    pub clouds: (f32, f32),
    /// Suspension posts reported per frame.
    pub posts: [EdFmSuspensionInfo; 4],
    /// Number of posts DCS reports.
    pub post_count: usize,
    /// Whether DCS counts the aircraft as in contact with the ground in this
    /// frame. In such a frame DCS reads parameters 105, 205 and 11 at the end of
    /// its reads, and in no other frame. In the traces this starts 1 to 4 frames
    /// before the first step the ground pushes on (once with no push), holds
    /// through short stretches of steps it does not push on, and ends 2 or 3 frames
    /// after the last step it pushes on (16 once). In `hot-lift.log` the last
    /// pushed step is frame 348 and the reads stop at frame 351. Every start and
    /// stop is in a frame 1, 4 or 7 mod 10 after the spawn's `ed_fm_configure`
    /// [seen in DCS 2.9.33.31054: `cold.log`, `air-contact.log`, `hot-lift.log`,
    /// `hot-steps.log`]. It is exactly the opposite of the unit's `Unit:inAir()`
    /// in DCS's mission scripting, frame by frame [seen in DCS 2.9.34.31370:
    /// `contact-fixed.log`, `contact-fixed-inair.txt`]. The rule DCS uses to start
    /// and end it is \[unverified\]: no height, up speed, rise or time since the
    /// last pushed step fits `hot-steps.log`, and no rule on the push and the post
    /// loads fits it either. So a test that sets this field from its own contact rule
    /// matches DCS's liftoff and touchdown frames only within a few frames.
    pub on_ground: bool,
}

impl DcsSnapshot {
    /// An aircraft at rest on flat ground at sea level, level, facing north, in
    /// standard atmosphere, with made-up round test values for mass. Its posts
    /// report all nine values 0, `integrity_factor` included, as DCS reports the
    /// probe's posts in every traced frame: level at rest (`hot-lift.log` after its
    /// landing, `hot-steps.log`), in an air start that falls to the ground
    /// (`air-contact.log`), and tipped about 0.7 rad in bank at rest, in a touchdown
    /// and under damage (`posts.log`, `damage.log`) [seen in DCS 2.9.33.31054 and
    /// 2.9.34.31370: every fixture in `fixtures/dcs/` of the probe on DCS's
    /// `uh-60a` shape, whose collision shell has no wheel cells]. On the `MI-24W`
    /// shape, whose shell has them, the probe parked level reported a load on its
    /// nose post only, about a third of its weight, and zeros on the two main posts
    /// [seen in DCS 2.9.34.31370: `refuel-stop.log`]. A type on that shape with no
    /// damage-model errors and posts that name their position and wheel cell
    /// reported the same split hot-started at rest [seen in DCS 2.9.34.31370:
    /// `fixed-hot.log`]; what carries the rest of the weight is \[unverified\].
    pub const AT_REST: Self = Self {
        surface: (0.0, 0.0, 1, [0.0, 1.0, 0.0]),
        mass: (1000.0, [0.0, 0.0, 0.0], [1000.0, 2000.0, 3000.0]),
        world: [[0.0; 3]; 5],
        quat: [0.0, 0.0, 0.0, 1.0],
        body: [[0.0; 3]; 5],
        body_angles: [0.0; 5],
        atmosphere: (0.0, 288.15, 340.294, 1.225, 101_325.0, [0.0; 3]),
        clouds: (0.0, -1.0),
        posts: [EdFmSuspensionInfo {
            acting_force: [0.0; 3],
            acting_force_point: [0.0; 3],
            integrity_factor: 0.0,
            struct_compression: 0.0,
            wheel_speed_x: 0.0,
        }; 4],
        post_count: 4,
        on_ground: true,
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

/// The `dt` of the spawn frame's `ed_fm_simulate`: DCS's step [seen in DCS 2.9.33:
/// every `ed_fm_simulate` in `cold.log`, `hot.log` and `air.log`].
pub const SPAWN_DT: f64 = 0.006;

/// Clouds DCS sends before the start call: both invalid [seen in DCS 2.9.33:
/// `cold.log` line 29, `air.log` line 54]. Later calls send [`DcsSnapshot::clouds`].
const PRE_START_CLOUDS: (f32, f32) = (-1.0, -1.0);

/// Draw arguments DCS passes to `ed_fm_set_draw_args_v2` [seen in DCS 2.9.33: every
/// call in `cold.log`, `hot.log` and `air.log`].
pub const DRAW_ARGS: usize = 1024;

/// Draw arguments DCS writes itself into the `ed_fm_set_draw_args_v2` array before
/// the first call of a spawn, `(index, value)` [seen in DCS 2.9.34.31370:
/// `fixtures/dcs/draw.log`, the first `D` line of each spawn; the same at all 8 spawns
/// of that session, hot and cold, before and after the probe began to tip]. 27, 32,
/// 445, 465, 481 and 482 come only there. 0, 3 and 5 stay 1 through frame 1 and are
/// 0 from frame 2 on. DCS also writes 324 and 325 there and at every later call (see
/// [`DCS_SPAWN_VARYING_DRAW_ARGS`]). The values may depend on the shape
/// \[unverified\].
pub const DCS_FIRST_DRAW_ARGS: [(usize, f32); 9] = [
    (0, 1.0),
    (3, 1.0),
    (5, 1.0),
    (27, 0.02),
    (32, 0.1),
    (445, 0.1),
    (465, 0.1),
    (481, 2.2),
    (482, 1.7),
];

/// Draw arguments DCS writes itself before every later `ed_fm_set_draw_args_v2` call
/// of a spawn, from its second call (in the spawn frame), with the value it writes:
/// in the marker spawn, these entries held DCS's value, not the probe's 0.25, at
/// every call [seen in DCS 2.9.34.31370: `fixtures/dcs/draw.log`, `probe-hot-draw`].
/// 0, 3 and 5 are 1 through frame 1 (see [`DCS_FIRST_DRAW_ARGS`]); 50 starts in
/// frame 1. These values are those of an undamaged aircraft: in a spawn that took
/// damage, DCS ramped 50 from 0 to 0.4 by 0.008 per 50 Hz tick, and 99 (not written
/// before) from -0.15 to -1 by -0.15, after the damage [seen in DCS 2.9.34.31370: the
/// raw log behind `fixtures/dcs/damage.log`, from frame 51,943]. `FakeDcs` writes
/// the undamaged values.
pub const DCS_DRAW_ARGS: [(usize, f32); 13] = [
    (0, 0.0),
    (1, 0.0),
    (2, 0.0),
    (3, 0.0),
    (4, 0.0),
    (5, 0.0),
    (6, 0.0),
    (50, 0.0),
    (76, 1.0),
    (77, 1.0),
    (134, 0.0),
    (135, 0.0),
    (136, 0.0),
];

/// Draw arguments DCS writes at every `ed_fm_set_draw_args_v2` call of a spawn, with
/// a value fixed through the spawn that differs at every spawn (324 from 0.0079 to
/// 0.9993, 325 from 0.036 to 0.84, over the 8 spawns of one session) [seen in DCS
/// 2.9.34.31370: `fixtures/dcs/draw.log`; the marker spawn held them at every call].
/// What sets them is \[unverified\]. `FakeDcs` writes the values of the neutral
/// spawn in `draw.log`, fixed, so tests stay repeatable.
pub const DCS_SPAWN_VARYING_DRAW_ARGS: [(usize, f32); 2] =
    [(324, 0.298_074_28), (325, 0.388_012_32)];

/// The draw argument DCS writes at the first `ed_fm_set_draw_args_v2` call after each
/// `ed_fm_set_fc3_cockpit_draw_args_v2` call, and its value there in the neutral
/// spawn [seen in DCS 2.9.34.31370: `fixtures/dcs/draw.log`]. Over the marker's 0.25
/// it wrote -1 the first time and -0.75 after; why is \[unverified\]. `FakeDcs`
/// writes it in frame 1, after its one cockpit call in the spawn frame.
pub const DCS_COCKPIT_DRAW_ARG: (usize, f32) = (41, -1.0);

/// Draw arguments DCS writes itself every 50 Hz tick of the frame counter: frames 2,
/// 5 and 8 of every 10 after `ed_fm_configure` [seen in DCS 2.9.34.31370:
/// `fixtures/dcs/draw.log`; 900 ticks each, in both spawns]. 459 and 524 are 0 in an
/// undamaged spawn; after damage, DCS ramped 459 by 0.005 per tick to 0.545 [seen in
/// DCS 2.9.34.31370: the raw log behind `fixtures/dcs/damage.log`]. 460
/// rises by 0.005 per tick from the value in the array, to 1 (0 to 1 in the neutral
/// spawn, the marker 0.25 to 0.255 at every tick in the marker spawn). 523 is a
/// triangle of 0.002 per tick from 0: up to 1, then down, whatever the array holds.
/// What they draw on the stock UH-60A shape is \[unverified\].
pub const DCS_TICK_DRAW_ARGS: [usize; 4] = [459, 460, 523, 524];

/// Step per tick of draw argument 460, then 523 (see [`DCS_TICK_DRAW_ARGS`]).
const TICK_STEPS: (f32, f64) = (0.005, 0.002);

/// Parameter ids DCS reads after the first `ed_fm_set_draw_args_v2` of a spawn, and
/// after the one in each frame, following [`FRAME_DRAW_HEAD`] [seen in DCS 2.9.33:
/// `cold.log` frames 0 and 2].
const DRAW_PARAMS: [u32; 30] = [
    10005, 10004, 10006, 10007, 10008, 103, 203, 101, 201, 114, 214, 112, 212, 2132, 109, 110, 124,
    8, 2127, 2123, 2128, 2124, 2129, 2130, 2125, 2126, 2136, 2137, 2134, 2135,
];
/// Read after the second `ed_fm_set_draw_args_v2` of a spawn [seen in DCS 2.9.33:
/// `cold.log` frame 0].
const SPAWN_DRAW2_PARAMS: [u32; 4] = [103, 203, 103, 203];
/// The stick-force ids DCS reads around each spawn command [seen in DCS 2.9.33:
/// `cold.log` frame 0].
const STICK_PARAMS: [u32; 12] = [
    2127, 2123, 2128, 2124, 2129, 2130, 2125, 2126, 2134, 2135, 2136, 2137,
];
/// Read after the spawn commands, before the spawn frame's `ed_fm_enable_debug_info`
/// [seen in DCS 2.9.33: `cold.log` frame 0].
const SPAWN_TAIL_PARAMS: [u32; 2] = [8, 108];
/// The commands DCS sends in the spawn frame, in order [seen in DCS 2.9.33:
/// `cold.log` frame 0, `hot.log` frame 6203, `air.log` frame 12564]. After
/// each of the first two, DCS reads [`STICK_PARAMS`].
///
/// DCS's input action table names the ids: 1609 `iCommandViewPauseOnOff`, 2035
/// `iCommandPlaneFeedbackTrimmer`, 2659 `iCommandPlaneFeedbackRudderPedals` [seen in
/// DCS 2.9.33.31054: the `Actions` table in DCS's GUI Lua state]. Why DCS sends them
/// at a spawn is \[unverified\].
const SPAWN_COMMANDS: [(i32, f32); 6] = [
    (1609, 1.0),
    (1609, 0.0),
    (2035, 0.0),
    (2659, 1.0),
    (2035, 0.0),
    (2659, 1.0),
];
/// Read before the first post's `ed_fm_suspension_feedback` [seen in DCS 2.9.33:
/// `cold.log` frame 2].
const ANTI_SKID: u32 = 2122;
/// Offsets in a suspension block read before each post's feedback: relative brake
/// moment, gear post state, wheel yaw, wheel self attitude [seen in DCS 2.9.33:
/// `cold.log` frame 2].
const POST_PARAMS: [u32; 4] = [0, 1, 4, 5];
/// Read after `ed_fm_get_shake_amplitude` [seen in DCS 2.9.33: `cold.log` frame 2].
const SHAKE_PARAMS: [u32; 3] = [100, 2131, 2102];
/// Read after the frame's `ed_fm_set_draw_args_v2`, before [`DRAW_PARAMS`]
/// [seen in DCS 2.9.33: `cold.log` frame 2].
const FRAME_DRAW_HEAD: [u32; 2] = [203, 103];
/// Read after [`DRAW_PARAMS`] in a frame [seen in DCS 2.9.33: `cold.log` frame 2,
/// `air.log` frame 12566].
const FRAME_DRAW_TAIL: [u32; 2] = [8, 108];
/// Read after [`FRAME_DRAW_TAIL`] in each frame in which the aircraft is in contact
/// with the ground ([`DcsSnapshot::on_ground`]), and in no other frame.
///
/// DCS starts reading it in a ground start in the first frame after the spawn
/// frame, and in the air start that fell 499 m in frame 1651 after it, the frame
/// before the first step the ground pushes on (that frame's
/// `ed_fm_set_current_state` acceleration is the first that differs from the
/// aircraft's own force plus gravity) [seen in DCS 2.9.33.31054: `cold.log`
/// frames 1-2, `hot.log` frames 6204-6205, `air-contact.log` frames 14215-14228,
/// none in `air.log`]. It stops when the aircraft leaves the ground: a probe that
/// lifted itself off was last pushed by the ground in the step of frame 348, read
/// it to frame 350, read only 8 and 108 in frames 351-2176 (at least 0.19 m above
/// its spawn height), and read it again from frame 2177, the frame before the
/// first step the ground pushed on at touchdown, in every frame to the end of the
/// cut (2267), also through the steps the ground did not push on as the probe
/// settled (2208-2211, 2213-2214, 2216-2217) [seen in DCS 2.9.33.31054:
/// `hot-lift.log`]. A probe that left the ground six times, slowly and fast, stopped it 2 to 16
/// frames after its last pushed step, at rises of 0.04 mm to 16 mm and up speeds
/// of 0.002 to 0.89 m/s, and once read it again in frames 1694-1703 with no pushed
/// step. Every start and stop is in a frame 1, 4 or 7 mod 10 after the spawn's
/// `ed_fm_configure` [seen in DCS 2.9.33.31054: `hot-steps.log`, `hot-lift.log`,
/// `air-contact.log`]. It comes in exactly the frames in which `Unit:inAir()` is
/// false [seen in DCS 2.9.34.31370: `contact-fixed.log`]. Which rule starts and
/// ends it is \[unverified\]. 105 and 11
/// also come earlier in some frames of every start kind, on the ground and in the
/// air, with the rotor-speed reads, which `FakeDcs` does not make.
const GROUND_TAIL: [u32; 3] = [105, 205, 11];
/// LERX vortex indices DCS asks for each frame, though each answer is false
/// [seen in DCS 2.9.33: `cold.log` frame 2].
const LERX: u32 = 3;

/// A scripted DCS.
pub struct FakeDcs<'h, T: Efm> {
    host: &'h Host<T>,
    draw_args: [f32; DRAW_ARGS],
    cockpit_draw_args: [f32; DRAW_ARGS],
    /// `ed_fm_set_draw_args_v2` calls since the last `ed_fm_configure`.
    draw_calls: u64,
    /// Frames since the last `ed_fm_configure`; the spawn frame is 0.
    frame_no: u64,
    /// 50 Hz ticks of [`DCS_TICK_DRAW_ARGS`] since the last `ed_fm_configure`.
    ticks: u64,
    /// `ed_fm_configure`'s `cfg_path`. DCS passes an empty string for the probe
    /// vehicle [seen in DCS 2.9.33: `cold.log` line 3], the default.
    pub cfg_path: &'static CStr,
    /// Called in [`FakeDcs::spawn`] right after `ed_fm_configure` returns, so a test
    /// can start counting allocations there. Does nothing by default.
    pub after_configure: fn(),
    /// Whether DCS reads parameters through `ed_fm_get_param`; true by default.
    pub read_params: bool,
    /// Axis commands [`FakeDcs::spawn`] sends in the spawn frame, in order, between
    /// the second and third spawn command (`1609 = 0` and `2035 = 0`). Empty by
    /// default, as DCS with no input device.
    ///
    /// With input devices connected, no resting value of an axis comes at a spawn.
    /// A pedal axis whose reading moved in almost every input poll arrived there in
    /// every spawn as 12 to 16 `ed_fm_set_command(2003, ...)` calls, about 17 ms
    /// after `1609 = 0`, in every start kind; roll and pitch axes that had not moved
    /// did not [seen in DCS 2.9.33.31054: `fixtures/dcs/device-spawn.log`, and six
    /// more spawns in the raw log behind it]. That DCS sends an axis when the
    /// device's reading changes is \[unverified\]. Set it to the test's own axis
    /// values.
    pub spawn_axes: Vec<(i32, f32)>,
    /// Loop guard: the most `true` answers DCS takes from one loop in a frame.
    pub loop_limit: usize,
}

impl<'h, T: Efm> FakeDcs<'h, T> {
    /// A fake DCS around `host`.
    pub fn new(host: &'h Host<T>) -> Self {
        Self {
            host,
            draw_args: [0.0; DRAW_ARGS],
            cockpit_draw_args: [0.0; DRAW_ARGS],
            draw_calls: 0,
            frame_no: 0,
            ticks: 0,
            cfg_path: c"",
            after_configure: || {},
            read_params: true,
            spawn_axes: Vec::new(),
            loop_limit: 1000,
        }
    }

    /// The host this drives.
    pub fn host(&self) -> &'h Host<T> {
        self.host
    }

    fn params(&self, ids: &[u32]) {
        if self.read_params {
            for &id in ids {
                self.host.ed_fm_get_param(id);
            }
        }
    }

    /// Spawns the aircraft and runs the spawn frame, in the order seen in DCS 2.9.33:
    /// install path, configure, flags, fuel, change mass, flags, the `livery`
    /// property, state, clouds and wind field, start (then `make_balance` for an air
    /// start), draw args and parameters, the cockpit draw args, the spawn commands
    /// with [`FakeDcs::spawn_axes`] among them, state again and the first
    /// `ed_fm_simulate` with [`SPAWN_DT`]. That frame reads no loads.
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
            h.ed_fm_configure(self.cfg_path.as_ptr());
        }
        // DCS passes a fresh array at each spawn [seen in DCS 2.9.34.31370: the first
        // `D` line of each spawn lists only the first call's entries].
        self.draw_args = [0.0; DRAW_ARGS];
        self.cockpit_draw_args = [0.0; DRAW_ARGS];
        (self.draw_calls, self.frame_no, self.ticks) = (0, 0, 0);
        (self.after_configure)();
        h.ed_fm_unlimited_fuel(0);
        h.ed_fm_set_immortal(0);
        h.ed_fm_set_internal_fuel(fuel);
        self.change_mass_loop(&mut FrameOut::default());
        h.ed_fm_set_easy_flight(0);
        h.ed_fm_set_immortal(0);
        h.ed_fm_unlimited_fuel(0);
        // SAFETY: as above.
        unsafe { h.ed_fm_set_property_numeric(c"livery".as_ptr(), 0.0) };
        self.state(snap, PRE_START_CLOUDS);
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
        self.params(&DRAW_PARAMS);
        self.draw();
        self.params(&SPAWN_DRAW2_PARAMS);
        // The cockpit's call comes from a second thread [seen in DCS 2.9.33: `cold.log`
        // lines 75 on]. `FakeDcs` models an aircraft whose cockpit folder loads,
        // which got an array of 1024 in 2.9.34 (see `cockpit_draw_arg`).
        let len = self.cockpit_draw_args.len();
        // SAFETY: the array is live and `len` long.
        unsafe { h.ed_fm_set_fc3_cockpit_draw_args_v2(self.cockpit_draw_args.as_mut_ptr(), len) };
        for (i, &(id, value)) in SPAWN_COMMANDS.iter().enumerate() {
            h.ed_fm_set_command(id, value);
            if i < 2 {
                self.params(&STICK_PARAMS);
            }
            if i == 1 {
                for &(id, value) in &self.spawn_axes {
                    h.ed_fm_set_command(id, value);
                }
            }
        }
        self.params(&SPAWN_TAIL_PARAMS);
        self.end_frame(snap, SPAWN_DT);
        balance
    }

    fn state(&self, s: &DcsSnapshot, clouds: (f32, f32)) {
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
        let clouds = AtmoCloudsAndPrecipitation {
            density: clouds.0,
            precipitation: clouds.1,
        };
        // DCS asks for no wind points, in body space, with 48-byte points
        // [seen in DCS 2.9.33: `cold.log` line 31].
        let mut wind = WindVectorField {
            field: null_mut(),
            field_points_count: 0,
            field_point_size_in_bytes: 48,
            space: WndvfSpace::IN_BODY_SPACE,
        };
        // SAFETY: both point to live locals.
        unsafe {
            h.ed_fm_set_clouds_density(&clouds);
            h.ed_fm_wind_vector_field_update_request(&mut wind);
        }
        h.ed_fm_wind_vector_field_done();
    }

    /// `ed_fm_enable_debug_info`, the state, and `ed_fm_simulate(dt)`.
    fn end_frame(&mut self, snap: &DcsSnapshot, dt: f64) {
        self.host.ed_fm_enable_debug_info();
        self.state(snap, snap.clouds);
        self.host.ed_fm_simulate(dt);
        self.frame_no += 1;
    }

    /// Writes the draw arguments DCS writes itself before a call, in the timing
    /// traced (see [`DCS_DRAW_ARGS`]).
    fn dcs_draw_args(&mut self) {
        let a = &mut self.draw_args;
        let (call, frame) = (self.draw_calls, self.frame_no);
        for (i, v) in DCS_SPAWN_VARYING_DRAW_ARGS {
            a[i] = v;
        }
        if call == 0 {
            for (i, v) in DCS_FIRST_DRAW_ARGS {
                a[i] = v;
            }
            return;
        }
        for (i, v) in DCS_DRAW_ARGS {
            if i != 50 || frame > 0 {
                a[i] = v;
            }
        }
        if frame < 2 {
            for i in [0, 3, 5] {
                a[i] = 1.0;
            }
        }
        if frame == 1 {
            a[DCS_COCKPIT_DRAW_ARG.0] = DCS_COCKPIT_DRAW_ARG.1;
        }
        if matches!(frame % 10, 2 | 5 | 8) {
            self.ticks += 1;
            let [z0, rise, tri, z1] = DCS_TICK_DRAW_ARGS;
            a[z0] = 0.0;
            a[z1] = 0.0;
            a[rise] = (a[rise] + TICK_STEPS.0).min(1.0);
            let t = (self.ticks as f64 * TICK_STEPS.1) % 2.0;
            a[tri] = (if t <= 1.0 { t } else { 2.0 - t }) as f32;
        }
    }

    fn draw(&mut self) {
        self.dcs_draw_args();
        self.draw_calls += 1;
        let len = self.draw_args.len();
        // SAFETY: the array is live and `len` long.
        unsafe {
            self.host
                .ed_fm_set_draw_args_v2(self.draw_args.as_mut_ptr(), len)
        };
    }

    /// DCS calls `ed_fm_change_mass` once per frame while it returns false [seen in
    /// DCS 2.9.33.31054 and 2.9.34.31370: every fixture]; that it calls again in
    /// the same frame while it returns true is \[unverified\].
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

    /// The loads, then each component loop, in DCS's order [seen in DCS 2.9.33:
    /// `cold.log` frame 2].
    fn loads(&self) -> ([f64; 6], [f64; 3]) {
        let h = self.host;
        let mut f = [0.0f64; 6];
        let mut m = [0.0f64; 3];
        let mut g = [0.0f64; 6];
        let mut c = [0.0f64; 6];
        {
            let fp: [*mut f64; 6] = core::array::from_fn(|i| &raw mut f[i]);
            let mp: [*mut f64; 3] = core::array::from_fn(|i| &raw mut m[i]);
            let gp: [*mut f64; 6] = core::array::from_fn(|i| &raw mut g[i]);
            let cp: [*mut f64; 6] = core::array::from_fn(|i| &raw mut c[i]);
            // SAFETY: every pointer points into a local array, live for the call.
            unsafe {
                h.ed_fm_add_local_force(fp[0], fp[1], fp[2], fp[3], fp[4], fp[5]);
                h.ed_fm_add_local_moment(mp[0], mp[1], mp[2]);
                h.ed_fm_add_global_force(gp[0], gp[1], gp[2], gp[3], gp[4], gp[5]);
                h.ed_fm_add_global_moment(gp[0], gp[1], gp[2]);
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
                for _ in 0..self.loop_limit {
                    if !h.ed_fm_add_global_force_component(cp[0], cp[1], cp[2], cp[3], cp[4], cp[5])
                    {
                        break;
                    }
                }
                for _ in 0..self.loop_limit {
                    if !h.ed_fm_add_global_moment_component(cp[0], cp[1], cp[2]) {
                        break;
                    }
                }
            }
        }
        (f, m)
    }

    /// One frame after the spawn frame, in the per-frame order seen in DCS 2.9.33,
    /// ending with `ed_fm_simulate(dt)`. The loads it returns are the previous
    /// step's, read before this step [seen in DCS 2.9.33: `cold.log` frame 2].
    pub fn frame(&mut self, snap: &DcsSnapshot, dt: f64) -> FrameOut {
        let h = self.host;
        let mut out = FrameOut::default();
        self.change_mass_loop(&mut out);
        self.params(&[ANTI_SKID]);
        for (i, post) in snap.posts[..snap.post_count].iter().enumerate() {
            if self.read_params {
                let base = 2001 + 10 * i as u32;
                for off in POST_PARAMS {
                    h.ed_fm_get_param(base + off);
                }
            }
            // SAFETY: `post` is live for the call.
            unsafe { h.ed_fm_suspension_feedback(i as i32, post) };
        }
        let (f, m) = self.loads();
        out.force = f;
        out.moment = m;
        out.shake = h.ed_fm_get_shake_amplitude();
        self.params(&SHAKE_PARAMS);
        for _ in 0..self.loop_limit {
            let mut ev = EdFmSimulationEvent::ZERO;
            // SAFETY: `ev` is live for the call.
            if !unsafe { h.ed_fm_pop_simulation_event(&mut ev) } {
                break;
            }
            out.events += 1;
        }
        for idx in 0..LERX {
            // ED's header defaults for `LERX_vortex` [ED header].
            let mut v = LerxVortex {
                opacity: 1.0,
                explosion_start: 1.0,
                spline: null_mut(),
                spline_points_count: 0,
                spline_point_size_in_bytes: 32,
                version: 0,
            };
            h.ed_fm_LERX_vortex_update(idx, &mut v);
        }
        h.ed_fm_get_internal_fuel();
        h.ed_fm_get_external_fuel();
        self.draw();
        self.params(&FRAME_DRAW_HEAD);
        self.params(&DRAW_PARAMS);
        self.params(&FRAME_DRAW_TAIL);
        if snap.on_ground {
            self.params(&GROUND_TAIL);
        }
        self.end_frame(snap, dt);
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

    /// Cockpit draw argument `i` as the aircraft last wrote it through
    /// `ed_fm_set_fc3_cockpit_draw_args_v2`. `FakeDcs` models an aircraft with a
    /// cockpit shape: it passes that call an array of [`DRAW_ARGS`], fresh at each
    /// spawn, and writes nothing into it. DCS 2.9.34 passed such an array, and wrote
    /// nothing into it, for the probe with the stock `Cockpit_Su-25T` shape [seen in
    /// DCS 2.9.34.31370: `fixtures/dcs/cockpit.log`; `fixtures/dcs/draw.log`, whose
    /// marker spawn kept the probe's marker in it]; DCS 2.9.33 passed a null array of
    /// size 0 for the probe with `shape_name = ""` [seen in DCS 2.9.33.31054:
    /// `cold.log`]; which cockpit shape DCS loaded then is \[unverified\]. A
    /// cockpit folder whose `mainpanel_init.lua` sets no `shape_name` got the same
    /// array of 1024, but DCS's log still named `Cockpit_Su-25T` at that spawn [seen
    /// in DCS 2.9.34.31370: `fixtures/dcs/cockpit-noshape.log`]. Whether the 2.9.34
    /// build or a loaded cockpit shape makes the difference from 2.9.33 is
    /// \[unverified\].
    pub fn cockpit_draw_arg(&self, i: usize) -> Option<f32> {
        self.cockpit_draw_args.get(i).copied()
    }

    /// Draw argument `i` as the aircraft last wrote it through
    /// `ed_fm_set_draw_args_v2`. Before each call `FakeDcs` writes the entries DCS
    /// writes itself ([`DCS_FIRST_DRAW_ARGS`], [`DCS_DRAW_ARGS`],
    /// [`DCS_SPAWN_VARYING_DRAW_ARGS`], [`DCS_COCKPIT_DRAW_ARG`],
    /// [`DCS_TICK_DRAW_ARGS`]), as DCS does, from all zeros at each spawn.
    pub fn draw_arg(&self, i: usize) -> Option<f32> {
        self.draw_args.get(i).copied()
    }
}
