//! The probe logs the draw arguments that change between its calls, and in the
//! marker mode writes the marker to every entry.

use std::ffi::CString;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use dcs_efm::fake::{
    DCS_COCKPIT_DRAW_ARG, DCS_DRAW_ARGS, DCS_FIRST_DRAW_ARGS, DCS_SPAWN_VARYING_DRAW_ARGS,
    DCS_TICK_DRAW_ARGS, DRAW_ARGS, DcsSnapshot, FakeDcs, SPAWN_DT,
};
use dcs_efm::replay::{self, Line};
use dcs_efm::{Export, Host, StartKind};
use efm_probe::Probe;
use efm_probe::draw::{DRAW_FUEL_KG, MARKER};

static HOST: Host<Probe> = Host::new();
static LOCK: Mutex<()> = Mutex::new(());

/// The index the test changes. Test value.
const INDEX: usize = 17;
/// The value the test writes there. Test value.
const VALUE: f32 = 0.75;

/// A `D` line's spawn (0-based), frame, export and entries.
type Draw = (usize, u64, Export, Vec<(usize, f32)>);

/// Whether DCS writes draw argument `i` itself, as `FakeDcs` does.
fn dcs_writes(i: usize) -> bool {
    DCS_FIRST_DRAW_ARGS
        .iter()
        .chain(&DCS_DRAW_ARGS)
        .chain(&DCS_SPAWN_VARYING_DRAW_ARGS)
        .map(|&(j, _)| j)
        .chain([DCS_COCKPIT_DRAW_ARG.0])
        .chain(DCS_TICK_DRAW_ARGS)
        .any(|j| j == i)
}

fn install(root: &Path) -> CString {
    let install = root.join("Saved Games/DCS/Mods/aircraft/Probe");
    std::fs::create_dir_all(&install).unwrap();
    CString::new(install.to_str().unwrap()).unwrap()
}

/// The probe's log under `root`, once the writer has written `releases` releases.
fn log(root: &Path, releases: u32) -> String {
    let logs = root.join("Saved Games/DCS/Logs");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let text = std::fs::read_dir(&logs)
            .ok()
            .and_then(|mut d| d.next())
            .and_then(|e| std::fs::read_to_string(e.ok()?.path()).ok())
            .unwrap_or_default();
        let last = text.lines().last().unwrap_or("");
        let done = format!("ed_fm_release={releases}");
        if (last.starts_with("K,") && last.contains(&done)) || Instant::now() > deadline {
            return text;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn draw_args_are_logged_and_marked() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = std::env::temp_dir().join(format!("efm-probe-draw-{}", std::process::id()));
    let install_c = install(&root);
    let snap = DcsSnapshot::AT_REST;

    // Neutral fuel: the probe writes nothing, so only the entries DCS writes are
    // set. After the spawn frame, the test makes the draw calls itself, from the
    // array as DCS left it, so it can change an entry between two frames.
    let mut dcs = FakeDcs::new(&HOST);
    dcs.spawn(&install_c, StartKind::Hot, &snap, 200.0);
    assert!((0..DRAW_ARGS).all(|i| dcs.draw_arg(i) == Some(0.0) || dcs_writes(i)));
    let mut a: [f32; DRAW_ARGS] = core::array::from_fn(|i| dcs.draw_arg(i).unwrap());
    let spawned = a;
    for frame in 0..2 {
        if frame == 1 {
            a[INDEX] = VALUE;
        }
        // SAFETY: the array is live and DRAW_ARGS long.
        unsafe { HOST.ed_fm_set_draw_args_v2(a.as_mut_ptr(), a.len()) };
        HOST.ed_fm_simulate(SPAWN_DT);
    }
    assert!(
        a.iter()
            .enumerate()
            .all(|(i, &v)| v == if i == INDEX { VALUE } else { spawned[i] })
    );
    dcs.release();

    // Marker fuel: every entry holds the marker after a frame.
    let mut dcs = FakeDcs::new(&HOST);
    dcs.spawn(&install_c, StartKind::Hot, &snap, DRAW_FUEL_KG);
    dcs.frame(&snap, SPAWN_DT);
    for i in 0..DRAW_ARGS {
        assert_eq!(dcs.draw_arg(i), Some(MARKER), "{i}");
    }
    dcs.release();

    let text = log(&root, 2);
    std::fs::remove_dir_all(&root).unwrap();
    assert!(!text.contains("\nX,"), "lines were dropped");
    let mut spawn = None::<usize>;
    let mut draws: Vec<Draw> = Vec::new();
    for l in replay::parse(&text).unwrap() {
        match l {
            Line::Header(_) => spawn = Some(spawn.map_or(0, |n| n + 1)),
            Line::DrawArgs {
                frame,
                export,
                entries,
                ..
            } => draws.push((spawn.unwrap(), frame, export, entries)),
            _ => {}
        }
    }
    // In the neutral spawn, after the spawn frame, only the test's change is
    // logged, in the frame of its call: the spawn frame is 0, so the second call
    // after it falls in frame 2. The spawn frame's calls list what DCS wrote.
    let neutral: Vec<&Draw> = draws.iter().filter(|d| d.0 == 0).collect();
    assert!(neutral.iter().all(|d| d.2 == Export::SetDrawArgsV2));
    assert!(
        neutral
            .iter()
            .filter(|d| d.1 == 0)
            .flat_map(|d| &d.3)
            .all(|&(i, _)| dcs_writes(i))
    );
    assert_eq!(
        neutral
            .iter()
            .filter(|d| d.1 > 0)
            .map(|d| (d.1, d.3.clone()))
            .collect::<Vec<_>>(),
        vec![(2, vec![(INDEX, VALUE)])]
    );
    // In the marker spawn, the probe left the marker everywhere, so each call lists
    // only entries DCS wrote over it.
    let marked: Vec<&Draw> = draws.iter().filter(|d| d.0 == 1).collect();
    assert!(!marked.is_empty());
    assert!(
        marked
            .iter()
            .flat_map(|d| &d.3)
            .all(|&(i, _)| dcs_writes(i)),
        "{marked:?}"
    );
}
