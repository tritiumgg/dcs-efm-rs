//! Typed DCS values, in aerospace axes and SI units.
//!
//! Body axes: x forward, y right, z down. World axes: north, east, down (NED).
//! Each type names the export it comes from and, where it builds on observed DCS
//! behavior, the tag of that behavior.

use core::ffi::CStr;
use core::ops::{Add, Mul, Neg, Sub};

use crate::abi::{EdDrawArgument, EdFmSimulationEvent};
use crate::axes::G;

/// A 3-vector.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    /// x component.
    pub x: f64,
    /// y component.
    pub y: f64,
    /// z component.
    pub z: f64,
}

impl Vec3 {
    /// (0, 0, 0).
    pub const ZERO: Self = Self::new(0.0, 0.0, 0.0);

    /// A vector from its components.
    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }

    /// Cross product.
    pub fn cross(self, o: Self) -> Self {
        Self::new(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }

    /// Dot product.
    pub fn dot(self, o: Self) -> f64 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
}

impl Add for Vec3 {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}

impl Sub for Vec3 {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}

impl Mul<f64> for Vec3 {
    type Output = Self;
    fn mul(self, k: f64) -> Self {
        Self::new(self.x * k, self.y * k, self.z * k)
    }
}

impl Neg for Vec3 {
    type Output = Self;
    fn neg(self) -> Self {
        Self::new(-self.x, -self.y, -self.z)
    }
}

/// A unit quaternion `w + xi + yj + zk` that rotates vectors as `q v q*`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quat {
    /// Scalar part.
    pub w: f64,
    /// i component.
    pub x: f64,
    /// j component.
    pub y: f64,
    /// k component.
    pub z: f64,
}

impl Default for Quat {
    fn default() -> Self {
        Self::IDENTITY
    }
}

/// Euler angles in radians, aerospace z-y-x order: yaw (heading), then pitch, then roll.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Euler {
    /// Rotation about body x, right wing down positive.
    pub roll: f64,
    /// Rotation about body y, nose up positive.
    pub pitch: f64,
    /// Rotation about the down axis, from north toward east positive.
    pub yaw: f64,
}

impl Quat {
    /// No rotation.
    pub const IDENTITY: Self = Self::new(1.0, 0.0, 0.0, 0.0);

    /// A quaternion from its components.
    pub const fn new(w: f64, x: f64, y: f64, z: f64) -> Self {
        Self { w, x, y, z }
    }

    /// The conjugate, which is the inverse rotation for a unit quaternion.
    pub const fn conj(self) -> Self {
        Self::new(self.w, -self.x, -self.y, -self.z)
    }

    /// Rotates `v` as `q v q*`.
    pub fn rotate(self, v: Vec3) -> Vec3 {
        let u = Vec3::new(self.x, self.y, self.z);
        let t = u.cross(v) * 2.0;
        v + t * self.w + u.cross(t)
    }

    /// Euler angles of the rotation from body axes to NED.
    pub fn euler(self) -> Euler {
        let Self { w, x, y, z } = self;
        let roll = (2.0 * (w * x + y * z)).atan2(1.0 - 2.0 * (x * x + y * y));
        let pitch = (2.0 * (w * y - z * x)).clamp(-1.0, 1.0).asin();
        let yaw = (2.0 * (w * z + x * y)).atan2(1.0 - 2.0 * (y * y + z * z));
        Euler { roll, pitch, yaw }
    }

    /// The rotation from body axes to NED for these Euler angles.
    pub fn from_euler(e: Euler) -> Self {
        let (sr, cr) = (e.roll * 0.5).sin_cos();
        let (sp, cp) = (e.pitch * 0.5).sin_cos();
        let (sy, cy) = (e.yaw * 0.5).sin_cos();
        Self::new(
            cr * cp * cy + sr * sp * sy,
            sr * cp * cy - cr * sp * sy,
            cr * sp * cy + sr * cp * sy,
            cr * cp * sy - sr * sp * cy,
        )
    }
}

/// The paths DCS gives at `ed_fm_configure`.
#[derive(Clone, Copy, Debug)]
pub struct DcsConfig<'a> {
    pub(crate) cfg_path: Option<&'a CStr>,
    pub(crate) install_path: Option<&'a CStr>,
}

impl<'a> DcsConfig<'a> {
    /// A configuration from raw C strings, for tests and restarts.
    pub const fn new(cfg_path: Option<&'a CStr>, install_path: Option<&'a CStr>) -> Self {
        Self {
            cfg_path,
            install_path,
        }
    }

