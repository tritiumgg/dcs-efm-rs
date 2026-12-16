//! `RecordingEfm`: each raw call becomes the right typed call, axes converted.

use std::sync::Mutex;

use dcs_efm::fake::{DcsSnapshot, FakeDcs};
use dcs_efm::{
    Atmosphere, BalanceState, BodyState, Clouds, Command, DcsConfig, DebugText, DrawArgs, Efm,
    FmParam, Host, Loads, MassChange, MassState, PostFeedback, Quat, SimEvent, SimEventIn,
    SimEventOut, StartKind, Surface, Vec3, WorldState, abi,
};

#[derive(Debug, Clone, PartialEq)]
enum Call {
    Configure(Option<String>, Option<String>),
    Start(StartKind),
    Balance(BalanceState),
    World(WorldState),
    Body(BodyState),
    Mass(MassState),
    Atmosphere(Atmosphere),
    Surface(Surface),
    Clouds(Clouds),
    Command(Command),
    Simulate(f64),
    NextMassChange,
    Param(u32),
    DrawArgs(usize, bool),
    Fc3DrawArgs(usize, bool),
    Shake,
    SetInternalFuel(f64),
    InternalFuel,
    SetExternalFuel(i32, f64, Vec3),
    ExternalFuel,
    Suspension(i32, PostFeedback),
    Damage(i32, f64),
    Repair,
    NeedsRepair,
    NextSimEvent,
    SimEventIn(String),
    Event(String),
    DebugInfo,
    DebugWatch(i32),
}

struct RecordingEfm {
    mass_changes: Vec<MassChange>,
    fuel: f64,
}

/// One host per test file is enough because tests share `CALLS` behind `LOCK`.
static LOCK: Mutex<()> = Mutex::new(());
static CALLS: Mutex<Vec<Call>> = Mutex::new(Vec::new());

fn log(c: Call) {
    CALLS.lock().unwrap().push(c);
}

fn take() -> Vec<Call> {
    std::mem::take(&mut *CALLS.lock().unwrap())
}

impl Efm for RecordingEfm {
    fn configure(cfg: &DcsConfig<'_>) -> Self {
        log(Call::Configure(
            cfg.cfg_path().map(str::to_owned),
            cfg.install_path().map(str::to_owned),
        ));
        RecordingEfm {
            mass_changes: vec![
                MassChange {
                    delta_mass: 10.0,
                    pos_body: Vec3::new(1.0, 2.0, 3.0),
                    inertia: Vec3::new(4.0, 5.0, 6.0),
                },
                MassChange {
                    delta_mass: 20.0,
                    pos_body: Vec3::ZERO,
                    inertia: Vec3::ZERO,
                },
            ],
            fuel: 0.0,
        }
    }
    fn start(&mut self, kind: StartKind) {
        log(Call::Start(kind));
    }
    fn balance(&mut self, s: &mut BalanceState) -> bool {
        log(Call::Balance(*s));
        s.velocity_ned = Vec3::new(30.0, 4.0, -1.0);
        s.pitch = 0.1;
        s.roll = 0.2;
        s.yaw = 0.3;
        true
    }
    fn set_world_state(&mut self, s: &WorldState) {
        log(Call::World(*s));
    }
    fn set_body_state(&mut self, s: &BodyState) {
        log(Call::Body(*s));
    }
    fn set_mass_state(&mut self, m: &MassState) {
        log(Call::Mass(*m));
    }
    fn set_atmosphere(&mut self, a: &Atmosphere) {
        log(Call::Atmosphere(*a));
    }
    fn set_surface(&mut self, s: &Surface) {
        log(Call::Surface(*s));
    }
    fn set_clouds(&mut self, c: &Clouds) {
        log(Call::Clouds(*c));
    }
    fn command(&mut self, c: Command) {
        log(Call::Command(c));
    }
    fn simulate(&mut self, dt: f64) -> Loads {
        log(Call::Simulate(dt));
        Loads {
            force: Vec3::new(100.0, 200.0, -300.0),
            moment: Vec3::new(1.0, 2.0, 3.0),
        }
    }
    fn next_mass_change(&mut self) -> Option<MassChange> {
        log(Call::NextMassChange);
        if self.mass_changes.is_empty() {
            None
        } else {
            Some(self.mass_changes.remove(0))
        }
    }
    fn param(&self, p: FmParam) -> f64 {
        log(Call::Param(p.0));
        f64::from(p.0) * 0.5
    }
    fn draw_args(&self, out: &mut DrawArgs<'_>) {
        log(Call::DrawArgs(out.len(), out.is_v2()));
        out.set(1, 0.75);
    }
    fn fc3_cockpit_draw_args(&self, out: &mut DrawArgs<'_>) {
        log(Call::Fc3DrawArgs(out.len(), out.is_v2()));
    }
    fn shake_amplitude(&self) -> f64 {
        log(Call::Shake);
        0.25
    }
    fn set_internal_fuel(&mut self, kg: f64) {
        log(Call::SetInternalFuel(kg));
        self.fuel = kg;
    }
    fn internal_fuel(&self) -> f64 {
        log(Call::InternalFuel);
        self.fuel
    }
    fn set_external_fuel(&mut self, station: i32, kg: f64, pos_body: Vec3) {
        log(Call::SetExternalFuel(station, kg, pos_body));
    }
    fn external_fuel(&self) -> f64 {
        log(Call::ExternalFuel);
        7.0
    }
    fn suspension(&mut self, post: i32, f: &PostFeedback) {
        log(Call::Suspension(post, *f));
    }
    fn damage(&mut self, element: i32, integrity: f64) {
        log(Call::Damage(element, integrity));
    }
    fn repair(&mut self) {
        log(Call::Repair);
    }
    fn needs_repair(&self) -> bool {
        log(Call::NeedsRepair);
        true
    }
    fn next_sim_event(&mut self) -> Option<SimEventOut<'_>> {
        log(Call::NextSimEvent);
        None
    }
    fn sim_event_in(&mut self, e: &SimEventIn<'_>) -> bool {
        log(Call::SimEventIn(format!("{e:?}")));
        true
    }
    fn event(&mut self, e: SimEvent<'_>) {
        log(Call::Event(format!("{e:?}")));
    }
    fn debug_info(&self) -> bool {
        log(Call::DebugInfo);
        true
    }
    fn debug_watch(&self, level: i32, out: &mut DebugText<'_>) {
        log(Call::DebugWatch(level));
        use core::fmt::Write;
        let _ = write!(out, "level {level}");
    }
}

