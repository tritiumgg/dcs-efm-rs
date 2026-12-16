//! `trace-cut [--frames <n>] [--max-bytes <n>] [--ranges <list>] [--spawn <n>] <log> <out>`: cuts a probe log to a
//! fixture (see the library). Writes nothing and exits 1 if the cut fails, for
//! example when it is larger than `--max-bytes`.

#![deny(unsafe_code)]

use std::process::ExitCode;

use trace_cut::{DEFAULT_FRAMES, DEFAULT_MAX_BYTES, Options, cut, parse_ranges};

const USAGE: &str = "usage: trace-cut [--frames <n>] [--max-bytes <n>] \
                     [--ranges <first>-<last>[,<first>-<last>...]] [--spawn <n>] <log> <out>";

fn parse_args(args: &[String]) -> Result<(Options, &str, &str), String> {
    let mut opts = Options::default();
    let mut files = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--frames" | "--max-bytes" | "--ranges" | "--spawn" => {
                let v = it.next().ok_or_else(|| format!("{a} needs a value"))?;
                let bad = || format!("{a}: not a whole number: {v:?}");
                match a.as_str() {
                    "--frames" => opts.frames = v.parse().map_err(|_| bad())?,
                    "--max-bytes" => opts.max_bytes = v.parse().map_err(|_| bad())?,
                    "--spawn" => {
                        opts.spawn = Some(v.parse().ok().filter(|&n| n > 0).ok_or_else(bad)?);
                    }
                    _ => opts.ranges = parse_ranges(v).map_err(|e| format!("{a}: {e}"))?,
                }
            }
            s if s.starts_with("--") => return Err(format!("unknown option {s}")),
            _ => files.push(a.as_str()),
        }
    }
    match files.as_slice() {
        [log, out] => Ok((opts, log, out)),
        _ => Err(format!(
            "need a log and an output file (defaults: --frames {DEFAULT_FRAMES}, \
             --max-bytes {DEFAULT_MAX_BYTES})"
        )),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (opts, log, out) = match parse_args(&args) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("trace-cut: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let text = match std::fs::read_to_string(log) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("trace-cut: {log}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let c = match cut(&text, &opts) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("trace-cut: {log}: {e}");
            return ExitCode::FAILURE;
        }
    };
    if let Some(n) = c.partial_line {
        eprintln!("trace-cut: {log}: line {n} has no line end; dropped it as a partial write");
    }
    if let Err(e) = std::fs::write(out, &c.text) {
        eprintln!("trace-cut: {out}: {e}");
        return ExitCode::FAILURE;
    }
    let more = if opts.ranges.is_empty() {
        "with an ed_fm_set_command"
    } else {
        "in the ranges"
    };
    println!(
        "trace-cut: {out}: {} of {} lines, {} bytes ({} frames after each configure, \
         {} more frames {more})",
        c.lines_out,
        c.lines_in,
        c.text.len(),
        opts.frames,
        c.command_frames
    );
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn options_default_and_parse() {
        let a = args(&["in.log", "out.log"]);
        let (o, i, f) = parse_args(&a).unwrap();
        assert_eq!((&o, i, f), (&Options::default(), "in.log", "out.log"));
        assert_eq!(o.frames, 300);
        assert_eq!(o.max_bytes, 2_000_000);
        let a = args(&["--frames", "5", "a", "--max-bytes", "10", "b"]);
        let (o, ..) = parse_args(&a).unwrap();
        assert_eq!((o.frames, o.max_bytes), (5, 10));
        assert!(parse_args(&args(&["a"])).is_err());
        assert!(parse_args(&args(&["--frames", "x", "a", "b"])).is_err());
        assert!(parse_args(&args(&["--frames"])).is_err());
        assert!(parse_args(&args(&["--bogus", "a", "b"])).is_err());
        let a = args(&["--ranges", "3-5,9", "a", "b"]);
        assert_eq!(parse_args(&a).unwrap().0.ranges, vec![3..=5, 9..=9]);
        let a = args(&["--spawn", "2", "a", "b"]);
        assert_eq!(parse_args(&a).unwrap().0.spawn, Some(2));
        assert!(parse_args(&args(&["--spawn", "0", "a", "b"])).is_err());
        for bad in ["", "5-3", "x", "1-", "-1", "1-2,"] {
            assert!(parse_ranges(bad).is_err(), "{bad:?}");
            assert!(parse_args(&args(&["--ranges", bad, "a", "b"])).is_err());
        }
    }
}
