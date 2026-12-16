//! Where the probe writes its log.

use std::path::{Path, PathBuf};

/// The log folders to try, in order, for an install path DCS gave:
/// `<DCS user folder>\Logs`, where the user folder is the install path up to its
/// last `\Mods\`; else the install path folder itself; then
/// `%USERPROFILE%\Saved Games\DCS\Logs`.
pub fn log_dirs(install_path: Option<&str>, user_profile: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(p) = install_path.filter(|p| !p.is_empty()) {
        match last_mods(p) {
            Some(i) => dirs.push(Path::new(&p[..i]).join("Logs")),
            None => dirs.push(PathBuf::from(p)),
        }
    }
    if let Some(home) = user_profile {
        dirs.push(home.join("Saved Games").join("DCS").join("Logs"));
    }
    dirs
}

/// Byte index of the last `\Mods\` (or `/Mods/`), case-insensitive.
fn last_mods(p: &str) -> Option<usize> {
    let b = p.as_bytes();
    (0..b.len().saturating_sub(5)).rev().find(|&i| {
        let sep = |c: u8| c == b'\\' || c == b'/';
        sep(b[i]) && sep(b[i + 5]) && b[i + 1..i + 5].eq_ignore_ascii_case(b"mods")
    })
}

/// The log file name for a load at `unix_seconds`.
pub fn file_name(unix_seconds: u64) -> String {
    format!("efm-probe-{unix_seconds}.log")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_folder_is_the_path_up_to_the_last_mods() {
        let d = log_dirs(
            Some(r"C:\Users\p\Saved Games\DCS\Mods\aircraft\Probe"),
            Some(Path::new("H")),
        );
        assert_eq!(d[0], Path::new(r"C:\Users\p\Saved Games\DCS").join("Logs"));
        assert_eq!(d[1], Path::new("H").join("Saved Games/DCS/Logs"));

        let d = log_dirs(Some("/a/mods/x/Mods/aircraft/P"), None);
        assert_eq!(d, [Path::new("/a/mods/x/Logs")]);
    }

    #[test]
    fn without_mods_the_install_folder_is_used() {
        assert_eq!(log_dirs(Some(r"D:\probe"), None), [Path::new(r"D:\probe")]);
        assert_eq!(
            log_dirs(Some(r"D:\Modsx\p"), None),
            [Path::new(r"D:\Modsx\p")]
        );
        assert!(log_dirs(None, None).is_empty());
        assert!(log_dirs(Some(""), None).is_empty());
    }

    #[test]
    fn name_has_the_load_time() {
        assert_eq!(file_name(1_700_000_000), "efm-probe-1700000000.log");
    }
}