static HOST: Host<RecordingEfm> = Host::new();

fn configured() -> std::sync::MutexGuard<'static, ()> {
    let g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    unsafe {
        HOST.ed_fm_set_plugin_data_install_path(
            c"C:\\Saved Games\\DCS\\Mods\\aircraft\\T".as_ptr(),
        );
        HOST.ed_fm_configure(c"cfg.lua".as_ptr());
    }
    take();
    g
}

#[test]
fn configure_passes_both_paths() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    take();
    unsafe {
        HOST.ed_fm_set_plugin_data_install_path(c"C:\\Mods\\T".as_ptr());
        HOST.ed_fm_configure(c"cfg.lua".as_ptr());
    }
    assert_eq!(
        take(),
        vec![Call::Configure(
            Some("cfg.lua".into()),
            Some("C:\\Mods\\T".into())
        )]
    );
}

#[test]
fn state_calls_convert_axes() {
    let _g = configured();
    HOST.ed_fm_set_current_state(
        1.0, 2.0, 3.0, // accel
        4.0, 5.0, 6.0, // velocity
        7.0, 8.0, 9.0, // position
        0.1, 0.2, 0.3, // angular accel
        0.0, 0.0, 0.5, // angular rate: about DCS z
        0.0, 0.0, 0.0, 1.0,
    );
    HOST.ed_fm_set_current_state_body_axis(
        1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 0.1, 0.2, 0.3, 0.0, 0.0, 0.4, 9.0, 9.0, 9.0,
        0.05, -0.02,
    );
    HOST.ed_fm_set_current_mass_state(500.0, 0.1, 0.2, 0.3, 10.0, 20.0, 30.0);
    HOST.ed_fm_set_atmosphere(100.0, 280.0, 335.0, 1.1, 99_000.0, 1.0, 2.0, 3.0);
    HOST.ed_fm_set_surface(5.0, 6.0, 2, 0.0, 1.0, 0.0);
    assert_eq!(
        take(),
        vec![
            Call::World(WorldState {
                position_ned: Vec3::new(7.0, 9.0, -8.0),
                velocity_ned: Vec3::new(4.0, 6.0, -5.0),
                accel_ned: Vec3::new(1.0, 3.0, -2.0),
                angular_rate_ned: Vec3::new(0.0, 0.5, -0.0),
                angular_accel_ned: Vec3::new(0.1, 0.3, -0.2),
                attitude: Quat::new(1.0, 0.0, 0.0, -0.0),
            }),
            Call::Body(BodyState {
                velocity: Vec3::new(4.0, 6.0, -5.0),
                accel: Vec3::new(1.0, 3.0, -2.0),
                wind: Vec3::new(7.0, 9.0, -8.0),
                rate: Vec3::new(0.0, 0.4, -0.0),
                angular_accel: Vec3::new(0.1, 0.3, -0.2),
                aoa: 0.05,
                aos: -0.02,
            }),
            Call::Mass(MassState {
                mass: 500.0,
                cg_body: Vec3::new(0.1, 0.3, -0.2),
                inertia: Vec3::new(10.0, 30.0, 20.0),
            }),
            Call::Atmosphere(Atmosphere {
                altitude: 100.0,
                temperature: 280.0,
                speed_of_sound: 335.0,
                density: 1.1,
                pressure: 99_000.0,
                wind_ned: Vec3::new(1.0, 3.0, -2.0),
            }),
            Call::Surface(Surface {
                height: 5.0,
                height_with_objects: 6.0,
                surface_type: 2,
                normal_ned: Vec3::new(0.0, 0.0, -1.0),
            }),
        ]
    );
}

