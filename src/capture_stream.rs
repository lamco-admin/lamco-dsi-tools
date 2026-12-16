//! A capture written as it is taken: One line for the header, one for each
//! record as it is handed over, and one that closes it.
//!
//! A capture that is one JSON document exists only once its command has
//! ended, and holds every record in memory until then. A run of hours cannot
//! be written that way: It would hold millions of records, and a crash or a
//! kill would lose all of them. A stream is the same capture as lines of
//! JSON. What was recorded is in the file as soon as it is handed over, the
//! closing line is written when the command ends by itself, and a file with
//! no closing line is still read, as far as it goes, and said to be unclosed.
//!
//! `docs/reference/capture-format.md` describes each line. Nothing here
//! touches anything but the file it is given.

use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::capture::{
    CAPTURE_SCHEMA_VERSION, Capture, DissectorOutcome, Environment, InstrumentCost,
    READABLE_SCHEMA_VERSIONS, ReadFault, create_private,
};
use crate::record::Record;
use crate::timing::{ClockIdentity, MeasuredDuration, Stamp};

/// What the first line of a stream holds: The header of the capture, as far
/// as it is known before anything was recorded.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Opened {
    pub tool: String,
    pub tool_version: String,
    #[serde(default)]
    pub host: Option<String>,
    pub clock: ClockIdentity,
    /// When the instrument started to observe, on its own clock.
    pub started: Stamp,
    #[serde(default)]
    pub environment: Option<Environment>,
    /// What the run was asked for.
    pub soak: Asked,
}

/// What a long run was asked for, as its first line states it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Asked {
    /// The command, as its capture names it.
    pub command: String,
    pub duration_ms: u64,
    /// The size past which the run ends itself. Zero means no cap.
    pub size_cap_bytes: u64,
}

/// How a stream's run ended, as its closing line states it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Ended {
    /// The dissector reached its own end: The duration ran out, or the thing
    /// it watched went away.
    RanItsLength,
    /// The file reached its size cap, and the run ended itself there.
    SizeCap,
    /// The time limit or a signal ended the command.
    CutShort,
    /// The dissector fell short by itself.
    FellShort,
    /// The file named with `--until-file` appeared, and the run ended there
    /// as it was asked to.
    UntilFile,
}

impl Ended {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::RanItsLength => "it ran its length",
            Self::SizeCap => "the file reached its size cap",
            Self::CutShort => "the command was ended from outside",
            Self::FellShort => "its dissector fell short",
            Self::UntilFile => "the file named with --until-file appeared",
        }
    }
}

/// What the last line of a stream holds: The rest of the header, which is
/// known only when the run has ended.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Closed {
    #[serde(default)]
    pub timestamp: Option<String>,
    pub window: MeasuredDuration,
    #[serde(default)]
    pub instrument: Option<InstrumentCost>,
    #[serde(default)]
    pub dissectors: Vec<DissectorOutcome>,
    pub ended: Ended,
    /// Records written before this line.
    pub records_written: u64,
    /// Bytes written before this line.
    pub bytes_written: u64,
}

/// One line of a stream.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Line {
    Opened(Opened),
    Record(Record),
    Closed(Closed),
}

/// The first line, which alone carries the format version.
#[derive(Debug, Serialize)]
struct FirstLine<'a> {
    schema_version: &'static str,
    opened: &'a Opened,
}

/// What a capture that was read from a stream says of the stream. Absent
/// from a capture that was written as one document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StreamNote {
    /// Whether the file has its closing line. One that has none was written
    /// by a run that was killed or crashed, or is still being written.
    pub closed: bool,
    /// How the run ended. Absent when the stream is not closed.
    pub ended: Option<Ended>,
    pub asked: Asked,
    /// Records read from the file.
    pub records_read: u64,
    /// The last line was not a whole line of JSON, which is what a run that
    /// was killed in the middle of a write leaves. It was left out.
    pub torn_last_line: bool,
}

