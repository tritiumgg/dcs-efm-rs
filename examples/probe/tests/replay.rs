//! A probe log replayed into a second `Host<Probe>` logs the same calls.
//!
//! The probe's counters and log file are per process, so the replay runs in a child
//! process: this test binary run again, with `REPLAY_LOG` naming the log to replay.

use std::ffi::{CString, c_char};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::null_mut;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use dcs_efm::abi::{
    AtmoCloudsAndPrecipitation, EdDrawArgument, EdFmSimulationEvent, EdFmSuspensionInfo,
    LerxVortex, WindVectorField, WindVectorFieldComponent, WndvfSpace,
};
use dcs_efm::fake::{DcsSnapshot, FakeDcs};
use dcs_efm::replay::{Line, Value};
use dcs_efm::{CallRecord, DcsConfig, Efm, Export, Host, StartKind};
use efm_probe::Probe;
use efm_probe::format::{Schemas, Stamp};

static HOST: Host<Probe> = Host::new();

const SPAWNS: [StartKind; 3] = [StartKind::Cold, StartKind::Hot, StartKind::HotInAir];
const FRAMES: usize = 50;
const ENV: &str = "REPLAY_LOG";
const TEST: &str = "a_replayed_log_logs_the_same_calls";
/// Where the child's probe writes, under its `%USERPROFILE%`.
const CHILD_LOGS: &str = "Saved Games/DCS/Logs";