#[test]
fn loads_go_back_in_dcs_axes_at_the_cg() {
    let _g = configured();
    HOST.ed_fm_set_current_mass_state(500.0, 0.1, 0.2, 0.3, 1.0, 1.0, 1.0);
    HOST.ed_fm_simulate(0.006);
    let mut f = [9.0f64; 6];
    let mut m = [9.0f64; 3];
    let p: [*mut f64; 6] = core::array::from_fn(|i| &raw mut f[i]);
    let q: [*mut f64; 3] = core::array::from_fn(|i| &raw mut m[i]);
    let comp = unsafe {
        HOST.ed_fm_add_local_force(p[0], p[1], p[2], p[3], p[4], p[5]);
        HOST.ed_fm_add_local_moment(q[0], q[1], q[2]);
        HOST.ed_fm_add_local_force_component(p[0], p[1], p[2], p[3], p[4], p[5])
            || HOST.ed_fm_add_local_moment_component(q[0], q[1], q[2])
            || HOST.ed_fm_add_global_force_component(p[0], p[1], p[2], p[3], p[4], p[5])
            || HOST.ed_fm_add_global_moment_component(q[0], q[1], q[2])
    };
    assert!(!comp);
    // Force (100, 200, -300) aerospace is (100, 300, 200) in DCS; CG as DCS gave it.
    assert_eq!(f, [100.0, 300.0, 200.0, 0.1, 0.2, 0.3]);
    assert_eq!(m, [1.0, -3.0, 2.0]);
    unsafe {
        HOST.ed_fm_add_global_force(p[0], p[1], p[2], p[3], p[4], p[5]);
        HOST.ed_fm_add_global_moment(q[0], q[1], q[2]);
    }
    assert_eq!(f, [0.0; 6]);
    assert_eq!(m, [0.0; 3]);
    let calls = take();
    assert_eq!(calls[1], Call::Simulate(0.006));
}

#[test]
fn change_mass_loop_answers_true_while_the_efm_has_changes() {
    let _g = configured();
    let mut v = [0.0f64; 7];
    let p: [*mut f64; 7] = core::array::from_fn(|i| &raw mut v[i]);
    let call = || unsafe { HOST.ed_fm_change_mass(p[0], p[1], p[2], p[3], p[4], p[5], p[6]) };
    assert!(call());
    // pos (1, 2, 3) aerospace -> (1, -3, 2) DCS; inertia (4, 5, 6) -> (4, 6, 5).
    assert_eq!(v, [10.0, 1.0, -3.0, 2.0, 4.0, 6.0, 5.0]);
    assert!(call());
    assert_eq!(v[0], 20.0);
    assert!(!call());
    assert!(!call());
    assert_eq!(take(), vec![Call::NextMassChange; 4]);
}

#[test]
fn balance_converts_in_and_out() {
    let _g = configured();
    let mut v = [0.0f64; 15];
    v[3] = 50.0; // DCS world vx (north)
    v[12] = 0.5; // DCS yaw
    let p: [*mut f64; 15] = core::array::from_fn(|i| &raw mut v[i]);
    let ok = unsafe {
        HOST.ed_fm_make_balance(
            p[0], p[1], p[2], p[3], p[4], p[5], p[6], p[7], p[8], p[9], p[10], p[11], p[12], p[13],
            p[14],
        )
    };
    assert!(ok);
    let calls = take();
    let Call::Balance(b) = calls[0] else {
        panic!("{calls:?}")
    };
    assert_eq!(b.velocity_ned, Vec3::new(50.0, 0.0, -0.0));
    assert_eq!(b.yaw, -0.5);
    // Written back: velocity NED (30, 4, -1) is DCS (30, 1, 4); heading 0.3 is yaw -0.3.
    assert_eq!(&v[3..6], &[30.0, 1.0, 4.0]);
    assert_eq!(&v[12..15], &[-0.3, 0.1, 0.2]);
}

