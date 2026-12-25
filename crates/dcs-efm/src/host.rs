//! `Host<T>`: the raw entry points, the binding's loops and the panic barrier.
//!
//! Every `ed_fm_*` method here takes DCS's raw arguments, converts them once, calls
//! the [`Efm`] and writes DCS's answer back in DCS axes. [`export_efm!`] makes one C
//! export per method; [`FakeDcs`](crate::fake::FakeDcs) calls them directly.
//!
//! Most calls arrive on one thread, but `ed_fm_set_fc3_cockpit_draw_args_v2` also
//! comes from a second one [seen in DCS 2.9.33: `fixtures/dcs/cold.log`]. The mutex
//! covers calls from both.

#![allow(unsafe_code)]

use core::ffi::{CStr, c_char};
use std::ffi::CString;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::abi::{
    AtmoCloudsAndPrecipitation, ED_FM_EVENT_FAILURE, ED_FM_EVENT_FIRE,
    ED_FM_EVENT_STRUCTURE_DAMAGE, EXPORT_COUNT, EdDrawArgument, EdFmSimulationEvent,
    EdFmSuspensionInfo, Export, LerxVortex, WindVectorField,
};
use crate::axes::{
    from_dcs, heading_from_dcs_yaw, heading_to_dcs_yaw, inertia_from_dcs, inertia_to_dcs,
    quat_from_dcs, to_dcs,
};
use crate::efm::Efm;
use crate::trace::{Arg, CallRecord};
use crate::types::{
    Atmosphere, BalanceState, BodyState, Clouds, Command, DcsConfig, DebugText, DrawArgs, FmParam,
    Loads, MassState, PostFeedback, SimEvent, SimEventIn, SimEventOut, StartKind, Surface,
    WorldState,
};

/// Counters a [`Host`] keeps since the DLL loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostStats {
    /// Calls per export answered with the neutral result because there was no usable
    /// instance (none yet, released, or poisoned).
    pub skipped: [u64; EXPORT_COUNT],
    /// Panics caught per export.
    pub panics: [u64; EXPORT_COUNT],
    /// Restarts after a panic.
    pub restarts: u64,
}

impl HostStats {
    /// Calls of `e` answered without an instance.
    pub fn skipped(&self, e: Export) -> u64 {
        self.skipped[e.index()]
    }

    /// Panics caught in `e`.
    pub fn panics(&self, e: Export) -> u64 {
        self.panics[e.index()]
    }
}

/// One DLL's binding state: the instance and what DCS last told it.
///
/// Create it with `Host::new()` in a `static`; [`export_efm!`](crate::export_efm) does this.
pub struct Host<T: Efm> {
    state: Mutex<State<T>>,
}

struct State<T> {
    inst: Option<T>,
    poisoned: bool,
    restarted: bool,
    cfg_path: Option<CString>,
    install_path: Option<CString>,
    start: Option<StartKind>,
    mass: Option<MassState>,
    world: Option<WorldState>,
    body: Option<BodyState>,
    atmosphere: Option<Atmosphere>,
    clouds: Option<Clouds>,
    surface: Option<Surface>,
    loads: Loads,
    cg_dcs: [f64; 3],
    stats: HostStats,
}

impl<T: Efm> Default for Host<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Efm> State<T> {
    const NEW: Self = Self {
        inst: None,
        poisoned: false,
        restarted: false,
        cfg_path: None,
        install_path: None,
        start: None,
        mass: None,
        world: None,
        body: None,
        atmosphere: None,
        clouds: None,
        surface: None,
        loads: Loads::ZERO,
        cg_dcs: [0.0; 3],
        stats: HostStats {
            skipped: [0; EXPORT_COUNT],
            panics: [0; EXPORT_COUNT],
            restarts: 0,
        },
    };

    /// Runs `f` on the instance inside the panic barrier. Returns the neutral result
    /// and counts the call if there is no usable instance; poisons the instance on a
    /// panic.
    fn call<R: Default>(&mut self, e: Export, f: impl FnOnce(&mut T) -> R) -> (R, bool) {
        let Some(inst) = self.inst.as_mut().filter(|_| !self.poisoned) else {
            self.stats.skipped[e.index()] += 1;
            return (R::default(), false);
        };
        match catch_unwind(AssertUnwindSafe(|| f(inst))) {
            Ok(r) => (r, false),
            Err(_) => {
                self.stats.panics[e.index()] += 1;
                self.poisoned = true;
                self.loads = Loads::ZERO;
                (R::default(), true)
            }
        }
    }

    fn drop_instance(&mut self, e: Export) {
        if let Some(inst) = self.inst.take()
            && catch_unwind(AssertUnwindSafe(|| drop(inst))).is_err()
        {
            self.stats.panics[e.index()] += 1;
        }
        self.poisoned = false;
        self.loads = Loads::ZERO;
    }

    fn forget_spawn(&mut self) {
        self.restarted = false;
        self.start = None;
        self.mass = None;
        self.world = None;
        self.body = None;
        self.atmosphere = None;
        self.clouds = None;
        self.surface = None;
        self.cg_dcs = [0.0; 3];
    }

    /// `Efm::configure` with the stored configuration. Returns true on a panic.
    fn create(&mut self, e: Export) -> bool {
        let r = {
            let cfg = DcsConfig::new(self.cfg_path.as_deref(), self.install_path.as_deref());
            catch_unwind(AssertUnwindSafe(|| T::configure(&cfg)))
        };
        match r {
            Ok(inst) => {
                self.inst = Some(inst);
                false
            }
            Err(_) => {
                self.stats.panics[e.index()] += 1;
                self.poisoned = true;
                true
            }
        }
    }

    /// Restarts the aircraft once per spawn after a panic: `configure` with the stored
    /// paths, then the last surface, mass, world state, body state, atmosphere and
    /// clouds, then the last start, in the order DCS sends them at a spawn [seen in DCS].
    /// The wind-field request DCS sends with the state has no `Efm` callback (`Host`
    /// answers "no points" itself), so there is nothing to replay for it. It does not
    /// replay fuel, flags, properties, commands, damage or mass changes. Allocates.
    fn restart(&mut self) {
        self.restarted = true;
        self.stats.restarts += 1;
        self.drop_instance(Export::Simulate);
        if self.create(Export::Simulate) {
            return;
        }
        let e = Export::Simulate;
        if let Some(s) = self.surface {
            self.call(e, |t| t.set_surface(&s));
        }
        if let Some(m) = self.mass {
            self.call(e, |t| t.set_mass_state(&m));
        }
        if let Some(w) = self.world {
            self.call(e, |t| t.set_world_state(&w));
        }
        if let Some(b) = self.body {
            self.call(e, |t| t.set_body_state(&b));
        }
        if let Some(a) = self.atmosphere {
            self.call(e, |t| t.set_atmosphere(&a));
        }
        if let Some(c) = self.clouds {
            self.call(e, |t| t.set_clouds(&c));
        }
        if let Some(k) = self.start {
            self.call(e, |t| t.start(k));
        }
    }
}