    /// `ed_fm_configure`'s `cfg_path`, if it is UTF-8.
    pub fn cfg_path(&self) -> Option<&'a str> {
        self.cfg_path.and_then(|c| c.to_str().ok())
    }

    /// The path from `ed_fm_set_plugin_data_install_path`, if DCS gave one before
    /// `configure` [seen in DCS] and it is UTF-8.
    pub fn install_path(&self) -> Option<&'a str> {
        self.install_path.and_then(|c| c.to_str().ok())
    }

    /// `cfg_path` as DCS's bytes.
    pub fn cfg_path_c(&self) -> Option<&'a CStr> {
        self.cfg_path
    }

    /// The install path as DCS's bytes.
    pub fn install_path_c(&self) -> Option<&'a CStr> {
        self.install_path
    }
}

/// How DCS starts the aircraft.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartKind {
    /// `ed_fm_cold_start`.
    Cold,
    /// `ed_fm_hot_start`.
    Hot,
    /// `ed_fm_hot_start_in_air`; DCS then calls `ed_fm_make_balance` once [seen in DCS].
    HotInAir,
}

/// `ed_fm_set_current_state`, in NED.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldState {
    /// Position of the 3D-model origin, not the CG \[unverified\], m.
    pub position_ned: Vec3,
    /// Velocity, m/s.
    pub velocity_ned: Vec3,
    /// Kinematic acceleration of the CG \[unverified\]: the velocity change from
    /// the previous frame's state to this frame's, over `dt`, with no lag
    /// [seen in DCS 2.9.33: `fixtures/dcs/air.log`, `hot-lift.log`], m/s2.
    pub accel_ned: Vec3,
    /// Angular rate, world axes, rad/s.
    pub angular_rate_ned: Vec3,
    /// Angular acceleration, world axes, rad/s2.
    pub angular_accel_ned: Vec3,
    /// Rotation from body axes to NED.
    pub attitude: Quat,
}

impl WorldState {
    /// Every value zero and the attitude level, facing north.
    pub const ZERO: Self = Self {
        position_ned: Vec3::ZERO,
        velocity_ned: Vec3::ZERO,
        accel_ned: Vec3::ZERO,
        angular_rate_ned: Vec3::ZERO,
        angular_accel_ned: Vec3::ZERO,
        attitude: Quat::IDENTITY,
    };

    /// Specific force in body axes, `R^T (a_ned - (0, 0, g))` with g = 9.81 m/s2.
    /// A body at rest gives (0, 0, -g).
    pub fn specific_force_body(&self) -> Vec3 {
        self.attitude
            .conj()
            .rotate(self.accel_ned - Vec3::new(0.0, 0.0, G))
    }

    /// Euler angles of [`Self::attitude`].
    pub fn euler(&self) -> Euler {
        self.attitude.euler()
    }
}

/// `ed_fm_set_current_state_body_axis`, in body axes.
///
/// DCS's yaw, pitch and roll are not given here: use [`WorldState::euler`]. They
/// equal its angles with DCS yaw = -heading [seen in DCS 2.9.33:
/// `fixtures/dcs/cold.log`, `hot.log`]. The raw values stay in the trace.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BodyState {
    /// Velocity, m/s.
    pub velocity: Vec3,
    /// Acceleration, m/s2.
    pub accel: Vec3,
    /// Wind velocity, m/s.
    pub wind: Vec3,
    /// Angular rate (p, q, r), rad/s.
    pub rate: Vec3,
    /// Angular acceleration, rad/s2.
    pub angular_accel: Vec3,
    /// Angle of attack as DCS gives it, rad: `atan2(w, u)` of the body air
    /// velocity (`velocity - wind`), positive with the airflow from below [seen in
    /// DCS 2.9.33: `fixtures/dcs/cold.log`, `air.log`, `air-wind.log`]. In the
    /// spawn frame DCS ignores the wind, and in the first frame after it uses
    /// approximately the previous call's wind (within 1e-6 rad) [seen in DCS
    /// 2.9.33: `air-wind.log`]. Below about
    /// 1 m/s it does not follow the velocity [seen in DCS 2.9.33: `cold.log`].
    pub aoa: f64,
    /// Angle of sideslip as DCS gives it, rad: `asin(v / |V|)` of the body air
    /// velocity (`velocity - wind`), positive with the airflow from the right [seen
    /// in DCS 2.9.33: `fixtures/dcs/cold.log`, `air-wind.log`], with the same
    /// spawn-frame exceptions as [`aoa`](Self::aoa). Below about 1 m/s it does not
    /// follow the velocity [seen in DCS 2.9.33: `cold.log`].
    pub aos: f64,
}

