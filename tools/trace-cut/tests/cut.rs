//! A cut of a log that `FakeDcs` drives keeps what the crate documentation lists,
//! drops the rest, and still replays.

use std::collections::BTreeSet;
use std::ffi::CString;
use std::sync::Mutex;

use dcs_efm::fake::{DcsSnapshot, FakeDcs};
use dcs_efm::{CallRecord, DcsConfig, Efm, Export, Host, StartKind};
use efm_probe::format::{self, Header, Stamp};
use trace_cut::{Error, Options, cut};

/// What a logging host has written, and its frame counter.
struct Log {
    text: String,
    seq: u64,
    frame: u64,
}

/// Logs every call in the probe's format with no sampling, as the probe does in its
/// first frames, and an `H` line at each configure.
macro_rules! logger {
    ($ty:ident, $log:ident) => {
        static $log: Mutex<Log> = Mutex::new(Log {
            text: String::new(),
            seq: 0,
            frame: 0,
        });

        struct $ty;

        impl Efm for $ty {
            fn configure(cfg: &DcsConfig<'_>) -> Self {
                let h = Header {
                    probe: "test",
                    dcs_efm: dcs_efm::VERSION,
                    ed_header: dcs_efm::ED_HEADER_REVISION,
                    install_path: cfg.install_path_c().map(|c| c.to_bytes()),
                    cfg_path: cfg.cfg_path_c().map(|c| c.to_bytes()),
                    pre_init: 0,
                };
                format::write_header(&mut $log.lock().unwrap().text, &h).unwrap();
                $ty
            }
            fn trace(rec: &CallRecord<'_>) {
                let mut l = $log.lock().unwrap();
                l.seq += 1;
                let stamp = Stamp {
                    seq: l.seq,
                    t_ns: l.seq * 1000,
                    frame: l.frame,
                    thread: 1,
                };
                if rec.export == Export::Simulate {
                    l.frame += 1;
                }
                format::write_call(&mut l.text, stamp, rec).unwrap();
            }
        }
    };
}

logger!(Original, ORIGINAL);
logger!(Replayed, REPLAYED);

static HOST: Host<Original> = Host::new();
static REPLAY_HOST: Host<Replayed> = Host::new();

/// The hosts and logs are shared, so tests that drive them run one at a time.
static SERIAL: Mutex<()> = Mutex::new(());

const FRAMES: u64 = 20;
const KEEP: u64 = 5;
/// Frames, counted from each spawn's configure, in which a command is sent.
const COMMAND_AT: [u64; 3] = [2, 9, 15];
/// Commands `FakeDcs::spawn` sends, as DCS does.
const SPAWN_COMMANDS: usize = 6;

/// A cold and a hot spawn of `FRAMES` frames each, with commands at `COMMAND_AT`,
/// and one line of each other kind after the first spawn.
fn original_log() -> String {
    let _ = std::mem::take(&mut ORIGINAL.lock().unwrap().text);
    let install = CString::new("/Mods/aircraft/Probe").unwrap();
    let mut dcs = FakeDcs::new(&HOST);
    let snap = DcsSnapshot::AT_REST;
    for (k, kind) in [StartKind::Cold, StartKind::Hot].into_iter().enumerate() {
        // The spawn runs frame 0.
        dcs.spawn(&install, kind, &snap, 100.0);
        for i in 1..FRAMES {
            if COMMAND_AT.contains(&i) {
                dcs.command(2001, i as f32 / 10.0);
            }
            dcs.frame(&snap, 0.006);
        }
        dcs.release();
        if k == 0 {
            let mut l = ORIGINAL.lock().unwrap();
            let f = l.frame;
            l.text.push_str(&format!(
                "K,1,{f},ed_fm_simulate={FRAMES}\nX,2,{f},dropped=3\n\
                 S,3,{f},skipped=4\nP,4,{f},ed_fm_simulate,panics=1\n"
            ));
        }
    }
    std::mem::take(&mut ORIGINAL.lock().unwrap().text)
}

fn fields(line: &str) -> Vec<&str> {
    line.split(',').collect()
}

/// A `C` line from its export on: what replay passes.
fn call_part(line: &str) -> String {
    fields(line)[5..].join(",")
}