#[test]
fn every_other_call_reaches_its_typed_method() {
    let _g = configured();
    let h = &HOST;
    h.ed_fm_cold_start();
    h.ed_fm_hot_start();
    h.ed_fm_hot_start_in_air();
    h.ed_fm_set_command(2001, -0.5);
    assert_eq!(h.ed_fm_get_param(103), 51.5);
    let mut d1 = [abi::EdDrawArgument { f: 0.0 }; 3];
    let mut d2 = [0.0f32; 4];
    unsafe {
        h.ed_fm_set_draw_args(d1.as_mut_ptr(), d1.len());
        h.ed_fm_set_draw_args_v2(d2.as_mut_ptr(), d2.len());
        h.ed_fm_set_fc3_cockpit_draw_args(d1.as_mut_ptr(), d1.len());
        h.ed_fm_set_fc3_cockpit_draw_args_v2(d2.as_mut_ptr(), d2.len());
        h.ed_fm_set_draw_args(core::ptr::null_mut(), 5);
    }
    assert_eq!(unsafe { d1[1].f }, 0.75);
    assert_eq!(d2[1], 0.75);
    assert_eq!(h.ed_fm_get_shake_amplitude(), 0.25);
    h.ed_fm_set_internal_fuel(40.0);
    h.ed_fm_refueling_add_fuel(2.0);
    assert_eq!(h.ed_fm_get_internal_fuel(), 42.0);
    h.ed_fm_set_external_fuel(3, 9.0, 1.0, 2.0, 3.0);
    assert_eq!(h.ed_fm_get_external_fuel(), 7.0);
    let info = abi::EdFmSuspensionInfo {
        acting_force: [0.0, 1000.0, 0.0],
        acting_force_point: [1.0, -1.0, 0.5],
        integrity_factor: 1.0,
        struct_compression: 0.1,
        wheel_speed_x: 0.0,
    };
    unsafe { h.ed_fm_suspension_feedback(2, &info) };
    h.ed_fm_on_damage(5, 0.5);
    h.ed_fm_repair();
    assert!(h.ed_fm_need_to_be_repaired());
    let mut ev = abi::EdFmSimulationEvent::ZERO;
    assert!(!unsafe { h.ed_fm_pop_simulation_event(&mut ev) });
    let mut fire = abi::EdFmSimulationEvent::ZERO;
    fire.event_type = abi::ED_FM_EVENT_FIRE;
    fire.event_params[1..4].copy_from_slice(&[1.0, 2.0, 3.0]);
    assert!(unsafe { h.ed_fm_push_simulation_event(&fire) });
    h.ed_fm_set_immortal(2);
    h.ed_fm_unlimited_fuel(0);
    h.ed_fm_set_easy_flight(1);
    unsafe {
        h.ed_fm_on_planned_failure(c"engine".as_ptr());
        h.ed_fm_set_property_numeric(c"n".as_ptr(), 1.5);
        h.ed_fm_set_property_string(c"livery".as_ptr(), c"x".as_ptr());
        h.ed_fm_set_property_string(c"livery".as_ptr(), core::ptr::null());
    }
    assert!(h.ed_fm_enable_debug_info());
    let mut buf = [0x55 as core::ffi::c_char; 16];
    let n = unsafe { h.ed_fm_debug_watch(1, buf.as_mut_ptr(), buf.len()) };
    assert_eq!(n, 7);
    assert_eq!(buf[7], 0);
    let clouds = abi::AtmoCloudsAndPrecipitation {
        density: 0.5,
        precipitation: -1.0,
    };
    unsafe { h.ed_fm_set_clouds_density(&clouds) };

    assert_eq!(
        take(),
        vec![
            Call::Start(StartKind::Cold),
            Call::Start(StartKind::Hot),
            Call::Start(StartKind::HotInAir),
            Call::Command(Command {
                id: 2001,
                value: -0.5
            }),
            Call::Param(103),
            Call::DrawArgs(3, false),
            Call::DrawArgs(4, true),
            Call::Fc3DrawArgs(3, false),
            Call::Fc3DrawArgs(4, true),
            Call::Shake,
            Call::SetInternalFuel(40.0),
            Call::InternalFuel,
            Call::SetInternalFuel(42.0),
            Call::InternalFuel,
            Call::SetExternalFuel(3, 9.0, Vec3::new(1.0, 3.0, -2.0)),
            Call::ExternalFuel,
            Call::Suspension(
                2,
                PostFeedback {
                    force: Vec3::new(0.0, 0.0, -1000.0),
                    point: Vec3::new(1.0, 0.5, 1.0),
                    integrity: 1.0,
                    compression: 0.1,
                    wheel_speed: 0.0,
                }
            ),
            Call::Damage(5, 0.5),
            Call::Repair,
            Call::NeedsRepair,
            Call::NextSimEvent,
            Call::SimEventIn(
                "Fire { handle: 0.0, origin_body: Vec3 { x: 1.0, y: 3.0, z: -2.0 }, \
                 direction_body: Vec3 { x: 0.0, y: 0.0, z: -0.0 }, speed: 0.0, scale: 0.0 }"
                    .into()
            ),
            Call::Event("Immortal(true)".into()),
            Call::Event("UnlimitedFuel(false)".into()),
            Call::Event("EasyFlight(true)".into()),
            Call::Event("PlannedFailure(\"engine\")".into()),
            Call::Event("PropertyNumeric(\"n\", 1.5)".into()),
            Call::Event("PropertyString(\"livery\", \"x\")".into()),
            Call::DebugInfo,
            Call::DebugWatch(1),
            Call::Clouds(Clouds {
                density: Some(0.5),
                precipitation: None
            }),
        ]
    );
}