/// A non-null C string, or `None`.
///
/// # Safety
///
/// `p` is null or points to a NUL-terminated string valid for `'a`.
unsafe fn cstr<'a>(p: *const c_char) -> Option<&'a CStr> {
    if p.is_null() {
        None
    } else {
        // SAFETY: non-null, and valid per the caller.
        Some(unsafe { CStr::from_ptr(p) })
    }
}

fn ptr_arg<P>(p: *const P) -> Arg<'static> {
    if p.is_null() { Arg::Null } else { Arg::Ptr }
}

/// Reads each non-null `double &`.
///
/// # Safety
///
/// Each pointer is null or valid for reads.
unsafe fn read_in<const N: usize>(
    ptrs: &[*mut f64; N],
    names: &[&'static str; N],
) -> [(&'static str, Arg<'static>); N] {
    core::array::from_fn(|i| {
        let p = ptrs[i];
        let v = if p.is_null() {
            Arg::Null
        } else {
            // SAFETY: non-null, and valid per the caller.
            Arg::F64(unsafe { p.read() })
        };
        (names[i], v)
    })
}

/// Writes each value to its non-null `double &`, skipping null ones.
///
/// # Safety
///
/// Each pointer is null or valid for writes.
unsafe fn write_out<const N: usize>(
    ptrs: &[*mut f64; N],
    vals: [f64; N],
    names: &[&'static str; N],
) -> [(&'static str, Arg<'static>); N] {
    core::array::from_fn(|i| {
        let p = ptrs[i];
        if p.is_null() {
            (names[i], Arg::Null)
        } else {
            // SAFETY: non-null, and valid per the caller.
            unsafe { p.write(vals[i]) };
            (names[i], Arg::F64(vals[i]))
        }
    })
}

const FORCE_NAMES: [&str; 6] = ["x", "y", "z", "pos_x", "pos_y", "pos_z"];
const MOMENT_NAMES: [&str; 3] = ["x", "y", "z"];
const MASS_NAMES: [&str; 7] = [
    "delta_mass",
    "delta_mass_pos_x",
    "delta_mass_pos_y",
    "delta_mass_pos_z",
    "delta_mass_moment_of_inertia_x",
    "delta_mass_moment_of_inertia_y",
    "delta_mass_moment_of_inertia_z",
];
const BALANCE_NAMES: [&str; 15] = [
    "ax",
    "ay",
    "az",
    "vx",
    "vy",
    "vz",
    "omegadotx",
    "omegadoty",
    "omegadotz",
    "omegax",
    "omegay",
    "omegaz",
    "yaw",
    "pitch",
    "roll",
];
const EVENT_PARAM_NAMES: [&str; 16] = [
    "event_params_0",
    "event_params_1",
    "event_params_2",
    "event_params_3",
    "event_params_4",
    "event_params_5",
    "event_params_6",
    "event_params_7",
    "event_params_8",
    "event_params_9",
    "event_params_10",
    "event_params_11",
    "event_params_12",
    "event_params_13",
    "event_params_14",
    "event_params_15",
];

fn message_bytes(msg: &[u8; 512]) -> &[u8] {
    let end = msg.iter().position(|&b| b == 0).unwrap_or(msg.len());
    &msg[..end]
}

/// The fields of an event, for a trace: type, message, then 16 params.
fn event_args(ev: &EdFmSimulationEvent) -> [(&'static str, Arg<'_>); 18] {
    core::array::from_fn(|i| match i {
        0 => ("event_type", Arg::U32(ev.event_type)),
        1 => (
            "event_message",
            Arg::Bytes(message_bytes(&ev.event_message)),
        ),
        _ => (EVENT_PARAM_NAMES[i - 2], Arg::F32(ev.event_params[i - 2])),
    })
}

fn vec_to_f32(v: crate::types::Vec3) -> [f32; 3] {
    to_dcs(v).map(|c| c as f32)
}

fn vec_from_f32(p: &[f32]) -> crate::types::Vec3 {
    from_dcs(f64::from(p[0]), f64::from(p[1]), f64::from(p[2]))
}

fn encode_event(e: SimEventOut<'_>) -> EdFmSimulationEvent {
    let mut out = EdFmSimulationEvent::ZERO;
    match e {
        SimEventOut::Failure(id) => {
            out.event_type = ED_FM_EVENT_FAILURE;
            let b = id.to_bytes();
            let n = b.len().min(out.event_message.len() - 1);
            out.event_message[..n].copy_from_slice(&b[..n]);
        }
        SimEventOut::StructureDamage { element, integrity } => {
            out.event_type = ED_FM_EVENT_STRUCTURE_DAMAGE;
            out.event_params[0] = element;
            out.event_params[1] = integrity;
        }
        SimEventOut::Fire {
            handle,
            origin_body,
            direction_body,
            speed,
            scale,
        } => {
            out.event_type = ED_FM_EVENT_FIRE;
            out.event_params[0] = handle;
            out.event_params[1..4].copy_from_slice(&vec_to_f32(origin_body));
            out.event_params[4..7].copy_from_slice(&vec_to_f32(direction_body));
            out.event_params[7] = speed;
            out.event_params[8] = scale;
        }
        SimEventOut::Raw(ev) => out = *ev,
    }
    out
}

fn decode_event(ev: &EdFmSimulationEvent) -> SimEventIn<'_> {
    match ev.event_type {
        ED_FM_EVENT_FAILURE => match CStr::from_bytes_until_nul(&ev.event_message) {
            Ok(id) => SimEventIn::Failure(id),
            Err(_) => SimEventIn::Raw(ev),
        },
        ED_FM_EVENT_STRUCTURE_DAMAGE => SimEventIn::StructureDamage {
            element: ev.event_params[0],
            integrity: ev.event_params[1],
        },
        ED_FM_EVENT_FIRE => SimEventIn::Fire {
            handle: ev.event_params[0],
            origin_body: vec_from_f32(&ev.event_params[1..4]),
            direction_body: vec_from_f32(&ev.event_params[4..7]),
            speed: ev.event_params[7],
            scale: ev.event_params[8],
        },
        _ => SimEventIn::Raw(ev),
    }
}

fn ret_bool(b: bool) -> [(&'static str, Arg<'static>); 1] {
    [("ret", Arg::Bool(u8::from(b)))]
}

#[allow(clippy::missing_safety_doc, clippy::too_many_arguments)]
impl<T: Efm> Host<T> {
    /// A host with no instance.
    pub const fn new() -> Self {
        Self {
            state: Mutex::new(State::NEW),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State<T>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn with<R: Default>(&self, e: Export, f: impl FnOnce(&mut T) -> R) -> (R, bool) {
        self.lock().call(e, f)
    }

    fn trace(
        &self,
        export: Export,
        args: &[(&'static str, Arg<'_>)],
        out: &[(&'static str, Arg<'_>)],
        panicked: bool,
    ) {
        let rec = CallRecord {
            export,
            args,
            out,
            panicked,
        };
        if catch_unwind(AssertUnwindSafe(|| T::trace(&rec))).is_err() {
            self.lock().stats.panics[export.index()] += 1;
        }
    }

    /// The host's counters.
    pub fn stats(&self) -> HostStats {
        self.lock().stats
    }

    /// True while an instance exists and is not poisoned.
    pub fn has_instance(&self) -> bool {
        let s = self.lock();
        s.inst.is_some() && !s.poisoned
    }

    /// Runs `f` on the instance, if one exists, poisoned or not.
    #[cfg(feature = "test-support")]
    pub fn with_instance<R>(&self, f: impl FnOnce(Option<&mut T>) -> R) -> R {
        f(self.lock().inst.as_mut())
    }

    // ---- Loads ----

    unsafe fn local_force(&self, e: Export, ptrs: [*mut f64; 6]) {
        // SAFETY: DCS passes null or valid `double &` [ED header].
        let args = unsafe { read_in(&ptrs, &FORCE_NAMES) };
        let (f, pos) = {
            let s = self.lock();
            (to_dcs(s.loads.force), s.cg_dcs)
        };
        let vals = [f[0], f[1], f[2], pos[0], pos[1], pos[2]];
        // SAFETY: DCS passes null or valid `double &` [ED header].
        let out = unsafe { write_out(&ptrs, vals, &FORCE_NAMES) };
        self.trace(e, &args, &out, false);
    }

    unsafe fn local_moment(&self, e: Export, ptrs: [*mut f64; 3], global: bool) {
        // SAFETY: DCS passes null or valid `double &` [ED header].
        let args = unsafe { read_in(&ptrs, &MOMENT_NAMES) };
        let vals = if global {
            [0.0; 3]
        } else {
            to_dcs(self.lock().loads.moment)
        };
        // SAFETY: DCS passes null or valid `double &` [ED header].
        let out = unsafe { write_out(&ptrs, vals, &MOMENT_NAMES) };
        self.trace(e, &args, &out, false);
    }

    fn component(&self, e: Export, args: &[(&'static str, Arg<'_>)]) -> bool {
        self.trace(e, args, &ret_bool(false), false);
        false
    }

    /// `ed_fm_add_local_force`: the latest step's force, applied at the latest CG.
    pub unsafe fn ed_fm_add_local_force(
        &self,
        x: *mut f64,
        y: *mut f64,
        z: *mut f64,
        pos_x: *mut f64,
        pos_y: *mut f64,
        pos_z: *mut f64,
    ) {
        // SAFETY: forwarded from the caller.
        unsafe { self.local_force(Export::AddLocalForce, [x, y, z, pos_x, pos_y, pos_z]) };
    }

    /// `ed_fm_add_global_force`: always zero.
    pub unsafe fn ed_fm_add_global_force(
        &self,
        x: *mut f64,
        y: *mut f64,
        z: *mut f64,
        pos_x: *mut f64,
        pos_y: *mut f64,
        pos_z: *mut f64,
    ) {
        let ptrs = [x, y, z, pos_x, pos_y, pos_z];
        // SAFETY: DCS passes null or valid `double &` [ED header].
        let args = unsafe { read_in(&ptrs, &FORCE_NAMES) };
        // SAFETY: DCS passes null or valid `double &` [ED header].
        let out = unsafe { write_out(&ptrs, [0.0; 6], &FORCE_NAMES) };
        self.trace(Export::AddGlobalForce, &args, &out, false);
    }

    /// `ed_fm_add_local_force_component`: always false.
    pub unsafe fn ed_fm_add_local_force_component(
        &self,
        x: *mut f64,
        y: *mut f64,
        z: *mut f64,
        pos_x: *mut f64,
        pos_y: *mut f64,
        pos_z: *mut f64,
    ) -> bool {
        // SAFETY: DCS passes null or valid `double &` [ED header].
        let args = unsafe { read_in(&[x, y, z, pos_x, pos_y, pos_z], &FORCE_NAMES) };
        self.component(Export::AddLocalForceComponent, &args)
    }

    /// `ed_fm_add_global_force_component`: always false.
    pub unsafe fn ed_fm_add_global_force_component(
        &self,
        x: *mut f64,
        y: *mut f64,
        z: *mut f64,
        pos_x: *mut f64,
        pos_y: *mut f64,
        pos_z: *mut f64,
    ) -> bool {
        // SAFETY: DCS passes null or valid `double &` [ED header].
        let args = unsafe { read_in(&[x, y, z, pos_x, pos_y, pos_z], &FORCE_NAMES) };
        self.component(Export::AddGlobalForceComponent, &args)
    }

    /// `ed_fm_add_local_moment`: the latest step's moment about the CG.
    pub unsafe fn ed_fm_add_local_moment(&self, x: *mut f64, y: *mut f64, z: *mut f64) {
        // SAFETY: forwarded from the caller.
        unsafe { self.local_moment(Export::AddLocalMoment, [x, y, z], false) };
    }

    /// `ed_fm_add_global_moment`: always zero.
    pub unsafe fn ed_fm_add_global_moment(&self, x: *mut f64, y: *mut f64, z: *mut f64) {
        // SAFETY: forwarded from the caller.
        unsafe { self.local_moment(Export::AddGlobalMoment, [x, y, z], true) };
    }

    /// `ed_fm_add_local_moment_component`: always false.
    pub unsafe fn ed_fm_add_local_moment_component(
        &self,
        x: *mut f64,
        y: *mut f64,
        z: *mut f64,
    ) -> bool {
        // SAFETY: DCS passes null or valid `double &` [ED header].
        let args = unsafe { read_in(&[x, y, z], &MOMENT_NAMES) };
        self.component(Export::AddLocalMomentComponent, &args)
    }

    /// `ed_fm_add_global_moment_component`: always false.
    pub unsafe fn ed_fm_add_global_moment_component(
        &self,
        x: *mut f64,
        y: *mut f64,
        z: *mut f64,
    ) -> bool {
        // SAFETY: DCS passes null or valid `double &` [ED header].
        let args = unsafe { read_in(&[x, y, z], &MOMENT_NAMES) };
        self.component(Export::AddGlobalMomentComponent, &args)
    }

    // ---- Step and environment ----

    /// `ed_fm_simulate`. Restarts a poisoned aircraft once per spawn first.
    pub fn ed_fm_simulate(&self, dt: f64) {
        let panicked = {
            let mut s = self.lock();
            if s.poisoned && !s.restarted {
                s.restart();
            }
            let (loads, p) = s.call(Export::Simulate, |t| t.simulate(dt));
            if !p {
                s.loads = loads;
            }
            p
        };
        self.trace(Export::Simulate, &[("dt", Arg::F64(dt))], &[], panicked);
    }

    /// `ed_fm_set_surface`.
    pub fn ed_fm_set_surface(
        &self,
        h: f64,
        h_obj: f64,
        surface_type: u32,
        normal_x: f64,
        normal_y: f64,
        normal_z: f64,
    ) {
        let v = Surface {
            height: h,
            height_with_objects: h_obj,
            surface_type,
            normal_ned: from_dcs(normal_x, normal_y, normal_z),
        };
        let p = {
            let mut s = self.lock();
            s.surface = Some(v);
            s.call(Export::SetSurface, |t| t.set_surface(&v)).1
        };
        let args = [
            ("h", Arg::F64(h)),
            ("h_obj", Arg::F64(h_obj)),
            ("surface_type", Arg::U32(surface_type)),
            ("normal_x", Arg::F64(normal_x)),
            ("normal_y", Arg::F64(normal_y)),
            ("normal_z", Arg::F64(normal_z)),
        ];
        self.trace(Export::SetSurface, &args, &[], p);
    }

    /// `ed_fm_set_atmosphere`.
    pub fn ed_fm_set_atmosphere(
        &self,
        h: f64,
        t: f64,
        a: f64,
        ro: f64,
        p: f64,
        wind_vx: f64,
        wind_vy: f64,
        wind_vz: f64,
    ) {
        let v = Atmosphere {
            altitude: h,
            temperature: t,
            speed_of_sound: a,
            density: ro,
            pressure: p,
            wind_ned: from_dcs(wind_vx, wind_vy, wind_vz),
        };
        let panicked = {
            let mut s = self.lock();
            s.atmosphere = Some(v);
            s.call(Export::SetAtmosphere, |e| e.set_atmosphere(&v)).1
        };
        let args = [
            ("h", Arg::F64(h)),
            ("t", Arg::F64(t)),
            ("a", Arg::F64(a)),
            ("ro", Arg::F64(ro)),
            ("p", Arg::F64(p)),
            ("wind_vx", Arg::F64(wind_vx)),
            ("wind_vy", Arg::F64(wind_vy)),
            ("wind_vz", Arg::F64(wind_vz)),
        ];
        self.trace(Export::SetAtmosphere, &args, &[], panicked);
    }

    /// `ed_fm_set_clouds_density`.
    pub unsafe fn ed_fm_set_clouds_density(&self, info: *const AtmoCloudsAndPrecipitation) {
        if info.is_null() {
            self.trace(Export::SetCloudsDensity, &[("info", Arg::Null)], &[], false);
            return;
        }
        // SAFETY: non-null, and DCS passes a valid `const &` [ED header].
        let raw = unsafe { info.read() };
        let valid = |v: f32| (v >= 0.0).then_some(v);
        let c = Clouds {
            density: valid(raw.density),
            precipitation: valid(raw.precipitation),
        };
        let p = {
            let mut s = self.lock();
            s.clouds = Some(c);
            s.call(Export::SetCloudsDensity, |t| t.set_clouds(&c)).1
        };
        let args = [
            ("density", Arg::F32(raw.density)),
            ("precipation", Arg::F32(raw.precipitation)),
        ];
        self.trace(Export::SetCloudsDensity, &args, &[], p);
    }

    /// `ed_fm_wind_vector_field_update_request`: always "no points".
    pub unsafe fn ed_fm_wind_vector_field_update_request(&self, in_out: *mut WindVectorField) {
        if in_out.is_null() {
            self.trace(
                Export::WindVectorFieldUpdateRequest,
                &[("in_out", Arg::Null)],
                &[],
                false,
            );
            return;
        }
        // SAFETY: non-null, and DCS passes a valid `&` [ED header].
        let w = unsafe { &mut *in_out };
        let args = [
            ("field", ptr_arg(w.field)),
            ("field_points_count", Arg::U32(w.field_points_count)),
            (
                "field_point_size_in_bytes",
                Arg::U32(w.field_point_size_in_bytes),
            ),
            ("space", Arg::I32(w.space.0)),
        ];
        w.field = core::ptr::null_mut();
        w.field_points_count = 0;
        let out = [("field", Arg::Null), ("field_points_count", Arg::U32(0))];
        self.trace(Export::WindVectorFieldUpdateRequest, &args, &out, false);
    }

    /// `ed_fm_wind_vector_field_done`.
    pub fn ed_fm_wind_vector_field_done(&self) {
        self.trace(Export::WindVectorFieldDone, &[], &[], false);
    }

    // ---- State ----

    /// `ed_fm_set_current_mass_state`.
    pub fn ed_fm_set_current_mass_state(
        &self,
        mass: f64,
        center_of_mass_x: f64,
        center_of_mass_y: f64,
        center_of_mass_z: f64,
        moment_of_inertia_x: f64,
        moment_of_inertia_y: f64,
        moment_of_inertia_z: f64,
    ) {
        let m = MassState {
            mass,
            cg_body: from_dcs(center_of_mass_x, center_of_mass_y, center_of_mass_z),
            inertia: inertia_from_dcs(
                moment_of_inertia_x,
                moment_of_inertia_y,
                moment_of_inertia_z,
            ),
        };
        let p = {
            let mut s = self.lock();
            s.mass = Some(m);
            s.cg_dcs = [center_of_mass_x, center_of_mass_y, center_of_mass_z];
            s.call(Export::SetCurrentMassState, |t| t.set_mass_state(&m))
                .1
        };
        let args = [
            ("mass", Arg::F64(mass)),
            ("center_of_mass_x", Arg::F64(center_of_mass_x)),
            ("center_of_mass_y", Arg::F64(center_of_mass_y)),
            ("center_of_mass_z", Arg::F64(center_of_mass_z)),
            ("moment_of_inertia_x", Arg::F64(moment_of_inertia_x)),
            ("moment_of_inertia_y", Arg::F64(moment_of_inertia_y)),
            ("moment_of_inertia_z", Arg::F64(moment_of_inertia_z)),
        ];
        self.trace(Export::SetCurrentMassState, &args, &[], p);
    }

    /// `ed_fm_set_current_state`.
    pub fn ed_fm_set_current_state(
        &self,
        ax: f64,
        ay: f64,
        az: f64,
        vx: f64,
        vy: f64,
        vz: f64,
        px: f64,
        py: f64,
        pz: f64,
        omegadotx: f64,
        omegadoty: f64,
        omegadotz: f64,
        omegax: f64,
        omegay: f64,
        omegaz: f64,
        quaternion_x: f64,
        quaternion_y: f64,
        quaternion_z: f64,
        quaternion_w: f64,
    ) {
        let w = WorldState {
            position_ned: from_dcs(px, py, pz),
            velocity_ned: from_dcs(vx, vy, vz),
            accel_ned: from_dcs(ax, ay, az),
            angular_rate_ned: from_dcs(omegax, omegay, omegaz),
            angular_accel_ned: from_dcs(omegadotx, omegadoty, omegadotz),
            attitude: quat_from_dcs(quaternion_x, quaternion_y, quaternion_z, quaternion_w),
        };
        let p = {
            let mut s = self.lock();
            s.world = Some(w);
            s.call(Export::SetCurrentState, |t| t.set_world_state(&w)).1
        };
        let args = [
            ("ax", Arg::F64(ax)),
            ("ay", Arg::F64(ay)),
            ("az", Arg::F64(az)),
            ("vx", Arg::F64(vx)),
            ("vy", Arg::F64(vy)),
            ("vz", Arg::F64(vz)),
            ("px", Arg::F64(px)),
            ("py", Arg::F64(py)),
            ("pz", Arg::F64(pz)),
            ("omegadotx", Arg::F64(omegadotx)),
            ("omegadoty", Arg::F64(omegadoty)),
            ("omegadotz", Arg::F64(omegadotz)),
            ("omegax", Arg::F64(omegax)),
            ("omegay", Arg::F64(omegay)),
            ("omegaz", Arg::F64(omegaz)),
            ("quaternion_x", Arg::F64(quaternion_x)),
            ("quaternion_y", Arg::F64(quaternion_y)),
            ("quaternion_z", Arg::F64(quaternion_z)),
            ("quaternion_w", Arg::F64(quaternion_w)),
        ];
        self.trace(Export::SetCurrentState, &args, &[], p);
    }

    /// `ed_fm_set_current_state_body_axis`.
    pub fn ed_fm_set_current_state_body_axis(
        &self,
        ax: f64,
        ay: f64,
        az: f64,
        vx: f64,
        vy: f64,
        vz: f64,
        wind_vx: f64,
        wind_vy: f64,
        wind_vz: f64,
        omegadotx: f64,
        omegadoty: f64,
        omegadotz: f64,
        omegax: f64,
        omegay: f64,
        omegaz: f64,
        yaw: f64,
        pitch: f64,
        roll: f64,
        common_angle_of_attack: f64,
        common_angle_of_slide: f64,
    ) {
        let b = BodyState {
            velocity: from_dcs(vx, vy, vz),
            accel: from_dcs(ax, ay, az),
            wind: from_dcs(wind_vx, wind_vy, wind_vz),
            rate: from_dcs(omegax, omegay, omegaz),
            angular_accel: from_dcs(omegadotx, omegadoty, omegadotz),
            aoa: common_angle_of_attack,
            aos: common_angle_of_slide,
        };
        let p = {
            let mut s = self.lock();
            s.body = Some(b);
            s.call(Export::SetCurrentStateBodyAxis, |t| t.set_body_state(&b))
                .1
        };
        let args = [
            ("ax", Arg::F64(ax)),
            ("ay", Arg::F64(ay)),
            ("az", Arg::F64(az)),
            ("vx", Arg::F64(vx)),
            ("vy", Arg::F64(vy)),
            ("vz", Arg::F64(vz)),
            ("wind_vx", Arg::F64(wind_vx)),
            ("wind_vy", Arg::F64(wind_vy)),
            ("wind_vz", Arg::F64(wind_vz)),
            ("omegadotx", Arg::F64(omegadotx)),
            ("omegadoty", Arg::F64(omegadoty)),
            ("omegadotz", Arg::F64(omegadotz)),
            ("omegax", Arg::F64(omegax)),
            ("omegay", Arg::F64(omegay)),
            ("omegaz", Arg::F64(omegaz)),
            ("yaw", Arg::F64(yaw)),
            ("pitch", Arg::F64(pitch)),
            ("roll", Arg::F64(roll)),
            ("common_angle_of_attack", Arg::F64(common_angle_of_attack)),
            ("common_angle_of_slide", Arg::F64(common_angle_of_slide)),
        ];
        self.trace(Export::SetCurrentStateBodyAxis, &args, &[], p);
    }

    /// `ed_fm_set_command`.
    pub fn ed_fm_set_command(&self, command: i32, value: f32) {
        let c = Command { id: command, value };
        let p = self.with(Export::SetCommand, |t| t.command(c)).1;
        let args = [("command", Arg::I32(command)), ("value", Arg::F32(value))];
        self.trace(Export::SetCommand, &args, &[], p);
    }

    // ---- Mass and fuel ----

    /// `ed_fm_change_mass`: the next [`Efm::next_mass_change`], or false.
    pub unsafe fn ed_fm_change_mass(
        &self,
        delta_mass: *mut f64,
        delta_mass_pos_x: *mut f64,
        delta_mass_pos_y: *mut f64,
        delta_mass_pos_z: *mut f64,
        delta_mass_moment_of_inertia_x: *mut f64,
        delta_mass_moment_of_inertia_y: *mut f64,
        delta_mass_moment_of_inertia_z: *mut f64,
    ) -> bool {
        let ptrs = [
            delta_mass,
            delta_mass_pos_x,
            delta_mass_pos_y,
            delta_mass_pos_z,
            delta_mass_moment_of_inertia_x,
            delta_mass_moment_of_inertia_y,
            delta_mass_moment_of_inertia_z,
        ];
        // SAFETY: DCS passes null or valid `double &` [ED header].
        let args = unsafe { read_in(&ptrs, &MASS_NAMES) };
        let (change, p) = if ptrs.iter().any(|q| q.is_null()) {
            (None, false)
        } else {
            self.with(Export::ChangeMass, |t| t.next_mass_change())
        };
        match change {
            Some(m) => {
                let pos = to_dcs(m.pos_body);
                let i = inertia_to_dcs(m.inertia);
                let vals = [m.delta_mass, pos[0], pos[1], pos[2], i[0], i[1], i[2]];
                // SAFETY: all non-null, and DCS passes valid `double &` [ED header].
                let w = unsafe { write_out(&ptrs, vals, &MASS_NAMES) };
                let mut out = [("ret", Arg::Bool(1)); 8];
                out[..7].copy_from_slice(&w);
                self.trace(Export::ChangeMass, &args, &out, p);
                true
            }
            None => {
                self.trace(Export::ChangeMass, &args, &ret_bool(false), p);
                false
            }
        }
    }

    /// `ed_fm_set_internal_fuel`.
    pub fn ed_fm_set_internal_fuel(&self, fuel: f64) {
        let p = self
            .with(Export::SetInternalFuel, |t| t.set_internal_fuel(fuel))
            .1;
        self.trace(Export::SetInternalFuel, &[("fuel", Arg::F64(fuel))], &[], p);
    }

    /// `ed_fm_get_internal_fuel`.
    pub fn ed_fm_get_internal_fuel(&self) -> f64 {
        let (v, p) = self.with(Export::GetInternalFuel, |t| t.internal_fuel());
        self.trace(Export::GetInternalFuel, &[], &[("ret", Arg::F64(v))], p);
        v
    }

    /// `ed_fm_set_external_fuel`.
    pub fn ed_fm_set_external_fuel(&self, station: i32, fuel: f64, x: f64, y: f64, z: f64) {
        let pos = from_dcs(x, y, z);
        let p = self
            .with(Export::SetExternalFuel, |t| {
                t.set_external_fuel(station, fuel, pos)
            })
            .1;
        let args = [
            ("station", Arg::I32(station)),
            ("fuel", Arg::F64(fuel)),
            ("x", Arg::F64(x)),
            ("y", Arg::F64(y)),
            ("z", Arg::F64(z)),
        ];
        self.trace(Export::SetExternalFuel, &args, &[], p);
    }

    /// `ed_fm_get_external_fuel`.
    pub fn ed_fm_get_external_fuel(&self) -> f64 {
        let (v, p) = self.with(Export::GetExternalFuel, |t| t.external_fuel());
        self.trace(Export::GetExternalFuel, &[], &[("ret", Arg::F64(v))], p);
        v
    }

    /// `ed_fm_refueling_add_fuel`.
    pub fn ed_fm_refueling_add_fuel(&self, fuel: f64) {
        let p = self
            .with(Export::RefuelingAddFuel, |t| t.refuel_add(fuel))
            .1;
        self.trace(
            Export::RefuelingAddFuel,
            &[("fuel", Arg::F64(fuel))],
            &[],
            p,
        );
    }

    // ---- Drawing ----

    unsafe fn draw_v1(&self, e: Export, array: *mut EdDrawArgument, size: usize, fc3: bool) {
        let p = if array.is_null() {
            false
        } else {
            // SAFETY: non-null; DCS passes `size` valid elements [ED header].
            let a = unsafe { core::slice::from_raw_parts_mut(array, size) };
            self.with(e, |t| {
                let mut d = DrawArgs::v1(a);
                if fc3 {
                    t.fc3_cockpit_draw_args(&mut d);
                } else {
                    t.draw_args(&mut d);
                }
            })
            .1
        };
        let args = [("array", ptr_arg(array)), ("size", Arg::Usize(size))];
        self.trace(e, &args, &[], p);
    }

    unsafe fn draw_v2(&self, e: Export, array: *mut f32, size: usize, fc3: bool) {
        let p = if array.is_null() {
            false
        } else {
            // SAFETY: non-null; DCS passes `size` valid elements [ED header].
            let a = unsafe { core::slice::from_raw_parts_mut(array, size) };
            self.with(e, |t| {
                let mut d = DrawArgs::v2(a);
                if fc3 {
                    t.fc3_cockpit_draw_args(&mut d);
                } else {
                    t.draw_args(&mut d);
                }
            })
            .1
        };
        let args = [("array", ptr_arg(array)), ("size", Arg::Usize(size))];
        self.trace(e, &args, &[], p);
    }

    /// `ed_fm_set_draw_args_v2`.
    pub unsafe fn ed_fm_set_draw_args_v2(&self, array: *mut f32, size: usize) {
        // SAFETY: forwarded from the caller.
        unsafe { self.draw_v2(Export::SetDrawArgsV2, array, size, false) };
    }

    /// `ed_fm_set_fc3_cockpit_draw_args_v2`.
    pub unsafe fn ed_fm_set_fc3_cockpit_draw_args_v2(&self, array: *mut f32, size: usize) {
        // SAFETY: forwarded from the caller.
        unsafe { self.draw_v2(Export::SetFc3CockpitDrawArgsV2, array, size, true) };
    }

    /// `ed_fm_set_draw_args`.
    pub unsafe fn ed_fm_set_draw_args(&self, array: *mut EdDrawArgument, size: usize) {
        // SAFETY: forwarded from the caller.
        unsafe { self.draw_v1(Export::SetDrawArgs, array, size, false) };
    }

    /// `ed_fm_set_fc3_cockpit_draw_args`.
    pub unsafe fn ed_fm_set_fc3_cockpit_draw_args(&self, array: *mut EdDrawArgument, size: usize) {
        // SAFETY: forwarded from the caller.
        unsafe { self.draw_v1(Export::SetFc3CockpitDrawArgs, array, size, true) };
    }

    /// `ed_fm_get_shake_amplitude`.
    pub fn ed_fm_get_shake_amplitude(&self) -> f64 {
        let (v, p) = self.with(Export::GetShakeAmplitude, |t| t.shake_amplitude());
        self.trace(Export::GetShakeAmplitude, &[], &[("ret", Arg::F64(v))], p);
        v
    }

    // ---- Life cycle ----

    /// `ed_fm_configure`: drops any instance and creates a new one.
    pub unsafe fn ed_fm_configure(&self, cfg_path: *const c_char) {
        // SAFETY: DCS passes null or a NUL-terminated path [ED header].
        let cfg = unsafe { cstr(cfg_path) };
        let p = {
            let mut s = self.lock();
            s.drop_instance(Export::Configure);
            s.forget_spawn();
            s.cfg_path = cfg.map(CStr::to_owned);
            s.create(Export::Configure)
        };
        self.trace(Export::Configure, &[("cfg_path", Arg::Str(cfg))], &[], p);
    }

    /// `ed_fm_release`: drops the instance.
    pub fn ed_fm_release(&self) {
        {
            let mut s = self.lock();
            s.drop_instance(Export::Release);
            s.forget_spawn();
        }
        self.trace(Export::Release, &[], &[], false);
    }

    /// `ed_fm_get_param`.
    pub fn ed_fm_get_param(&self, param_enum: u32) -> f64 {
        let (v, p) = self.with(Export::GetParam, |t| t.param(FmParam(param_enum)));
        let args = [("param_enum", Arg::U32(param_enum))];
        self.trace(Export::GetParam, &args, &[("ret", Arg::F64(v))], p);
        v
    }

    fn start(&self, e: Export, kind: StartKind) {
        let p = {
            let mut s = self.lock();
            s.start = Some(kind);
            s.call(e, |t| t.start(kind)).1
        };
        self.trace(e, &[], &[], p);
    }

    /// `ed_fm_cold_start`.
    pub fn ed_fm_cold_start(&self) {
        self.start(Export::ColdStart, StartKind::Cold);
    }

    /// `ed_fm_hot_start`.
    pub fn ed_fm_hot_start(&self) {
        self.start(Export::HotStart, StartKind::Hot);
    }

    /// `ed_fm_hot_start_in_air`.
    pub fn ed_fm_hot_start_in_air(&self) {
        self.start(Export::HotStartInAir, StartKind::HotInAir);
    }

    /// `ed_fm_make_balance`: writes the balanced state back only when
    /// [`Efm::balance`] returns true.
    pub unsafe fn ed_fm_make_balance(
        &self,
        ax: *mut f64,
        ay: *mut f64,
        az: *mut f64,
        vx: *mut f64,
        vy: *mut f64,
        vz: *mut f64,
        omegadotx: *mut f64,
        omegadoty: *mut f64,
        omegadotz: *mut f64,
        omegax: *mut f64,
        omegay: *mut f64,
        omegaz: *mut f64,
        yaw: *mut f64,
        pitch: *mut f64,
        roll: *mut f64,
    ) -> bool {
        let ptrs = [
            ax, ay, az, vx, vy, vz, omegadotx, omegadoty, omegadotz, omegax, omegay, omegaz, yaw,
            pitch, roll,
        ];
        // SAFETY: DCS passes null or valid `double &` [ED header].
        let args = unsafe { read_in(&ptrs, &BALANCE_NAMES) };
        if ptrs.iter().any(|q| q.is_null()) {
            self.trace(Export::MakeBalance, &args, &ret_bool(false), false);
            return false;
        }
        // SAFETY: all non-null, and DCS passes valid `double &` [ED header].
        let v: [f64; 15] = core::array::from_fn(|i| unsafe { ptrs[i].read() });
        let mut b = BalanceState {
            accel_ned: from_dcs(v[0], v[1], v[2]),
            velocity_ned: from_dcs(v[3], v[4], v[5]),
            angular_accel_ned: from_dcs(v[6], v[7], v[8]),
            angular_rate_ned: from_dcs(v[9], v[10], v[11]),
            yaw: heading_from_dcs_yaw(v[12]),
            pitch: v[13],
            roll: v[14],
        };
        let (ok, p) = self.with(Export::MakeBalance, |t| t.balance(&mut b));
        if !ok {
            self.trace(Export::MakeBalance, &args, &ret_bool(false), p);
            return false;
        }
        let [a, vel, wd, w] = [
            b.accel_ned,
            b.velocity_ned,
            b.angular_accel_ned,
            b.angular_rate_ned,
        ]
        .map(to_dcs);
        let vals = [
            a[0],
            a[1],
            a[2],
            vel[0],
            vel[1],
            vel[2],
            wd[0],
            wd[1],
            wd[2],
            w[0],
            w[1],
            w[2],
            heading_to_dcs_yaw(b.yaw),
            b.pitch,
            b.roll,
        ];
        // SAFETY: as above.
        let written = unsafe { write_out(&ptrs, vals, &BALANCE_NAMES) };
        let mut out = [("ret", Arg::Bool(1)); 16];
        out[..15].copy_from_slice(&written);
        self.trace(Export::MakeBalance, &args, &out, p);
        true
    }

    // ---- Params and debug ----

    /// `ed_fm_enable_debug_info`.
    pub fn ed_fm_enable_debug_info(&self) -> bool {
        let (v, p) = self.with(Export::EnableDebugInfo, |t| t.debug_info());
        self.trace(Export::EnableDebugInfo, &[], &ret_bool(v), p);
        v
    }

    /// `ed_fm_debug_watch`: returns the bytes written, without the NUL.
    pub unsafe fn ed_fm_debug_watch(
        &self,
        level: i32,
        buffer: *mut c_char,
        maxlen: usize,
    ) -> usize {
        let args = [
            ("level", Arg::I32(level)),
            ("buffer", ptr_arg(buffer)),
            ("maxlen", Arg::Usize(maxlen)),
        ];
        if buffer.is_null() || maxlen == 0 {
            self.trace(Export::DebugWatch, &args, &[("ret", Arg::Usize(0))], false);
            return 0;
        }
        // SAFETY: non-null; DCS passes `maxlen` writable bytes [ED header].
        let buf = unsafe { core::slice::from_raw_parts_mut(buffer.cast::<u8>(), maxlen) };
        let (n, p) = self.with(Export::DebugWatch, |t| {
            let mut d = DebugText::new(&mut *buf);
            t.debug_watch(level, &mut d);
            d.len()
        });
        let out = [("text", Arg::Bytes(&buf[..n])), ("ret", Arg::Usize(n))];
        self.trace(Export::DebugWatch, &args, &out, p);
        n
    }

    /// `ed_fm_set_plugin_data_install_path`: stored for the next
    /// [`Efm::configure`]. Allocates.
    pub unsafe fn ed_fm_set_plugin_data_install_path(&self, path: *const c_char) {
        // SAFETY: DCS passes null or a NUL-terminated path [ED header].
        let c = unsafe { cstr(path) };
        self.lock().install_path = c.map(CStr::to_owned);
        self.trace(
            Export::SetPluginDataInstallPath,
            &[("path", Arg::Str(c))],
            &[],
            false,
        );
    }

    // ---- Damage and flags ----

    /// `ed_fm_on_planned_failure`.
    pub unsafe fn ed_fm_on_planned_failure(&self, failure: *const c_char) {
        // SAFETY: DCS passes null or a NUL-terminated id [ED header].
        let c = unsafe { cstr(failure) };
        let p = match c {
            Some(id) => {
                self.with(Export::OnPlannedFailure, |t| {
                    t.event(SimEvent::PlannedFailure(id))
                })
                .1
            }
            None => false,
        };
        self.trace(
            Export::OnPlannedFailure,
            &[("failure", Arg::Str(c))],
            &[],
            p,
        );
    }

    /// `ed_fm_on_damage`.
    pub fn ed_fm_on_damage(&self, element: i32, element_integrity_factor: f64) {
        let p = self
            .with(Export::OnDamage, |t| {
                t.damage(element, element_integrity_factor)
            })
            .1;
        let args = [
            ("element", Arg::I32(element)),
            (
                "element_integrity_factor",
                Arg::F64(element_integrity_factor),
            ),
        ];
        self.trace(Export::OnDamage, &args, &[], p);
    }

    /// `ed_fm_repair`.
    pub fn ed_fm_repair(&self) {
        let p = self.with(Export::Repair, |t| t.repair()).1;
        self.trace(Export::Repair, &[], &[], p);
    }

    /// `ed_fm_need_to_be_repaired`.
    pub fn ed_fm_need_to_be_repaired(&self) -> bool {
        let (v, p) = self.with(Export::NeedToBeRepaired, |t| t.needs_repair());
        self.trace(Export::NeedToBeRepaired, &[], &ret_bool(v), p);
        v
    }

    fn flag(&self, e: Export, value: u8, ev: SimEvent<'static>) {
        let p = self.with(e, |t| t.event(ev)).1;
        self.trace(e, &[("value", Arg::Bool(value))], &[], p);
    }

    /// `ed_fm_set_immortal`.
    pub fn ed_fm_set_immortal(&self, value: u8) {
        self.flag(Export::SetImmortal, value, SimEvent::Immortal(value != 0));
    }

    /// `ed_fm_unlimited_fuel`.
    pub fn ed_fm_unlimited_fuel(&self, value: u8) {
        self.flag(
            Export::UnlimitedFuel,
            value,
            SimEvent::UnlimitedFuel(value != 0),
        );
    }

    /// `ed_fm_set_easy_flight`.
    pub fn ed_fm_set_easy_flight(&self, value: u8) {
        self.flag(
            Export::SetEasyFlight,
            value,
            SimEvent::EasyFlight(value != 0),
        );
    }

    /// `ed_fm_set_property_numeric`.
    pub unsafe fn ed_fm_set_property_numeric(&self, property_name: *const c_char, value: f32) {
        // SAFETY: DCS passes null or a NUL-terminated name [ED header].
        let name = unsafe { cstr(property_name) };
        let p = match name {
            Some(n) => {
                self.with(Export::SetPropertyNumeric, |t| {
                    t.event(SimEvent::PropertyNumeric(n, value))
                })
                .1
            }
            None => false,
        };
        let args = [
            ("property_name", Arg::Str(name)),
            ("value", Arg::F32(value)),
        ];
        self.trace(Export::SetPropertyNumeric, &args, &[], p);
    }

    /// `ed_fm_set_property_string`.
    pub unsafe fn ed_fm_set_property_string(
        &self,
        property_name: *const c_char,
        value: *const c_char,
    ) {
        // SAFETY: DCS passes null or NUL-terminated strings [ED header].
        let (name, val) = unsafe { (cstr(property_name), cstr(value)) };
        let p = match (name, val) {
            (Some(n), Some(v)) => {
                self.with(Export::SetPropertyString, |t| {
                    t.event(SimEvent::PropertyString(n, v))
                })
                .1
            }
            _ => false,
        };
        let args = [("property_name", Arg::Str(name)), ("value", Arg::Str(val))];
        self.trace(Export::SetPropertyString, &args, &[], p);
    }

    // ---- Events and effects ----

    /// `ed_fm_pop_simulation_event`: the next [`Efm::next_sim_event`], or false.
    pub unsafe fn ed_fm_pop_simulation_event(&self, out: *mut EdFmSimulationEvent) -> bool {
        if out.is_null() {
            self.trace(
                Export::PopSimulationEvent,
                &[("out", Arg::Null)],
                &ret_bool(false),
                false,
            );
            return false;
        }
        let (ev, p) = self.with(Export::PopSimulationEvent, |t| {
            t.next_sim_event().map(encode_event)
        });
        let args = [("out", Arg::Ptr)];
        match ev {
            Some(ev) => {
                // SAFETY: non-null, and DCS passes a valid `&` [ED header].
                unsafe { out.write(ev) };
                let fields = event_args(&ev);
                let mut o = [("ret", Arg::Bool(1)); 19];
                o[..18].copy_from_slice(&fields);
                self.trace(Export::PopSimulationEvent, &args, &o, p);
                true
            }
            None => {
                self.trace(Export::PopSimulationEvent, &args, &ret_bool(false), p);
                false
            }
        }
    }

    /// `ed_fm_push_simulation_event`.
    pub unsafe fn ed_fm_push_simulation_event(&self, event: *const EdFmSimulationEvent) -> bool {
        if event.is_null() {
            self.trace(
                Export::PushSimulationEvent,
                &[("event", Arg::Null)],
                &ret_bool(false),
                false,
            );
            return false;
        }
        // SAFETY: non-null, and DCS passes a valid `const &` [ED header].
        let ev = unsafe { &*event };
        let decoded = decode_event(ev);
        let (v, p) = self.with(Export::PushSimulationEvent, |t| t.sim_event_in(&decoded));
        self.trace(
            Export::PushSimulationEvent,
            &event_args(ev),
            &ret_bool(v),
            p,
        );
        v
    }

    /// `ed_fm_suspension_feedback`.
    pub unsafe fn ed_fm_suspension_feedback(&self, idx: i32, info: *const EdFmSuspensionInfo) {
        if info.is_null() {
            let args = [("idx", Arg::I32(idx)), ("info", Arg::Null)];
            self.trace(Export::SuspensionFeedback, &args, &[], false);
            return;
        }
        // SAFETY: non-null, and DCS passes a valid pointer [ED header].
        let i = unsafe { info.read() };
        let f = PostFeedback {
            force: from_dcs(i.acting_force[0], i.acting_force[1], i.acting_force[2]),
            point: from_dcs(
                i.acting_force_point[0],
                i.acting_force_point[1],
                i.acting_force_point[2],
            ),
            integrity: i.integrity_factor,
            compression: i.struct_compression,
            wheel_speed: i.wheel_speed_x,
        };
        let p = self
            .with(Export::SuspensionFeedback, |t| t.suspension(idx, &f))
            .1;
        let args = [
            ("idx", Arg::I32(idx)),
            ("acting_force_0", Arg::F64(i.acting_force[0])),
            ("acting_force_1", Arg::F64(i.acting_force[1])),
            ("acting_force_2", Arg::F64(i.acting_force[2])),
            ("acting_force_point_0", Arg::F64(i.acting_force_point[0])),
            ("acting_force_point_1", Arg::F64(i.acting_force_point[1])),
            ("acting_force_point_2", Arg::F64(i.acting_force_point[2])),
            ("integrity_factor", Arg::F64(i.integrity_factor)),
            ("struct_compression", Arg::F64(i.struct_compression)),
            ("wheel_speed_X", Arg::F64(i.wheel_speed_x)),
        ];
        self.trace(Export::SuspensionFeedback, &args, &[], p);
    }

    /// `ed_fm_LERX_vortex_update`: always false.
    #[allow(non_snake_case)]
    pub fn ed_fm_LERX_vortex_update(&self, idx: u32, out: *mut LerxVortex) -> bool {
        let args = [("idx", Arg::U32(idx)), ("out", ptr_arg(out))];
        self.trace(Export::LerxVortexUpdate, &args, &ret_bool(false), false);
        false
    }
}
