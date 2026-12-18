//! Cuts a probe log (format 2, see `dcs_efm::replay`) to a fixture small enough to
//! commit that still replays.
//!
//! The cut keeps, in their order and byte for byte:
//!
//! - every `H`, `E`, `K`, `X`, `S` and `P` line;
//! - the `C` line of every call to an export in the probe's `ALWAYS` list;
//! - every `C` line of the first [`Options::frames`] frames after each
//!   `ed_fm_configure`, counting the configure's own frame (the configure-window
//!   rule);
//! - every `C` line of each frame that holds an `ed_fm_set_command` call (the
//!   command-frame rule);
//! - every `D` line of a frame that the configure-window or command-frame rule keeps.
//!
//! With [`Options::ranges`], the command-frame rule changes: every `C` and `D` line
//! of each frame in a range is kept, and an `ed_fm_set_command` line outside the ranges and the
//! configure windows is dropped, with the rest of its frame. This cuts a log where a
//! device sends commands in every frame down to the frames of interest.
//!
//! With [`Options::spawn`], the cut reads only one spawn of a log. The probe writes
//! the `H` line at `ed_fm_configure`, after DCS's calls that come before it, so a
//! spawn starts at the `C` lines just before its `H` line, back to the last
//! `ed_fm_release` or other line, and runs to the next spawn's start. The probe
//! writes a schema's `E` line once, before its first `C` line, so a spawn's `C` lines
//! can use schemas defined before the spawn. The cut keeps each such `E` line that a
//! kept `C` line names, in its order, before the spawn's first line; it drops the
//! other `E` lines before the spawn. An export can have several schema numbers, for
//! example after the probe writes its schemas again following a failed file write;
//! the cut keeps the `E` line of each number it needs.
//!
//! It drops every other `C` and `D` line. A frame is the `C` lines that carry one frame
//! number; its `ed_fm_simulate` ends it.
//!
//! The probe ends every line with `\n`. A last line without one is a partial write,
//! for example when DCS was killed; the cut drops it, whether it parses or not, and
//! reports it in [`Cut::partial_line`].

#![deny(unsafe_code)]

use std::collections::BTreeSet;
use std::fmt;
use std::ops::RangeInclusive;

use dcs_efm::Export;
use dcs_efm::replay::{self, Line};

/// Default for [`Options::frames`].
pub const DEFAULT_FRAMES: u64 = 300;

/// Default for [`Options::max_bytes`]: the fixture budget, 2 MB.
pub const DEFAULT_MAX_BYTES: usize = 2_000_000;

/// What to keep and how large the result may be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    /// Frames kept whole after each `ed_fm_configure`, counting its own frame.
    pub frames: u64,
    /// Largest result, in bytes.
    pub max_bytes: usize,
    /// Frame numbers kept whole. When not empty, these replace the frames kept for
    /// holding an `ed_fm_set_command` (see the crate documentation).
    pub ranges: Vec<RangeInclusive<u64>>,
    /// The 1-based spawn to cut, or `None` for the whole log.
    pub spawn: Option<usize>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            frames: DEFAULT_FRAMES,
            max_bytes: DEFAULT_MAX_BYTES,
            ranges: Vec::new(),
            spawn: None,
        }
    }
}

/// Parses a range list, `<first>-<last>[,<first>-<last>...]` or a single `<frame>` in
/// place of a range, inclusive.
pub fn parse_ranges(s: &str) -> Result<Vec<RangeInclusive<u64>>, String> {
    s.split(',')
        .map(|r| {
            let bad = || format!("not a frame or frame range: {r:?}");
            let (a, b) = r.split_once('-').unwrap_or((r, r));
            let a: u64 = a.parse().map_err(|_| bad())?;
            let b: u64 = b.parse().map_err(|_| bad())?;
            if a > b {
                return Err(bad());
            }
            Ok(a..=b)
        })
        .collect()
}