/// `ed_fm_set_current_mass_state`: mass, CG and diagonal inertias only [seen in DCS].
///
/// DCS's rotation still uses a product of inertia: the fourth
/// `moment_of_inertia` value of the type's Lua, which this call never carries. A
/// Lua value of 1000 gave the tensor entry -1000 between DCS's forward and up
/// axes, and a Lua value of -500 gave +500 [seen in DCS 2.9.34.31370: one flight
/// each, `fixtures/dcs/air-inertia.log` and `air-inertia-neg.log`;
/// `tests/trace_inertia.rs`]. That a Lua value `L` gives the entry `-L` for other
/// sizes or another DCS build is \[unverified\]. For these two values, it follows
/// from the axes that in these body axes (x forward, y right, z down) the tensor
/// entry between x and z is `+L` and the product of inertia `Ixz = sum(m x z)` is
/// `-L`, so a model writes `L = -Ixz`. A model with a positive `Ixz` needs a
/// negative `L`; one, -500, has flown.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MassState {
    /// Mass, kg.
    pub mass: f64,
    /// CG from the 3D-model origin, body axes, m.
    pub cg_body: Vec3,
    /// Diagonal inertias (Ixx, Iyy, Izz), kg m2.
    pub inertia: Vec3,
}

/// `ed_fm_set_atmosphere`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Atmosphere {
    /// Altitude above sea level, m.
    pub altitude: f64,
    /// Temperature, K.
    pub temperature: f64,
    /// Speed of sound, m/s.
    pub speed_of_sound: f64,
    /// Density, kg/m3.
    pub density: f64,
    /// Pressure, Pa.
    pub pressure: f64,
    /// Wind including turbulence, NED, m/s.
    pub wind_ned: Vec3,
}

/// `ed_fm_set_surface`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Surface {
    /// Terrain height under the aircraft, m.
    pub height: f64,
    /// Height including objects, m.
    pub height_with_objects: f64,
    /// DCS's surface type.
    pub surface_type: u32,
    /// Surface normal, NED.
    pub normal_ned: Vec3,
}

/// `ed_fm_set_clouds_density`. `None` where DCS sends a negative value, which the
/// header calls invalid.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Clouds {
    /// Cloud density.
    pub density: Option<f32>,
    /// Precipitation.
    pub precipitation: Option<f32>,
}

/// `ed_fm_set_command`, with DCS's id and value unchanged: an axis value reaches
/// the aircraft as the mission or input sent it [seen in DCS 2.9.33:
/// `fixtures/dcs/axis-commands.log`].
///
/// The axis meanings below come from scripted holds on DCS's stock aircraft (a
/// stock-aircraft scripted check, DCS 2.9.33), read from their cockpit controls and
/// their response. Keys arrive under their own ids with value 0; DCS does not map
/// them onto axis ids [seen in DCS 2.9.33: `key-commands.log`].
///
/// With input devices bound, a scripted value still arrives unchanged, and the
/// pilot's invert and curve do not touch it [seen in DCS 2.9.33:
/// `fixtures/dcs/device-axes.log`]. A device value has them applied before it
/// arrives: across the screen where the pilot set an invert and a curve on pitch,
/// the device pitch value changed sign (0.094 to -0.0045) while roll stayed, and
/// afterward a full forward stick arrived as +1 [seen in DCS 2.9.33:
/// `device-axes.log`, `device-forward.log`]. The owner's stick base is mounted
/// reversed, and its vendor software normally inverts its X and Y axes to correct
/// for it (owner's statement). With no invert and no curve set in DCS and the
/// vendor Y invert on (owner's statement), full forward arrived as -1.0 [seen in
/// DCS 2.9.34: `device-push.log`]. So DCS's invert flips the sign it sends, with
/// two caveats: the two pushes ran in different DCS builds, and the curve was set
/// only in the first. In a later session, with no invert set in DCS, a push
/// forward came negative and a push right positive [seen in DCS 2.9.34, a raw
/// session log]; that the vendor inverts were on there rests on these signs and
/// on the owner's word that they are normally on. With both vendor inverts off
/// (owner's statement), the reversed base sent full forward as +1.0 and full
/// right as -1.0 [seen in DCS 2.9.34: `device-noinvert.log`]. A normally mounted
/// base of this kind with no invert anywhere sends the signs of the inverts-on
/// case, forward negative and right positive, as the stock aircraft read them
/// \[unverified: inferred from the reversed mount, not flown; one device\]. A
/// pilot's invert can reverse a device axis's sign, so the signs below are
/// certain only for scripted values. The next device value on an axis replaces a
/// held scripted value, and a device that sends none leaves it [seen in DCS
/// 2.9.33: `device-axes.log`]. With the stick untouched, a pitch hold stood for
/// 60 s with DCS's force-feedback option on and 65 s with it off, through small
/// roll values, until the stick was moved [seen in DCS 2.9.34:
/// `device-hold.log`, `device-hold-ffb-off.log`]. That DCS sends a device value
/// when the reading changes is \[unverified\]: DCS also sent values equal to
/// the one before.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Command {
    /// Command id.
    pub id: i32,
    /// Value; -1..1 for axes [seen in DCS].
    pub value: f32,
}

