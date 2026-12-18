//! Replay of a probe log: parses probe log format 2 and calls each logged export on a
//! [`Host`] with the raw inputs DCS passed.
//!
//! The format is defined by the probe (`examples/probe/src/format.rs`). In short, one
//! record per line, fields separated by `,`:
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
//! A `D` line lists the entries of a draw-argument array that differ on entry from
//! what the probe left there after its previous call to that export; the first call
//! lists every entry that is not `+0.0`. It is parsed into [`Line::DrawArgs`], and
//! [`replay`] skips it.
//!
//! An `E` line names a schema: an export without its `ed_fm_` prefix and its input
//! and output names. A `C` line gives the schema's number and one value per name.
//! [`parse`] reads a log's `E` lines in order, so a `C` line must come after the `E`
//! line of its schema; a log stays parseable with any `C` lines removed if every `E`
//! line stays. [`parse_line`] alone knows no schema and rejects a format-2 `C` line.
//!
//! A value is `~` (null pointer), `*` (non-null pointer, contents not logged) or text
//! with `%XX` escapes. Numbers are text in Rust's round-trip form (`NaN`, `inf`,
//! `-0.0`); [`Value`] parses them on access.
//!
//! [`replay`] gives each pointer input a buffer of its own, filled with the logged
//! values; contents the log does not hold (draw-argument arrays, the buffers DCS
//! fills) start zeroed. Outputs in the log are not checked: they are what the logging
//! aircraft answered. Replay allocates.

#![allow(unsafe_code)]

use core::ffi::c_char;
use core::fmt;
use core::ptr::null_mut;
use core::str::FromStr;
use std::collections::HashMap;
use std::ffi::CString;

use crate::abi::{
    AtmoCloudsAndPrecipitation, EdDrawArgument, EdFmSimulationEvent, EdFmSuspensionInfo, Export,
    LerxVortex, WindVectorField, WindVectorFieldComponent, WndvfSpace,
};
use crate::efm::Efm;
use crate::host::Host;

/// The probe log format version this module reads.
pub const FORMAT: u32 = 2;

/// Largest buffer, in elements, that replay gives one pointer input.
pub const MAX_BUFFER: usize = 1 << 20;

/// A parse or replay error, with its 1-based line number (0 when the call did not come
/// from a log).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    /// 1-based line number, or 0.
    pub line: usize,
    /// What is wrong.
    pub message: String,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for Error {}

/// One logged value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    /// `~`: a null pointer.
    Null,
    /// `*`: a non-null pointer whose contents were not logged.
    Ptr,
    /// Text with its escapes undone. Numbers are text too.
    Text(Vec<u8>),
}

impl Value {
    /// The text, if this is text.
    pub fn bytes(&self) -> Option<&[u8]> {
        match self {
            Value::Text(b) => Some(b),
            _ => None,
        }
    }

    fn num<N: FromStr>(&self) -> Option<N> {
        core::str::from_utf8(self.bytes()?).ok()?.parse().ok()
    }

    /// A `double`.
    pub fn f64(&self) -> Option<f64> {
        self.num()
    }

    /// A `float`.
    pub fn f32(&self) -> Option<f32> {
        self.num()
    }

    /// An `int`.
    pub fn i32(&self) -> Option<i32> {
        self.num()
    }

    /// An `unsigned`.
    pub fn u32(&self) -> Option<u32> {
        self.num()
    }

    /// A `size_t`.
    pub fn usize(&self) -> Option<usize> {
        self.num()
    }

    /// A `bool`, as the byte DCS passed or the value returned.
    pub fn bool_byte(&self) -> Option<u8> {
        self.num()
    }
}

/// An `H` line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    /// Format version: [`FORMAT`].
    pub format: u32,
    /// The probe's version.
    pub probe: String,
    /// `dcs-efm`'s version.
    pub dcs_efm: String,
    /// ED's header revision.
    pub ed_header: String,
    /// The install path, from its last `\Mods\` on; `None` for null.
    pub install_path: Option<Vec<u8>>,
    /// `ed_fm_configure`'s `cfg_path`, shortened the same way; `None` for null.
    pub cfg_path: Option<Vec<u8>>,
    /// Calls before the first `ed_fm_configure`, not written.
    pub pre_init: u64,
}

