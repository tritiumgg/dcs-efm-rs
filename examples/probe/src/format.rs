//! The probe log format, version 2.
//!
//! One record per line, fields separated by `,`, lines ended by `\n`:
//!
//! ```text
//! H,format=2,probe=<ver>,dcs_efm=<ver>,ed_header=<rev>,install_path=<p>,cfg_path=<p>,pre_init=<n>
//! E,<schema>,<export>,<input name>,...,|,<output name>,...
//! C,<seq>,<t_ns>,<frame>,<thread>,<schema>,<value>,...
//! K,<t_ns>,<frame>,<export>=<count>;<export>=<count>;...
//! X,<t_ns>,<frame>,dropped=<n>
//! P,<t_ns>,<frame>,<export>,panics=<n>
//! S,<t_ns>,<frame>,skipped=<n>
//! D,<t_ns>,<frame>,<export>,<index>=<value>;<index>=<value>;...
//! ```
//!
//! - `H`: written at each `ed_fm_configure`, before that call's `C` line. `pre_init`
//!   counts the calls made before the first `ed_fm_configure`, which are not written.
//!   `install_path` and `cfg_path` keep only the part from the last `\Mods\` on, or
//!   else the last path component, so no user folder name is written. The `C` lines
//!   of `ed_fm_set_plugin_data_install_path` and `ed_fm_configure` shorten their path
//!   the same way.
//! - `E`: a schema: an export, without its `ed_fm_` prefix, and the names of its
//!   inputs, then `|`, then the names of its outputs, in the order and with the names
//!   of ED's header (the binding's `CallRecord`); the result is the output `ret`.
//!   `schema` numbers schemas from 1 in order of first use. An export has one schema
//!   per set of names; a null pointer input can change them (`info=~` in place of the
//!   fields it points to). A schema's `E` line comes before its first `C` line, and
//!   no number is defined twice in one log. After a failed file write, the probe
//!   writes each schema again under a new number.
//! - `C`: one call. `seq` counts every call since load, written or not. `t_ns` is
//!   nanoseconds since the DLL's first call, written or not. `frame` counts
//!   `ed_fm_simulate` calls since load; a frame's calls carry its number and its
//!   `ed_fm_simulate` ends it. `thread` numbers threads from 1 in order of their first
//!   call. The values follow, inputs then outputs, one per name of the schema.
//! - `K`: calls per export since load, every 10 s and after `ed_fm_release`. Exports
//!   not yet called are left out.
//! - `X`: lines dropped since the last `X` line. A line is dropped when the buffer is
//!   full, and the `C` lines appended while a file write fails are dropped too. A new
//!   schema's `E` line and the `C` line after it count as one. A failed file write
//!   loses its whole batch, uncounted: the probe cuts the file back to its length
//!   before the batch, so no partial line stays, and writes each schema's `E` line
//!   again before its next `C` line, so the log still parses, but the calls in the
//!   lost batch are gone. If the file cannot be cut back, the probe writes nothing
//!   more to it.
//! - `P`: a panic the binding caught in that export; `panics` counts them since load.
//! - `S`: sampled calls not written in the frame that this frame's `ed_fm_simulate`
//!   ends, because the frame passed the probe's per-frame cap.
//! - `D`: the entries of a draw-argument array, passed to the draw-argument export
//!   `export`, that differ on entry from what the probe left there after its previous
//!   call to that export. The first call lists every entry that is not `+0.0`.
//!   `index` is the entry's 0-based index, in increasing order, and `value` its
//!   `float`. `t_ns` and `frame` are those of the call.
//!
//! Every line stands alone apart from a `C` line's schema, so a log keeps parsing
//! with any of its `C` or `D` lines removed, as long as every `E` line stays.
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
//! A `C` line logs a draw-argument array as pointer and size only; its entries go in
//! `D` lines.

use core::fmt::{self, Write};

use dcs_efm::{Arg, CallRecord, EXPORTS};

/// Format version written in the `H` line.
pub const FORMAT: u32 = 2;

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

/// Most schemas [`Schemas`] holds for one export.
pub const MAX_SCHEMAS_PER_EXPORT: usize = 4;
/// Most input and output names [`Schemas`] holds for one schema.
pub const MAX_NAMES: usize = 32;