#[test]
fn null_pointers_get_neutral_answers() {
    let _g = configured();
    let n = core::ptr::null_mut::<f64>();
    let h = &HOST;
    unsafe {
        h.ed_fm_add_local_force(n, n, n, n, n, n);
        assert!(!h.ed_fm_change_mass(n, n, n, n, n, n, n));
        assert!(!h.ed_fm_make_balance(n, n, n, n, n, n, n, n, n, n, n, n, n, n, n));
        assert!(!h.ed_fm_pop_simulation_event(core::ptr::null_mut()));
        assert!(!h.ed_fm_push_simulation_event(core::ptr::null()));
        h.ed_fm_suspension_feedback(0, core::ptr::null());
        h.ed_fm_set_clouds_density(core::ptr::null());
        h.ed_fm_wind_vector_field_update_request(core::ptr::null_mut());
        assert_eq!(h.ed_fm_debug_watch(0, core::ptr::null_mut(), 10), 0);
        h.ed_fm_on_planned_failure(core::ptr::null());
        h.ed_fm_set_property_numeric(core::ptr::null(), 1.0);
        h.ed_fm_configure(core::ptr::null());
    }
    assert_eq!(
        take(),
        vec![Call::Configure(
            None,
            Some("C:\\Saved Games\\DCS\\Mods\\aircraft\\T".into())
        )]
    );
}

#[test]
fn fake_dcs_runs_a_hot_spawn_and_frames() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    take();
    let mut dcs = FakeDcs::new(&HOST);
    dcs.cfg_path = c"test.cfg";
    assert!(
        dcs.spawn(c"C:\\Mods\\T", StartKind::Hot, &DcsSnapshot::AT_REST, 100.0)
            .is_none()
    );
    let first = dcs.frame(&DcsSnapshot::AT_REST, 0.006);
    // The two mass changes went out at spawn. The spawn frame ended with the first
    // simulate, so the first frame after it reads that step's loads.
    assert_eq!(first.mass_change_count, 0);
    assert_eq!(first.force, [100.0, 300.0, 200.0, 0.0, 0.0, 0.0]);
    let second = dcs.frame(&DcsSnapshot::AT_REST, 0.006);
    assert_eq!(second.force[..3], [100.0, 300.0, 200.0]);
    assert_eq!(second.shake, 0.25);
    let calls = take();
    assert_eq!(
        calls[0],
        Call::Configure(Some("test.cfg".into()), Some("C:\\Mods\\T".into()))
    );
    assert_eq!(
        calls.iter().filter(|c| **c == Call::NextMassChange).count(),
        3 + 2
    );
    dcs.release();
    assert!(!HOST.has_instance());
}

#[test]
fn fake_dcs_air_start_balances() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut dcs = FakeDcs::new(&HOST);
    let (ok, v) = dcs
        .spawn(
            c"C:\\Mods\\T",
            StartKind::HotInAir,
            &DcsSnapshot::AT_REST,
            0.0,
        )
        .unwrap();
    assert!(ok);
    assert_eq!(&v[3..6], &[30.0, 1.0, 4.0]);
    take();
}