/// Why a cut failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// A line does not parse as a probe log.
    Parse(replay::Error),
    /// [`Options::spawn`] is 0, or the log has fewer `H` lines than it.
    NoSpawn {
        /// The spawn asked for.
        spawn: usize,
        /// The `H` lines in the log.
        spawns: usize,
    },
    /// The result is larger than [`Options::max_bytes`].
    TooLarge {
        /// The result's size.
        bytes: usize,
        /// The limit.
        max_bytes: usize,
        /// Frames kept whole after each configure.
        frames: u64,
        /// Frames kept because they hold an `ed_fm_set_command` or lie in a range,
        /// outside the configure windows.
        command_frames: usize,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Parse(e) => e.fmt(f),
            Error::NoSpawn { spawn, spawns } => {
                write!(f, "there is no spawn {spawn}: the log has {spawns}")
            }
            Error::TooLarge {
                bytes,
                max_bytes,
                frames,
                command_frames,
            } => write!(
                f,
                "the cut is {bytes} bytes, over the limit of {max_bytes} bytes \
                 ({frames} frames after each configure, plus {command_frames} frames \
                 with an ed_fm_set_command or in the ranges); keep fewer frames or \
                 raise the limit"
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
    /// windows. With [`Options::ranges`], the frames with calls kept because they lie
    /// in a range, outside the configure windows.
    pub command_frames: usize,
    /// The 1-based number of a last line dropped because it has no `\n`.
    pub partial_line: Option<usize>,
}

/// The index of each spawn's first line (see the crate documentation). An `E` line
/// among the calls before an `H` line belongs to that spawn.
fn spawn_starts(parsed: &[(&str, Line)]) -> Vec<usize> {
    let pre_configure = |l: &Line| match l {
        Line::Call(c) => c.export != Export::Release,
        Line::Schema(_) => true,
        _ => false,
    };
    let mut starts = Vec::new();
    for (i, (_, l)) in parsed.iter().enumerate() {
        if matches!(l, Line::Header(_)) {
            let prev = starts.last().map_or(0, |&s| s + 1);
            let mut s = i;
            while s > prev && pre_configure(&parsed[s - 1].1) {
                s -= 1;
            }
            starts.push(s);
        }
    }
    starts
}

/// The schema number of a format-2 `C` line, which `parse` has accepted.
fn schema_number(raw: &str) -> Option<u32> {
    raw.strip_prefix("C,")?.split(',').nth(4)?.parse().ok()
}

/// Cuts `log` as the crate documentation says. Fails if a line does not parse or the
/// result is larger than `opts.max_bytes`.
pub fn cut(log: &str, opts: &Options) -> Result<Cut, Error> {
    let whole = log.rfind('\n').map_or("", |i| &log[..=i]);
    let partial_line = (whole.len() < log.len()).then(|| whole.lines().count() + 1);
    let lines = replay::parse(whole).map_err(Error::Parse)?;
    let mut parsed: Vec<(&str, Line)> = whole.lines().zip(lines).collect();
    let lines_in = parsed.len() + usize::from(partial_line.is_some());
    // The `E` lines before the cut spawn: schema number and line.
    let mut before: Vec<(u32, &str)> = Vec::new();
    if let Some(spawn) = opts.spawn {
        let starts = spawn_starts(&parsed);
        let Some(&first) = spawn.checked_sub(1).and_then(|i| starts.get(i)) else {
            return Err(Error::NoSpawn {
                spawn,
                spawns: starts.len(),
            });
        };
        let end = starts.get(spawn).copied().unwrap_or(parsed.len());
        parsed.truncate(end);
        before = parsed
            .drain(..first)
            .filter_map(|(raw, l)| match l {
                Line::Schema(s) => Some((s.number, raw)),
                _ => None,
            })
            .collect();
    }

    let ranged = !opts.ranges.is_empty();
    let in_range = |f: u64| opts.ranges.iter().any(|r| r.contains(&f));
    let mut windows = Vec::new();
    let mut commands = BTreeSet::new();
    for (_, l) in &parsed {
        if let Line::Call(c) = l {
            match c.export {
                Export::Configure => windows.push(c.frame..c.frame.saturating_add(opts.frames)),
                Export::SetCommand if !ranged => {
                    commands.insert(c.frame);
                }
                _ if ranged && in_range(c.frame) => {
                    commands.insert(c.frame);
                }
                _ => {}
            }
        }
    }
    let in_window = |f: u64| windows.iter().any(|w| w.contains(&f));
    let command_frames = commands.iter().filter(|&&f| !in_window(f)).count();
    let always = |e: Export| efm_probe::ALWAYS.contains(&e) && !(ranged && e == Export::SetCommand);

    let kept: Vec<&str> = parsed
        .iter()
        .filter(|(_, l)| match l {
            Line::Call(c) => always(c.export) || in_window(c.frame) || commands.contains(&c.frame),
            Line::DrawArgs { frame, .. } => in_window(*frame) || commands.contains(frame),
            _ => true,
        })
        .map(|&(raw, _)| raw)
        .collect();
    let needed: BTreeSet<u32> = kept.iter().filter_map(|raw| schema_number(raw)).collect();
    let mut text = String::new();
    let mut lines_out = 0;
    let schemas = before
        .iter()
        .filter(|(n, _)| needed.contains(n))
        .map(|&(_, raw)| raw);
    for raw in schemas.chain(kept) {
        text.push_str(raw);
        text.push('\n');
        lines_out += 1;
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
        lines_in,
        lines_out,
        command_frames,
        partial_line,
    })
}
