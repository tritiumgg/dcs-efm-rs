//! The probe reports its internal fuel: the mission's fuel plus every refueled
//! amount, or plus half of each in the half-report mode.

use std::ffi::CString;
use std::sync::{Mutex, PoisonError};

use dcs_efm::fake::{DcsSnapshot, FakeDcs, SPAWN_DT};
use dcs_efm::{Host, StartKind};
use efm_probe::{Probe, REFUEL_HALF_FUEL_KG};

static HOST: Host<Probe> = Host::new();
/// The tests share [`HOST`], so they run one at a time.
static LOCK: Mutex<()> = Mutex::new(());

/// Mission fuel, kg. Test value.
const MISSION_FUEL: f64 = 50.0;
/// One refuel call's amount, as DCS sent it in a ground-crew refuel [seen in DCS
/// 2.9.34: `fixtures/dcs/refuel.log`].
const STEP: f64 = 2.0;

#[test]
fn internal_fuel_is_the_mission_fuel_plus_every_refuel() {
    let _lock = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let root = std::env::temp_dir().join(format!("efm-probe-fuel-{}", std::process::id()));
    let install = root.join("Saved Games/DCS/Mods/aircraft/Probe");
    std::fs::create_dir_all(&install).unwrap();
    let install_c = CString::new(install.to_str().unwrap()).unwrap();
    let snap = DcsSnapshot::AT_REST;

    let mut dcs = FakeDcs::new(&HOST);
    dcs.spawn(&install_c, StartKind::Cold, &snap, MISSION_FUEL);
    dcs.frame(&snap, SPAWN_DT);
    let h = dcs.host();
    assert_eq!(h.ed_fm_get_internal_fuel(), MISSION_FUEL);
    for n in 1..=75 {
        h.ed_fm_refueling_add_fuel(STEP);
        dcs.frame(&snap, SPAWN_DT);
        assert_eq!(
            h.ed_fm_get_internal_fuel(),
            MISSION_FUEL + STEP * f64::from(n)
        );
    }
    assert_eq!(h.ed_fm_get_internal_fuel(), 200.0);

    // A new spawn reports its own mission fuel.
    dcs.release();
    let mut dcs = FakeDcs::new(&HOST);
    dcs.spawn(&install_c, StartKind::Hot, &snap, 80.0);
    assert_eq!(dcs.host().ed_fm_get_internal_fuel(), 80.0);
    dcs.release();

    // A refuel before DCS sends the mission's fuel counts from 0.
    let h = &HOST;
    // SAFETY: the path is a live C string.
    unsafe { h.ed_fm_configure(c"".as_ptr()) };
    assert_eq!(h.ed_fm_get_internal_fuel(), 0.0);
    h.ed_fm_refueling_add_fuel(STEP);
    assert_eq!(h.ed_fm_get_internal_fuel(), STEP);
    h.ed_fm_release();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn half_report_fuel_adds_half_of_each_refuel() {
    let _lock = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let root = std::env::temp_dir().join(format!("efm-probe-fuel-half-{}", std::process::id()));
    let install = root.join("Saved Games/DCS/Mods/aircraft/Probe");
    std::fs::create_dir_all(&install).unwrap();
    let install_c = CString::new(install.to_str().unwrap()).unwrap();
    let snap = DcsSnapshot::AT_REST;

    // (mission fuel, reported fuel after two refuels): the marker and its tolerance
    // edge arm the half-report mode; past the edge and elsewhere, every kg counts.
    for (fuel, after) in [
        (REFUEL_HALF_FUEL_KG, 62.0),
        (REFUEL_HALF_FUEL_KG + 0.5, 62.5),
        (REFUEL_HALF_FUEL_KG - 0.5, 61.5),
        (REFUEL_HALF_FUEL_KG + 0.6, 64.6),
        (MISSION_FUEL, 54.0),
    ] {
        let mut dcs = FakeDcs::new(&HOST);
        dcs.spawn(&install_c, StartKind::Cold, &snap, fuel);
        dcs.frame(&snap, SPAWN_DT);
        let h = dcs.host();
        assert_eq!(h.ed_fm_get_internal_fuel(), fuel);
        for _ in 0..2 {
            h.ed_fm_refueling_add_fuel(STEP);
            dcs.frame(&snap, SPAWN_DT);
        }
        let got = h.ed_fm_get_internal_fuel();
        assert!(
            (got - after).abs() < 1e-9,
            "mission fuel {fuel}: {got}, not {after}"
        );
        dcs.release();
    }
    let _ = std::fs::remove_dir_all(&root);
}
