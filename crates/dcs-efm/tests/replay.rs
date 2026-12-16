//! Parsing probe log format 1 and replaying its calls into a `Host`.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use dcs_efm::replay::{self, Header, Line, Value, parse, parse_line, parse_value};
use dcs_efm::{Arg, CallRecord, DcsConfig, EXPORTS, Efm, Export, Host, StartKind};

fn text(s: &[u8]) -> Value {
    Value::Text(s.to_vec())
}

#[test]
fn pointer_markers_and_plain_text() {
    assert_eq!(parse_value("~"), Ok(Value::Null));
    assert_eq!(parse_value("*"), Ok(Value::Ptr));
    assert_eq!(parse_value(""), Ok(text(b"")));
    assert_eq!(parse_value("test.cfg"), Ok(text(b"test.cfg")));
    assert_eq!(parse_value("a b"), Ok(text(b"a b")));
}

#[test]
fn escapes_are_undone() {
    // Every byte the probe escapes: separators, markers, control and high bytes.
    assert_eq!(
        parse_value("a%2Cb%3Dc%25d%7Ce%7Ef%2Ag%0Ah%7F%C3%A9 i"),
        Ok(text(b"a,b=c%d|e~f*g\nh\x7f\xc3\xa9 i"))
    );
    // An escaped marker is text, not a pointer.
    assert_eq!(parse_value("%7E"), Ok(text(b"~")));
    assert_eq!(parse_value("%2A"), Ok(text(b"*")));
    assert_eq!(parse_value("%00"), Ok(text(b"\0")));
}