impl Command {
    /// Cyclic pitch axis (`iCommandPlanePitch`): positive is cyclic aft, nose up
    /// [seen in DCS 2.9.33, stock-aircraft scripted check].
    pub const PITCH: i32 = 2001;
    /// Cyclic roll axis (`iCommandPlaneRoll`): positive is cyclic right
    /// [seen in DCS 2.9.33, stock-aircraft scripted check].
    pub const ROLL: i32 = 2002;
    /// Pedal axis (`iCommandPlaneRudder`): positive is right pedal
    /// [seen in DCS 2.9.33, stock-aircraft scripted check].
    pub const RUDDER: i32 = 2003;
    /// Throttle axis (`iCommandPlaneThrustCommon`): positive is toward idle; -1 is
    /// full throttle, +1 idle [seen in DCS 2.9.33, stock-aircraft scripted check].
    pub const THROTTLE: i32 = 2004;
    /// Collective axis (`iCommandPlaneCollective`): positive is collective down;
    /// -1 is full up, +1 full down [seen in DCS 2.9.33, stock-aircraft scripted
    /// check].
    pub const COLLECTIVE: i32 = 2087;
}

/// Loads returned from [`Efm::simulate`](crate::Efm::simulate), body axes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Loads {
    /// Force, N, applied at the CG.
    pub force: Vec3,
    /// Moment about the CG, N m.
    pub moment: Vec3,
}

impl Loads {
    /// No force and no moment.
    pub const ZERO: Self = Self {
        force: Vec3::ZERO,
        moment: Vec3::ZERO,
    };
}

/// One answer to `ed_fm_change_mass`, body axes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MassChange {
    /// Mass added (negative to remove), kg.
    pub delta_mass: f64,
    /// Position of the mass from the 3D-model origin, m.
    pub pos_body: Vec3,
    /// The piece's own diagonal inertias, kg m2. That DCS adds the parallel-axis
    /// terms itself is \[unverified\].
    pub inertia: Vec3,
}

/// `ed_fm_make_balance`, in and out, NED.
///
/// DCS's yaw is a right-hand turn about its up axis, so `yaw` here (a heading) is
/// DCS's negated; pitch and roll pass unchanged. The input angles equal the Euler
/// angles of the next `ed_fm_set_current_state` quaternion [seen in DCS 2.9.33:
/// `fixtures/dcs/air.log`], but only yaw is nonzero there. Pitch is
/// \[unverified\]. The body-axis call's pitch and roll signs match the quaternion's
/// for pitch -0.13..0 rad and roll 0..0.49 rad [seen in DCS 2.9.33: `cold.log`].
/// Every traced balance call (air spawns only) passes roll 0, and the mission
/// editor cannot set roll for an air spawn (owner), so no trace shows the balance
/// roll sign. The balance roll is assumed to follow the per-frame convention, right
/// wing down positive \[unverified\].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BalanceState {
    /// Acceleration, m/s2.
    pub accel_ned: Vec3,
    /// Velocity, m/s.
    pub velocity_ned: Vec3,
    /// Angular acceleration, rad/s2.
    pub angular_accel_ned: Vec3,
    /// Angular rate, rad/s.
    pub angular_rate_ned: Vec3,
    /// Heading, rad.
    pub yaw: f64,
    /// Pitch, nose up positive, rad.
    pub pitch: f64,
    /// Roll, right wing down positive, rad.
    pub roll: f64,
}

/// `ed_fm_suspension_feedback`, body axes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PostFeedback {
    /// Force acting on the post, N.
    pub force: Vec3,
    /// Point of action, m. Whether it is in the 3D-model frame or the CG frame
    /// is \[unverified\].
    pub point: Vec3,
    /// Integrity factor.
    pub integrity: f64,
    /// Compression.
    pub compression: f64,
    /// Wheel speed.
    pub wheel_speed: f64,
}