/// The file a stream is written to.
///
/// Every line is written whole and the file is flushed after each batch, so
/// what a kill can lose is the batch that had not been handed over, and what
/// it can leave is one torn line at the end.
pub(crate) struct StreamWriter {
    file: BufWriter<Box<dyn Write + Send>>,
    records: u64,
    bytes: u64,
}

impl std::fmt::Debug for StreamWriter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StreamWriter")
            .field("records", &self.records)
            .field("bytes", &self.bytes)
            .finish_non_exhaustive()
    }
}

fn write_fault(path: &Path, error: &std::io::Error) -> String {
    format!("writing the capture stream '{}': {error}", path.display())
}

impl StreamWriter {
    /// Create the file and write its first line.
    pub(crate) fn create(path: &Path, opened: &Opened) -> Result<Self, String> {
        let file = create_private(path).map_err(|e| write_fault(path, &e))?;
        Self::over(Box::new(file), opened).map_err(|e| write_fault(path, &e))
    }

    /// Write the first line to what the stream goes to.
    fn over(to: Box<dyn Write + Send>, opened: &Opened) -> std::io::Result<Self> {
        let mut writer = Self {
            file: BufWriter::with_capacity(WRITE_BUFFER_BYTES, to),
            records: 0,
            bytes: 0,
        };
        let first = FirstLine {
            schema_version: CAPTURE_SCHEMA_VERSION,
            opened,
        };
        writer.line(&first)?;
        writer.file.flush()?;
        Ok(writer)
    }

    fn line<T: Serialize>(&mut self, value: &T) -> std::io::Result<()> {
        let mut text = serde_json::to_vec(value).map_err(std::io::Error::other)?;
        text.push(b'\n');
        self.file.write_all(&text)?;
        self.bytes += text.len() as u64;
        Ok(())
    }

    /// Write a batch of records, each as a line, and flush.
    pub(crate) fn append(&mut self, records: &[Record]) -> std::io::Result<()> {
        for record in records {
            self.line(&RecordLine { record })?;
            self.records += 1;
        }
        self.file.flush()
    }

    pub(crate) fn records_written(&self) -> u64 {
        self.records
    }

    pub(crate) fn bytes_written(&self) -> u64 {
        self.bytes
    }

    /// Write the closing line. The stream is whole after this.
    pub(crate) fn close(mut self, closed: &ClosedBy) -> std::io::Result<(u64, u64)> {
        let (records, bytes) = (self.records, self.bytes);
        let line = ClosedLine {
            closed: Closed {
                timestamp: closed.timestamp.clone(),
                window: closed.window.clone(),
                instrument: closed.instrument.clone(),
                dissectors: closed.dissectors.clone(),
                ended: closed.ended,
                records_written: records,
                bytes_written: bytes,
            },
        };
        self.line(&line)?;
        self.file.flush()?;
        Ok((records, bytes))
    }
}

/// The buffer in front of the file. It is flushed after every batch, so it
/// bounds a single write and not what is held between writes.
pub(crate) const WRITE_BUFFER_BYTES: usize = 64 * 1024;

#[derive(Serialize)]
struct RecordLine<'a> {
    record: &'a Record,
}

#[derive(Serialize)]
struct ClosedLine {
    closed: Closed,
}

/// What a command knows when it closes its stream.
#[derive(Debug, Clone)]
pub(crate) struct ClosedBy {
    pub timestamp: Option<String>,
    pub window: MeasuredDuration,
    pub instrument: Option<InstrumentCost>,
    pub dissectors: Vec<DissectorOutcome>,
    pub ended: Ended,
}

/// Whether a text begins as a stream does: With a line that is a JSON object
/// holding `opened`. A capture written as one document begins with `{` and a
/// line break, or holds no `opened` member.
pub(crate) fn is_stream(text: &str) -> bool {
    let first = text.lines().next().unwrap_or("");
    serde_json::from_str::<serde_json::Value>(first)
        .is_ok_and(|value| value.get("opened").is_some())
}

