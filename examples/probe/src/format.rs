//! The probe log format, version 1.
//!
//! One record per line, fields separated by `,`, lines ended by `\n`:
//!
//! ```text
//! H,format=1,probe=<ver>,dcs_efm=<ver>,ed_header=<rev>,install_path=<p>,cfg_path=<p>,pre_init=<n>
//! C,<seq>,<t_ns>,<frame>,<thread>,<export>,<name>=<value>,...,|,<name>=<value>,...
//! K,<t_ns>,<frame>,<export>=<count>;<export>=<count>;...
//! X,<t_ns>,<frame>,dropped=<n>
//! P,<t_ns>,<frame>,<export>,panics=<n>
//! S,<t_ns>,<frame>,skipped=<n>
//! ```
//!
//! - `H`: written at each `ed_fm_configure`, before that call's `C` line. `pre_init`
//!   counts the calls made before the first `ed_fm_configure`, which are not written.
//!   `install_path` and `cfg_path` keep only the part from the last `\Mods\` on, or
//!   else the last path component, so no user folder name is written. The `C` lines
//!   of `ed_fm_set_plugin_data_install_path` and `ed_fm_configure` shorten their path
//!   the same way.
//! - `C`: one call. `seq` counts every call since load, written or not. `t_ns` is
//!   nanoseconds since the DLL's first call, written or not. `frame` counts `ed_fm_simulate` calls since
//!   load; a frame's calls carry its number and its `ed_fm_simulate` ends it. `thread`
//!   numbers threads from 1 in order of their first call. Inputs come before the
//!   `|` field, outputs after it, in the order and with the names of ED's header (the
//!   binding's `CallRecord`); the result is the output `ret`.
//! - `K`: calls per export since load, every 10 s and after `ed_fm_release`. Exports
//!   not yet called are left out.
//! - `X`: lines dropped because the buffer was full since the last `X` line.
//! - `P`: a panic the binding caught in that export; `panics` counts them since load.
//! - `S`: sampled calls not written in the frame that this frame's `ed_fm_simulate`
//!   ends, because the frame passed the probe's per-frame cap.
//!
//! Values:
//!
//! | Kind | Written as |
//! |---|---|
//! | `double`, `float` | Rust's shortest round-trip form (`0.006`, `1.0`, `-0.0`, `1e-7`, `NaN`, `inf`) |
//! | `int`, `unsigned`, `size_t` | decimal |
//! | `bool` | the byte DCS passed or the value returned, in decimal |
//! | text | its bytes, with `%XX` (upper-case hex) for `%`, `,`, `=`, `\|`, `~`, `*`, control bytes and bytes from 0x7F up |
//! | null pointer | `~` |
//! | non-null pointer, contents not logged | `*` |
//!
//! Draw-argument arrays are logged as pointer and size only.

use core::fmt::{self, Write};

use dcs_efm::{Arg, CallRecord};

/// Format version written in the `H` line.
pub const FORMAT: u32 = 1;

/// Writes text with the escapes above.
pub fn write_text(w: &mut (impl Write + ?Sized), bytes: &[u8]) -> fmt::Result {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut start = 0;
    for (i, &b) in bytes.iter().enumerate() {
        let plain = (0x20..0x7f).contains(&b) && !b"%,=|~*".contains(&b);
        if !plain {
            // SAFETY-free: the run before `i` is printable ASCII, so valid UTF-8.
            w.write_str(core::str::from_utf8(&bytes[start..i]).map_err(|_| fmt::Error)?)?;
            w.write_char('%')?;
            w.write_char(char::from(HEX[usize::from(b >> 4)]))?;
            w.write_char(char::from(HEX[usize::from(b & 0xf)]))?;
            start = i + 1;
        }
    }
    w.write_str(core::str::from_utf8(&bytes[start..]).map_err(|_| fmt::Error)?)
}

/// Writes one value.
pub fn write_arg(w: &mut (impl Write + ?Sized), a: &Arg<'_>) -> fmt::Result {
    match *a {
        Arg::F64(v) => write!(w, "{v:?}"),
        Arg::F32(v) => write!(w, "{v:?}"),
        Arg::I32(v) => write!(w, "{v}"),
        Arg::U32(v) => write!(w, "{v}"),
        Arg::Bool(v) => write!(w, "{v}"),
        Arg::Usize(v) => write!(w, "{v}"),
        Arg::Str(Some(s)) => write_text(w, s.to_bytes()),
        Arg::Bytes(b) => write_text(w, b),
        Arg::Str(None) | Arg::Null => w.write_char('~'),
        Arg::Ptr => w.write_char('*'),
    }
}

/// Position of a call in the log.
#[derive(Clone, Copy, Debug)]
pub struct Stamp {
    /// Calls since load, counting this one.
    pub seq: u64,
    /// Nanoseconds since the first call.
    pub t_ns: u64,
    /// `ed_fm_simulate` calls since load before this call.
    pub frame: u64,
    /// Thread number.
    pub thread: u32,
}