/// A `C` line: one call.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    /// Calls since load, counting this one.
    pub seq: u64,
    /// Nanoseconds since the DLL's first call.
    pub t_ns: u64,
    /// `ed_fm_simulate` calls since load before this call.
    pub frame: u64,
    /// Thread number.
    pub thread: u32,
    /// The export called.
    pub export: Export,
    /// Inputs, in header order.
    pub args: Vec<(String, Value)>,
    /// Outputs, then `ret`.
    pub out: Vec<(String, Value)>,
}

fn find<'v>(list: &'v [(String, Value)], name: &str) -> Option<&'v Value> {
    list.iter().find(|(n, _)| n == name).map(|(_, v)| v)
}

impl Call {
    /// The input named `name`.
    pub fn arg(&self, name: &str) -> Option<&Value> {
        find(&self.args, name)
    }

    /// The output named `name`.
    pub fn out(&self, name: &str) -> Option<&Value> {
        find(&self.out, name)
    }
}

/// An `E` line: the names a schema gives its `C` lines' values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Schema {
    /// The schema's number.
    pub number: u32,
    /// The export.
    pub export: Export,
    /// Input names, in header order.
    pub inputs: Vec<String>,
    /// Output names, then `ret`.
    pub outputs: Vec<String>,
}

/// One line of a probe log.
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    /// `H`: written at each `ed_fm_configure`.
    Header(Header),
    /// `E`: a schema, written before its first `C` line.
    Schema(Schema),
    /// `C`: one call.
    Call(Call),
    /// `K`: calls per export since load.
    Counts {
        /// Nanoseconds since the first call.
        t_ns: u64,
        /// Frame number.
        frame: u64,
        /// Calls per export, for exports called at least once.
        counts: Vec<(Export, u64)>,
    },
    /// `X`: lines dropped since the last `X` line.
    Dropped {
        /// Nanoseconds since the first call.
        t_ns: u64,
        /// Frame number.
        frame: u64,
        /// Lines dropped.
        dropped: u64,
    },
    /// `P`: a panic caught in an export.
    Panic {
        /// Nanoseconds since the first call.
        t_ns: u64,
        /// Frame number.
        frame: u64,
        /// The export.
        export: Export,
        /// Panics in that export since load.
        panics: u64,
    },
    /// `S`: sampled calls not written in a frame.
    Skipped {
        /// Nanoseconds since the first call.
        t_ns: u64,
        /// Frame number.
        frame: u64,
        /// Calls not written.
        skipped: u64,
    },
    /// `D`: draw-argument entries that differ on entry from what the probe left there
    /// after its previous call to that export; the first call lists every entry
    /// that is not `+0.0`.
    DrawArgs {
        /// Nanoseconds since the first call.
        t_ns: u64,
        /// Frame number.
        frame: u64,
        /// The draw-argument export.
        export: Export,
        /// `(index, value)` pairs, in increasing index order.
        entries: Vec<(usize, f32)>,
    },
}

/// Undoes the text escapes. `~` and `*` alone are a null and a non-null pointer.
pub fn parse_value(s: &str) -> Result<Value, String> {
    match s {
        "~" => return Ok(Value::Null),
        "*" => return Ok(Value::Ptr),
        _ => {}
    }
    let hex = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    };
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                let (Some(hi), Some(lo)) = (
                    b.get(i + 1).copied().and_then(hex),
                    b.get(i + 2).copied().and_then(hex),
                ) else {
                    return Err(format!("bad escape in {s:?}"));
                };
                out.push(hi << 4 | lo);
                i += 3;
            }
            c if (0x20..0x7f).contains(&c) && !b",=|~*".contains(&c) => {
                out.push(c);
                i += 1;
            }
            c => return Err(format!("unescaped byte 0x{c:02X} in {s:?}")),
        }
    }
    Ok(Value::Text(out))
}

fn int<N: FromStr>(s: &str, what: &str) -> Result<N, String> {
    s.parse().map_err(|_| format!("bad {what}: {s:?}"))
}

fn export(name: &str) -> Result<Export, String> {
    Export::from_name(name).ok_or_else(|| format!("unknown export {name:?}"))
}

/// Splits `name=value`.
fn named<'s>(field: &'s str, name: &str) -> Result<&'s str, String> {
    field
        .strip_prefix(name)
        .and_then(|r| r.strip_prefix('='))
        .ok_or_else(|| format!("expected {name}=, got {field:?}"))
}

fn path(s: &str) -> Result<Option<Vec<u8>>, String> {
    match parse_value(s)? {
        Value::Null => Ok(None),
        Value::Text(b) => Ok(Some(b)),
        Value::Ptr => Err("a path cannot be *".into()),
    }
}