fn not_a_capture(source: &str, reason: String) -> ReadFault {
    ReadFault::NotACapture {
        source: source.to_owned(),
        reason,
    }
}

/// Read the first line of a stream: The version is checked before the shape,
/// as it is for a capture written as one document.
fn opened_of(first: &str, source: &str) -> Result<Opened, ReadFault> {
    let value: serde_json::Value = serde_json::from_str(first).map_err(|e| {
        not_a_capture(
            source,
            format!("its first line is not JSON ({e}), so it is no capture stream"),
        )
    })?;
    let Some(version) = value.get("schema_version").and_then(|v| v.as_str()) else {
        return Err(not_a_capture(
            source,
            "the first line of the stream has no schema_version member".to_owned(),
        ));
    };
    let Some(opened) = value.get("opened") else {
        return Err(not_a_capture(
            source,
            "the first line has no opened member, so it is no capture stream".to_owned(),
        ));
    };
    if !READABLE_SCHEMA_VERSIONS.contains(&version) {
        let member = |key: &str| opened.get(key).and_then(|v| v.as_str());
        return Err(ReadFault::UnknownSchema {
            source: source.to_owned(),
            found: version.to_owned(),
            written_by: member("tool")
                .zip(member("tool_version"))
                .map(|(tool, version)| format!("{tool} {version}")),
        });
    }
    serde_json::from_value(opened.clone())
        .map_err(|e| not_a_capture(source, format!("the first line of the stream: {e}")))
}

/// What reading a stream line by line came to, beside the records.
#[derive(Debug, Clone)]
pub(crate) struct Scanned {
    pub opened: Opened,
    pub closed: Option<Closed>,
    pub records_read: u64,
    pub torn_last_line: bool,
    /// The arrival of the last record read, for a stream with no closing
    /// line to say when it ended.
    pub last_arrival_ns: Option<u64>,
}

impl Scanned {
    pub(crate) fn note(&self) -> StreamNote {
        StreamNote {
            closed: self.closed.is_some(),
            ended: self.closed.as_ref().map(|closed| closed.ended),
            asked: self.opened.soak.clone(),
            records_read: self.records_read,
            torn_last_line: self.torn_last_line,
        }
    }

    /// The window of the capture. A stream that was not closed has no end
    /// stamp of its own: Its window ends at the arrival of the last record
    /// that was written, which the stamp's role says.
    pub(crate) fn window(&self) -> MeasuredDuration {
        if let Some(closed) = &self.closed {
            return closed.window.clone();
        }
        let end_ns = self
            .last_arrival_ns
            .unwrap_or(self.opened.started.value_ns)
            .max(self.opened.started.value_ns);
        MeasuredDuration::between(
            self.opened.started.clone(),
            Stamp {
                clock: self.opened.started.clock,
                value_ns: end_ns,
                role: "last_record_of_unclosed_stream".to_owned(),
            },
        )
    }

    /// The capture's header with no record in it, for a reader that took the
    /// records one at a time.
    pub(crate) fn header(&self) -> Capture {
        Capture {
            schema_version: CAPTURE_SCHEMA_VERSION.to_owned(),
            tool: self.opened.tool.clone(),
            tool_version: self.opened.tool_version.clone(),
            timestamp: self.closed.as_ref().and_then(|c| c.timestamp.clone()),
            host: self.opened.host.clone(),
            clock: self.opened.clock.clone(),
            window: self.window(),
            instrument: self.closed.as_ref().and_then(|c| c.instrument.clone()),
            environment: self.opened.environment.clone(),
            dissectors: self
                .closed
                .as_ref()
                .map(|c| c.dissectors.clone())
                .unwrap_or_default(),
            records: Vec::new(),
            stream: Some(self.note()),
        }
    }
}

