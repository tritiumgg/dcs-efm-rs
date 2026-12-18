//! Code shared by the probe's tests.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Longest a test waits for the probe's writer. The writer swaps buffers every
/// 200 ms and at once after `ed_fm_release`, but under load, such as two cargo runs
/// sharing a target dir, a batch can take seconds. A test that finds the log
/// written stops waiting at once.
pub const LOG_WAIT: Duration = Duration::from_secs(30);

/// Waits for the probe's log in `logs` to end with the `K` line the writer writes
/// after the `releases`th `ed_fm_release`, and returns the log. Panics after
/// [`LOG_WAIT`].
pub fn read_log(logs: &Path, releases: usize) -> String {
    let deadline = Instant::now() + LOG_WAIT;
    let done = format!("ed_fm_release={releases}");
    loop {
        let text = std::fs::read_dir(logs)
            .ok()
            .and_then(|mut d| d.next())
            .and_then(|e| std::fs::read_to_string(e.ok()?.path()).ok())
            .unwrap_or_default();
        let last = text.lines().last().unwrap_or("");
        if last.starts_with("K,") && last.contains(&done) {
            return text;
        }
        assert!(
            Instant::now() < deadline,
            "no K line with {done} in {} after {LOG_WAIT:?}; last line: {last:?}",
            logs.display()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Removes a folder when dropped, so a failed assert or a timeout leaves nothing
/// behind.
pub struct TempDir(pub PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