#[derive(Clone, Copy)]
struct Slot {
    /// Schema number; 0 for a free slot.
    number: u32,
    inputs: usize,
    names: [&'static str; MAX_NAMES],
    len: usize,
}

const FREE: Slot = Slot {
    number: 0,
    inputs: 0,
    names: [""; MAX_NAMES],
    len: 0,
};

impl Slot {
    fn matches(&self, rec: &CallRecord<'_>) -> bool {
        self.inputs == rec.args.len()
            && self.len == rec.args.len() + rec.out.len()
            && rec
                .args
                .iter()
                .chain(rec.out)
                .zip(&self.names)
                .all(|((n, _), m)| n == m)
    }
}

/// The schemas a format-2 log has defined, so each `E` line is written once.
///
/// Fixed size, so writing never allocates. A call whose schema does not fit
/// ([`MAX_SCHEMAS_PER_EXPORT`], [`MAX_NAMES`]) is not written: [`Schemas::write_call`]
/// returns an error.
pub struct Schemas {
    slots: [[Slot; MAX_SCHEMAS_PER_EXPORT]; EXPORTS.len()],
    next: u32,
}

impl Default for Schemas {
    fn default() -> Self {
        Self::new()
    }
}

impl Schemas {
    /// No schema defined yet: for a new log.
    pub const fn new() -> Self {
        Self {
            slots: [[FREE; MAX_SCHEMAS_PER_EXPORT]; EXPORTS.len()],
            next: 1,
        }
    }

    /// Forgets every schema, so each is written again, under a new number, before its
    /// next call. Numbers already used stay used.
    pub fn forget(&mut self) {
        self.slots = [[FREE; MAX_SCHEMAS_PER_EXPORT]; EXPORTS.len()];
    }