#[test]
fn a_cut_keeps_the_listed_lines_drops_the_rest_and_replays() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let log = original_log();
    let opts = Options {
        frames: KEEP,
        ..Options::default()
    };
    let c = cut(&log, &opts).unwrap();

    // The expected lines, found from the text alone.
    let mut configure = Vec::new();
    let mut command = BTreeSet::new();
    for l in log.lines().filter(|l| l.starts_with("C,")) {
        let f = fields(l);
        let frame: u64 = f[3].parse().unwrap();
        match f[5] {
            "ed_fm_configure" => configure.push(frame),
            "ed_fm_set_command" => {
                command.insert(frame);
            }
            _ => {}
        }
    }
    assert_eq!(configure.len(), 2);
    // Each spawn frame holds the spawn's commands too.
    assert_eq!(command.len(), 2 * (COMMAND_AT.len() + 1));
    let always: Vec<&str> = efm_probe::ALWAYS.iter().map(|e| e.name()).collect();
    let expected: Vec<&str> = log
        .lines()
        .filter(|l| {
            let f = fields(l);
            if f[0] != "C" {
                return true;
            }
            let frame: u64 = f[3].parse().unwrap();
            always.contains(&f[5])
                || configure.iter().any(|&s| (s..s + KEEP).contains(&frame))
                || command.contains(&frame)
        })
        .collect();
    let kept: Vec<&str> = c.text.lines().collect();
    assert_eq!(kept.len(), expected.len());
    for (k, e) in kept.iter().zip(&expected) {
        assert_eq!(k, e);
    }
    assert_eq!((c.lines_in, c.lines_out), (log.lines().count(), kept.len()));
    // Frames 9 and 15 of each spawn lie outside the window; frame 2 inside it.
    assert_eq!(c.command_frames, 4);

    // Every line kind stays; something was dropped.
    for k in ["H,", "K,", "X,", "S,", "P,"] {
        assert_eq!(
            log.lines().filter(|l| l.starts_with(k)).count(),
            kept.iter().filter(|l| l.starts_with(k)).count(),
            "{k}"
        );
    }
    assert!(kept.len() < log.lines().count());
    // Frames outside the windows and without a command lose their calls.
    let simulates = |t: &str| t.matches(",ed_fm_simulate,dt=").count();
    assert_eq!(simulates(&log), 2 * FRAMES as usize);
    assert_eq!(simulates(&c.text), 2 * (KEEP as usize + 2));

    // The cut replays, with the same calls in the same order.
    let _ = std::mem::take(&mut REPLAYED.lock().unwrap().text);
    let n = dcs_efm::replay::replay(&REPLAY_HOST, &c.text).unwrap();
    let replayed = std::mem::take(&mut REPLAYED.lock().unwrap().text);
    let calls = |t: &str| -> Vec<String> {
        t.lines()
            .filter(|l| l.starts_with("C,"))
            .map(call_part)
            .collect()
    };
    assert_eq!(n, calls(&c.text).len());
    assert_eq!(calls(&replayed), calls(&c.text));
}

#[test]
fn ranges_keep_their_frames_and_replace_the_command_frames() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let log = original_log();
    let configure: Vec<u64> = log
        .lines()
        .filter(|l| l.starts_with("C,") && fields(l)[5] == "ed_fm_configure")
        .map(|l| fields(l)[3].parse().unwrap())
        .collect();
    assert_eq!(configure.len(), 2);
    // The frame counter runs on across tests, so ranges count from the first spawn.
    // Its frame 9 holds a command; frames 12 and 13 hold none.
    let s = configure[0];
    let ranges = vec![s + 9..=s + 9, s + 12..=s + 13];
    let opts = Options {
        frames: KEEP,
        ranges: ranges.clone(),
        ..Options::default()
    };
    let c = cut(&log, &opts).unwrap();
    let always: Vec<&str> = efm_probe::ALWAYS
        .iter()
        .filter(|&&e| e != Export::SetCommand)
        .map(|e| e.name())
        .collect();
    let expected: Vec<&str> = log
        .lines()
        .filter(|l| {
            let f = fields(l);
            if f[0] != "C" {
                return true;
            }
            let frame: u64 = f[3].parse().unwrap();
            always.contains(&f[5])
                || configure.iter().any(|&s| (s..s + KEEP).contains(&frame))
                || ranges.iter().any(|r| r.contains(&frame))
        })
        .collect();
    let kept: Vec<&str> = c.text.lines().collect();
    assert_eq!(kept, expected);
    assert_eq!(c.command_frames, 3);
    // The commands kept: the spawn's and frame 2's in each spawn (in a configure
    // window), and frame 9's.
    let commands = |t: &str| t.matches(",ed_fm_set_command,").count();
    assert_eq!(commands(&log), 2 * (COMMAND_AT.len() + SPAWN_COMMANDS));
    assert_eq!(commands(&c.text), 2 * (SPAWN_COMMANDS + 1) + 1);
    let simulates = |t: &str| t.matches(",ed_fm_simulate,dt=").count();
    assert_eq!(simulates(&c.text), 2 * KEEP as usize + 3);

    let _ = std::mem::take(&mut REPLAYED.lock().unwrap().text);
    let n = dcs_efm::replay::replay(&REPLAY_HOST, &c.text).unwrap();
    assert_eq!(n, kept.iter().filter(|l| l.starts_with("C,")).count());
}

