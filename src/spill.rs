//! Where a long run's records go while it is still running.
//!
//! A dissector holds what it recorded and hands it back when it ends. Over a
//! run of hours that is millions of records, held where a crash loses them.
//! A dissector that records for a window therefore hands over what it has at
//! each turn of its loop ([`crate::cli::RequestedWindow::spill`]): With no
//! stream open that does nothing and costs one atomic read, and with one open
//! the records are written to the stream as lines and leave memory.
//!
//! What a run with a stream holds is so bounded by one turn of its
//! dissector's loop, which is the records of one frame or of one wake of the
//! display socket, and by the 64 KiB buffer in front of the file.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::capture::PixelReading;
use crate::capture_stream::StreamWriter;
use crate::record::Record;
use crate::timing;

/// Why a spill ended the run it belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Full {
    /// The stream reached its size cap.
    SizeCap,
    /// The stream could not be written any more.
    WriteFailed,
}

/// What a stream that is open is written with, and what is counted on the
/// way: The closing line and the report need sums over every record, and the
/// records are gone from memory by then.
#[derive(Debug)]
struct Open {
    writer: StreamWriter,
    /// Zero means no cap.
    cap_bytes: u64,
    /// How often a person is told how far the run is. Nothing means never.
    progress_every: Option<Duration>,
    began_ns: u64,
    asked_ns: u64,
    last_progress_ns: u64,
    by_mechanism: BTreeMap<String, u64>,
    by_member: BTreeMap<String, u64>,
    pixels: PixelReading,
    write_error: Option<String>,
    full: Option<Full>,
}

/// What a run that spilled comes to when it is closed.
#[derive(Debug)]
pub(crate) struct Spilled {
    pub writer: StreamWriter,
    pub by_mechanism: BTreeMap<String, u64>,
    pub by_member: BTreeMap<String, u64>,
    pub pixels: PixelReading,
    pub write_error: Option<String>,
    pub cap_bytes: u64,
}

/// The stream of a run, when it has one.
#[derive(Debug, Default)]
pub(crate) struct Spill {
    on: AtomicBool,
    open: Mutex<Option<Open>>,
}

/// A length of time as a person reads it in a progress line.
pub(crate) fn span_text(ns: u64) -> String {
    let secs = ns / 1_000_000_000;
    match secs {
        0..60 => format!("{secs} s"),
        60..3600 => format!("{} min {} s", secs / 60, secs % 60),
        _ => format!("{} h {} min", secs / 3600, (secs % 3600) / 60),
    }
}

/// A size as a person reads it.
pub(crate) fn size_text(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    let size = bytes as f64;
    if size < KIB {
        format!("{bytes} B")
    } else if size < KIB * KIB {
        format!("{:.1} KiB", size / KIB)
    } else if size < KIB * KIB * KIB {
        format!("{:.1} MiB", size / (KIB * KIB))
    } else {
        format!("{:.2} GiB", size / (KIB * KIB * KIB))
    }
}

impl Open {
    fn progress_line(&self, now_ns: u64) -> String {
        format!(
            "soak: {} of {}, {} records, {} written{}",
            span_text(now_ns.saturating_sub(self.began_ns)),
            span_text(self.asked_ns),
            self.writer.records_written(),
            size_text(self.writer.bytes_written()),
            if self.cap_bytes == 0 {
                String::new()
            } else {
                format!(" of a cap of {}", size_text(self.cap_bytes))
            }
        )
    }

    fn take(&mut self, records: &mut Vec<Record>) -> Option<Full> {
        if records.is_empty() || self.full.is_some() {
            return self.full;
        }
        for record in records.iter() {
            *self
                .by_mechanism
                .entry(record.mechanism_id.to_string())
                .or_default() += 1;
            *self.by_member.entry(record.member.clone()).or_default() += 1;
            self.pixels.add(record);
        }
        if let Err(error) = self.writer.append(records) {
            self.write_error = Some(error.to_string());
            self.full = Some(Full::WriteFailed);
        }
        records.clear();
        if self.cap_bytes > 0 && self.writer.bytes_written() >= self.cap_bytes {
            self.full.get_or_insert(Full::SizeCap);
        }
        let now_ns = timing::monotonic_now_ns();
        if let Some(every) = self.progress_every
            && now_ns.saturating_sub(self.last_progress_ns) >= every.as_nanos() as u64
        {
            self.last_progress_ns = now_ns;
            eprintln!("{}", self.progress_line(now_ns));
        }
        self.full
    }
}

