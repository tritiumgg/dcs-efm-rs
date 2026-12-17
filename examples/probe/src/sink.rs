//! The log buffer and its writer thread.
//!
//! Exports append lines to the active buffer under a mutex, within its capacity, so
//! they never allocate. The writer thread swaps in its spare buffer every 200 ms, or
//! at once after `ed_fm_release`, and writes the full one to the file. A line that
//! does not fit is dropped and counted; the writer writes the count in an `X` line.
//!
//! A failed file write loses its batch, which may hold `E` lines. The writer then
//! drops the lines appended since (they may use those schemas), counts them as
//! dropped, and marks the schemas lost; the next [`Sink::call_line`] tells its writer
//! to forget them, so each schema's `E` line is written again, under a new number,
//! before its next `C` line.

use std::io::Write;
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
    /// A batch failed to write since the last `call_line`.
    schemas_lost: bool,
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
                schemas_lost: false,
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

    /// Appends one `C` line, with its `E` line if `f` writes one, as [`Sink::line`]
    /// does. `f`'s second argument is true once after a failed file write: `f` must
    /// forget every schema it has written before writing.
    pub fn call_line(&self, f: impl FnOnce(&mut dyn core::fmt::Write, bool) -> core::fmt::Result) {
        let mut a = self.active.lock().unwrap_or_else(PoisonError::into_inner);
        let lost = core::mem::take(&mut a.schemas_lost);
        let start = a.data.len();
        if f(&mut Bounded(&mut a.data), lost).is_err() {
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
        mut file: impl Write,
        cap: usize,
        mut trailer: impl FnMut(&mut Vec<u8>, u64, bool),
    ) -> ! {
        let mut spare = Vec::with_capacity(cap);
        let mut tail = Vec::with_capacity(64 << 10);
        let mut last_counts = Instant::now();
        loop {
            self.write_batch(
                &mut file,
                &mut spare,
                &mut tail,
                &mut last_counts,
                &mut trailer,
            );
        }
    }

    /// One turn of the writer loop: waits, swaps buffers and writes the full one.
    fn write_batch(
        &self,
        file: &mut impl Write,
        spare: &mut Vec<u8>,
        tail: &mut Vec<u8>,
        last_counts: &mut Instant,
        trailer: &mut impl FnMut(&mut Vec<u8>, u64, bool),
    ) {
        let (dropped, release) = {
            let a = self.active.lock().unwrap_or_else(PoisonError::into_inner);
            let (mut a, _) = self
                .wake
                .wait_timeout_while(a, SWAP_EVERY, |a| !a.release)
                .unwrap_or_else(PoisonError::into_inner);
            core::mem::swap(&mut a.data, spare);
            let r = (a.dropped, a.release);
            a.dropped = 0;
            a.release = false;
            r
        };
        let counts_due = release || last_counts.elapsed() >= COUNTS_EVERY;
        if counts_due {
            *last_counts = Instant::now();
        }
        tail.clear();
        trailer(tail, dropped, counts_due);
        // A write error loses this batch; nothing better is possible in DCS.
        if file.write_all(spare).is_err() {
            let mut a = self.active.lock().unwrap_or_else(PoisonError::into_inner);
            let lines = a.data.iter().filter(|&&b| b == b'\n').count();
            a.dropped += lines as u64;
            a.data.clear();
            a.schemas_lost = true;
        }
        let _ = file.write_all(tail);
        if release {
            let _ = file.flush();
        }
        spare.clear();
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

    /// Fails every write while `fail` is set; else appends to `out`.
    struct Flaky {
        fail: bool,
        out: Vec<u8>,
    }

    impl Write for Flaky {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            if self.fail {
                return Err(std::io::Error::other("disk full"));
            }
            self.out.extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn after_a_failed_write_each_schema_is_written_again() {
        use crate::format::{Schemas, Stamp};
        use dcs_efm::{Arg, CallRecord, Export};

        let rec = CallRecord {
            export: Export::Simulate,
            args: &[("dt", Arg::F64(0.006))],
            out: &[],
            panicked: false,
        };
        let st = Stamp {
            seq: 1,
            t_ns: 0,
            frame: 0,
            thread: 1,
        };
        let mut sc = Schemas::new();
        let mut call = |s: &Sink| {
            s.call_line(|w, lost| {
                if lost {
                    sc.forget();
                }
                sc.write_call(w, st, &rec)
            });
        };
        let s = Sink::new(1 << 10);
        let mut file = Flaky {
            fail: true,
            out: Vec::new(),
        };
        let (mut spare, mut tail) = (Vec::with_capacity(1 << 10), Vec::new());
        let mut last = Instant::now();
        let mut trailer = |t: &mut Vec<u8>, dropped: u64, _: bool| {
            if dropped > 0 {
                t.extend_from_slice(format!("X,{dropped}\n").as_bytes());
            }
        };
        s.release();
        // The batch with schema 1's E line is lost; the next call writes it again
        // as schema 2.
        call(&s);
        s.write_batch(&mut file, &mut spare, &mut tail, &mut last, &mut trailer);
        file.fail = false;
        call(&s);
        s.release();
        s.write_batch(&mut file, &mut spare, &mut tail, &mut last, &mut trailer);
        assert_eq!(
            String::from_utf8(file.out).unwrap(),
            "E,2,simulate,dt,|\nC,1,0,0,1,2,0.006\n"
        );
    }
}