/// Flag and property calls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SimEvent<'a> {
    /// `ed_fm_set_immortal`.
    Immortal(bool),
    /// `ed_fm_unlimited_fuel`.
    UnlimitedFuel(bool),
    /// `ed_fm_set_easy_flight`.
    EasyFlight(bool),
    /// `ed_fm_on_planned_failure`.
    PlannedFailure(&'a CStr),
    /// `ed_fm_set_property_numeric`: name, value.
    PropertyNumeric(&'a CStr, f32),
    /// `ed_fm_set_property_string`: name, value.
    PropertyString(&'a CStr, &'a CStr),
}

/// An event the aircraft gives DCS through `ed_fm_pop_simulation_event`.
#[derive(Clone, Copy, Debug)]
pub enum SimEventOut<'a> {
    /// `ED_FM_EVENT_FAILURE` with a failure id. Truncated to 511 bytes.
    Failure(&'a CStr),
    /// `ED_FM_EVENT_STRUCTURE_DAMAGE`.
    StructureDamage {
        /// Element number, as in `ed_fm_on_damage`.
        element: f32,
        /// Integrity factor.
        integrity: f32,
    },
    /// `ED_FM_EVENT_FIRE`, body axes.
    Fire {
        /// Fire control handle.
        handle: f32,
        /// Origin, m.
        origin_body: Vec3,
        /// Emitter direction.
        direction_body: Vec3,
        /// Particle speed.
        speed: f32,
        /// Scale; zero or less stops the fire.
        scale: f32,
    },
    /// Any event, as DCS's struct (no axis conversion).
    Raw(&'a EdFmSimulationEvent),
}

/// An event DCS gives the aircraft through `ed_fm_push_simulation_event`.
#[derive(Clone, Copy, Debug)]
pub enum SimEventIn<'a> {
    /// `ED_FM_EVENT_FAILURE` with a NUL-terminated failure id.
    Failure(&'a CStr),
    /// `ED_FM_EVENT_STRUCTURE_DAMAGE`.
    StructureDamage {
        /// Element number.
        element: f32,
        /// Integrity factor.
        integrity: f32,
    },
    /// `ED_FM_EVENT_FIRE`, body axes.
    Fire {
        /// Fire control handle.
        handle: f32,
        /// Origin, m.
        origin_body: Vec3,
        /// Emitter direction.
        direction_body: Vec3,
        /// Particle speed.
        speed: f32,
        /// Scale.
        scale: f32,
    },
    /// Any other event, as DCS's struct.
    Raw(&'a EdFmSimulationEvent),
}

impl core::fmt::Debug for EdFmSimulationEvent {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let end = self
            .event_message
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(self.event_message.len());
        f.debug_struct("EdFmSimulationEvent")
            .field("event_type", &self.event_type)
            .field(
                "event_message",
                &core::str::from_utf8(&self.event_message[..end]),
            )
            .field("event_params", &self.event_params)
            .finish()
    }
}

/// A parameter id for `ed_fm_get_param` (`ed_fm_param_enum`).
///
/// Values for force feedback are in DCS's own units; ED's header gives no units,
/// signs or ranges. On one force-feedback base, in one DCS build, with the base
/// mounted reversed and its vendor inverts on: a positive stick-force center
/// moved the stick aft (pitch) and right (roll) as DCS reports the axes, and a
/// larger center moved it further, up to the ±0.5 flown at stiffness 0.25; the
/// pitch shake frequency is in Hz, played 2 to 5 % slow (32 Hz as 30.3 Hz) [seen
/// in DCS 2.9.34: `fixtures/dcs/ffb-*.log`;
/// `crates/dcs-efm/tests/trace_ffb.rs`]. That the center spans -1 to 1 over the
/// stick's travel, the units of the stiffness and the shake amplitude, and the
/// signs on another base are \[unverified\]. The force in newtons at any value
/// is unknown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FmParam(pub u32);

/// The parameters each engine block repeats, as offsets in the block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
#[allow(missing_docs)]
pub enum EngineParam {
    Rpm = 0,
    RelatedRpm,
    CoreRpm,
    CoreRelatedRpm,
    Thrust,
    RelatedThrust,
    CoreThrust,
    CoreRelatedThrust,
    /// For helicopters, the main rotor RPM.
    PropellerRpm,
    PropellerPitch,
    PropellerTilt,
    PropellerIntegrityFactor,
    Temperature,
    OilPressure,
    FuelFlow,
    Combustion,
    PistonManifoldPressure,
    StarterRelatedRpm,
    StarterRelatedTorque,
    StarterSpinDownRelatedRpm,
    StarterSpinDownRelatedTorque,
    StarterClutchEngagedRelatedRpm,
    StarterClutchEngagedRelatedTorque,
    Torque,
    RelativeTorque,
    MixtureAlpha,
    OperabilityFactor,
    FanPhase,
    Gain,
    Detonation,
    MainBearingDamage,
    FlowSpeed,
}

/// The parameters each suspension block repeats, as offsets in the block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
#[allow(missing_docs)]
pub enum SuspensionParam {
    RelativeBrakeMoment = 0,
    /// 0 fully retracted to 1 fully released.
    GearPostState,
    UpLock,
    DownLock,
    WheelYaw,
    WheelSelfAttitude,
}

#[allow(missing_docs)]
impl FmParam {
    /// Ids per engine block.
    pub const ENGINE_BLOCK: u32 = 100;
    /// Engine blocks; block 0 is the APU.
    pub const ENGINE_COUNT: u32 = 20;
    /// Ids per suspension block.
    pub const SUSPENSION_BLOCK: u32 = 10;
    /// Suspension blocks the header names (0 to 10).
    pub const SUSPENSION_COUNT: u32 = 11;

    pub const END_ENGINE_BLOCK: Self = Self(2000);
    pub const OXYGEN_SUPPLY: Self = Self(2102);
    /// Rotor flow speed for helicopters.
    pub const FLOW_VELOCITY: Self = Self(2103);
    pub const CAN_ACCEPT_FUEL_FROM_TANKER: Self = Self(2104);
    pub const FUEL_TANK_GROUP_0_LEFT: Self = Self(2105);
    pub const FUEL_TANK_GROUP_0_RIGHT: Self = Self(2106);
    pub const FUEL_TANK_GROUP_1_LEFT: Self = Self(2107);
    pub const FUEL_TANK_GROUP_1_RIGHT: Self = Self(2108);
    pub const FUEL_TANK_GROUP_2_LEFT: Self = Self(2109);
    pub const FUEL_TANK_GROUP_2_RIGHT: Self = Self(2110);
    pub const FUEL_TANK_GROUP_3_LEFT: Self = Self(2111);
    pub const FUEL_TANK_GROUP_3_RIGHT: Self = Self(2112);
    pub const FUEL_TANK_GROUP_4_LEFT: Self = Self(2113);
    pub const FUEL_TANK_GROUP_4_RIGHT: Self = Self(2114);
    pub const FUEL_TANK_GROUP_5_LEFT: Self = Self(2115);
    pub const FUEL_TANK_GROUP_5_RIGHT: Self = Self(2116);
    pub const FUEL_TANK_GROUP_6_LEFT: Self = Self(2117);
    pub const FUEL_TANK_GROUP_6_RIGHT: Self = Self(2118);
    pub const FUEL_INTERNAL_FUEL: Self = Self(2119);
    pub const FUEL_TOTAL_FUEL: Self = Self(2120);
    pub const FUEL_LOW_SIGNAL: Self = Self(2121);
    pub const ANTI_SKID_ENABLE: Self = Self(2122);
    /// Spring center, pitch: + moved the stick aft on one base (see the type's
    /// docs).
    pub const STICK_FORCE_CENTRAL_PITCH: Self = Self(2123);
    /// Spring stiffness, pitch.
    pub const STICK_FORCE_FACTOR_PITCH: Self = Self(2124);
    /// Shake amplitude, pitch.
    pub const STICK_FORCE_SHAKE_AMPLITUDE_PITCH: Self = Self(2125);
    /// Shake frequency, pitch, Hz (see the type's docs).
    pub const STICK_FORCE_SHAKE_FREQUENCY_PITCH: Self = Self(2126);
    /// Spring center, roll: + moved the stick right on one base (see the type's
    /// docs).
    pub const STICK_FORCE_CENTRAL_ROLL: Self = Self(2127);
    /// Spring stiffness, roll.
    pub const STICK_FORCE_FACTOR_ROLL: Self = Self(2128);
    /// Shake amplitude, roll. With the pitch frequency at 0, a roll shake of 0.25
    /// at 10 or 20 Hz showed no line at its frequency above 0.0031-0.0165 of the
    /// axis, the smallest the data would show [seen in DCS 2.9.34:
    /// `fixtures/dcs/ffb-shake-fast.log`]; whether DCS plays roll shake at all is
    /// \[unverified\].
    pub const STICK_FORCE_SHAKE_AMPLITUDE_ROLL: Self = Self(2129);
    /// Shake frequency, roll.
    pub const STICK_FORCE_SHAKE_FREQUENCY_ROLL: Self = Self(2130);
    pub const COCKPIT_PRESSURIZATION_OVER_EXTERNAL: Self = Self(2131);
    pub const COCKPIT_ALTIMETER_PRESSURE_SETTING_MM_HG: Self = Self(2132);
    pub const INTERRUPT_REFUEL: Self = Self(2133);
    pub const PEDALS_FORCE_CENTRAL: Self = Self(2134);
    pub const PEDALS_FORCE_FACTOR: Self = Self(2135);
    pub const PEDALS_FORCE_SHAKE_AMPLITUDE: Self = Self(2136);
    pub const PEDALS_FORCE_SHAKE_FREQUENCY: Self = Self(2137);
    pub const FC3_RESERVED_SPACE: Self = Self(10000);
    pub const FC3_GEAR_HANDLE_POS: Self = Self(10001);
    pub const FC3_FLAPS_HANDLE_POS: Self = Self(10002);
    pub const FC3_SPEED_BRAKE_HANDLE_POS: Self = Self(10003);
    pub const FC3_STICK_PITCH: Self = Self(10004);
    pub const FC3_STICK_ROLL: Self = Self(10005);
    pub const FC3_RUDDER_PEDALS: Self = Self(10006);
    pub const FC3_THROTTLE_LEFT: Self = Self(10007);
    pub const FC3_THROTTLE_RIGHT: Self = Self(10008);
    pub const FC3_CAS_FAILURE_PITCH_CHANNEL: Self = Self(10009);
    pub const FC3_CAS_FAILURE_ROLL_CHANNEL: Self = Self(10010);
    pub const FC3_CAS_FAILURE_YAW_CHANNEL: Self = Self(10011);
    pub const FC3_AUTOPILOT_STATUS: Self = Self(10012);
    pub const FC3_AUTOPILOT_FAILURE_ATTITUDE_STABILIZATION: Self = Self(10013);
    pub const FC3_STICK_PITCH_LIMITER: Self = Self(10014);
    pub const FC3_STICK_ROLL_L_LIMITER: Self = Self(10015);
    pub const FC3_PEDAL_L_LIMITER: Self = Self(10016);
    pub const FC3_PEDAL_R_LIMITER: Self = Self(10017);
    pub const FC3_BREAKE_CHUTE_STATUS: Self = Self(10018);
    pub const FC3_BREAKE_CHUTE_VALUE: Self = Self(10019);
    pub const FC3_WHEEL_BRAKE_LEFT: Self = Self(10020);
    pub const FC3_WHEEL_BRAKE_RIGHT: Self = Self(10021);
    pub const FC3_WHEEL_BRAKE_COMMAND_LEFT: Self = Self(10022);
    pub const FC3_WHEEL_BRAKE_COMMAND_RIGHT: Self = Self(10023);
    pub const FC3_AR_DOOR_PROBE_HANDLE_POS: Self = Self(10024);
    pub const FC3_RESERVED_SPACE_END: Self = Self(11000);

    /// A parameter of engine block `n` (0 is the APU, 1 the leftmost engine).
    /// `None` if `n` is 20 or more.
    pub const fn engine(n: u32, p: EngineParam) -> Option<Self> {
        if n < Self::ENGINE_COUNT {
            Some(Self(n * Self::ENGINE_BLOCK + p as u32))
        } else {
            None
        }
    }

    /// A parameter of suspension block `n`. `None` if `n` is 11 or more.
    pub const fn suspension(n: u32, p: SuspensionParam) -> Option<Self> {
        if n < Self::SUSPENSION_COUNT {
            Some(Self(2001 + n * Self::SUSPENSION_BLOCK + p as u32))
        } else {
            None
        }
    }
}

/// Draw arguments DCS passes through `ed_fm_set_draw_args` (v1, a union array) or
/// `ed_fm_set_draw_args_v2` (a `float` array).
pub struct DrawArgs<'a>(DrawArgsInner<'a>);

enum DrawArgsInner<'a> {
    V1(&'a mut [EdDrawArgument]),
    V2(&'a mut [f32]),
}

impl<'a> DrawArgs<'a> {
    /// A view over a v1 array.
    pub fn v1(args: &'a mut [EdDrawArgument]) -> Self {
        Self(DrawArgsInner::V1(args))
    }

    /// A view over a v2 array.
    pub fn v2(args: &'a mut [f32]) -> Self {
        Self(DrawArgsInner::V2(args))
    }

    /// True for the `_v2` exports.
    pub fn is_v2(&self) -> bool {
        matches!(self.0, DrawArgsInner::V2(_))
    }

    /// Number of arguments.
    pub fn len(&self) -> usize {
        match &self.0 {
            DrawArgsInner::V1(a) => a.len(),
            DrawArgsInner::V2(a) => a.len(),
        }
    }

    /// True if DCS passed no arguments.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Argument `i`, read as `float`.
    #[allow(unsafe_code)]
    pub fn get(&self, i: usize) -> Option<f32> {
        match &self.0 {
            // SAFETY: every bit pattern of the union's first 4 bytes is a valid `f32`.
            DrawArgsInner::V1(a) => a.get(i).map(|v| unsafe { v.f }),
            DrawArgsInner::V2(a) => a.get(i).copied(),
        }
    }

    /// Sets argument `i`. Returns false if `i` is out of range.
    pub fn set(&mut self, i: usize, v: f32) -> bool {
        match &mut self.0 {
            DrawArgsInner::V1(a) => a.get_mut(i).map(|e| e.f = v).is_some(),
            DrawArgsInner::V2(a) => a.get_mut(i).map(|e| *e = v).is_some(),
        }
    }
}

/// The text buffer of `ed_fm_debug_watch`. Writes past its end are cut; the text is
/// always NUL-terminated.
pub struct DebugText<'a> {
    buf: &'a mut [u8],
    len: usize,
}

impl<'a> DebugText<'a> {
    /// A writer over `buf`, which holds the text and its terminating NUL.
    pub fn new(buf: &'a mut [u8]) -> Self {
        if let Some(b) = buf.first_mut() {
            *b = 0;
        }
        Self { buf, len: 0 }
    }

    /// Bytes written, without the NUL.
    pub fn len(&self) -> usize {
        self.len
    }

    /// True if nothing was written.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The text written.
    pub fn as_bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }
}

