//! `probe-install`: installs and removes the probe mod and missions in a DCS Saved
//! Games folder (see the library).
//!
//! - `probe-install install --saved-games <dir> --source <staged mod dir>`
//! - `probe-install uninstall --saved-games <dir> --logs-to <dir>`
//! - `probe-install status --saved-games <dir>`
//!
//! Exits 2 on a usage error and 1 when a command refuses or fails.

#![deny(unsafe_code)]

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage:
  probe-install install --saved-games <dir> --source <staged mod dir>
  probe-install uninstall --saved-games <dir> --logs-to <dir>
  probe-install status --saved-games <dir>";

/// A parsed command line.
#[derive(Debug, PartialEq, Eq)]
enum Command {
    Install {
        saved: PathBuf,
        source: PathBuf,
    },
    Uninstall {
        saved: PathBuf,
        logs_to: Option<PathBuf>,
    },
    Status {
        saved: PathBuf,
    },
}

fn parse_args(args: &[String]) -> Result<Command, String> {
    let (cmd, rest) = args.split_first().ok_or("need a command")?;
    let allowed: &[&str] = match cmd.as_str() {
        "install" => &["--saved-games", "--source"],
        "uninstall" => &["--saved-games", "--logs-to"],
        "status" => &["--saved-games"],
        c => return Err(format!("unknown command {c:?}")),
    };
    let (mut saved, mut source, mut logs_to) = (None, None, None);
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        if !allowed.contains(&a.as_str()) {
            return Err(format!("{cmd}: unexpected argument {a:?}"));
        }
        let v = PathBuf::from(it.next().ok_or_else(|| format!("{a} needs a value"))?);
        let slot = match a.as_str() {
            "--saved-games" => &mut saved,
            "--source" => &mut source,
            _ => &mut logs_to,
        };
        if slot.replace(v).is_some() {
            return Err(format!("{a} given twice"));
        }
    }
    let saved = saved.ok_or("--saved-games <dir> is required")?;
    Ok(match cmd.as_str() {
        "install" => Command::Install {
            saved,
            source: source.ok_or("--source <staged mod dir> is required")?,
        },
        // A missing --logs-to is the library's refusal, so it is reported the same way.
        "uninstall" => Command::Uninstall { saved, logs_to },
        _ => Command::Status { saved },
    })
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = match parse_args(&args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("probe-install: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let result = match &cmd {
        Command::Install { saved, source } => probe_install::install(saved, source),
        Command::Uninstall { saved, logs_to } => {
            probe_install::uninstall(saved, logs_to.as_deref())
        }
        Command::Status { saved } => probe_install::status(saved),
    };
    match result {
        Ok(lines) => {
            for l in lines {
                println!("{l}");
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            for l in &e.done {
                println!("{l}");
            }
            eprintln!("probe-install: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn commands_parse() {
        assert_eq!(
            parse_args(&args(&["install", "--saved-games", "s", "--source", "m"])),
            Ok(Command::Install {
                saved: "s".into(),
                source: "m".into()
            })
        );
        assert_eq!(
            parse_args(&args(&[
                "uninstall",
                "--logs-to",
                "l",
                "--saved-games",
                "s"
            ])),
            Ok(Command::Uninstall {
                saved: "s".into(),
                logs_to: Some("l".into())
            })
        );
        assert_eq!(
            parse_args(&args(&["uninstall", "--saved-games", "s"])),
            Ok(Command::Uninstall {
                saved: "s".into(),
                logs_to: None
            })
        );
        assert_eq!(
            parse_args(&args(&["status", "--saved-games", "s"])),
            Ok(Command::Status { saved: "s".into() })
        );
        for bad in [
            &[][..],
            &["bogus"],
            &["install", "--saved-games", "s"],
            &["install", "--source", "m"],
            &["status", "--saved-games"],
            &["status", "--saved-games", "s", "--source", "m"],
            &["status", "--saved-games", "s", "--saved-games", "t"],
            &["uninstall", "--saved-games", "s", "extra"],
        ] {
            assert!(parse_args(&args(bad)).is_err(), "{bad:?}");
        }
    }
}