fn exact<const N: usize>(f: &[&str], kind: &str) -> Result<(), String> {
    if f.len() == N {
        Ok(())
    } else {
        Err(format!("{kind} line has {} fields, not {N}", f.len()))
    }
}

fn name(n: &str) -> Result<String, String> {
    if !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        Ok(n.to_owned())
    } else {
        Err(format!("bad name {n:?}"))
    }
}

/// Parses an `E` line's fields.
fn schema(f: &[&str]) -> Result<Schema, String> {
    if f.len() < 4 {
        return Err("E line too short".into());
    }
    let bar = f[3..]
        .iter()
        .position(|&x| x == "|")
        .ok_or("E line has no | field")?
        + 3;
    Ok(Schema {
        number: int(f[1], "schema")?,
        export: export(&format!("ed_fm_{}", f[2]))?,
        inputs: f[3..bar]
            .iter()
            .map(|n| name(n))
            .collect::<Result<_, _>>()?,
        outputs: f[bar + 1..]
            .iter()
            .map(|n| name(n))
            .collect::<Result<_, _>>()?,
    })
}

/// Parses a `D` line's fields.
fn draw(f: &[&str]) -> Result<Line, String> {
    exact::<5>(f, "D")?;
    let export = export(f[3])?;
    if !matches!(
        export,
        Export::SetDrawArgs
            | Export::SetDrawArgsV2
            | Export::SetFc3CockpitDrawArgs
            | Export::SetFc3CockpitDrawArgsV2
    ) {
        return Err(format!("{} takes no draw arguments", export.name()));
    }
    let entries: Vec<(usize, f32)> = if f[4].is_empty() {
        Vec::new()
    } else {
        f[4].split(';')
            .map(|e| {
                let (i, v) = e
                    .split_once('=')
                    .ok_or_else(|| format!("expected index=value, got {e:?}"))?;
                Ok((int(i, "index")?, int(v, "value")?))
            })
            .collect::<Result<_, String>>()?
    };
    if entries.windows(2).any(|w| w[0].0 >= w[1].0) {
        return Err("D line indexes are not in increasing order".into());
    }
    Ok(Line::DrawArgs {
        t_ns: int(f[1], "t_ns")?,
        frame: int(f[2], "frame")?,
        export,
        entries,
    })
}

/// Reads a log's lines in order, keeping the schemas its `E` lines define.
#[derive(Clone, Debug, Default)]
pub struct Parser {
    schemas: HashMap<u32, Schema>,
}

impl Parser {
    /// A parser that knows no schema: for the start of a log.
    pub fn new() -> Self {
        Self::default()
    }

    /// Parses the next line, without its `\n`. An `E` line defines its schema for the
    /// lines after it.
    pub fn line(&mut self, line: &str) -> Result<Line, String> {
        let f: Vec<&str> = line.split(',').collect();
        match f[0] {
            "E" => {
                let s = schema(&f)?;
                if self.schemas.contains_key(&s.number) {
                    return Err(format!("schema {} defined twice", s.number));
                }
                self.schemas.insert(s.number, s.clone());
                Ok(Line::Schema(s))
            }
            "C" => {
                if f.len() < 6 {
                    return Err("C line too short".into());
                }
                let number: u32 = int(f[5], "schema")?;
                let s = self
                    .schemas
                    .get(&number)
                    .ok_or_else(|| format!("schema {number} has no E line before it"))?;
                let values = &f[6..];
                let n = s.inputs.len() + s.outputs.len();
                if values.len() != n {
                    return Err(format!(
                        "C line has {} values, but schema {number} names {n}",
                        values.len()
                    ));
                }
                let zip =
                    |names: &[String], vals: &[&str]| -> Result<Vec<(String, Value)>, String> {
                        names
                            .iter()
                            .zip(vals)
                            .map(|(n, v)| Ok((n.clone(), parse_value(v)?)))
                            .collect()
                    };
                let (ins, outs) = values.split_at(s.inputs.len());
                Ok(Line::Call(Call {
                    seq: int(f[1], "seq")?,
                    t_ns: int(f[2], "t_ns")?,
                    frame: int(f[3], "frame")?,
                    thread: int(f[4], "thread")?,
                    export: s.export,
                    args: zip(&s.inputs, ins)?,
                    out: zip(&s.outputs, outs)?,
                }))
            }
            _ => parse_line(line),
        }
    }
}