#[test]
fn bad_escapes_and_raw_separators_are_errors() {
    for bad in [
        "%", "%2", "%2c", "%GG", "a~", "~~", "a*b", "a|b", "a=b", "\t", "é",
    ] {
        assert!(parse_value(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn numbers_parse_bit_for_bit() {
    let v = |s: &str| parse_value(s).unwrap();
    assert!(v("NaN").f64().unwrap().is_nan());
    assert!(v("NaN").f32().unwrap().is_nan());
    assert_eq!(v("-0.0").f64().unwrap().to_bits(), (-0.0f64).to_bits());
    assert_eq!(v("-0.0").f32().unwrap().to_bits(), (-0.0f32).to_bits());
    assert_eq!(v("inf").f64(), Some(f64::INFINITY));
    assert_eq!(v("-inf").f64(), Some(f64::NEG_INFINITY));
    for x in [0.006, 1.0, 1e-7, 1e300, f64::MIN_POSITIVE, 518.909973] {
        let s = format!("{x:?}");
        assert_eq!(v(&s).f64().unwrap().to_bits(), x.to_bits(), "{s}");
    }
    for x in [518.91f32, -0.5, 1e-30, f32::MAX] {
        let s = format!("{x:?}");
        assert_eq!(v(&s).f32().unwrap().to_bits(), x.to_bits(), "{s}");
    }
    assert_eq!(v("-7").i32(), Some(-7));
    assert_eq!(v("4294967295").u32(), Some(u32::MAX));
    assert_eq!(v("1106").usize(), Some(1106));
    assert_eq!(v("1").bool_byte(), Some(1));
    assert_eq!(v("255").bool_byte(), Some(255));
    assert_eq!(v("-1").u32(), None);
    assert_eq!(Value::Null.f64(), None);
    assert_eq!(Value::Ptr.i32(), None);
}

#[test]
fn header_line() {
    let l = parse_line(
        "H,format=1,probe=0.1.0,dcs_efm=0.1.0,ed_header=55c5380e-58e246ee,\
         install_path=\\Mods\\aircraft\\P%2Cx,cfg_path=~,pre_init=2",
    )
    .unwrap();
    assert_eq!(
        l,
        Line::Header(Header {
            format: 1,
            probe: "0.1.0".into(),
            dcs_efm: "0.1.0".into(),
            ed_header: "55c5380e-58e246ee".into(),
            install_path: Some(b"\\Mods\\aircraft\\P,x".to_vec()),
            cfg_path: None,
            pre_init: 2,
        })
    );
    assert!(
        parse_line("H,format=2,probe=a,dcs_efm=a,ed_header=a,install_path=~,cfg_path=~,pre_init=0")
            .is_err()
    );
    assert!(parse_line("H,format=1,probe=a").is_err());
}

#[test]
fn call_line_with_inputs_and_outputs() {
    let Line::Call(c) = parse_line("C,5,1000,2,1,ed_fm_get_param,param_enum=8,|,ret=0.0").unwrap()
    else {
        panic!()
    };
    assert_eq!((c.seq, c.t_ns, c.frame, c.thread), (5, 1000, 2, 1));
    assert_eq!(c.export, Export::GetParam);
    assert_eq!(c.arg("param_enum").and_then(Value::u32), Some(8));
    assert_eq!(c.out("ret").and_then(Value::f64), Some(0.0));

    let Line::Call(c) = parse_line("C,1,0,0,1,ed_fm_release,|").unwrap() else {
        panic!()
    };
    assert!(c.args.is_empty() && c.out.is_empty());

    let Line::Call(c) =
        parse_line("C,9,9,0,1,ed_fm_set_property_string,property_name=livery,value=~,|").unwrap()
    else {
        panic!()
    };
    assert_eq!(c.arg("property_name"), Some(&text(b"livery")));
    assert_eq!(c.arg("value"), Some(&Value::Null));

    let Line::Call(c) = parse_line("C,9,9,0,1,ed_fm_set_draw_args,array=*,size=1106,|").unwrap()
    else {
        panic!()
    };
    assert_eq!(c.arg("array"), Some(&Value::Ptr));

    for bad in [
        "C,1,0,0,1,ed_fm_nope,|",
        "C,1,0,0,1,ed_fm_release",
        "C,x,0,0,1,ed_fm_release,|",
        "C,1,0,0,1,ed_fm_get_param,param_enum,|",
        "C,1,0,0",
    ] {
        assert!(parse_line(bad).is_err(), "{bad}");
    }
}

#[test]
fn counts_dropped_panic_and_skipped_lines() {
    assert_eq!(
        parse_line("K,10,3,ed_fm_simulate=201;ed_fm_get_param=6604").unwrap(),
        Line::Counts {
            t_ns: 10,
            frame: 3,
            counts: vec![(Export::Simulate, 201), (Export::GetParam, 6604)],
        }
    );
    assert_eq!(
        parse_line("K,10,3,").unwrap(),
        Line::Counts {
            t_ns: 10,
            frame: 3,
            counts: vec![],
        }
    );
    assert_eq!(
        parse_line("X,11,4,dropped=7").unwrap(),
        Line::Dropped {
            t_ns: 11,
            frame: 4,
            dropped: 7,
        }
    );
    assert_eq!(
        parse_line("P,12,5,ed_fm_simulate,panics=1").unwrap(),
        Line::Panic {
            t_ns: 12,
            frame: 5,
            export: Export::Simulate,
            panics: 1,
        }
    );
    assert_eq!(
        parse_line("S,13,6,skipped=1000").unwrap(),
        Line::Skipped {
            t_ns: 13,
            frame: 6,
            skipped: 1000,
        }
    );
    for bad in [
        "K,1,1,ed_fm_x=1",
        "X,1,1,lost=1",
        "P,1,1,ed_fm_simulate",
        "S,1,1",
        "Q,1",
        "",
    ] {
        assert!(parse_line(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn parse_reports_the_line_number() {
    let e = parse("X,1,1,dropped=0\nX,1,1,oops\n").unwrap_err();
    assert_eq!(e.line, 2);
    assert_eq!(parse("X,1,1,dropped=0\r\n").unwrap().len(), 1);
}

// ---- Replay ----

static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Rec;

impl Efm for Rec {
    fn configure(_cfg: &DcsConfig<'_>) -> Self {
        Rec
    }
    fn trace(rec: &CallRecord<'_>) {
        let args: Vec<String> = rec
            .args
            .iter()
            .map(|(n, a)| match a {
                Arg::F64(v) => format!("{n}={:x}", v.to_bits()),
                Arg::F32(v) => format!("{n}={:x}", v.to_bits()),
                Arg::Str(Some(s)) => format!("{n}={:?}", s.to_bytes()),
                Arg::Bytes(b) => format!("{n}={b:?}"),
                a => format!("{n}={a:?}"),
            })
            .collect();
        SEEN.lock()
            .unwrap()
            .push(format!("{} {}", rec.export.name(), args.join(" ")));
    }
}

static HOST: Host<Rec> = Host::new();

#[test]
fn replay_calls_each_export_with_its_raw_inputs() {
    let log = "H,format=1,probe=0.1.0,dcs_efm=0.1.0,ed_header=r,install_path=~,cfg_path=a,pre_init=0\n\
C,1,0,0,1,ed_fm_set_plugin_data_install_path,path=\\Mods\\P%2C1,|\n\
C,2,0,0,1,ed_fm_configure,cfg_path=a,|\n\
C,3,0,0,1,ed_fm_set_property_string,property_name=livery,value=~,|\n\
C,4,0,0,1,ed_fm_set_command,command=2001,value=-0.0,|\n\
C,5,0,0,1,ed_fm_make_balance,ax=0.0,ay=~,az=0.0,vx=NaN,vy=1e-7,vz=0.0,omegadotx=0.0,omegadoty=0.0,omegadotz=0.0,omegax=0.0,omegay=0.0,omegaz=0.0,yaw=1.5,pitch=0.0,roll=0.0,|,ret=0\n\
C,6,0,0,1,ed_fm_set_draw_args_v2,array=*,size=3,|\n\
C,7,0,0,1,ed_fm_suspension_feedback,idx=0,info=~,|\n\
C,8,0,0,1,ed_fm_set_immortal,value=2,|\n\
S,1,0,skipped=4\n\
C,9,0,0,1,ed_fm_simulate,dt=0.006,|\n\
K,1,1,ed_fm_simulate=1\n";
    SEEN.lock().unwrap().clear();
    assert_eq!(replay::replay(&HOST, log), Ok(9));
    let seen = std::mem::take(&mut *SEEN.lock().unwrap());
    let nan = f64::NAN.to_bits();
    assert_eq!(
        seen[0],
        "ed_fm_set_plugin_data_install_path path=[92, 77, 111, 100, 115, 92, 80, 44, 49]"
    );
    assert_eq!(seen[1], "ed_fm_configure cfg_path=[97]");
    assert_eq!(
        seen[2],
        "ed_fm_set_property_string property_name=[108, 105, 118, 101, 114, 121] value=Str(None)"
    );
    assert_eq!(
        seen[3],
        format!(
            "ed_fm_set_command command=I32(2001) value={:x}",
            (-0.0f32).to_bits()
        )
    );
    assert!(
        seen[4].starts_with(&format!(
            "ed_fm_make_balance ax=0 ay=Null az=0 vx={nan:x} vy={:x}",
            1e-7f64.to_bits()
        )),
        "{}",
        seen[4]
    );
    assert_eq!(seen[5], "ed_fm_set_draw_args_v2 array=Ptr size=Usize(3)");
    assert_eq!(seen[6], "ed_fm_suspension_feedback idx=I32(0) info=Null");
    assert_eq!(seen[7], "ed_fm_set_immortal value=Bool(2)");
    assert_eq!(
        seen[8],
        format!("ed_fm_simulate dt={:x}", 0.006f64.to_bits())
    );
    assert_eq!(seen.len(), 9);
}

#[test]
fn replay_rejects_a_call_with_a_missing_input_and_names_its_line() {
    let e = replay::replay(&HOST, "X,1,1,dropped=0\nC,1,0,0,1,ed_fm_simulate,|\n").unwrap_err();
    assert_eq!(e.line, 2);
    assert!(e.message.contains("dt"), "{}", e.message);
    let e = replay::replay(
        &HOST,
        "C,1,0,0,1,ed_fm_set_draw_args,array=*,size=99999999999,|\n",
    )
    .unwrap_err();
    assert!(e.message.contains("too large"), "{}", e.message);
}

// ---- Fixtures: DCS traces ----

/// Calls per export, as `Efm::trace` saw them, and `Efm::start` calls.
struct Counts {
    calls: [u64; EXPORTS.len()],
    starts: u64,
    panicked: u64,
}

static COUNTS: Mutex<Counts> = Mutex::new(Counts {
    calls: [0; EXPORTS.len()],
    starts: 0,
    panicked: 0,
});

struct Counting;

impl Efm for Counting {
    fn configure(_cfg: &DcsConfig<'_>) -> Self {
        Counting
    }
    fn trace(rec: &CallRecord<'_>) {
        let mut c = COUNTS.lock().unwrap();
        c.calls[rec.export.index()] += 1;
        c.panicked += u64::from(rec.panicked);
    }
    fn start(&mut self, _kind: StartKind) {
        COUNTS.lock().unwrap().starts += 1;
    }
}

static FIXTURE_HOST: Host<Counting> = Host::new();

/// Largest fixture file, in bytes.
const FIXTURE_BUDGET: u64 = 2_000_000;

/// Every `.log` file under the repository's `fixtures/`, sorted.
fn fixtures() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let mut out = Vec::new();
    let mut dirs = vec![root];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x == "log") {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

#[test]
fn every_fixture_replays_with_one_start_per_spawn_and_every_call() {
    let files = fixtures();
    assert!(files.len() >= 4, "{files:?}");
    for path in files {
        let name = path.display();
        let size = std::fs::metadata(&path).unwrap().len();
        assert!(size <= FIXTURE_BUDGET, "{name}: {size} bytes");
        let log = std::fs::read_to_string(&path).unwrap();

        let mut want = [0u64; EXPORTS.len()];
        let mut spawns = 0;
        for l in parse(&log).unwrap() {
            match l {
                Line::Call(c) => want[c.export.index()] += 1,
                Line::Header(_) => spawns += 1,
                _ => {}
            }
        }
        assert!(spawns > 0, "{name}");

        *COUNTS.lock().unwrap() = Counts {
            calls: [0; EXPORTS.len()],
            starts: 0,
            panicked: 0,
        };
        let before = FIXTURE_HOST.stats();
        let n = replay::replay(&FIXTURE_HOST, &log).unwrap_or_else(|e| panic!("{name}: {e}"));
        let after = FIXTURE_HOST.stats();
        let got = COUNTS.lock().unwrap();

        assert_eq!(n as u64, want.iter().sum::<u64>(), "{name}");
        assert_eq!(after.panics, before.panics, "{name}");
        assert_eq!(got.panicked, 0, "{name}");
        assert_eq!(got.starts, spawns, "{name}: starts");
        for &e in Export::ALL {
            assert_eq!(
                got.calls[e.index()],
                want[e.index()],
                "{name}: {}",
                e.name()
            );
        }
    }
}