/// Waits for the probe's log in `logs` to end with the `K` line written after the
/// `releases`th `ed_fm_release`.
fn read_log(logs: &Path, releases: usize) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    let done = format!("ed_fm_release={releases}");
    loop {
        let text = std::fs::read_dir(logs)
            .ok()
            .and_then(|mut d| d.next())
            .and_then(|e| std::fs::read_to_string(e.ok()?.path()).ok())
            .unwrap_or_default();
        let last = text.lines().last().unwrap_or("");
        if (last.starts_with("K,") && last.contains(&done)) || Instant::now() > deadline {
            return text;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The logged calls without `seq` and `t_ns`, one line each, with each value's name.
fn calls(log: &str) -> Vec<String> {
    let text = |v: &Value| match v {
        Value::Null => "~".to_owned(),
        Value::Ptr => "*".to_owned(),
        Value::Text(b) => String::from_utf8_lossy(b).into_owned(),
    };
    let pairs = |l: &[(String, Value)]| {
        l.iter()
            .map(|(n, v)| format!(",{n}={}", text(v)))
            .collect::<String>()
    };
    dcs_efm::replay::parse(log)
        .unwrap()
        .into_iter()
        .filter_map(|l| match l {
            Line::Call(c) => Some(format!(
                "C,{},{},{}{},|{}",
                c.frame,
                c.thread,
                c.export.name(),
                pairs(&c.args),
                pairs(&c.out)
            )),
            _ => None,
        })
        .collect()
}

/// Replays `log`, then waits until the probe's writer has written the whole replay,
/// since the writer thread does not outlive the process.
fn child(log: &Path) {
    let text = std::fs::read_to_string(log).unwrap();
    let n = dcs_efm::replay::replay(&HOST, &text).unwrap();
    assert_eq!(n, calls(&text).len());
    let home = std::env::var_os("USERPROFILE").unwrap();
    let written = read_log(&Path::new(&home).join(CHILD_LOGS), SPAWNS.len());
    assert_eq!(calls(&written).len(), n);
}

/// Removes a folder when dropped, so a failed assert leaves nothing behind.
struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_replayed_log_logs_the_same_calls() {
    if let Some(log) = std::env::var_os(ENV) {
        return child(Path::new(&log));
    }
    let base =
        TempDir(std::env::temp_dir().join(format!("efm-probe-replay-{}", std::process::id())));
    let first = base.0.join("first");
    let second = base.0.join("second");
    std::fs::create_dir_all(&second).unwrap();
    let install = first.join("Mods/aircraft/Probe");
    std::fs::create_dir_all(&install).unwrap();
    let install_c = CString::new(install.to_str().unwrap()).unwrap();

    let mut dcs = FakeDcs::new(&HOST);
    let mut snap = DcsSnapshot::AT_REST;
    for (k, kind) in SPAWNS.into_iter().enumerate() {
        snap.world[1] = [30.0, -0.5, 1e-7];
        snap.body_angles = [0.1, -0.0, f64::NAN, 0.02, -0.03];
        dcs.spawn(&install_c, kind, &snap, 100.0 + k as f64);
        for i in 0..FRAMES {
            if i % 10 == 0 {
                dcs.command(2001 + k as i32, i as f32 / 50.0);
            }
            snap.world[2][0] = i as f64 * 0.1;
            dcs.frame(&snap, 0.006);
        }
        dcs.release();
    }
    let original = read_log(&first.join("Logs"), SPAWNS.len());
    // The install path keeps only its part from the last `\Mods\` on, in every line.
    assert!(!original.contains(base.0.to_str().unwrap()));
    let paths: Vec<String> = calls(&original)
        .into_iter()
        .filter(|l| l.contains(",ed_fm_set_plugin_data_install_path,"))
        .collect();
    assert_eq!(paths.len(), SPAWNS.len() - 1);
    for l in paths {
        assert!(l.ends_with(",path=/Mods/aircraft/Probe,|"), "{l}");
    }
    let log_file = base.0.join("original.log");
    std::fs::write(&log_file, &original).unwrap();

    // The first install path came before the first configure and is not in the log,
    // so the child's probe writes to its `%USERPROFILE%` fallback.
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", TEST, "--test-threads=1"])
        .env(ENV, &log_file)
        .env("USERPROFILE", &second)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let replayed = read_log(&second.join(CHILD_LOGS), SPAWNS.len());

    let (a, b) = (calls(&original), calls(&replayed));
    assert_eq!(
        a.iter().filter(|l| l.contains(",ed_fm_simulate,")).count(),
        SPAWNS.len() * (FRAMES + 1)
    );
    for e in [
        "ed_fm_cold_start",
        "ed_fm_hot_start",
        "ed_fm_hot_start_in_air",
    ] {
        assert_eq!(
            a.iter().filter(|l| l.contains(&format!(",{e},"))).count(),
            1
        );
    }
    assert_eq!(a.len(), b.len());
    for (x, y) in a.iter().zip(&b) {
        assert_eq!(x, y);
    }
}

// ---- Every export ----

/// Logs each call in the probe's format, into `LOG`, with no sampling.
struct Logger;

static LOG: Mutex<String> = Mutex::new(String::new());
static SCHEMAS: Mutex<Schemas> = Mutex::new(Schemas::new());
static LOGGER: Host<Logger> = Host::new();

impl Efm for Logger {
    fn configure(_cfg: &DcsConfig<'_>) -> Self {
        Logger
    }
    fn trace(rec: &CallRecord<'_>) {
        let stamp = Stamp {
            seq: 0,
            t_ns: 0,
            frame: 0,
            thread: 1,
        };
        SCHEMAS
            .lock()
            .unwrap()
            .write_call(&mut *LOG.lock().unwrap(), stamp, rec)
            .unwrap();
    }
}

/// Calls every export at least once, with non-null and null pointer forms.
#[allow(clippy::too_many_lines)]
fn call_every_export(h: &Host<Logger>) {
    let n = null_mut::<f64>();
    let mut v = [1.5f64; 15];
    let p: [*mut f64; 15] = core::array::from_fn(|i| &raw mut v[i]);
    let mut draw = [EdDrawArgument { f: 0.0 }; 4];
    let mut draw2 = [0.0f32; 4];
    let mut buf = [0 as c_char; 16];
    let mut points = [WindVectorFieldComponent::default(); 2];
    let mut wind = WindVectorField {
        field: points.as_mut_ptr(),
        field_points_count: 2,
        field_point_size_in_bytes: 48,
        space: WndvfSpace::IN_WORLD_SPACE,
    };
    let mut ev = EdFmSimulationEvent::ZERO;
    ev.event_type = 2;
    ev.event_message[..5].copy_from_slice(b"a,b=c");
    ev.event_params[0] = 3.0;
    ev.event_params[1] = -0.0;
    ev.event_params[15] = 0.25;
    let post = EdFmSuspensionInfo {
        acting_force: [1.0, 2.0, 3.0],
        acting_force_point: [-1.0, 0.5, 1e-7],
        integrity_factor: 0.9,
        struct_compression: 0.1,
        wheel_speed_x: 3.0,
    };
    let clouds = AtmoCloudsAndPrecipitation {
        density: 0.25,
        precipitation: -1.0,
    };
    let mut lerx = LerxVortex {
        opacity: 0.0,
        explosion_start: 0.0,
        spline: null_mut(),
        spline_points_count: 0,
        spline_point_size_in_bytes: 0,
        version: 0,
    };
    // SAFETY: every pointer is null or points to a live local of the right size.
    unsafe {
        h.ed_fm_set_plugin_data_install_path(c"\\Mods\\aircraft\\P,1".as_ptr());
        h.ed_fm_set_plugin_data_install_path(core::ptr::null());
        h.ed_fm_configure(c"a=b|c".as_ptr());
        h.ed_fm_add_local_force(p[0], p[1], p[2], p[3], p[4], n);
        h.ed_fm_add_global_force(p[0], p[1], p[2], p[3], p[4], p[5]);
        h.ed_fm_add_local_force_component(p[0], p[1], p[2], p[3], p[4], p[5]);
        h.ed_fm_add_global_force_component(p[0], p[1], p[2], p[3], p[4], n);
        h.ed_fm_add_local_moment(p[0], p[1], p[2]);
        h.ed_fm_add_global_moment(p[0], n, p[2]);
        h.ed_fm_add_local_moment_component(p[0], p[1], p[2]);
        h.ed_fm_add_global_moment_component(p[0], p[1], n);
        h.ed_fm_set_surface(1.0, 2.0, 3, 0.0, 1.0, -0.0);
        h.ed_fm_set_atmosphere(1.0, 288.15, 340.0, 1.225, 101_325.0, f64::NAN, 0.5, -0.5);
        h.ed_fm_set_clouds_density(&clouds);
        h.ed_fm_set_clouds_density(core::ptr::null());
        h.ed_fm_wind_vector_field_update_request(&mut wind);
        h.ed_fm_wind_vector_field_update_request(null_mut());
        h.ed_fm_wind_vector_field_done();
        h.ed_fm_set_current_mass_state(1000.0, 0.1, 0.2, 0.3, 1.0, 2.0, 3.0);
        h.ed_fm_set_current_state(
            0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 13.0, 14.0, 0.0,
            0.0, 0.0, 1.0,
        );
        h.ed_fm_set_current_state_body_axis(
            0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 13.0, 14.0, 0.1,
            0.2, 0.3, 0.4, -0.5,
        );
        h.ed_fm_set_command(2001, -1.0);
        h.ed_fm_change_mass(p[0], p[1], p[2], p[3], p[4], p[5], p[6]);
        h.ed_fm_change_mass(p[0], n, p[2], p[3], p[4], p[5], p[6]);
        h.ed_fm_set_internal_fuel(100.0);
        h.ed_fm_get_internal_fuel();
        h.ed_fm_set_external_fuel(2, 50.0, 1.0, -2.0, 3.0);
        h.ed_fm_get_external_fuel();
        h.ed_fm_refueling_add_fuel(5.0);
        h.ed_fm_set_draw_args_v2(draw2.as_mut_ptr(), draw2.len());
        h.ed_fm_set_draw_args_v2(null_mut(), 7);
        h.ed_fm_set_fc3_cockpit_draw_args_v2(draw2.as_mut_ptr(), draw2.len());
        h.ed_fm_set_draw_args(draw.as_mut_ptr(), draw.len());
        h.ed_fm_set_fc3_cockpit_draw_args(draw.as_mut_ptr(), draw.len());
        h.ed_fm_set_fc3_cockpit_draw_args(null_mut(), 0);
        h.ed_fm_get_shake_amplitude();
        h.ed_fm_get_param(8);
        h.ed_fm_cold_start();
        h.ed_fm_hot_start();
        h.ed_fm_hot_start_in_air();
        h.ed_fm_make_balance(
            p[0], p[1], p[2], p[3], p[4], p[5], p[6], p[7], p[8], p[9], p[10], p[11], p[12], p[13],
            p[14],
        );
        h.ed_fm_make_balance(
            p[0], p[1], p[2], p[3], p[4], p[5], p[6], p[7], p[8], p[9], p[10], p[11], n, p[13],
            p[14],
        );
        h.ed_fm_enable_debug_info();
        h.ed_fm_debug_watch(1, buf.as_mut_ptr(), buf.len());
        h.ed_fm_debug_watch(2, null_mut(), 16);
        h.ed_fm_on_planned_failure(c"engine%fire".as_ptr());
        h.ed_fm_on_planned_failure(core::ptr::null());
        h.ed_fm_on_damage(7, 0.5);
        h.ed_fm_repair();
        h.ed_fm_need_to_be_repaired();
        h.ed_fm_set_immortal(1);
        h.ed_fm_unlimited_fuel(0);
        h.ed_fm_set_easy_flight(2);
        h.ed_fm_set_property_numeric(c"n~*".as_ptr(), 0.5);
        h.ed_fm_set_property_numeric(core::ptr::null(), 0.5);
        h.ed_fm_set_property_string(c"livery".as_ptr(), c"\x01\x7f\xc3\xa9".as_ptr());
        h.ed_fm_set_property_string(c"livery".as_ptr(), core::ptr::null());
        h.ed_fm_pop_simulation_event(&mut ev);
        h.ed_fm_pop_simulation_event(null_mut());
        h.ed_fm_push_simulation_event(&ev);
        h.ed_fm_push_simulation_event(core::ptr::null());
        h.ed_fm_suspension_feedback(1, &post);
        h.ed_fm_suspension_feedback(2, core::ptr::null());
        h.ed_fm_LERX_vortex_update(0, &mut lerx);
        h.ed_fm_LERX_vortex_update(1, null_mut());
        h.ed_fm_simulate(0.006);
        h.ed_fm_release();
    }
}

#[test]
fn every_export_replays_with_the_same_inputs() {
    let _ = std::mem::take(&mut *LOG.lock().unwrap());
    *SCHEMAS.lock().unwrap() = Schemas::new();
    call_every_export(&LOGGER);
    let original = std::mem::take(&mut *LOG.lock().unwrap());
    let logged = calls(&original);
    for e in Export::ALL {
        assert!(
            logged
                .iter()
                .any(|l| l.contains(&format!(",{},", e.name()))),
            "{} not called",
            e.name()
        );
    }
    // The replay's log defines its schemas again, in the same order.
    *SCHEMAS.lock().unwrap() = Schemas::new();
    let n = dcs_efm::replay::replay(&LOGGER, &original).unwrap();
    let replayed = std::mem::take(&mut *LOG.lock().unwrap());
    assert_eq!(n, logged.len());
    let (a, b): (Vec<&str>, Vec<&str>) = (original.lines().collect(), replayed.lines().collect());
    assert_eq!(a.len(), b.len());
    for (x, y) in a.iter().zip(&b) {
        assert_eq!(x, y);
    }
}