/// Read a stream one line at a time and hand each record to `each`, with the
/// header and the record's index. One record is in memory at a time, so a
/// file of any size is read.
///
/// A last line that is not whole JSON is what a killed run leaves, and is
/// left out and counted. Any other line that cannot be read ends the read:
/// A stream with a broken middle is not a capture.
pub(crate) fn scan(
    lines: impl BufRead,
    source: &str,
    mut each: impl FnMut(&Opened, usize, Record),
) -> Result<Scanned, ReadFault> {
    let unreadable = |e: std::io::Error| ReadFault::of_io(source, &e);
    let mut lines = lines.lines();
    let first_line = lines
        .next()
        .transpose()
        .map_err(unreadable)?
        .unwrap_or_default();
    let mut scanned = Scanned {
        opened: opened_of(&first_line, source)?,
        closed: None,
        records_read: 0,
        torn_last_line: false,
        last_arrival_ns: None,
    };
    // A line is judged torn only when nothing follows it, so one line is
    // held back until the next is seen.
    let mut broken: Option<(u64, String)> = None;
    for (number, line) in (2u64..).zip(lines) {
        let line = line.map_err(unreadable)?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some((at, why)) = broken.take() {
            return Err(not_a_capture(
                source,
                format!("line {at} of the stream cannot be read ({why}), and lines follow it"),
            ));
        }
        if scanned.closed.is_some() {
            return Err(not_a_capture(
                source,
                format!("line {number} of the stream comes after its closing line"),
            ));
        }
        match serde_json::from_str::<Line>(&line) {
            Ok(Line::Record(record)) => {
                scanned.last_arrival_ns = Some(record.instrument_arrival_ns);
                each(&scanned.opened, scanned.records_read as usize, record);
                scanned.records_read += 1;
            }
            Ok(Line::Closed(closed)) => scanned.closed = Some(closed),
            Ok(Line::Opened(_)) => {
                return Err(not_a_capture(
                    source,
                    format!("line {number} of the stream opens a second stream"),
                ));
            }
            Err(e) => broken = Some((number, e.to_string())),
        }
    }
    scanned.torn_last_line = broken.is_some();
    Ok(scanned)
}

/// Read a stream from a file one line at a time.
pub(crate) fn scan_file(
    path: &Path,
    each: impl FnMut(&Opened, usize, Record),
) -> Result<Scanned, ReadFault> {
    let source = path.display().to_string();
    let file = File::open(path).map_err(|e| ReadFault::of_io(&source, &e))?;
    scan(BufReader::new(file), &source, each)
}

/// Whether the file at `path` begins as a stream does. A file that cannot be
/// opened is none; the read that follows says why.
pub(crate) fn file_is_stream(path: &Path) -> bool {
    File::open(path).is_ok_and(|file| begins_as_stream(BufReader::new(file)))
}

/// A stream's first line is its header, some hundreds of bytes. A capture
/// written as one document on a single line could be far longer, and is not
/// read whole to find that out.
fn begins_as_stream(text: impl BufRead) -> bool {
    let mut first = String::new();
    let mut head = std::io::Read::take(text, FIRST_LINE_LIMIT);
    head.read_line(&mut first).is_ok() && is_stream(&first)
}

/// The most that is read of a file to tell whether it is a stream.
const FIRST_LINE_LIMIT: u64 = 256 * 1024;

