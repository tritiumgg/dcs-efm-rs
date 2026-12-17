//! Parsing probe log format 2 (and format 1, kept only for the committed fixtures)
//! and replaying its calls into a `Host`.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use dcs_efm::replay::{self, Header, Line, Parser, Schema, Value, parse, parse_line, parse_value};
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
    let Line::Header(h) =
        parse_line("H,format=2,probe=a,dcs_efm=a,ed_header=a,install_path=~,cfg_path=~,pre_init=0")
            .unwrap()
    else {
        panic!()
    };
    assert_eq!(h.format, 2);
    assert!(
        parse_line("H,format=3,probe=a,dcs_efm=a,ed_header=a,install_path=~,cfg_path=~,pre_init=0")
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

/// Tests that use `HOST` and `SEEN` hold this for their whole body.
static LOCK: Mutex<()> = Mutex::new(());

#[test]
fn replay_calls_each_export_with_its_raw_inputs() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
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
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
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

// ---- Format 2 ----

/// The `C` lines of `fixtures/dcs-2.9.33.31054/cold.log` frame 2, in format 1.
const FRAME_2_FORMAT_1: &str = "\
C,724,7369182900,2,1,ed_fm_change_mass,delta_mass=0.0,delta_mass_pos_x=0.0,delta_mass_pos_y=0.0,delta_mass_pos_z=0.0,delta_mass_moment_of_inertia_x=0.0,delta_mass_moment_of_inertia_y=0.0,delta_mass_moment_of_inertia_z=0.0,|,ret=0\n\
C,725,7369183400,2,1,ed_fm_get_param,param_enum=2122,|,ret=0.0\n\
C,726,7369183700,2,1,ed_fm_get_param,param_enum=2001,|,ret=0.0\n\
C,727,7369184000,2,1,ed_fm_get_param,param_enum=2002,|,ret=0.0\n\
C,728,7369184200,2,1,ed_fm_get_param,param_enum=2005,|,ret=0.0\n\
C,729,7369184400,2,1,ed_fm_get_param,param_enum=2006,|,ret=0.0\n\
C,730,7369185500,2,1,ed_fm_suspension_feedback,idx=0,acting_force_0=0.0,acting_force_1=0.0,acting_force_2=0.0,acting_force_point_0=0.0,acting_force_point_1=0.0,acting_force_point_2=0.0,integrity_factor=0.0,struct_compression=0.0,wheel_speed_X=0.0,|\n\
C,731,7369186300,2,1,ed_fm_get_param,param_enum=2011,|,ret=0.0\n\
C,732,7369186500,2,1,ed_fm_get_param,param_enum=2012,|,ret=0.0\n\
C,733,7369186700,2,1,ed_fm_get_param,param_enum=2015,|,ret=0.0\n\
C,734,7369186900,2,1,ed_fm_get_param,param_enum=2016,|,ret=0.0\n\
C,735,7369187700,2,1,ed_fm_suspension_feedback,idx=1,acting_force_0=0.0,acting_force_1=0.0,acting_force_2=0.0,acting_force_point_0=0.0,acting_force_point_1=0.0,acting_force_point_2=0.0,integrity_factor=0.0,struct_compression=0.0,wheel_speed_X=0.0,|\n\
C,736,7369188500,2,1,ed_fm_get_param,param_enum=2021,|,ret=0.0\n\
C,737,7369188700,2,1,ed_fm_get_param,param_enum=2022,|,ret=0.0\n\
C,738,7369188900,2,1,ed_fm_get_param,param_enum=2025,|,ret=0.0\n\
C,739,7369189100,2,1,ed_fm_get_param,param_enum=2026,|,ret=0.0\n\
C,740,7369189600,2,1,ed_fm_suspension_feedback,idx=2,acting_force_0=0.0,acting_force_1=0.0,acting_force_2=0.0,acting_force_point_0=0.0,acting_force_point_1=0.0,acting_force_point_2=0.0,integrity_factor=0.0,struct_compression=0.0,wheel_speed_X=0.0,|\n\
C,741,7369190300,2,1,ed_fm_add_local_force,x=0.0,y=0.0,z=0.0,pos_x=0.0,pos_y=0.0,pos_z=0.0,|,x=0.0,y=-0.0,z=0.0,pos_x=0.0,pos_y=0.0,pos_z=0.0\n\
C,742,7369191100,2,1,ed_fm_add_local_moment,x=0.0,y=0.0,z=0.0,|,x=0.0,y=-0.0,z=0.0\n\
C,743,7369191600,2,1,ed_fm_add_global_force,x=0.0,y=0.0,z=0.0,pos_x=0.0,pos_y=0.0,pos_z=0.0,|,x=0.0,y=0.0,z=0.0,pos_x=0.0,pos_y=0.0,pos_z=0.0\n\
C,744,7369192400,2,1,ed_fm_add_global_moment,x=0.0,y=0.0,z=0.0,|,x=0.0,y=0.0,z=0.0\n\
C,745,7369192800,2,1,ed_fm_add_local_force_component,x=0.0,y=0.0,z=0.0,pos_x=0.0,pos_y=0.0,pos_z=0.0,|,ret=0\n\
C,746,7369193200,2,1,ed_fm_add_local_moment_component,x=0.0,y=0.0,z=0.0,|,ret=0\n\
C,747,7369193600,2,1,ed_fm_add_global_force_component,x=0.0,y=0.0,z=0.0,pos_x=0.0,pos_y=0.0,pos_z=0.0,|,ret=0\n\
C,748,7369194000,2,1,ed_fm_add_global_moment_component,x=0.0,y=0.0,z=0.0,|,ret=0\n\
C,749,7369194300,2,1,ed_fm_get_shake_amplitude,|,ret=0.0\n\
C,750,7369194600,2,1,ed_fm_get_param,param_enum=100,|,ret=0.0\n\
C,751,7369195000,2,1,ed_fm_get_param,param_enum=2131,|,ret=0.0\n\
C,752,7369195200,2,1,ed_fm_get_param,param_enum=2102,|,ret=0.0\n\
C,753,7369195600,2,1,ed_fm_pop_simulation_event,out=*,|,ret=0\n\
C,754,7369195900,2,1,ed_fm_LERX_vortex_update,idx=0,out=*,|,ret=0\n\
C,755,7369196200,2,1,ed_fm_LERX_vortex_update,idx=1,out=*,|,ret=0\n\
C,756,7369197800,2,1,ed_fm_LERX_vortex_update,idx=2,out=*,|,ret=0\n\
C,757,7369200700,2,1,ed_fm_get_internal_fuel,|,ret=0.0\n\
C,758,7369201000,2,1,ed_fm_get_external_fuel,|,ret=0.0\n\
C,759,7369201900,2,1,ed_fm_set_draw_args_v2,array=*,size=1024,|\n\
C,760,7369203700,2,1,ed_fm_get_param,param_enum=203,|,ret=0.0\n\
C,761,7369203900,2,1,ed_fm_get_param,param_enum=103,|,ret=0.0\n\
C,762,7369206500,2,1,ed_fm_get_param,param_enum=10005,|,ret=0.0\n\
C,763,7369206800,2,1,ed_fm_get_param,param_enum=10004,|,ret=0.0\n\
C,764,7369207100,2,1,ed_fm_get_param,param_enum=10006,|,ret=0.0\n\
C,765,7369207300,2,1,ed_fm_get_param,param_enum=10007,|,ret=0.0\n\
C,766,7369207500,2,1,ed_fm_get_param,param_enum=10008,|,ret=0.0\n\
C,767,7369207800,2,1,ed_fm_get_param,param_enum=103,|,ret=0.0\n\
C,768,7369207900,2,1,ed_fm_get_param,param_enum=203,|,ret=0.0\n\
C,769,7369208200,2,1,ed_fm_get_param,param_enum=101,|,ret=0.0\n\
C,770,7369208400,2,1,ed_fm_get_param,param_enum=201,|,ret=0.0\n\
C,771,7369208600,2,1,ed_fm_get_param,param_enum=114,|,ret=0.0\n\
C,772,7369208800,2,1,ed_fm_get_param,param_enum=214,|,ret=0.0\n\
C,773,7369209000,2,1,ed_fm_get_param,param_enum=112,|,ret=0.0\n\
C,774,7369209200,2,1,ed_fm_get_param,param_enum=212,|,ret=0.0\n\
C,775,7369209700,2,1,ed_fm_get_param,param_enum=2132,|,ret=0.0\n\
C,776,7369209900,2,1,ed_fm_get_param,param_enum=109,|,ret=0.0\n\
C,777,7369210200,2,1,ed_fm_get_param,param_enum=110,|,ret=0.0\n\
C,778,7369210400,2,1,ed_fm_get_param,param_enum=124,|,ret=0.0\n\
C,779,7369210600,2,1,ed_fm_get_param,param_enum=8,|,ret=0.0\n\
C,780,7369210800,2,1,ed_fm_get_param,param_enum=2127,|,ret=0.0\n\
C,781,7369211100,2,1,ed_fm_get_param,param_enum=2123,|,ret=0.0\n\
C,782,7369211300,2,1,ed_fm_get_param,param_enum=2128,|,ret=0.0\n\
C,783,7369211500,2,1,ed_fm_get_param,param_enum=2124,|,ret=0.0\n\
C,784,7369211700,2,1,ed_fm_get_param,param_enum=2129,|,ret=0.0\n\
C,785,7369211900,2,1,ed_fm_get_param,param_enum=2130,|,ret=0.0\n\
C,786,7369212200,2,1,ed_fm_get_param,param_enum=2125,|,ret=0.0\n\
C,787,7369212400,2,1,ed_fm_get_param,param_enum=2126,|,ret=0.0\n\
C,788,7369212600,2,1,ed_fm_get_param,param_enum=2136,|,ret=0.0\n\
C,789,7369212900,2,1,ed_fm_get_param,param_enum=2137,|,ret=0.0\n\
C,790,7369213100,2,1,ed_fm_get_param,param_enum=2134,|,ret=0.0\n\
C,791,7369213300,2,1,ed_fm_get_param,param_enum=2135,|,ret=0.0\n\
C,792,7369217600,2,1,ed_fm_get_param,param_enum=8,|,ret=0.0\n\
C,793,7369217900,2,1,ed_fm_get_param,param_enum=108,|,ret=0.0\n\
C,794,7369219200,2,1,ed_fm_get_param,param_enum=105,|,ret=0.0\n\
C,795,7369219500,2,1,ed_fm_get_param,param_enum=205,|,ret=0.0\n\
C,796,7369219700,2,1,ed_fm_get_param,param_enum=11,|,ret=0.0\n\
C,797,7369220700,2,1,ed_fm_enable_debug_info,|,ret=0\n\
C,798,7369221200,2,1,ed_fm_set_surface,h=18.01001739501953,h_obj=18.01001739501953,surface_type=22,normal_x=0.0,normal_y=1.0,normal_z=0.0,|\n\
C,799,7369221900,2,1,ed_fm_set_current_mass_state,mass=1000.0,center_of_mass_x=0.0,center_of_mass_y=0.0,center_of_mass_z=0.0,moment_of_inertia_x=2000.0,moment_of_inertia_y=10000.0,moment_of_inertia_z=10000.0,|\n\
C,800,7369222800,2,1,ed_fm_set_current_state,ax=-0.40211789798736575,ay=27.345007471084596,az=-0.5416457767486572,vx=-0.0024127073879241945,vy=0.10521004482650759,vz=-0.0032498746604919435,px=-318000.0000072381,py=18.95998062809346,pz=635799.9999902503,omegadotx=0.323776150226593,omegadoty=-0.28946558818817136,omegadotz=-19.898572311496736,omegax=0.001942656901359558,omegay=-0.0017367935291290283,omegaz=-0.11939143386898042,quaternion_x=0.0,quaternion_y=0.0,quaternion_z=0.0,quaternion_w=1.0,|\n\
C,801,7369225600,2,1,ed_fm_set_current_state_body_axis,ax=-0.40211789798736575,ay=27.345007471084596,az=-0.5416457767486572,vx=-0.0024127073879241945,vy=0.10521004482650759,vz=-0.0032498746604919435,wind_vx=0.0,wind_vy=0.0,wind_vz=0.0,omegadotx=0.323776150226593,omegadoty=-0.28946558818817136,omegadotz=-19.898572311496736,omegax=0.001942656901359558,omegay=-0.0017367935291290283,omegaz=-0.11939143386898042,yaw=-0.0,pitch=0.0,roll=0.0,common_angle_of_attack=-0.0,common_angle_of_slide=0.0,|\n\
C,802,7369227800,2,1,ed_fm_set_atmosphere,h=18.95998062809346,t=293.02676012591735,a=343.129934891425,ro=1.197021270824339,p=101101.19985165738,wind_vx=0.0,wind_vy=0.0,wind_vz=0.0,|\n\
C,803,7369230700,2,1,ed_fm_set_clouds_density,density=0.0,precipation=-1.0,|\n\
C,804,7369231100,2,1,ed_fm_wind_vector_field_update_request,field=~,field_points_count=0,field_point_size_in_bytes=48,space=0,|,field=~,field_points_count=0\n\
C,805,7369231600,2,1,ed_fm_wind_vector_field_done,|\n\
C,806,7369231800,2,1,ed_fm_simulate,dt=0.006,|\n";

/// The same calls in format 2, with their `E` lines.
const FRAME_2_FORMAT_2: &str = "\
E,1,change_mass,delta_mass,delta_mass_pos_x,delta_mass_pos_y,delta_mass_pos_z,delta_mass_moment_of_inertia_x,delta_mass_moment_of_inertia_y,delta_mass_moment_of_inertia_z,|,ret\n\
C,724,7369182900,2,1,1,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0\n\
E,2,get_param,param_enum,|,ret\n\
C,725,7369183400,2,1,2,2122,0.0\n\
C,726,7369183700,2,1,2,2001,0.0\n\
C,727,7369184000,2,1,2,2002,0.0\n\
C,728,7369184200,2,1,2,2005,0.0\n\
C,729,7369184400,2,1,2,2006,0.0\n\
E,3,suspension_feedback,idx,acting_force_0,acting_force_1,acting_force_2,acting_force_point_0,acting_force_point_1,acting_force_point_2,integrity_factor,struct_compression,wheel_speed_X,|\n\
C,730,7369185500,2,1,3,0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0\n\
C,731,7369186300,2,1,2,2011,0.0\n\
C,732,7369186500,2,1,2,2012,0.0\n\
C,733,7369186700,2,1,2,2015,0.0\n\
C,734,7369186900,2,1,2,2016,0.0\n\
C,735,7369187700,2,1,3,1,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0\n\
C,736,7369188500,2,1,2,2021,0.0\n\
C,737,7369188700,2,1,2,2022,0.0\n\
C,738,7369188900,2,1,2,2025,0.0\n\
C,739,7369189100,2,1,2,2026,0.0\n\
C,740,7369189600,2,1,3,2,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0\n\
E,4,add_local_force,x,y,z,pos_x,pos_y,pos_z,|,x,y,z,pos_x,pos_y,pos_z\n\
C,741,7369190300,2,1,4,0.0,0.0,0.0,0.0,0.0,0.0,0.0,-0.0,0.0,0.0,0.0,0.0\n\
E,5,add_local_moment,x,y,z,|,x,y,z\n\
C,742,7369191100,2,1,5,0.0,0.0,0.0,0.0,-0.0,0.0\n\
E,6,add_global_force,x,y,z,pos_x,pos_y,pos_z,|,x,y,z,pos_x,pos_y,pos_z\n\
C,743,7369191600,2,1,6,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0\n\
E,7,add_global_moment,x,y,z,|,x,y,z\n\
C,744,7369192400,2,1,7,0.0,0.0,0.0,0.0,0.0,0.0\n\
E,8,add_local_force_component,x,y,z,pos_x,pos_y,pos_z,|,ret\n\
C,745,7369192800,2,1,8,0.0,0.0,0.0,0.0,0.0,0.0,0\n\
E,9,add_local_moment_component,x,y,z,|,ret\n\
C,746,7369193200,2,1,9,0.0,0.0,0.0,0\n\
E,10,add_global_force_component,x,y,z,pos_x,pos_y,pos_z,|,ret\n\
C,747,7369193600,2,1,10,0.0,0.0,0.0,0.0,0.0,0.0,0\n\
E,11,add_global_moment_component,x,y,z,|,ret\n\
C,748,7369194000,2,1,11,0.0,0.0,0.0,0\n\
E,12,get_shake_amplitude,|,ret\n\
C,749,7369194300,2,1,12,0.0\n\
C,750,7369194600,2,1,2,100,0.0\n\
C,751,7369195000,2,1,2,2131,0.0\n\
C,752,7369195200,2,1,2,2102,0.0\n\
E,13,pop_simulation_event,out,|,ret\n\
C,753,7369195600,2,1,13,*,0\n\
E,14,LERX_vortex_update,idx,out,|,ret\n\
C,754,7369195900,2,1,14,0,*,0\n\
C,755,7369196200,2,1,14,1,*,0\n\
C,756,7369197800,2,1,14,2,*,0\n\
E,15,get_internal_fuel,|,ret\n\
C,757,7369200700,2,1,15,0.0\n\
E,16,get_external_fuel,|,ret\n\
C,758,7369201000,2,1,16,0.0\n\
E,17,set_draw_args_v2,array,size,|\n\
C,759,7369201900,2,1,17,*,1024\n\
C,760,7369203700,2,1,2,203,0.0\n\
C,761,7369203900,2,1,2,103,0.0\n\
C,762,7369206500,2,1,2,10005,0.0\n\
C,763,7369206800,2,1,2,10004,0.0\n\
C,764,7369207100,2,1,2,10006,0.0\n\
C,765,7369207300,2,1,2,10007,0.0\n\
C,766,7369207500,2,1,2,10008,0.0\n\
C,767,7369207800,2,1,2,103,0.0\n\
C,768,7369207900,2,1,2,203,0.0\n\
C,769,7369208200,2,1,2,101,0.0\n\
C,770,7369208400,2,1,2,201,0.0\n\
C,771,7369208600,2,1,2,114,0.0\n\
C,772,7369208800,2,1,2,214,0.0\n\
C,773,7369209000,2,1,2,112,0.0\n\
C,774,7369209200,2,1,2,212,0.0\n\
C,775,7369209700,2,1,2,2132,0.0\n\
C,776,7369209900,2,1,2,109,0.0\n\
C,777,7369210200,2,1,2,110,0.0\n\
C,778,7369210400,2,1,2,124,0.0\n\
C,779,7369210600,2,1,2,8,0.0\n\
C,780,7369210800,2,1,2,2127,0.0\n\
C,781,7369211100,2,1,2,2123,0.0\n\
C,782,7369211300,2,1,2,2128,0.0\n\
C,783,7369211500,2,1,2,2124,0.0\n\
C,784,7369211700,2,1,2,2129,0.0\n\
C,785,7369211900,2,1,2,2130,0.0\n\
C,786,7369212200,2,1,2,2125,0.0\n\
C,787,7369212400,2,1,2,2126,0.0\n\
C,788,7369212600,2,1,2,2136,0.0\n\
C,789,7369212900,2,1,2,2137,0.0\n\
C,790,7369213100,2,1,2,2134,0.0\n\
C,791,7369213300,2,1,2,2135,0.0\n\
C,792,7369217600,2,1,2,8,0.0\n\
C,793,7369217900,2,1,2,108,0.0\n\
C,794,7369219200,2,1,2,105,0.0\n\
C,795,7369219500,2,1,2,205,0.0\n\
C,796,7369219700,2,1,2,11,0.0\n\
E,18,enable_debug_info,|,ret\n\
C,797,7369220700,2,1,18,0\n\
E,19,set_surface,h,h_obj,surface_type,normal_x,normal_y,normal_z,|\n\
C,798,7369221200,2,1,19,18.01001739501953,18.01001739501953,22,0.0,1.0,0.0\n\
E,20,set_current_mass_state,mass,center_of_mass_x,center_of_mass_y,center_of_mass_z,moment_of_inertia_x,moment_of_inertia_y,moment_of_inertia_z,|\n\
C,799,7369221900,2,1,20,1000.0,0.0,0.0,0.0,2000.0,10000.0,10000.0\n\
E,21,set_current_state,ax,ay,az,vx,vy,vz,px,py,pz,omegadotx,omegadoty,omegadotz,omegax,omegay,omegaz,quaternion_x,quaternion_y,quaternion_z,quaternion_w,|\n\
C,800,7369222800,2,1,21,-0.40211789798736575,27.345007471084596,-0.5416457767486572,-0.0024127073879241945,0.10521004482650759,-0.0032498746604919435,-318000.0000072381,18.95998062809346,635799.9999902503,0.323776150226593,-0.28946558818817136,-19.898572311496736,0.001942656901359558,-0.0017367935291290283,-0.11939143386898042,0.0,0.0,0.0,1.0\n\
E,22,set_current_state_body_axis,ax,ay,az,vx,vy,vz,wind_vx,wind_vy,wind_vz,omegadotx,omegadoty,omegadotz,omegax,omegay,omegaz,yaw,pitch,roll,common_angle_of_attack,common_angle_of_slide,|\n\
C,801,7369225600,2,1,22,-0.40211789798736575,27.345007471084596,-0.5416457767486572,-0.0024127073879241945,0.10521004482650759,-0.0032498746604919435,0.0,0.0,0.0,0.323776150226593,-0.28946558818817136,-19.898572311496736,0.001942656901359558,-0.0017367935291290283,-0.11939143386898042,-0.0,0.0,0.0,-0.0,0.0\n\
E,23,set_atmosphere,h,t,a,ro,p,wind_vx,wind_vy,wind_vz,|\n\
C,802,7369227800,2,1,23,18.95998062809346,293.02676012591735,343.129934891425,1.197021270824339,101101.19985165738,0.0,0.0,0.0\n\
E,24,set_clouds_density,density,precipation,|\n\
C,803,7369230700,2,1,24,0.0,-1.0\n\
E,25,wind_vector_field_update_request,field,field_points_count,field_point_size_in_bytes,space,|,field,field_points_count\n\
C,804,7369231100,2,1,25,~,0,48,0,~,0\n\
E,26,wind_vector_field_done,|\n\
C,805,7369231600,2,1,26\n\
E,27,simulate,dt,|\n\
C,806,7369231800,2,1,27,0.006\n";

#[test]
fn format_2_parses_to_the_same_calls_as_format_1_in_at_most_0_6_of_the_bytes() {
    let one = parse(FRAME_2_FORMAT_1).unwrap();
    let two: Vec<Line> = parse(FRAME_2_FORMAT_2)
        .unwrap()
        .into_iter()
        .filter(|l| !matches!(l, Line::Schema(_)))
        .collect();
    assert_eq!(one.len(), 83);
    assert_eq!(one, two);
    let c_bytes: usize = FRAME_2_FORMAT_2
        .lines()
        .filter(|l| l.starts_with("C,"))
        .map(|l| l.len() + 1)
        .sum();
    // The E lines are written once per log, so the C lines carry the ratio.
    assert!(
        c_bytes * 10 <= FRAME_2_FORMAT_1.len() * 6,
        "{c_bytes} of {}",
        FRAME_2_FORMAT_1.len()
    );
}

#[test]
fn schema_lines_name_the_values_of_later_call_lines() {
    let mut p = Parser::new();
    assert_eq!(
        p.line("E,3,suspension_feedback,idx,info,|").unwrap(),
        Line::Schema(Schema {
            number: 3,
            export: Export::SuspensionFeedback,
            inputs: vec!["idx".into(), "info".into()],
            outputs: vec![],
        })
    );
    p.line("E,4,get_param,param_enum,|,ret").unwrap();
    p.line("E,5,release,|").unwrap();
    let Line::Call(c) = p.line("C,9,8,7,2,3,1,~").unwrap() else {
        panic!()
    };
    assert_eq!((c.seq, c.t_ns, c.frame, c.thread), (9, 8, 7, 2));
    assert_eq!(c.export, Export::SuspensionFeedback);
    assert_eq!(c.arg("idx"), Some(&text(b"1")));
    assert_eq!(c.arg("info"), Some(&Value::Null));
    let Line::Call(c) = p.line("C,1,0,0,1,4,8,0.0").unwrap() else {
        panic!()
    };
    assert_eq!(c.out("ret").and_then(Value::f64), Some(0.0));
    let Line::Call(c) = p.line("C,1,0,0,1,5").unwrap() else {
        panic!()
    };
    assert!(c.args.is_empty() && c.out.is_empty());
    for bad in [
        "C,1,0,0,1,4,8",
        "C,1,0,0,1,4,8,0.0,1",
        "C,1,0,0,1,6,8,0.0",
        "C,1,0,0,1,4,8,a=b",
        "E,4,get_param,param_enum,|,ret",
        "E,7,nope,|",
        "E,7,get_param,param_enum",
        "E,7,get_param,a=b,|",
        "E,x,get_param,|",
    ] {
        assert!(p.line(bad).is_err(), "{bad}");
    }
    // A format-1 line still parses in a format-2 log's parser.
    let Line::Call(c) = p
        .line("C,5,1000,2,1,ed_fm_get_param,param_enum=8,|,ret=0.0")
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(c.export, Export::GetParam);
}

#[test]
fn a_call_line_without_its_schema_line_is_an_error_naming_the_line() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let log = "H,format=2,probe=a,dcs_efm=a,ed_header=a,install_path=~,cfg_path=~,pre_init=0\n\
E,1,simulate,dt,|\n\
C,1,0,0,1,1,0.006\n\
C,2,0,1,1,2,8,0.0\n";
    let e = parse(log).unwrap_err();
    assert_eq!(e.line, 4);
    assert!(e.message.contains("schema 2"), "{e}");
    let e = replay::replay(&HOST, log).unwrap_err();
    assert_eq!(e.line, 4);
    assert!(parse_line("C,1,0,0,1,1,0.006").is_err());
    // A cut that keeps the E lines and drops C lines still parses.
    let cut = "E,1,simulate,dt,|\nE,2,get_param,param_enum,|,ret\nC,2,0,1,1,2,8,0.0\n";
    assert_eq!(parse(cut).unwrap().len(), 3);
}

#[test]
fn a_format_2_log_replays() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    SEEN.lock().unwrap().clear();
    let n = replay::replay(&HOST, FRAME_2_FORMAT_2).unwrap();
    let seen = std::mem::take(&mut *SEEN.lock().unwrap());
    assert_eq!(n, 83);
    assert_eq!(seen.len(), 83);
    assert_eq!(
        seen[82],
        format!("ed_fm_simulate dt={:x}", 0.006f64.to_bits())
    );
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