/// Parses one line, without its `\n`, knowing no schema: an `E` line parses, but a
/// format-2 `C` line is an error. Use [`parse`] or [`Parser`] for a log.
pub fn parse_line(line: &str) -> Result<Line, String> {
    let f: Vec<&str> = line.split(',').collect();
    match f[0] {
        "H" => {
            exact::<8>(&f, "H")?;
            let format = int(named(f[1], "format")?, "format")?;
            if format != FORMAT {
                return Err(format!("format {format}, not {FORMAT}"));
            }
            Ok(Line::Header(Header {
                format,
                probe: named(f[2], "probe")?.to_owned(),
                dcs_efm: named(f[3], "dcs_efm")?.to_owned(),
                ed_header: named(f[4], "ed_header")?.to_owned(),
                install_path: path(named(f[5], "install_path")?)?,
                cfg_path: path(named(f[6], "cfg_path")?)?,
                pre_init: int(named(f[7], "pre_init")?, "pre_init")?,
            }))
        }
        "E" => schema(&f).map(Line::Schema),
        "C" => Err(match f.get(5) {
            Some(n) => format!("C line uses schema {n}, but no E line came before it"),
            None => "C line too short".into(),
        }),
        "K" => {
            exact::<4>(&f, "K")?;
            let counts = if f[3].is_empty() {
                Vec::new()
            } else {
                f[3].split(';')
                    .map(|c| {
                        let (n, v) = c
                            .split_once('=')
                            .ok_or_else(|| format!("expected export=count, got {c:?}"))?;
                        Ok((export(n)?, int(v, "count")?))
                    })
                    .collect::<Result<_, String>>()?
            };
            Ok(Line::Counts {
                t_ns: int(f[1], "t_ns")?,
                frame: int(f[2], "frame")?,
                counts,
            })
        }
        "X" => {
            exact::<4>(&f, "X")?;
            Ok(Line::Dropped {
                t_ns: int(f[1], "t_ns")?,
                frame: int(f[2], "frame")?,
                dropped: int(named(f[3], "dropped")?, "dropped")?,
            })
        }
        "P" => {
            exact::<5>(&f, "P")?;
            Ok(Line::Panic {
                t_ns: int(f[1], "t_ns")?,
                frame: int(f[2], "frame")?,
                export: export(f[3])?,
                panics: int(named(f[4], "panics")?, "panics")?,
            })
        }
        "S" => {
            exact::<4>(&f, "S")?;
            Ok(Line::Skipped {
                t_ns: int(f[1], "t_ns")?,
                frame: int(f[2], "frame")?,
                skipped: int(named(f[3], "skipped")?, "skipped")?,
            })
        }
        "D" => draw(&f),
        k => Err(format!("unknown line kind {k:?}")),
    }
}

/// Parses a whole log. A `\r\n` line end is taken as `\n`.
pub fn parse(log: &str) -> Result<Vec<Line>, Error> {
    let mut p = Parser::new();
    log.lines()
        .enumerate()
        .map(|(i, l)| {
            p.line(l).map_err(|message| Error {
                line: i + 1,
                message,
            })
        })
        .collect()
}

/// Parses `log` and calls each `C` line's export on `host` with its raw inputs, in
/// order. Other lines are skipped. Returns the number of calls made. Nothing is
/// called if the log does not parse.
///
/// Calls before the first `ed_fm_configure` are not in the log (the `H` line counts
/// them in `pre_init`), so they are not replayed. Among them is DCS's first
/// `ed_fm_set_plugin_data_install_path`; the first configure of a replay therefore
/// sees no install path. The `H` line's shortened path is not passed in its place.
pub fn replay<T: Efm>(host: &Host<T>, log: &str) -> Result<usize, Error> {
    let lines = parse(log)?;
    let mut n = 0;
    for (i, l) in lines.iter().enumerate() {
        if let Line::Call(c) = l {
            call(host, c).map_err(|e| Error {
                line: i + 1,
                message: e.message,
            })?;
            n += 1;
        }
    }
    Ok(n)
}

fn get<'c>(c: &'c Call, name: &str) -> Result<&'c Value, String> {
    c.arg(name)
        .ok_or_else(|| format!("{} has no input {name}", c.export.name()))
}

