//! The log buffer and its writer thread.
//!
//! Exports append lines to the active buffer under a mutex, within its capacity, so
//! they never allocate. The writer thread swaps in its spare buffer every 200 ms, or
//! at once after `ed_fm_release`, and writes the full one to the file. A line that
//! does not fit is dropped and counted; the writer writes the count in an `X` line.

use std::fs::File;
use std::io::Write as _;
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Size of each of the two buffers.
pub const BUFFER_BYTES: usize = 8 << 20;
/// How often the writer swaps buffers.
pub const SWAP_EVERY: Duration = Duration::from_millis(200);
/// How often the writer writes a `K` line.
pub const COUNTS_EVERY: Duration = Duration::from_secs(10);

struct Active {
    data: Vec<u8>,
    dropped: u64,
    release: bool,
}

/// The shared buffer.
pub struct Sink {
    active: Mutex<Active>,
    wake: Condvar,
}

/// Appends to a `Vec` only within its capacity.
struct Bounded<'a>(&'a mut Vec<u8>);

impl core::fmt::Write for Bounded<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        if self.0.capacity() - self.0.len() < s.len() {
            return Err(core::fmt::Error);
        }
        self.0.extend_from_slice(s.as_bytes());
        Ok(())
    }
}

impl Sink {
    /// A sink with an empty buffer of `cap` bytes. Allocates.
    pub fn new(cap: usize) -> Self {
        Self {
            active: Mutex::new(Active {
                data: Vec::with_capacity(cap),
                dropped: 0,
                release: false,
            }),
            wake: Condvar::new(),
        }
    }

    /// Appends one line written by `f`, or drops and counts it if it does not fit.
    /// Does not allocate.
    pub fn line(&self, f: impl FnOnce(&mut dyn core::fmt::Write) -> core::fmt::Result) {
        let mut a = self.active.lock().unwrap_or_else(PoisonError::into_inner);
        let start = a.data.len();
        if f(&mut Bounded(&mut a.data)).is_err() {
            a.data.truncate(start);
            a.dropped += 1;
        }
    }

    /// Wakes the writer to write and flush at once, with a `K` line.
    pub fn release(&self) {
        let mut a = self.active.lock().unwrap_or_else(PoisonError::into_inner);
        a.release = true;
        self.wake.notify_one();
    }

    /// The writer loop. `trailer(dropped, counts_due)` writes the `X` and `K` lines
    /// after each buffer. Runs until the process ends.
    pub fn run_writer(
        &self,
        mut file: File,
        cap: usize,
        mut trailer: impl FnMut(&mut Vec<u8>, u64, bool),
    ) -> ! {
        let mut spare = Vec::with_capacity(cap);
        let mut tail = Vec::with_capacity(64 << 10);
        let mut last_counts = Instant::now();
        loop {
            let (dropped, release) = {
                let a = self.active.lock().unwrap_or_else(PoisonError::into_inner);
                let (mut a, _) = self
                    .wake
                    .wait_timeout_while(a, SWAP_EVERY, |a| !a.release)
                    .unwrap_or_else(PoisonError::into_inner);
                core::mem::swap(&mut a.data, &mut spare);
                let r = (a.dropped, a.release);
                a.dropped = 0;
                a.release = false;
                r
            };
            let counts_due = release || last_counts.elapsed() >= COUNTS_EVERY;
            if counts_due {
                last_counts = Instant::now();
            }
            tail.clear();
            trailer(&mut tail, dropped, counts_due);
            // A write error loses this batch; nothing better is possible in DCS.
            let _ = file.write_all(&spare);
            let _ = file.write_all(&tail);
            if release {
                let _ = file.flush();
            }
            spare.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_that_does_not_fit_is_dropped_whole() {
        let s = Sink::new(16);
        s.line(|w| w.write_str("0123456789\n"));
        s.line(|w| {
            w.write_str("abc")?;
            w.write_str("defghij\n")
        });
        s.line(|w| w.write_str("x\n"));
        let a = s.active.lock().unwrap();
        assert_eq!(a.data, b"0123456789\nx\n");
        assert_eq!(a.dropped, 1);
        assert_eq!(a.data.capacity(), 16);
    }
}
