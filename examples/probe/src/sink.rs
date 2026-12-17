//! The log buffer and its writer thread.
//!
//! Exports append lines to the active buffer under a mutex, within its capacity, so
//! they never allocate. The writer thread swaps in its spare buffer every 200 ms, or
//! at once after `ed_fm_release`, and writes the full one to the file. A line that
//! does not fit is dropped and counted; the writer writes the count in an `X` line.
//!
//! A failed file write loses its batch, which may hold `E` lines. The writer cuts the
//! file back to its length before the batch, so no partial line stays, drops the
//! `C` lines appended since (they may use the lost schemas) and counts them in the
//! next `X` line, and marks the schemas lost; the next [`Sink::call_line`] tells its
//! writer to forget them, so each schema's `E` line is written again, under a new
//! number, before its next `C` line. If the file cannot be cut back, the writer stops
//! writing to it.

use std::fs::File;
use std::io::{self, Write};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Size of each of the two buffers.
pub const BUFFER_BYTES: usize = 8 << 20;
/// How often the writer swaps buffers.
pub const SWAP_EVERY: Duration = Duration::from_millis(200);
/// How often the writer writes a `K` line.
pub const COUNTS_EVERY: Duration = Duration::from_secs(10);

/// The log file: written at its end, and cut back after a failed write.
pub trait LogFile: Write {
    /// The file's length in bytes.
    fn end(&mut self) -> io::Result<u64>;
    /// Cuts the file to `len` bytes.
    fn cut_to(&mut self, len: u64) -> io::Result<()>;
}

impl LogFile for File {
    fn end(&mut self) -> io::Result<u64> {
        Ok(self.metadata()?.len())
    }
    fn cut_to(&mut self, len: u64) -> io::Result<()> {
        self.set_len(len)
    }
}

/// Lines in `data` that start with `C,`.
fn call_lines(data: &[u8]) -> u64 {
    data.split(|&b| b == b'\n')
        .filter(|l| l.starts_with(b"C,"))
        .count() as u64
}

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
        mut file: impl LogFile,
        cap: usize,
        mut trailer: impl FnMut(&mut Vec<u8>, u64, bool),
    ) -> ! {
        let mut spare = Vec::with_capacity(cap);
        let mut tail = Vec::with_capacity(64 << 10);
        let mut last_counts = Instant::now();
        let mut broken = false;
        loop {
            self.write_batch(
                &mut file,
                &mut broken,
                &mut spare,
                &mut tail,
                &mut last_counts,
                &mut trailer,
            );
        }
    }

    /// One turn of the writer loop: waits, swaps buffers and writes the full one.
    /// `broken` is set when a failed write could not be cut back; nothing is written
    /// after that.
    fn write_batch(
        &self,
        file: &mut impl LogFile,
        broken: &mut bool,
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
        if !*broken {
            // A write error loses this batch; nothing better is possible in DCS. A
            // write may stop partway through a line, so the file is cut back.
            let ok = file.end().and_then(|start| {
                let r = file.write_all(spare).and_then(|()| file.write_all(tail));
                if r.is_err() {
                    file.cut_to(start).inspect_err(|_| *broken = true)?;
                }
                r
            });
            if ok.is_err() {
                let mut a = self.active.lock().unwrap_or_else(PoisonError::into_inner);
                // The tail's X line may be lost, so its count is carried on.
                a.dropped += dropped + call_lines(&a.data);
                a.data.clear();
                a.schemas_lost = true;
            }
            if release && !*broken {
                let _ = file.flush();
            }
        } else {
            let mut a = self.active.lock().unwrap_or_else(PoisonError::into_inner);
            a.dropped += dropped + call_lines(spare);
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

    /// A log file in memory. While `accept` is `Some(n)`, it takes `n` more bytes,
    /// then appends a call line to `sink` and fails, as a full disk would.
    struct Flaky<'a> {
        out: Vec<u8>,
        accept: Option<usize>,
        sink: &'a Sink,
        cut_fails: bool,
    }

    impl Write for Flaky<'_> {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            match self.accept {
                None => {
                    self.out.extend_from_slice(b);
                    Ok(b.len())
                }
                Some(0) => {
                    self.sink.call_line(|w, _| w.write_str("C,1,0,0,1,9\n"));
                    self.sink
                        .call_line(|w, _| w.write_str("E,9,release,|\nC,2,0,0,1,9\n"));
                    Err(io::Error::other("disk full"))
                }
                Some(n) => {
                    let n = n.min(b.len());
                    self.out.extend_from_slice(&b[..n]);
                    self.accept = Some(self.accept.unwrap_or(0) - n);
                    Ok(n)
                }
            }
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl LogFile for Flaky<'_> {
        fn end(&mut self) -> io::Result<u64> {
            Ok(self.out.len() as u64)
        }
        fn cut_to(&mut self, len: u64) -> io::Result<()> {
            if self.cut_fails {
                return Err(io::Error::other("cannot cut"));
            }
            self.out.truncate(len as usize);
            Ok(())
        }
    }

    fn trailer(t: &mut Vec<u8>, dropped: u64, _: bool) {
        if dropped > 0 {
            t.extend_from_slice(format!("X,{dropped}\n").as_bytes());
        }
    }

    /// Runs one writer turn at once.
    fn turn(s: &Sink, file: &mut Flaky<'_>, broken: &mut bool) {
        let (mut spare, mut tail) = (Vec::with_capacity(1 << 10), Vec::new());
        s.release();
        s.write_batch(
            file,
            broken,
            &mut spare,
            &mut tail,
            &mut Instant::now(),
            &mut trailer,
        );
    }

    #[test]
    fn after_a_failed_write_the_file_is_cut_back_and_each_schema_written_again() {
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
        let mut broken = false;
        let mut file = Flaky {
            out: b"H\n".to_vec(),
            accept: None,
            sink: &s,
            cut_fails: false,
        };
        call(&s);
        turn(&s, &mut file, &mut broken);
        // The next batch, with a new schema, stops partway; two call lines (one with
        // an E line) arrive while it is written.
        s.line(|w| w.write_str("S,1,0,skipped=1\n"));
        file.accept = Some(5);
        turn(&s, &mut file, &mut broken);
        file.accept = None;
        call(&s);
        turn(&s, &mut file, &mut broken);
        assert!(!broken);
        assert_eq!(
            String::from_utf8(file.out).unwrap(),
            "H\nE,1,simulate,dt,|\nC,1,0,0,1,1,0.006\n\
             E,2,simulate,dt,|\nC,1,0,0,1,2,0.006\nX,2\n"
        );
    }

    #[test]
    fn a_file_that_cannot_be_cut_back_is_not_written_again() {
        let s = Sink::new(1 << 10);
        let mut broken = false;
        let mut file = Flaky {
            out: Vec::new(),
            accept: Some(3),
            sink: &s,
            cut_fails: true,
        };
        s.line(|w| w.write_str("S,1,0,skipped=1\n"));
        turn(&s, &mut file, &mut broken);
        assert!(broken);
        file.accept = None;
        s.line(|w| w.write_str("S,2,0,skipped=1\n"));
        turn(&s, &mut file, &mut broken);
        assert_eq!(file.out, b"S,1");
        // Drops are still counted: the two call lines and one more.
        s.call_line(|w, _| w.write_str("C,3,0,0,1,9\n"));
        turn(&s, &mut file, &mut broken);
        assert_eq!(s.active.lock().unwrap().dropped, 3);
    }
}