fn typed<V>(
    c: &Call,
    name: &str,
    kind: &str,
    f: impl Fn(&Value) -> Option<V>,
) -> Result<V, String> {
    let v = get(c, name)?;
    f(v).ok_or_else(|| format!("{}: {name} is not a {kind}: {v:?}", c.export.name()))
}

fn f64_(c: &Call, n: &str) -> Result<f64, String> {
    typed(c, n, "double", Value::f64)
}
fn f32_(c: &Call, n: &str) -> Result<f32, String> {
    typed(c, n, "float", Value::f32)
}
fn i32_(c: &Call, n: &str) -> Result<i32, String> {
    typed(c, n, "int", Value::i32)
}
fn u32_(c: &Call, n: &str) -> Result<u32, String> {
    typed(c, n, "unsigned", Value::u32)
}
fn u8_(c: &Call, n: &str) -> Result<u8, String> {
    typed(c, n, "bool", Value::bool_byte)
}
fn usize_(c: &Call, n: &str) -> Result<usize, String> {
    typed(c, n, "size_t", Value::usize)
}

fn f64s<const N: usize>(c: &Call, names: [&str; N]) -> Result<[f64; N], String> {
    let mut out = [0.0; N];
    for (o, n) in out.iter_mut().zip(names) {
        *o = f64_(c, n)?;
    }
    Ok(out)
}

/// `double &` inputs: `None` for `~`.
fn refs<const N: usize>(c: &Call, names: [&str; N]) -> Result<[Option<f64>; N], String> {
    let mut out = [None; N];
    for (o, n) in out.iter_mut().zip(names) {
        *o = match get(c, n)? {
            Value::Null => None,
            _ => Some(f64_(c, n)?),
        };
    }
    Ok(out)
}

/// Calls `f` with a pointer to a copy of each value, or null for `None`.
fn with_refs<const N: usize, R>(v: [Option<f64>; N], f: impl FnOnce([*mut f64; N]) -> R) -> R {
    let mut vals = v.map(|x| x.unwrap_or(0.0));
    let base = vals.as_mut_ptr();
    // Pointers into `vals`, which outlives `f`.
    let ptrs = core::array::from_fn(|i| {
        if v[i].is_some() {
            base.wrapping_add(i)
        } else {
            null_mut()
        }
    });
    f(ptrs)
}

/// A C string input: `None` for `~`.
fn text(c: &Call, n: &str) -> Result<Option<CString>, String> {
    match get(c, n)? {
        Value::Null => Ok(None),
        Value::Text(b) => CString::new(b.clone())
            .map(Some)
            .map_err(|_| format!("{}: {n} holds a NUL", c.export.name())),
        Value::Ptr => Err(format!("{}: {n} is * but must be text", c.export.name())),
    }
}

fn cptr(s: &Option<CString>) -> *const c_char {
    s.as_ref().map_or(core::ptr::null(), |s| s.as_ptr())
}

/// True if the pointer input `n` is non-null.
fn non_null(c: &Call, n: &str) -> Result<bool, String> {
    Ok(!matches!(get(c, n)?, Value::Null))
}

fn buffer_len(c: &Call, n: usize) -> Result<usize, String> {
    if n > MAX_BUFFER {
        Err(format!("{}: buffer of {n} is too large", c.export.name()))
    } else {
        Ok(n)
    }
}

const FORCE: [&str; 6] = ["x", "y", "z", "pos_x", "pos_y", "pos_z"];
const MOMENT: [&str; 3] = ["x", "y", "z"];

/// Calls `c`'s export on `host` with its raw inputs.
pub fn call<T: Efm>(host: &Host<T>, c: &Call) -> Result<(), Error> {
    dispatch(host, c).map_err(|message| Error { line: 0, message })
}

