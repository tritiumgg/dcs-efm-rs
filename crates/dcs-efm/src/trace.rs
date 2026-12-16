//! The raw record of each call, for probes and recordings.

use core::ffi::CStr;

use crate::abi::Export;

/// One raw value of a call, as DCS passed it or as the binding wrote it back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Arg<'a> {
    /// `double`.
    F64(f64),
    /// `float`.
    F32(f32),
    /// `int`.
    I32(i32),
    /// `unsigned`.
    U32(u32),
    /// `bool`, as the byte DCS passed or the value returned.
    Bool(u8),
    /// `size_t`.
    Usize(usize),
    /// `const char *`; `None` for a null pointer.
    Str(Option<&'a CStr>),
    /// A fixed-size text field, up to its first NUL.
    Bytes(&'a [u8]),
    /// A non-null pointer whose contents are not recorded (draw-argument arrays and
    /// the buffers DCS fills).
    Ptr,
    /// A null pointer.
    Null,
}

/// One call DCS made, with its raw arguments in DCS axes.
///
/// Argument names follow ED's header. Fields of a struct DCS passes by pointer are
/// named `<field>` or `<field>_<index>`. Outputs list what the binding wrote back and
/// the result as `ret`.
#[derive(Clone, Copy, Debug)]
pub struct CallRecord<'a> {
    /// The export DCS called.
    pub export: Export,
    /// Inputs, in header order.
    pub args: &'a [(&'static str, Arg<'a>)],
    /// Values written back, then `ret`.
    pub out: &'a [(&'static str, Arg<'a>)],
    /// True if the [`Efm`](crate::Efm) panicked in this call.
    pub panicked: bool,
}