#[test]
fn a_spawn_cut_keeps_only_that_spawns_lines() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let log = original_log();
    let h: Vec<usize> = log
        .lines()
        .enumerate()
        .filter(|(_, l)| l.starts_with("H,"))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(h.len(), 2);
    let lines: Vec<&str> = log.lines().collect();
    // The second spawn's install-path call comes before its `H` line, so it starts
    // there.
    assert!(lines[h[1] - 1].contains(",ed_fm_set_plugin_data_install_path,"));
    assert!(lines[h[1] - 2].starts_with("P,"));
    let s2 = h[1] - 1;
    for (spawn, want) in [(1, &lines[..s2]), (2, &lines[s2..])] {
        let opts = Options {
            spawn: Some(spawn),
            ..Options::default()
        };
        let c = cut(&log, &opts).unwrap();
        assert_eq!(c.text.lines().collect::<Vec<_>>(), want, "spawn {spawn}");
        assert_eq!(c.lines_in, lines.len());
        assert_eq!(c.text.matches(",ed_fm_configure,").count(), 1);
    }
    let opts = Options {
        spawn: Some(3),
        ..Options::default()
    };
    let e = cut(&log, &opts).unwrap_err();
    assert_eq!(
        e,
        Error::NoSpawn {
            spawn: 3,
            spawns: 2
        }
    );
    assert!(e.to_string().contains("no spawn 3"), "{e}");
    let opts = Options {
        spawn: Some(0),
        ..Options::default()
    };
    assert_eq!(
        cut(&log, &opts).unwrap_err(),
        Error::NoSpawn {
            spawn: 0,
            spawns: 2
        }
    );
}

#[test]
fn a_cut_over_the_byte_limit_fails_with_its_size() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let log = original_log();
    let full = cut(&log, &Options::default()).unwrap();
    // 300 frames cover every frame of this short log.
    assert!(full.text == log);
    let opts = Options {
        max_bytes: full.text.len() - 1,
        ..Options::default()
    };
    let e = cut(&log, &opts).unwrap_err();
    assert!(matches!(e, Error::TooLarge { bytes, .. } if bytes == full.text.len()));
    assert!(e.to_string().contains("over the limit"), "{e}");
    let opts = Options {
        max_bytes: full.text.len(),
        ..Options::default()
    };
    assert!(cut(&log, &opts).is_ok());
}

#[test]
fn a_line_that_does_not_parse_fails_with_its_number() {
    let e = cut("K,1,0,\nC,1,2\n", &Options::default()).unwrap_err();
    assert!(matches!(e, Error::Parse(ref p) if p.line == 2), "{e:?}");
    assert!(e.to_string().starts_with("line 2: "), "{e}");
}

#[test]
fn a_last_line_without_a_line_end_is_dropped_and_reported() {
    let whole = "K,1,0,\nX,2,0,dropped=1\n";
    // Cut mid-value: it would not parse, and must not fail the cut.
    let c = cut(&format!("{whole}C,3,4,0,1,ed_fm_simu"), &Options::default()).unwrap();
    assert_eq!(c.text, whole);
    assert_eq!((c.partial_line, c.lines_in, c.lines_out), (Some(3), 3, 2));
    // Cut where it still parses, with a wrong value: dropped all the same.
    let c = cut(&format!("{whole}X,3,0,dropped=1"), &Options::default()).unwrap();
    assert_eq!((c.text.as_str(), c.partial_line), (whole, Some(3)));
    // A log that ends with a line end loses nothing.
    let c = cut(whole, &Options::default()).unwrap();
    assert_eq!((c.text.as_str(), c.partial_line), (whole, None));
    // A first line with no line end is the whole log, and partial.
    let c = cut("K,1,0,", &Options::default()).unwrap();
    assert_eq!((c.text.as_str(), c.partial_line), ("", Some(1)));
}