/// The whole stream as one capture, every record in memory. This is how the
/// commands that need all the records at once read a stream, and what bounds
/// the size of a stream they can read.
pub(crate) fn assemble(text: &str, source: &str) -> Result<Capture, ReadFault> {
    let mut records = Vec::new();
    let scanned = scan(text.as_bytes(), source, |_, _, record| records.push(record))?;
    let mut capture = scanned.header();
    capture.records = records;
    Ok(capture)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::record::{Kind, Native};
    use crate::timing::ClockSource;

    fn stamp(role: &str, value_ns: u64) -> Stamp {
        Stamp {
            clock: ClockSource::InstrumentArrival,
            value_ns,
            role: role.to_owned(),
        }
    }

    fn opened() -> Opened {
        Opened {
            tool: "watcher".to_owned(),
            tool_version: "test".to_owned(),
            host: None,
            clock: ClockIdentity {
                machine_id: Some("m".to_owned()),
                boot_id: Some("b".to_owned()),
                instrument_clock_id: Some(1),
            },
            started: stamp("capture_start", 1_000),
            environment: None,
            soak: Asked {
                command: "capture observe".to_owned(),
                duration_ms: 60_000,
                size_cap_bytes: 0,
            },
        }
    }

    fn fact(arrival_ns: u64) -> Record {
        Record::observed_at(
            ("scripted", "test.scripted"),
            "fact",
            Kind::Event,
            Native::Map(vec![("n".to_owned(), Native::U64(arrival_ns))]),
            arrival_ns,
        )
    }

    fn closing() -> ClosedBy {
        ClosedBy {
            timestamp: None,
            window: MeasuredDuration::between(
                stamp("capture_start", 1_000),
                stamp("capture_end", 9_000),
            ),
            instrument: None,
            dissectors: Vec::new(),
            ended: Ended::RanItsLength,
        }
    }

    /// Somewhere a stream can be written in a test with no file.
    #[derive(Clone, Default)]
    struct Kept(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

    impl Write for Kept {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn written(close: bool) -> String {
        let kept = Kept::default();
        let mut writer = StreamWriter::over(Box::new(kept.clone()), &opened()).unwrap();
        writer.append(&[fact(2_000), fact(3_000)]).unwrap();
        writer.append(&[fact(4_000)]).unwrap();
        assert_eq!(writer.records_written(), 3);
        if close {
            let (records, bytes) = writer.close(&closing()).unwrap();
            assert_eq!(records, 3);
            assert!(bytes > 0);
        }
        String::from_utf8(kept.0.lock().unwrap().clone()).unwrap()
    }

    #[test]
    fn a_closed_stream_reads_back_as_the_capture_it_is() {
        let text = written(true);
        assert!(begins_as_stream(text.as_bytes()));
        // One line each for the header, three records and the closing.
        assert_eq!(text.lines().count(), 5);
        let capture = assemble(&text, "soak.jsonl").unwrap();
        assert_eq!(capture.records.len(), 3);
        assert_eq!(capture.records[2].instrument_arrival_ns, 4_000);
        assert_eq!(capture.window.elapsed_ns(), Some(8_000));
        let note = capture.stream.unwrap();
        assert!(note.closed && !note.torn_last_line);
        assert_eq!(note.ended, Some(Ended::RanItsLength));
        assert_eq!(note.asked.duration_ms, 60_000);
    }

    #[test]
    fn a_stream_with_no_closing_line_is_read_as_far_as_it_goes_and_said_to_be_unclosed() {
        let text = written(false);
        let mut seen = Vec::new();
        let scanned = scan(text.as_bytes(), "unclosed", |_, index, record| {
            seen.push((index, record.instrument_arrival_ns));
        })
        .unwrap();
        assert_eq!(seen, [(0, 2_000), (1, 3_000), (2, 4_000)]);
        assert!(scanned.closed.is_none());
        let header = scanned.header();
        let note = header.stream.unwrap();
        assert!(!note.closed);
        assert_eq!(note.ended, None);
        // The window ends at the last record that was written, and says so.
        assert_eq!(header.window.elapsed_ns(), Some(3_000));
        assert_eq!(header.window.end.role, "last_record_of_unclosed_stream");
        assert!(header.dissectors.is_empty());
    }

    #[test]
    fn a_torn_last_line_is_left_out_and_a_broken_middle_is_refused() {
        let mut text = written(false);
        text.push_str("{\"record\":{\"mechanism_id\":\"scri");
        let capture = assemble(&text, "killed").unwrap();
        assert_eq!(capture.records.len(), 3);
        assert!(capture.stream.unwrap().torn_last_line);

        text.push('\n');
        text.push_str(
            &serde_json::to_string(&RecordLine {
                record: &fact(5_000),
            })
            .unwrap(),
        );
        let fault = assemble(&text, "broken").unwrap_err();
        assert_eq!(fault.kind(), "not_a_capture");
        assert!(fault.to_string().contains("lines follow it"), "{fault}");
    }

    #[test]
    fn a_document_is_no_stream_and_a_stream_of_another_version_is_refused_whole() {
        assert!(!is_stream("{\n  \"schema_version\": \"v1\",\n"));
        assert!(!is_stream(
            "{\"schema_version\":\"v1\",\"records\":[],\"clock\":{}}"
        ));
        assert!(!is_stream(""));

        let text =
            written(true).replacen("\"schema_version\":\"v1\"", "\"schema_version\":\"v9\"", 1);
        assert!(is_stream(&text));
        let fault = assemble(&text, "later").unwrap_err();
        assert_eq!(fault.kind(), "unknown_schema_version");
        assert!(
            fault.to_string().contains("written by watcher test"),
            "{fault}"
        );
    }

    #[test]
    fn nothing_follows_a_closing_line() {
        let mut text = written(true);
        text.push_str(
            &serde_json::to_string(&RecordLine {
                record: &fact(5_000),
            })
            .unwrap(),
        );
        text.push('\n');
        let fault = assemble(&text, "appended").unwrap_err();
        assert!(
            fault.to_string().contains("after its closing line"),
            "{fault}"
        );
    }

    /// The test runs twice. In the first run it starts itself again as a child
    /// process whose umask was set by the shell that starts it, since the
    /// umask belongs to the process and changing it here would change the
    /// mode of every file another test creates meanwhile. In the child, which
    /// is told so by `CHILD_UMASK`, it writes and checks the files. The child
    /// leaves a marker file when it got to the end, so that a child that ran
    /// no test at all, because a name did not match, cannot pass.
    const CHILD_UMASK: &str = "LAMCO_CAPTURE_MODE_TEST_UMASK";

    fn child_umask() -> Option<String> {
        std::env::var(CHILD_UMASK).ok()
    }

    fn rerun_under_umask(test: &str, umask: &str, scratch: &Path) {
        let marker = scratch.join(format!("finished-{umask}"));
        let status = std::process::Command::new("sh")
            .args(["-c", &format!("umask {umask}; exec \"$0\" \"$@\"")])
            .arg(std::env::current_exe().unwrap())
            .args(["--exact", test, "--nocapture", "--test-threads=1"])
            .env(CHILD_UMASK, umask)
            .env("LAMCO_CAPTURE_MODE_TEST_DIR", scratch)
            .status()
            .unwrap();
        assert!(status.success(), "the child under umask {umask} failed");
        assert!(marker.exists(), "the child under umask {umask} ran no test");
    }

    fn mode_of(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn a_stream_file_is_private_whatever_the_umask() {
        const NAME: &str = "capture_stream::tests::a_stream_file_is_private_whatever_the_umask";
        let Some(umask) = child_umask() else {
            let scratch = std::env::temp_dir().join(format!("stream-mode-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&scratch);
            std::fs::create_dir_all(&scratch).unwrap();
            for umask in ["022", "002", "000"] {
                rerun_under_umask(NAME, umask, &scratch);
            }
            std::fs::remove_dir_all(&scratch).unwrap();
            return;
        };
        let scratch = PathBuf::from(std::env::var_os("LAMCO_CAPTURE_MODE_TEST_DIR").unwrap());

        let path = scratch.join(format!("stream-{umask}.jsonl"));
        let mut writer = StreamWriter::create(&path, &opened()).unwrap();
        writer.append(&[fact(2_000)]).unwrap();
        writer.close(&closing()).unwrap();
        assert_eq!(mode_of(&path), 0o600);
        assert_eq!(std::fs::read_to_string(&path).unwrap().lines().count(), 3);

        std::fs::write(scratch.join(format!("finished-{umask}")), "").unwrap();
    }
}