impl Spill {
    /// Open the stream: From here on what is handed over is written to it.
    pub(crate) fn begin(
        &self,
        writer: StreamWriter,
        cap_bytes: u64,
        progress_every: Option<Duration>,
        asked: Duration,
    ) {
        let now_ns = timing::monotonic_now_ns();
        let mut open = self
            .open
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *open = Some(Open {
            writer,
            cap_bytes,
            progress_every,
            began_ns: now_ns,
            asked_ns: u64::try_from(asked.as_nanos()).unwrap_or(u64::MAX),
            last_progress_ns: now_ns,
            by_mechanism: BTreeMap::new(),
            by_member: BTreeMap::new(),
            pixels: PixelReading::none(),
            write_error: None,
            full: None,
        });
        self.on.store(true, Ordering::Release);
    }

    /// Whether a stream is open, which is whether handing records over
    /// writes them. A dissector whose records are made from something else
    /// asks before it makes them.
    #[cfg_attr(
        not(any(test, feature = "pipewire")),
        expect(
            dead_code,
            reason = "asked by the reader of a screen cast's stream, which is in a build only \
                      with the pipewire feature"
        )
    )]
    pub(crate) fn is_open(&self) -> bool {
        self.on.load(Ordering::Acquire)
    }

    /// Hand over what was recorded. With a stream open the records are
    /// written and `records` is left empty; with none nothing is touched.
    /// What comes back is why the run has to end, when it has to.
    pub(crate) fn take(&self, records: &mut Vec<Record>) -> Option<Full> {
        if !self.on.load(Ordering::Acquire) {
            return None;
        }
        let mut open = self
            .open
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        open.as_mut().and_then(|open| open.take(records))
    }

    /// Close the spill and hand back the writer with what was counted.
    /// Nothing when no stream was open. `tail` is what the run still held
    /// when it ended, and is written whatever the size of the file: The cap
    /// ends a run, and what the run recorded while it ended is still its.
    pub(crate) fn end(&self, tail: &mut Vec<Record>) -> Option<Spilled> {
        self.on.store(false, Ordering::Release);
        let mut open = self
            .open
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()?;
        if open.full == Some(Full::SizeCap) {
            open.full = None;
        }
        open.take(tail);
        Some(Spilled {
            writer: open.writer,
            by_mechanism: open.by_mechanism,
            by_member: open.by_member,
            pixels: open.pixels,
            write_error: open.write_error,
            cap_bytes: open.cap_bytes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_no_stream_open_a_spill_leaves_the_records_where_they_are() {
        let spill = Spill::default();
        let mut records = vec![Record::observed_at(
            ("scripted", "test.scripted"),
            "fact",
            crate::record::Kind::Event,
            crate::record::Native::Null,
            5,
        )];
        assert!(!spill.is_open());
        assert_eq!(spill.take(&mut records), None);
        assert_eq!(records.len(), 1);
        assert!(spill.end(&mut records).is_none());
        assert_eq!(records.len(), 1);
    }

    #[test]
    fn spans_and_sizes_read_in_the_unit_that_fits() {
        assert_eq!(span_text(42_000_000_000), "42 s");
        assert_eq!(span_text(125_000_000_000), "2 min 5 s");
        assert_eq!(span_text(7_320_000_000_000), "2 h 2 min");
        assert_eq!(size_text(512), "512 B");
        assert_eq!(size_text(1536), "1.5 KiB");
        assert_eq!(size_text(5 * 1024 * 1024), "5.0 MiB");
        assert_eq!(size_text(3 * 1024 * 1024 * 1024), "3.00 GiB");
    }
}
