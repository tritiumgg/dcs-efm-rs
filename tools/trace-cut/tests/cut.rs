//! A cut of a log that `FakeDcs` drives keeps what the crate documentation lists,
//! drops the rest, and still replays.

use std::collections::BTreeSet;
use std::ffi::CString;
use std::sync::Mutex;

use dcs_efm::fake::{DcsSnapshot, FakeDcs};
use dcs_efm::replay::{self, Line};
use dcs_efm::{CallRecord, DcsConfig, Efm, Export, Host, StartKind};
use efm_probe::format::{self, Header, Schemas, Stamp};
use trace_cut::{Error, Options, cut, parse_ranges};

/// What a logging host has written, its frame counter, and the schemas its log has
/// defined.
struct Log {
    text: String,
    seq: u64,
    frame: u64,
    schemas: Schemas,
}

impl Log {
    /// Starts a new log: no text and no schema defined.
    fn restart(&mut self) {
        self.text.clear();
        self.schemas = Schemas::new();
    }
}

/// Logs every call in the probe's format with no sampling, as the probe does in its
/// first frames, and an `H` line at each configure. Like the probe, it writes each
/// schema's `E` line once per log, not once per spawn.
macro_rules! logger {
    ($ty:ident, $log:ident) => {
        static $log: Mutex<Log> = Mutex::new(Log {
            text: String::new(),
            seq: 0,
            frame: 0,
            schemas: Schemas::new(),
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
                let Log { text, schemas, .. } = &mut *l;
                schemas.write_call(text, stamp, rec).unwrap();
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
    original_log_forgetting_at(None)
}

/// [`original_log`], with the logger forgetting every schema before frame `forget`
/// of the first spawn, as the probe does after a failed file write.
fn original_log_forgetting_at(forget: Option<u64>) -> String {
    ORIGINAL.lock().unwrap().restart();
    let install = CString::new("/Mods/aircraft/Probe").unwrap();
    let mut dcs = FakeDcs::new(&HOST);
    let snap = DcsSnapshot::AT_REST;
    for (k, kind) in [StartKind::Cold, StartKind::Hot].into_iter().enumerate() {
        // The spawn runs frame 0.
        dcs.spawn(&install, kind, &snap, 100.0);
        for i in 1..FRAMES {
            if k == 0 && forget == Some(i) {
                ORIGINAL.lock().unwrap().schemas.forget();
            }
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

/// Each line of a whole log, with the frame and export of a `C` line.
fn rows(log: &str) -> Vec<(&str, Option<(u64, &'static str)>)> {
    let parsed = replay::parse(log).unwrap();
    log.lines()
        .zip(parsed)
        .map(|(raw, l)| match l {
            Line::Call(c) => (raw, Some((c.frame, c.export.name()))),
            _ => (raw, None),
        })
        .collect()
}

/// The calls of a log: export, inputs and outputs, what replay passes and answers.
fn calls(log: &str) -> Vec<replay::Call> {
    replay::parse(log)
        .unwrap()
        .into_iter()
        .filter_map(|l| match l {
            Line::Call(c) => Some(replay::Call {
                seq: 0,
                t_ns: 0,
                frame: 0,
                thread: 0,
                ..c
            }),
            _ => None,
        })
        .collect()
}

/// The `ed_fm_simulate` calls of a log.
fn simulates(log: &str) -> usize {
    exports(log, Export::Simulate)
}

/// The calls of a log to `e`.
fn exports(log: &str, e: Export) -> usize {
    calls(log).iter().filter(|c| c.export == e).count()
}

/// The schema number a format-2 `C` line uses.
fn schema_of(line: &str) -> Option<u32> {
    line.strip_prefix("C,")?.split(',').nth(4)?.parse().ok()
}

/// The schema numbers of a log's `E` lines.
fn schema_numbers<'a>(lines: impl IntoIterator<Item = &'a str>) -> Vec<u32> {
    lines
        .into_iter()
        .filter_map(|l| l.strip_prefix("E,")?.split(',').next()?.parse().ok())
        .collect()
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

    // The expected lines, found from the parsed log.
    let rows = rows(&log);
    let mut configure = Vec::new();
    let mut command = BTreeSet::new();
    for &(_, c) in &rows {
        match c {
            Some((frame, "ed_fm_configure")) => configure.push(frame),
            Some((frame, "ed_fm_set_command")) => {
                command.insert(frame);
            }
            _ => {}
        }
    }
    assert_eq!(configure.len(), 2);
    // Each spawn frame holds the spawn's commands too.
    assert_eq!(command.len(), 2 * (COMMAND_AT.len() + 1));
    let always: Vec<&str> = efm_probe::ALWAYS.iter().map(|e| e.name()).collect();
    let expected: Vec<&str> = rows
        .iter()
        .filter(|&&(_, c)| {
            let Some((frame, export)) = c else {
                return true;
            };
            always.contains(&export)
                || configure.iter().any(|&s| (s..s + KEEP).contains(&frame))
                || command.contains(&frame)
        })
        .map(|&(raw, _)| raw)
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
    for k in ["H,", "E,", "K,", "X,", "S,", "P,"] {
        assert_eq!(
            log.lines().filter(|l| l.starts_with(k)).count(),
            kept.iter().filter(|l| l.starts_with(k)).count(),
            "{k}"
        );
    }
    assert!(kept.len() < log.lines().count());
    // Frames outside the windows and without a command lose their calls.
    assert_eq!(simulates(&log), 2 * FRAMES as usize);
    assert_eq!(simulates(&c.text), 2 * (KEEP as usize + 2));

    // The cut replays, with the same calls in the same order.
    REPLAYED.lock().unwrap().restart();
    let n = dcs_efm::replay::replay(&REPLAY_HOST, &c.text).unwrap();
    let replayed = std::mem::take(&mut REPLAYED.lock().unwrap().text);
    assert_eq!(n, calls(&c.text).len());
    assert_eq!(calls(&replayed), calls(&c.text));
}

#[test]
fn ranges_keep_their_frames_and_replace_the_command_frames() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let log = original_log();
    let rows = rows(&log);
    let configure: Vec<u64> = rows
        .iter()
        .filter_map(|&(_, c)| match c {
            Some((frame, "ed_fm_configure")) => Some(frame),
            _ => None,
        })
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
    let expected: Vec<&str> = rows
        .iter()
        .filter(|&&(_, c)| {
            let Some((frame, export)) = c else {
                return true;
            };
            always.contains(&export)
                || configure.iter().any(|&s| (s..s + KEEP).contains(&frame))
                || ranges.iter().any(|r| r.contains(&frame))
        })
        .map(|&(raw, _)| raw)
        .collect();
    let kept: Vec<&str> = c.text.lines().collect();
    assert_eq!(kept, expected);
    assert_eq!(c.command_frames, 3);
    // The commands kept: the spawn's and frame 2's in each spawn (in a configure
    // window), and frame 9's.
    let commands = |t: &str| exports(t, Export::SetCommand);
    assert_eq!(commands(&log), 2 * (COMMAND_AT.len() + SPAWN_COMMANDS));
    assert_eq!(commands(&c.text), 2 * (SPAWN_COMMANDS + 1) + 1);
    assert_eq!(simulates(&c.text), 2 * KEEP as usize + 3);

    REPLAYED.lock().unwrap().restart();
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
    let rows = rows(&log);
    // The second spawn's install-path call comes before its `H` line, so it starts
    // there.
    assert_eq!(
        rows[h[1] - 1].1.map(|(_, e)| e),
        Some("ed_fm_set_plugin_data_install_path")
    );
    assert!(lines[h[1] - 2].starts_with("P,"));
    let s2 = h[1] - 1;
    // The second spawn uses schemas the first defined, so its cut starts with
    // their `E` lines.
    let used_2: BTreeSet<u32> = lines[s2..].iter().filter_map(|l| schema_of(l)).collect();
    let spawn_1_schemas: Vec<&str> = lines[..s2]
        .iter()
        .copied()
        .filter(|l| schema_numbers([*l]).iter().any(|n| used_2.contains(n)))
        .collect();
    assert!(!spawn_1_schemas.is_empty());
    let want_2: Vec<&str> = spawn_1_schemas
        .iter()
        .chain(&lines[s2..])
        .copied()
        .collect();
    for (spawn, want) in [(1, &lines[..s2]), (2, &want_2[..])] {
        let opts = Options {
            spawn: Some(spawn),
            ..Options::default()
        };
        let c = cut(&log, &opts).unwrap();
        assert_eq!(c.text.lines().collect::<Vec<_>>(), want, "spawn {spawn}");
        assert_eq!(c.lines_in, lines.len());
        assert_eq!(exports(&c.text, Export::Configure), 1);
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

#[test]
fn a_spawn_cut_keeps_the_schema_lines_written_before_the_spawn() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let log = original_log();
    let opts = Options {
        frames: KEEP,
        spawn: Some(2),
        ..Options::default()
    };
    let c = cut(&log, &opts).unwrap();
    let h2 = log.match_indices("\nH,").nth(1).unwrap().0;
    let (spawn_1, _) = log.split_at(h2);
    // The cut starts with `E` lines written during spawn 1, then spawn 2's first
    // line.
    let first_call = c.text.lines().position(|l| l.starts_with("C,")).unwrap();
    assert!(first_call > 0);
    let leading: Vec<&str> = c.text.lines().take(first_call).collect();
    for l in &leading {
        assert!(l.starts_with("E,"), "{l}");
        assert!(spawn_1.lines().any(|s| s == *l), "{l}");
    }
    // It is enough to replay.
    REPLAYED.lock().unwrap().restart();
    let n = dcs_efm::replay::replay(&REPLAY_HOST, &c.text).unwrap();
    assert_eq!(n, calls(&c.text).len());
    // Without those lines, the cut does not parse.
    let bare: String = c
        .text
        .lines()
        .skip(first_call)
        .map(|l| format!("{l}\n"))
        .collect();
    let e = replay::parse(&bare).unwrap_err();
    assert!(e.message.contains("no E line"), "{e}");
}

#[test]
fn a_spawn_cut_keeps_each_schema_number_it_needs_and_no_other() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    // The logger forgets its schemas in spawn 1, as the probe does after a failed
    // file write, so the per-frame exports get a second number.
    let log = original_log_forgetting_at(Some(10));
    let parsed = replay::parse(&log).unwrap();
    let simulate_schemas: Vec<u32> = parsed
        .iter()
        .filter_map(|l| match l {
            Line::Schema(s) if s.export == Export::Simulate => Some(s.number),
            _ => None,
        })
        .collect();
    assert_eq!(simulate_schemas.len(), 2);
    let opts = Options {
        frames: KEEP,
        spawn: Some(2),
        ..Options::default()
    };
    let c = cut(&log, &opts).unwrap();
    let kept = schema_numbers(c.text.lines());
    // Spawn 2 uses only the second number.
    assert!(kept.contains(&simulate_schemas[1]));
    assert!(!kept.contains(&simulate_schemas[0]));
    // Each kept `E` line is used by a kept `C` line.
    let used: BTreeSet<u32> = c.text.lines().filter_map(schema_of).collect();
    assert_eq!(kept.iter().copied().collect::<BTreeSet<_>>(), used);
    REPLAYED.lock().unwrap().restart();
    let n = dcs_efm::replay::replay(&REPLAY_HOST, &c.text).unwrap();
    assert_eq!(n, calls(&c.text).len());

    // Spawn 2's install-path call comes before its `H` line with a new `E` line
    // ahead of it. That `E` line belongs to spawn 2, so spawn 1's cut ends with a
    // `C` line.
    let opts = Options {
        frames: KEEP,
        spawn: Some(1),
        ..Options::default()
    };
    let c = cut(&log, &opts).unwrap();
    let lines: Vec<&str> = c.text.lines().collect();
    let last_call = lines.iter().rposition(|l| l.starts_with("C,")).unwrap();
    assert!(
        !lines[last_call..].iter().any(|l| l.starts_with("E,")),
        "{:?}",
        &lines[last_call..]
    );
    REPLAYED.lock().unwrap().restart();
    let n = dcs_efm::replay::replay(&REPLAY_HOST, &c.text).unwrap();
    assert_eq!(n, calls(&c.text).len());

    // A whole-log cut keeps both numbers of every export, as every `E` line.
    let c = cut(&log, &Options::default()).unwrap();
    assert_eq!(schema_numbers(c.text.lines()), schema_numbers(log.lines()));
}

#[test]
fn a_draw_line_is_kept_only_in_a_kept_frame() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let log = original_log();
    let rows = rows(&log);
    let s = rows
        .iter()
        .find_map(|&(_, c)| match c {
            Some((frame, "ed_fm_configure")) => Some(frame),
            _ => None,
        })
        .unwrap();
    // Frame 1 of the first spawn lies in the configure window; frame 12 lies outside
    // it and holds no command.
    let (kept_frame, dropped_frame) = (s + 1, s + 12);
    let draw = |frame: u64| {
        let mut l = String::new();
        format::write_draw(&mut l, 1, frame, "ed_fm_set_draw_args_v2", [(3, 0.25)]).unwrap();
        l
    };
    // Each `D` line goes after its frame's `ed_fm_set_draw_args_v2` line.
    let mut with_draws = String::new();
    for &(raw, c) in &rows {
        with_draws.push_str(raw);
        with_draws.push('\n');
        if let Some((f, "ed_fm_set_draw_args_v2")) = c
            && (f == kept_frame || f == dropped_frame)
        {
            with_draws.push_str(&draw(f));
        }
    }
    let (kept_line, dropped_line) = (draw(kept_frame), draw(dropped_frame));
    assert!(with_draws.contains(&kept_line) && with_draws.contains(&dropped_line));
    let opts = Options {
        frames: KEEP,
        ..Options::default()
    };
    let c = cut(&with_draws, &opts).unwrap();
    assert!(c.text.contains(&kept_line), "{kept_line}");
    assert!(!c.text.contains(&dropped_line), "{dropped_line}");
    // The `D` lines change nothing else.
    let plain = cut(&log, &opts).unwrap();
    assert_eq!(c.text.replace(&kept_line, ""), plain.text);
    // A cut with `D` lines replays.
    REPLAYED.lock().unwrap().restart();
    let n = dcs_efm::replay::replay(&REPLAY_HOST, &c.text).unwrap();
    assert_eq!(n, calls(&c.text).len());

    // A range keeps the `D` line of a frame outside the configure window.
    let opts = Options {
        frames: KEEP,
        ranges: parse_ranges(&dropped_frame.to_string()).unwrap(),
        ..Options::default()
    };
    let c = cut(&with_draws, &opts).unwrap();
    assert!(c.text.contains(&kept_line), "{kept_line}");
    assert!(c.text.contains(&dropped_line), "{dropped_line}");
}
