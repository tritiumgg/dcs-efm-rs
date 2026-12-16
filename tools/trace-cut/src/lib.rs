//! Cuts a probe log (format 1, see `dcs_efm::replay`) to a fixture small enough to
//! commit that still replays.
//!
//! The cut keeps, in their order and byte for byte:
//!
//! - every `H`, `K`, `X`, `S` and `P` line;
//! - the `C` line of every call to an export in the probe's `ALWAYS` list;
//! - every `C` line of the first [`Options::frames`] frames after each
//!   `ed_fm_configure`, counting the configure's own frame;
//! - every `C` line of each frame that holds an `ed_fm_set_command` call.
//!
//! It drops every other `C` line. A frame is the `C` lines that carry one frame
//! number; its `ed_fm_simulate` ends it.

#![deny(unsafe_code)]

use std::collections::BTreeSet;
use std::fmt;

use dcs_efm::Export;
use dcs_efm::replay::{Line, parse_line};

/// Default for [`Options::frames`].
pub const DEFAULT_FRAMES: u64 = 300;

/// Default for [`Options::max_bytes`]: the fixture budget, 2 MB.
pub const DEFAULT_MAX_BYTES: usize = 2_000_000;

/// What to keep and how large the result may be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// Frames kept whole after each `ed_fm_configure`, counting its own frame.
    pub frames: u64,
    /// Largest result, in bytes.
    pub max_bytes: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            frames: DEFAULT_FRAMES,
            max_bytes: DEFAULT_MAX_BYTES,
        }
    }
}

/// Why a cut failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// A line does not parse as probe log format 1.
    Parse {
        /// 1-based line number.
        line: usize,
        /// What is wrong.
        message: String,
    },
    /// The result is larger than [`Options::max_bytes`].
    TooLarge {
        /// The result's size.
        bytes: usize,
        /// The limit.
        max_bytes: usize,
        /// Frames kept whole after each configure.
        frames: u64,
        /// Frames kept because they hold an `ed_fm_set_command`, outside the
        /// configure windows.
        command_frames: usize,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Parse { line, message } => write!(f, "line {line}: {message}"),
            Error::TooLarge {
                bytes,
                max_bytes,
                frames,
                command_frames,
            } => write!(
                f,
                "the cut is {bytes} bytes, over the limit of {max_bytes} bytes \
                 ({frames} frames after each configure, plus {command_frames} frames \
                 with an ed_fm_set_command); keep fewer frames or raise the limit"
            ),
        }
    }
}

impl std::error::Error for Error {}

/// A finished cut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cut {
    /// The kept lines, each ended by `\n`.
    pub text: String,
    /// Lines read.
    pub lines_in: usize,
    /// Lines kept.
    pub lines_out: usize,
    /// Frames kept because they hold an `ed_fm_set_command`, outside the configure
    /// windows.
    pub command_frames: usize,
}

/// Cuts `log` as the crate documentation says. Fails if a line does not parse or the
/// result is larger than `opts.max_bytes`.
pub fn cut(log: &str, opts: Options) -> Result<Cut, Error> {
    let parsed: Vec<(&str, Line)> = log
        .lines()
        .enumerate()
        .map(|(i, l)| {
            parse_line(l)
                .map(|p| (l, p))
                .map_err(|message| Error::Parse {
                    line: i + 1,
                    message,
                })
        })
        .collect::<Result<_, _>>()?;

    let mut windows = Vec::new();
    let mut commands = BTreeSet::new();
    for (_, l) in &parsed {
        if let Line::Call(c) = l {
            match c.export {
                Export::Configure => windows.push(c.frame..c.frame.saturating_add(opts.frames)),
                Export::SetCommand => {
                    commands.insert(c.frame);
                }
                _ => {}
            }
        }
    }
    let in_window = |f: u64| windows.iter().any(|w| w.contains(&f));
    let command_frames = commands.iter().filter(|&&f| !in_window(f)).count();

    let mut text = String::new();
    let mut lines_out = 0;
    for (raw, l) in &parsed {
        let keep = match l {
            Line::Call(c) => {
                efm_probe::ALWAYS.contains(&c.export)
                    || in_window(c.frame)
                    || commands.contains(&c.frame)
            }
            _ => true,
        };
        if keep {
            text.push_str(raw);
            text.push('\n');
            lines_out += 1;
        }
    }
    if text.len() > opts.max_bytes {
        return Err(Error::TooLarge {
            bytes: text.len(),
            max_bytes: opts.max_bytes,
            frames: opts.frames,
            command_frames,
        });
    }
    Ok(Cut {
        text,
        lines_in: parsed.len(),
        lines_out,
        command_frames,
    })
}