/// Writes a `C` line.
pub fn write_call(w: &mut (impl Write + ?Sized), s: Stamp, rec: &CallRecord<'_>) -> fmt::Result {
    write!(
        w,
        "C,{},{},{},{},{}",
        s.seq,
        s.t_ns,
        s.frame,
        s.thread,
        rec.export.name()
    )?;
    for (name, a) in rec.args {
        write!(w, ",{name}=")?;
        write_arg(w, a)?;
    }
    w.write_str(",|")?;
    for (name, a) in rec.out {
        write!(w, ",{name}=")?;
        write_arg(w, a)?;
    }
    w.write_char('\n')
}

/// Writes an `S` line.
pub fn write_skipped(
    w: &mut (impl Write + ?Sized),
    t_ns: u64,
    frame: u64,
    skipped: u64,
) -> fmt::Result {
    writeln!(w, "S,{t_ns},{frame},skipped={skipped}")
}

/// Writes a `P` line.
pub fn write_panic(
    w: &mut (impl Write + ?Sized),
    t_ns: u64,
    frame: u64,
    export: &str,
    panics: u64,
) -> fmt::Result {
    writeln!(w, "P,{t_ns},{frame},{export},panics={panics}")
}

/// What the `H` line records.
pub struct Header<'a> {
    /// The probe's version.
    pub probe: &'a str,
    /// `dcs-efm`'s version.
    pub dcs_efm: &'a str,
    /// ED's header revision.
    pub ed_header: &'a str,
    /// The install path DCS gave.
    pub install_path: Option<&'a [u8]>,
    /// `ed_fm_configure`'s `cfg_path`.
    pub cfg_path: Option<&'a [u8]>,
    /// Calls before the first configure.
    pub pre_init: u64,
}

/// Writes an `H` line.
pub fn write_header(w: &mut (impl Write + ?Sized), h: &Header<'_>) -> fmt::Result {
    write!(
        w,
        "H,format={FORMAT},probe={},dcs_efm={},ed_header={},install_path=",
        h.probe, h.dcs_efm, h.ed_header
    )?;
    match h.install_path {
        Some(p) => write_text(w, p)?,
        None => w.write_char('~')?,
    }
    w.write_str(",cfg_path=")?;
    match h.cfg_path {
        Some(p) => write_text(w, p)?,
        None => w.write_char('~')?,
    }
    writeln!(w, ",pre_init={}", h.pre_init)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcs_efm::Export;

    fn s(f: impl FnOnce(&mut String) -> fmt::Result) -> String {
        let mut out = String::new();
        f(&mut out).unwrap();
        out
    }

    #[test]
    fn text_escapes_separators_and_control_bytes() {
        assert_eq!(
            s(|w| write_text(w, b"a,b=c%d|e~f*g\nh\x7f\xc3\xa9 i")),
            "a%2Cb%3Dc%25d%7Ce%7Ef%2Ag%0Ah%7F%C3%A9 i"
        );
        assert_eq!(s(|w| write_text(w, b"")), "");
    }

    #[test]
    fn floats_round_trip() {
        for v in [0.006, 1.0, -0.0, 1e-7, 1e300, f64::MIN_POSITIVE, 518.909973] {
            let t = s(|w| write_arg(w, &Arg::F64(v)));
            assert_eq!(t.parse::<f64>().unwrap().to_bits(), v.to_bits(), "{t}");
        }
        for v in [518.91f32, -0.5, 1e-30, f32::MAX] {
            let t = s(|w| write_arg(w, &Arg::F32(v)));
            assert_eq!(t.parse::<f32>().unwrap().to_bits(), v.to_bits(), "{t}");
        }
        assert_eq!(s(|w| write_arg(w, &Arg::F64(f64::NAN))), "NaN");
    }

    #[test]
    fn call_line_has_inputs_then_outputs() {
        let rec = CallRecord {
            export: Export::GetParam,
            args: &[("param_enum", Arg::U32(8))],
            out: &[("ret", Arg::F64(0.0))],
            panicked: false,
        };
        let st = Stamp {
            seq: 5,
            t_ns: 1000,
            frame: 2,
            thread: 1,
        };
        assert_eq!(
            s(|w| write_call(w, st, &rec)),
            "C,5,1000,2,1,ed_fm_get_param,param_enum=8,|,ret=0.0\n"
        );
        let rec = CallRecord {
            export: Export::SetPropertyString,
            args: &[
                ("property_name", Arg::Str(Some(c"livery"))),
                ("value", Arg::Str(None)),
            ],
            out: &[],
            panicked: false,
        };
        assert_eq!(
            s(|w| write_call(w, st, &rec)),
            "C,5,1000,2,1,ed_fm_set_property_string,property_name=livery,value=~,|\n"
        );
    }

    #[test]
    fn header_line() {
        let h = Header {
            probe: "0.1.0",
            dcs_efm: "0.1.0",
            ed_header: "r",
            install_path: Some(b"C:\\Saved Games\\DCS\\Mods\\aircraft\\P"),
            cfg_path: None,
            pre_init: 1,
        };
        assert_eq!(
            s(|w| write_header(w, &h)),
            "H,format=1,probe=0.1.0,dcs_efm=0.1.0,ed_header=r,\
             install_path=C:\\Saved Games\\DCS\\Mods\\aircraft\\P,cfg_path=~,pre_init=1\n"
        );
    }
}
