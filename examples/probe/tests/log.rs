//! The probe, driven in-process by `FakeDcs`, writes a log with every call and
//! allocates nothing on the calling thread after `ed_fm_configure`.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::ffi::CString;
use std::time::{Duration, Instant};

use dcs_efm::abi::EdDrawArgument;
use dcs_efm::fake::{DcsSnapshot, FakeDcs};
use dcs_efm::{Host, StartKind};
use efm_probe::Probe;

struct Counting;

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static COUNT: Cell<u64> = const { Cell::new(0) };
}

fn note() {
    let _ = COUNTING.try_with(|on| {
        if on.get() {
            let _ = COUNT.try_with(|c| c.set(c.get() + 1));
        }
    });
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        note();
        // SAFETY: forwarded from the caller.
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        // SAFETY: forwarded from the caller.
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        note();
        // SAFETY: forwarded from the caller.
        unsafe { System.realloc(p, l, n) }
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

static HOST: Host<Probe> = Host::new();

fn field<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("{name}=");
    line.split(',').find_map(|f| f.strip_prefix(key.as_str()))
}

#[test]
fn the_probe_logs_every_call_losslessly_without_allocating() {
    let root = std::env::temp_dir().join(format!("efm-probe-test-{}", std::process::id()));
    let install = root.join("Saved Games/DCS/Mods/aircraft/Probe");
    std::fs::create_dir_all(&install).unwrap();
    let install_c = CString::new(install.to_str().unwrap()).unwrap();

    // A call before the first configure is counted, not written.
    HOST.ed_fm_get_param(8);

    let mut dcs = FakeDcs::new(&HOST);
    dcs.cfg_path = c"test.cfg";
    let mut snap = DcsSnapshot::AT_REST;
    snap.world[1] = [0.1, -1e-7, 518.909973];
    // Count from the end of configure, so the rest of the spawn frame, with its
    // first simulate, is checked too.
    dcs.after_configure = || COUNTING.with(|c| c.set(true));
    dcs.spawn(&install_c, StartKind::Hot, &snap, 100.0);
    // DCS 2.9.33 sends neither of these to the probe vehicle, so `FakeDcs` does not
    // either; the probe still logs them [seen in DCS 2.9.33: no such call in
    // `fixtures/dcs-2.9.33.31054/`; `ed_fm_set_draw_args_v2` and
    // `ed_fm_set_property_numeric` instead].
    let mut draw = [EdDrawArgument { f: 0.0 }; 1106];
    // SAFETY: the strings are NUL-terminated and the array is live and 1106 long.
    unsafe {
        HOST.ed_fm_set_property_string(c"livery".as_ptr(), c"test".as_ptr());
        HOST.ed_fm_set_draw_args(draw.as_mut_ptr(), draw.len());
    }

    for i in 0..200 {
        dcs.command(2001, i as f32 / 200.0);
        dcs.frame(&snap, 0.006);
    }
    // A pause: DCS keeps reading params while no frame ends.
    let pause = efm_probe::MAX_SAMPLED_PER_FRAME + 1_000;
    for _ in 0..pause {
        HOST.ed_fm_get_param(8);
    }
    HOST.ed_fm_simulate(0.006);
    dcs.release();
    COUNTING.with(|c| c.set(false));
    assert_eq!(COUNT.with(Cell::get), 0, "allocations after configure");

    let logs = root.join("Saved Games/DCS/Logs");
    let deadline = Instant::now() + Duration::from_secs(5);
    let text = loop {
        let text = std::fs::read_dir(&logs)
            .ok()
            .and_then(|mut d| d.next())
            .and_then(|e| std::fs::read_to_string(e.ok()?.path()).ok())
            .unwrap_or_default();
        if text.contains("\nK,") || Instant::now() > deadline {
            break text;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    std::fs::remove_dir_all(&root).unwrap();

    let lines: Vec<&str> = text.lines().collect();
    let h = lines[0];
    assert!(h.starts_with("H,format=1,"), "{h}");
    // The get_param and the install path call came before the first configure.
    assert_eq!(field(h, "pre_init"), Some("2"));
    assert_eq!(field(h, "cfg_path"), Some("test.cfg"));
    assert_eq!(field(h, "ed_header"), Some(dcs_efm::ED_HEADER_REVISION));
    // Only the part from the last \Mods\ on; the temp folder is not written.
    assert_eq!(field(h, "install_path"), Some("/Mods/aircraft/Probe"));
    assert!(!text.contains(root.to_str().unwrap()));
    assert!(lines[1].starts_with("C,3,"), "{}", lines[1]);
    assert!(lines[1].contains(",ed_fm_configure,cfg_path=test.cfg,|"));

    let calls: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|l| l.starts_with("C,"))
        .collect();
    let simulates = calls
        .iter()
        .filter(|l| l.contains(",ed_fm_simulate,"))
        .count();
    // 200 frames, the spawn frame and the frame that ends the pause.
    assert_eq!(simulates, 202);
    // The pause frame wrote the cap, then one S line for the rest.
    let s = lines.iter().find(|l| l.starts_with("S,")).unwrap();
    let skipped: u64 = field(s, "skipped").unwrap().parse().unwrap();
    assert_eq!(skipped, pause - efm_probe::MAX_SAMPLED_PER_FRAME);
    assert_eq!(
        calls
            .iter()
            .filter(|l| l.contains(",ed_fm_set_command,"))
            .count(),
        200 + 6
    );
    // seq counts every call with no gap up to the pause.
    for (i, l) in calls.iter().take(1_000).enumerate() {
        assert_eq!(l.split(',').nth(1).unwrap(), (i + 3).to_string(), "{l}");
    }

    // DCS's raw values come back bit for bit.
    let state = calls
        .iter()
        .find(|l| l.contains(",ed_fm_set_current_state,"))
        .unwrap();
    for (name, v) in [("vx", 0.1f64), ("vy", -1e-7), ("vz", 518.909973)] {
        let got: f64 = field(state, name).unwrap().parse().unwrap();
        assert_eq!(got.to_bits(), v.to_bits(), "{name}");
    }
    let cmd = calls
        .iter()
        .find(|l| l.contains(",ed_fm_set_command,") && l.contains("value=0.005"))
        .unwrap();
    assert!(cmd.ends_with(",|"), "{cmd}");
    let prop = calls
        .iter()
        .find(|l| l.contains(",ed_fm_set_property_string,"))
        .unwrap();
    assert!(prop.contains("property_name=livery,value=test,|"));
    let draw = calls
        .iter()
        .find(|l| l.contains(",ed_fm_set_draw_args,"))
        .unwrap();
    assert!(draw.contains("array=*,size=1106,|"), "{draw}");
    let param = calls
        .iter()
        .find(|l| l.contains(",ed_fm_get_param,"))
        .unwrap();
    assert!(param.ends_with(",|,ret=0.0"), "{param}");

    let k = lines.iter().rev().find(|l| l.starts_with("K,")).unwrap();
    assert!(k.contains("ed_fm_simulate=202"), "{k}");
    // Outside the pause: 1 before configure, 60 in the spawn frame and 57 in each of
    // 200 frames with four posts.
    let params = 1 + 60 + 200 * 57 + pause;
    assert!(k.contains(&format!("ed_fm_get_param={params};")), "{k}");
    assert!(k.contains("ed_fm_release=1"), "{k}");
    assert!(!text.contains("\nX,"));
}