#[allow(clippy::too_many_lines)]
fn dispatch<T: Efm>(h: &Host<T>, c: &Call) -> Result<(), String> {
    use Export as E;
    // SAFETY (every block below): each pointer is null or points to a local buffer
    // that is live for the call and as large as the call's size input says.
    match c.export {
        E::AddLocalForce => with_refs(refs(c, FORCE)?, |p| unsafe {
            h.ed_fm_add_local_force(p[0], p[1], p[2], p[3], p[4], p[5]);
        }),
        E::AddGlobalForce => with_refs(refs(c, FORCE)?, |p| unsafe {
            h.ed_fm_add_global_force(p[0], p[1], p[2], p[3], p[4], p[5]);
        }),
        E::AddLocalForceComponent => with_refs(refs(c, FORCE)?, |p| unsafe {
            h.ed_fm_add_local_force_component(p[0], p[1], p[2], p[3], p[4], p[5]);
        }),
        E::AddGlobalForceComponent => with_refs(refs(c, FORCE)?, |p| unsafe {
            h.ed_fm_add_global_force_component(p[0], p[1], p[2], p[3], p[4], p[5]);
        }),
        E::AddLocalMoment => with_refs(refs(c, MOMENT)?, |p| unsafe {
            h.ed_fm_add_local_moment(p[0], p[1], p[2]);
        }),
        E::AddGlobalMoment => with_refs(refs(c, MOMENT)?, |p| unsafe {
            h.ed_fm_add_global_moment(p[0], p[1], p[2]);
        }),
        E::AddLocalMomentComponent => with_refs(refs(c, MOMENT)?, |p| unsafe {
            h.ed_fm_add_local_moment_component(p[0], p[1], p[2]);
        }),
        E::AddGlobalMomentComponent => with_refs(refs(c, MOMENT)?, |p| unsafe {
            h.ed_fm_add_global_moment_component(p[0], p[1], p[2]);
        }),
        E::Simulate => h.ed_fm_simulate(f64_(c, "dt")?),
        E::SetSurface => {
            let [hh, ho] = f64s(c, ["h", "h_obj"])?;
            let [nx, ny, nz] = f64s(c, ["normal_x", "normal_y", "normal_z"])?;
            h.ed_fm_set_surface(hh, ho, u32_(c, "surface_type")?, nx, ny, nz);
        }
        E::SetAtmosphere => {
            let v = f64s(
                c,
                ["h", "t", "a", "ro", "p", "wind_vx", "wind_vy", "wind_vz"],
            )?;
            h.ed_fm_set_atmosphere(v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7]);
        }
        E::SetCloudsDensity => {
            // The probe logs `info=~` for a null pointer, else the two fields.
            if c.arg("info").is_some() {
                unsafe { h.ed_fm_set_clouds_density(core::ptr::null()) };
            } else {
                let info = AtmoCloudsAndPrecipitation {
                    density: f32_(c, "density")?,
                    precipitation: f32_(c, "precipation")?,
                };
                unsafe { h.ed_fm_set_clouds_density(&info) };
            }
        }
        E::WindVectorFieldUpdateRequest => {
            if c.arg("in_out").is_some() {
                unsafe { h.ed_fm_wind_vector_field_update_request(null_mut()) };
            } else {
                let count = u32_(c, "field_points_count")?;
                let size = u32_(c, "field_point_size_in_bytes")?;
                let elem = size_of::<WindVectorFieldComponent>();
                let bytes = (count as usize).saturating_mul((size as usize).max(elem));
                let n = buffer_len(c, bytes.div_ceil(elem))?;
                let mut points = vec![WindVectorFieldComponent::default(); n];
                let field = if non_null(c, "field")? {
                    points.as_mut_ptr()
                } else {
                    null_mut()
                };
                let mut w = WindVectorField {
                    field,
                    field_points_count: count,
                    field_point_size_in_bytes: size,
                    space: WndvfSpace(i32_(c, "space")?),
                };
                unsafe { h.ed_fm_wind_vector_field_update_request(&mut w) };
            }
        }
        E::WindVectorFieldDone => h.ed_fm_wind_vector_field_done(),
        E::SetCurrentMassState => {
            let v = f64s(
                c,
                [
                    "mass",
                    "center_of_mass_x",
                    "center_of_mass_y",
                    "center_of_mass_z",
                    "moment_of_inertia_x",
                    "moment_of_inertia_y",
                    "moment_of_inertia_z",
                ],
            )?;
            h.ed_fm_set_current_mass_state(v[0], v[1], v[2], v[3], v[4], v[5], v[6]);
        }
        E::SetCurrentState => {
            let v = f64s(
                c,
                [
                    "ax",
                    "ay",
                    "az",
                    "vx",
                    "vy",
                    "vz",
                    "px",
                    "py",
                    "pz",
                    "omegadotx",
                    "omegadoty",
                    "omegadotz",
                    "omegax",
                    "omegay",
                    "omegaz",
                    "quaternion_x",
                    "quaternion_y",
                    "quaternion_z",
                    "quaternion_w",
                ],
            )?;
            h.ed_fm_set_current_state(
                v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7], v[8], v[9], v[10], v[11], v[12],
                v[13], v[14], v[15], v[16], v[17], v[18],
            );
        }
        E::SetCurrentStateBodyAxis => {
            let v = f64s(
                c,
                [
                    "ax",
                    "ay",
                    "az",
                    "vx",
                    "vy",
                    "vz",
                    "wind_vx",
                    "wind_vy",
                    "wind_vz",
                    "omegadotx",
                    "omegadoty",
                    "omegadotz",
                    "omegax",
                    "omegay",
                    "omegaz",
                    "yaw",
                    "pitch",
                    "roll",
                    "common_angle_of_attack",
                    "common_angle_of_slide",
                ],
            )?;
            h.ed_fm_set_current_state_body_axis(
                v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7], v[8], v[9], v[10], v[11], v[12],
                v[13], v[14], v[15], v[16], v[17], v[18], v[19],
            );
        }
        E::SetCommand => h.ed_fm_set_command(i32_(c, "command")?, f32_(c, "value")?),
        E::ChangeMass => {
            let names = [
                "delta_mass",
                "delta_mass_pos_x",
                "delta_mass_pos_y",
                "delta_mass_pos_z",
                "delta_mass_moment_of_inertia_x",
                "delta_mass_moment_of_inertia_y",
                "delta_mass_moment_of_inertia_z",
            ];
            with_refs(refs(c, names)?, |p| unsafe {
                h.ed_fm_change_mass(p[0], p[1], p[2], p[3], p[4], p[5], p[6]);
            });
        }
        E::SetInternalFuel => h.ed_fm_set_internal_fuel(f64_(c, "fuel")?),
        E::GetInternalFuel => {
            h.ed_fm_get_internal_fuel();
        }
        E::SetExternalFuel => {
            let [fuel, x, y, z] = f64s(c, ["fuel", "x", "y", "z"])?;
            h.ed_fm_set_external_fuel(i32_(c, "station")?, fuel, x, y, z);
        }
        E::GetExternalFuel => {
            h.ed_fm_get_external_fuel();
        }
        E::RefuelingAddFuel => h.ed_fm_refueling_add_fuel(f64_(c, "fuel")?),
        E::SetDrawArgs | E::SetFc3CockpitDrawArgs => {
            let size = usize_(c, "size")?;
            let mut a = vec![EdDrawArgument { f: 0.0 }; buffer_len(c, size)?];
            let p = if non_null(c, "array")? {
                a.as_mut_ptr()
            } else {
                null_mut()
            };
            if c.export == E::SetDrawArgs {
                unsafe { h.ed_fm_set_draw_args(p, size) };
            } else {
                unsafe { h.ed_fm_set_fc3_cockpit_draw_args(p, size) };
            }
        }
        E::SetDrawArgsV2 | E::SetFc3CockpitDrawArgsV2 => {
            let size = usize_(c, "size")?;
            let mut a = vec![0.0f32; buffer_len(c, size)?];
            let p = if non_null(c, "array")? {
                a.as_mut_ptr()
            } else {
                null_mut()
            };
            if c.export == E::SetDrawArgsV2 {
                unsafe { h.ed_fm_set_draw_args_v2(p, size) };
            } else {
                unsafe { h.ed_fm_set_fc3_cockpit_draw_args_v2(p, size) };
            }
        }
        E::GetShakeAmplitude => {
            h.ed_fm_get_shake_amplitude();
        }
        E::Configure => {
            let s = text(c, "cfg_path")?;
            unsafe { h.ed_fm_configure(cptr(&s)) };
        }
        E::Release => h.ed_fm_release(),
        E::GetParam => {
            h.ed_fm_get_param(u32_(c, "param_enum")?);
        }
        E::ColdStart => h.ed_fm_cold_start(),
        E::HotStart => h.ed_fm_hot_start(),
        E::HotStartInAir => h.ed_fm_hot_start_in_air(),
        E::MakeBalance => {
            let names = [
                "ax",
                "ay",
                "az",
                "vx",
                "vy",
                "vz",
                "omegadotx",
                "omegadoty",
                "omegadotz",
                "omegax",
                "omegay",
                "omegaz",
                "yaw",
                "pitch",
                "roll",
            ];
            with_refs(refs(c, names)?, |p| unsafe {
                h.ed_fm_make_balance(
                    p[0], p[1], p[2], p[3], p[4], p[5], p[6], p[7], p[8], p[9], p[10], p[11],
                    p[12], p[13], p[14],
                );
            });
        }
        E::EnableDebugInfo => {
            h.ed_fm_enable_debug_info();
        }
        E::DebugWatch => {
            let maxlen = usize_(c, "maxlen")?;
            let mut buf = vec![0u8; buffer_len(c, maxlen)?];
            let p = if non_null(c, "buffer")? {
                buf.as_mut_ptr().cast::<c_char>()
            } else {
                null_mut()
            };
            unsafe { h.ed_fm_debug_watch(i32_(c, "level")?, p, maxlen) };
        }
        E::SetPluginDataInstallPath => {
            let s = text(c, "path")?;
            unsafe { h.ed_fm_set_plugin_data_install_path(cptr(&s)) };
        }
        E::OnPlannedFailure => {
            let s = text(c, "failure")?;
            unsafe { h.ed_fm_on_planned_failure(cptr(&s)) };
        }
        E::OnDamage => h.ed_fm_on_damage(i32_(c, "element")?, f64_(c, "element_integrity_factor")?),
        E::Repair => h.ed_fm_repair(),
        E::NeedToBeRepaired => {
            h.ed_fm_need_to_be_repaired();
        }
        E::SetImmortal => h.ed_fm_set_immortal(u8_(c, "value")?),
        E::UnlimitedFuel => h.ed_fm_unlimited_fuel(u8_(c, "value")?),
        E::SetEasyFlight => h.ed_fm_set_easy_flight(u8_(c, "value")?),
        E::SetPropertyNumeric => {
            let n = text(c, "property_name")?;
            unsafe { h.ed_fm_set_property_numeric(cptr(&n), f32_(c, "value")?) };
        }
        E::SetPropertyString => {
            let (n, v) = (text(c, "property_name")?, text(c, "value")?);
            unsafe { h.ed_fm_set_property_string(cptr(&n), cptr(&v)) };
        }
        E::PopSimulationEvent => {
            let mut ev = EdFmSimulationEvent::ZERO;
            let p = if non_null(c, "out")? {
                &raw mut ev
            } else {
                null_mut()
            };
            unsafe { h.ed_fm_pop_simulation_event(p) };
        }
        E::PushSimulationEvent => {
            if c.arg("event").is_some() {
                unsafe { h.ed_fm_push_simulation_event(core::ptr::null()) };
            } else {
                let mut ev = EdFmSimulationEvent::ZERO;
                ev.event_type = u32_(c, "event_type")?;
                let msg = get(c, "event_message")?
                    .bytes()
                    .ok_or("ed_fm_push_simulation_event: event_message is not text")?;
                if msg.len() > ev.event_message.len() {
                    return Err("ed_fm_push_simulation_event: event_message too long".into());
                }
                ev.event_message[..msg.len()].copy_from_slice(msg);
                for (i, p) in ev.event_params.iter_mut().enumerate() {
                    *p = f32_(c, &format!("event_params_{i}"))?;
                }
                unsafe { h.ed_fm_push_simulation_event(&ev) };
            }
        }
        E::SuspensionFeedback => {
            let idx = i32_(c, "idx")?;
            if c.arg("info").is_some() {
                unsafe { h.ed_fm_suspension_feedback(idx, core::ptr::null()) };
            } else {
                let v = f64s(
                    c,
                    [
                        "acting_force_0",
                        "acting_force_1",
                        "acting_force_2",
                        "acting_force_point_0",
                        "acting_force_point_1",
                        "acting_force_point_2",
                        "integrity_factor",
                        "struct_compression",
                        "wheel_speed_X",
                    ],
                )?;
                let info = EdFmSuspensionInfo {
                    acting_force: [v[0], v[1], v[2]],
                    acting_force_point: [v[3], v[4], v[5]],
                    integrity_factor: v[6],
                    struct_compression: v[7],
                    wheel_speed_x: v[8],
                };
                unsafe { h.ed_fm_suspension_feedback(idx, &info) };
            }
        }
        E::LerxVortexUpdate => {
            let mut v = LerxVortex {
                opacity: 0.0,
                explosion_start: 0.0,
                spline: null_mut(),
                spline_points_count: 0,
                spline_point_size_in_bytes: 0,
                version: 0,
            };
            let p = if non_null(c, "out")? {
                &raw mut v
            } else {
                null_mut()
            };
            h.ed_fm_LERX_vortex_update(u32_(c, "idx")?, p);
        }
    }
    Ok(())
}