    /// Writes the call's `E` line if its schema is new, then its `C` line. The schema
    /// counts as defined only if both writes succeed, so a caller that drops a failed
    /// write whole (the probe's sink) never leaves a `C` line without its `E` line.
    pub fn write_call(
        &mut self,
        w: &mut (impl Write + ?Sized),
        s: Stamp,
        rec: &CallRecord<'_>,
    ) -> fmt::Result {
        let slots = &mut self.slots[rec.export.index()];
        let number = match slots.iter().find(|x| x.number != 0 && x.matches(rec)) {
            Some(x) => x.number,
            None => {
                let len = rec.args.len() + rec.out.len();
                let free = slots.iter().position(|x| x.number == 0);
                let (Some(i), true) = (free, len <= MAX_NAMES) else {
                    return Err(fmt::Error);
                };
                let short = rec.export.name();
                let short = short.strip_prefix("ed_fm_").unwrap_or(short);
                write!(w, "E,{},{short}", self.next)?;
                for (name, _) in rec.args {
                    write!(w, ",{name}")?;
                }
                w.write_str(",|")?;
                for (name, _) in rec.out {
                    write!(w, ",{name}")?;
                }
                w.write_char('\n')?;
                write_values(w, s, self.next, rec)?;
                let mut slot = Slot {
                    number: self.next,
                    inputs: rec.args.len(),
                    len,
                    ..FREE
                };
                for (n, (name, _)) in slot.names.iter_mut().zip(rec.args.iter().chain(rec.out)) {
                    *n = name;
                }
                slots[i] = slot;
                self.next += 1;
                return Ok(());
            }
        };
        write_values(w, s, number, rec)
    }
}

/// Writes a format-2 `C` line.
fn write_values(
    w: &mut (impl Write + ?Sized),
    s: Stamp,
    schema: u32,
    rec: &CallRecord<'_>,
) -> fmt::Result {
    write!(
        w,
        "C,{},{},{},{},{schema}",
        s.seq, s.t_ns, s.frame, s.thread
    )?;
    for (_, a) in rec.args.iter().chain(rec.out) {
        w.write_char(',')?;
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

/// Writes a `D` line: `entries` are `(index, value)` pairs, in increasing index
/// order. `export` is the draw-argument export's full name.
pub fn write_draw(
    w: &mut (impl Write + ?Sized),
    t_ns: u64,
    frame: u64,
    export: &str,
    entries: impl IntoIterator<Item = (usize, f32)>,
) -> fmt::Result {
    write!(w, "D,{t_ns},{frame},{export},")?;
    for (i, (index, value)) in entries.into_iter().enumerate() {
        if i > 0 {
            w.write_char(';')?;
        }
        write!(w, "{index}={value:?}")?;
    }
    w.write_char('\n')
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
        let mut sc = Schemas::new();
        assert_eq!(
            s(|w| sc.write_call(w, st, &rec)),
            "E,1,get_param,param_enum,|,ret\nC,5,1000,2,1,1,8,0.0\n"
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
            s(|w| sc.write_call(w, st, &rec)),
            "E,2,set_property_string,property_name,value,|\nC,5,1000,2,1,2,livery,~\n"
        );
    }

    #[test]
    fn format_2_writes_each_schema_once_before_its_first_call() {
        let st = Stamp {
            seq: 5,
            t_ns: 1000,
            frame: 2,
            thread: 1,
        };
        let param = CallRecord {
            export: Export::GetParam,
            args: &[("param_enum", Arg::U32(8))],
            out: &[("ret", Arg::F64(0.0))],
            panicked: false,
        };
        let post = CallRecord {
            export: Export::SuspensionFeedback,
            args: &[("idx", Arg::I32(1)), ("info", Arg::Null)],
            out: &[],
            panicked: false,
        };
        let post_info = CallRecord {
            export: Export::SuspensionFeedback,
            args: &[("idx", Arg::I32(1)), ("integrity_factor", Arg::F64(1.0))],
            out: &[],
            panicked: false,
        };
        let mut sc = Schemas::new();
        let mut out = String::new();
        for rec in [&param, &param, &post, &post_info, &post] {
            sc.write_call(&mut out, st, rec).unwrap();
        }
        assert_eq!(
            out,
            "E,1,get_param,param_enum,|,ret\n\
             C,5,1000,2,1,1,8,0.0\n\
             C,5,1000,2,1,1,8,0.0\n\
             E,2,suspension_feedback,idx,info,|\n\
             C,5,1000,2,1,2,1,~\n\
             E,3,suspension_feedback,idx,integrity_factor,|\n\
             C,5,1000,2,1,3,1,1.0\n\
             C,5,1000,2,1,2,1,~\n"
        );
    }

    #[test]
    fn format_2_defines_a_schema_only_when_its_lines_are_written() {
        let st = Stamp {
            seq: 1,
            t_ns: 0,
            frame: 0,
            thread: 1,
        };
        let rec = CallRecord {
            export: Export::Simulate,
            args: &[("dt", Arg::F64(0.006))],
            out: &[],
            panicked: false,
        };
        struct Full;
        impl Write for Full {
            fn write_str(&mut self, _: &str) -> fmt::Result {
                Err(fmt::Error)
            }
        }
        let mut sc = Schemas::new();
        assert!(sc.write_call(&mut Full, st, &rec).is_err());
        let mut out = String::new();
        sc.write_call(&mut out, st, &rec).unwrap();
        assert_eq!(out, "E,1,simulate,dt,|\nC,1,0,0,1,1,0.006\n");
        // A schema that does not fit is an error, and nothing is defined.
        let many = [("x", Arg::F64(0.0)); MAX_NAMES + 1];
        let big = CallRecord { args: &many, ..rec };
        assert!(sc.write_call(&mut String::new(), st, &big).is_err());
    }

    #[test]
    fn draw_line_parses_back_to_its_values() {
        use dcs_efm::replay::{Line, parse_line};
        let entries = [(0, 0.25f32), (7, -1.0), (512, f32::MAX), (1023, 1e-7)];
        for (export, list) in [
            (Export::SetDrawArgsV2, &entries[..]),
            (Export::SetFc3CockpitDrawArgsV2, &[][..]),
        ] {
            let line = s(|w| write_draw(w, 9, 3, export.name(), list.iter().copied()));
            assert!(line.ends_with('\n'));
            assert_eq!(
                parse_line(line.trim_end_matches('\n')).unwrap(),
                Line::DrawArgs {
                    t_ns: 9,
                    frame: 3,
                    export,
                    entries: list.to_vec(),
                }
            );
        }
        assert_eq!(
            s(|w| write_draw(w, 9, 3, "ed_fm_set_draw_args_v2", [(2, 0.5), (5, 1.0)])),
            "D,9,3,ed_fm_set_draw_args_v2,2=0.5;5=1.0\n"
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
            "H,format=2,probe=0.1.0,dcs_efm=0.1.0,ed_header=r,\
             install_path=C:\\Saved Games\\DCS\\Mods\\aircraft\\P,cfg_path=~,pre_init=1\n"
        );
    }
}