impl core::fmt::Write for DebugText<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let room = self.buf.len().saturating_sub(1).saturating_sub(self.len);
        let n = room.min(s.len());
        self.buf[self.len..self.len + n].copy_from_slice(&s.as_bytes()[..n]);
        self.len += n;
        if let Some(b) = self.buf.get_mut(self.len) {
            *b = 0;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::fmt::Write;

    #[test]
    fn param_ids_follow_the_header() {
        assert_eq!(FmParam::engine(1, EngineParam::Rpm), Some(FmParam(100)));
        assert_eq!(
            FmParam::engine(0, EngineParam::PropellerRpm),
            Some(FmParam(8))
        );
        assert_eq!(
            FmParam::engine(1, EngineParam::RelativeTorque),
            Some(FmParam(124))
        );
        assert_eq!(
            FmParam::engine(2, EngineParam::PropellerRpm),
            Some(FmParam(208))
        );
        assert_eq!(
            FmParam::engine(19, EngineParam::FlowSpeed),
            Some(FmParam(1931))
        );
        assert_eq!(FmParam::engine(20, EngineParam::Rpm), None);
        assert_eq!(
            FmParam::suspension(0, SuspensionParam::RelativeBrakeMoment),
            Some(FmParam(2001))
        );
        assert_eq!(
            FmParam::suspension(10, SuspensionParam::RelativeBrakeMoment),
            Some(FmParam(2101))
        );
        assert_eq!(
            FmParam::suspension(1, SuspensionParam::WheelSelfAttitude),
            Some(FmParam(2016))
        );
        // ED_FM_OXYGEN_SUPPLY follows suspension 10's first id.
        assert_eq!(FmParam::OXYGEN_SUPPLY.0, 2101 + 1);
        assert_eq!(FmParam::FLOW_VELOCITY.0, 2103);
        assert_eq!(FmParam::STICK_FORCE_CENTRAL_PITCH.0, 2123);
        assert_eq!(FmParam::PEDALS_FORCE_SHAKE_FREQUENCY.0, 2137);
        assert_eq!(EngineParam::FlowSpeed as u32, 31);
    }

    #[test]
    fn quaternion_euler_round_trip() {
        let e = Euler {
            roll: 0.3,
            pitch: -0.2,
            yaw: 2.5,
        };
        let back = Quat::from_euler(e).euler();
        assert!((back.roll - e.roll).abs() < 1e-12);
        assert!((back.pitch - e.pitch).abs() < 1e-12);
        assert!((back.yaw - e.yaw).abs() < 1e-12);
    }

    #[test]
    fn debug_text_truncates_and_terminates() {
        let mut buf = [0xffu8; 6];
        let mut t = DebugText::new(&mut buf);
        write!(t, "abc{}", 12345).unwrap();
        assert_eq!(t.as_bytes(), b"abc12");
        assert_eq!(t.len(), 5);
        assert_eq!(buf, *b"abc12\0");

        let mut empty: [u8; 0] = [];
        let mut t = DebugText::new(&mut empty);
        write!(t, "x").unwrap();
        assert!(t.is_empty());
    }

    #[test]
    fn draw_args_read_and_write_both_forms() {
        let mut v1 = [EdDrawArgument { f: 0.5 }, EdDrawArgument { f: 0.0 }];
        let mut d = DrawArgs::v1(&mut v1);
        assert_eq!(d.get(0), Some(0.5));
        assert!(d.set(1, 0.25));
        assert!(!d.set(2, 1.0));
        assert_eq!(d.get(1), Some(0.25));
        assert!(!d.is_v2());

        let mut v2 = [0.0f32; 3];
        let mut d = DrawArgs::v2(&mut v2);
        assert!(d.set(2, -1.0));
        assert_eq!(d.len(), 3);
        assert!(d.is_v2());
        assert_eq!(v2[2], -1.0);
    }
}
