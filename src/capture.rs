//! The capture: the one document every `dsisee` command emits and every
//! `dsitell` command reads.
//!
//! A capture is a header that makes its times usable (the tool, the machine
//! and boot whose clock the stamps were read from, the observation window),
//! what the session offered the instrument, the outcome of every dissector,
//! and the records. `docs/reference/capture-format.md` describes each field.
//!
//! Nothing here touches the system. Writing a capture needs facts that were
//! read elsewhere (`crate::dissector` gathers them); reading one needs only
//! the text of a file.

use std::fmt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::record::Record;
use crate::timing::{ClockIdentity, MeasuredDuration};

/// Format version of a [`Capture`]. It changes when a field is renamed,
/// removed or changes meaning. Added fields don't change it.
pub(crate) const CAPTURE_SCHEMA_VERSION: &str = "v1";

/// Every format version this build reads. A version is added here when a
/// later format can still be read as the [`Capture`] below, and a capture in
/// any other version is refused whole: Reading part of a document whose
/// members may have changed meaning would give a wrong reading with no sign
/// that it is one.
pub(crate) const READABLE_SCHEMA_VERSIONS: [&str; 1] = [CAPTURE_SCHEMA_VERSION];

/// The three things that stop a dissector from being run unattended. They are
/// independent: a dissector can show a dialog and change nothing, or change
/// something and ask nobody.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub(crate) struct Gates {
    /// The desktop asks a person for permission before the dissector can read
    /// anything.
    pub permission_dialog: bool,
    /// It needs more privilege than the logged-in user has.
    pub needs_privilege: bool,
    /// It changes something on the machine beyond reading from it.
    pub side_effects: bool,
}

impl Gates {
    /// A dissector that only reads, with the user's own rights, and asks
    /// nobody.
    pub(crate) const NONE: Self = Self {
        permission_dialog: false,
        needs_privilege: false,
        side_effects: false,
    };

    /// Why a dissector with these gates is not run, given whether the user
    /// allowed dialogs. Nothing means it may run.
    pub(crate) fn reason_to_skip(self, dialogs_allowed: bool) -> Option<&'static str> {
        if self.side_effects {
            Some("it has side effects, and observing changes nothing")
        } else if self.needs_privilege {
            Some("it needs more privilege than the logged-in user has")
        } else if self.permission_dialog && !dialogs_allowed {
            Some("it shows a permission dialog; pass --allow-dialogs to run it")
        } else {
            None
        }
    }
}

/// Something a dissector needs the session to have before it is worth running.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Need {
    /// It reads only what every session has: the environment and files.
    Nothing,
    /// The socket `WAYLAND_DISPLAY` names exists.
    WaylandSocket,
    /// A session bus address is set, or the default socket exists.
    SessionBus,
    /// The system bus socket exists.
    SystemBus,
    /// `pw-dump` is on `PATH`.
    PwDump,
    /// `pw-profiler` is on `PATH`.
    PwProfiler,
}

impl Need {
    /// Everything that can be looked for.
    pub(crate) const FINDABLE: [Self; 5] = [
        Self::WaylandSocket,
        Self::SessionBus,
        Self::SystemBus,
        Self::PwDump,
        Self::PwProfiler,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Nothing => "nothing",
            Self::WaylandSocket => "a Wayland display socket",
            Self::SessionBus => "a D-Bus session bus",
            Self::SystemBus => "the D-Bus system bus",
            Self::PwDump => "the pw-dump program",
            Self::PwProfiler => "the pw-profiler program",
        }
    }
}

/// The transports present in the session the capture was taken in.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Environment {
    pub wayland_display: Option<String>,
    pub xdg_runtime_dir: Option<String>,
    /// What was found, of the things a dissector can need.
    pub present: Vec<Need>,
}

impl Environment {
    pub(crate) fn has(&self, need: Need) -> bool {
        need == Need::Nothing || self.present.contains(&need)
    }
}

/// The outcome of one dissector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum OutcomeStatus {
    /// Ran and returned its records.
    Ran,
    /// Not run: a gate is closed. The detail says which.
    Skipped,
    /// The mechanism is not present here. A faithful negative, not an error.
    NotAvailable,
    /// The mechanism is present and declined.
    Refused,
    /// The mechanism is present and went wrong.
    Failed,
    /// No answer arrived within the limit.
    TimedOut,
}

impl OutcomeStatus {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Ran => "ran",
            Self::Skipped => "skipped",
            Self::NotAvailable => "not available",
            Self::Refused => "refused",
            Self::Failed => "failed",
            Self::TimedOut => "timed out",
        }
    }
}

/// One dissector as the capture lists it: what it is, and what became of it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct DissectorOutcome {
    pub mechanism_id: String,
    pub finding_prefix: String,
    pub function: String,
    pub transport: String,
    pub observability: String,
    pub gates: Gates,
    pub status: OutcomeStatus,
    pub record_count: usize,
    /// Why it did not run, or how it fell short. Absent when it ran.
    pub detail: Option<String>,
    /// From the dissector being started until it returned, on the
    /// instrument's clock. Absent when it was never started.
    #[serde(default)]
    pub took: Option<MeasuredDuration>,
    /// Present when the dissector was ended for a reason that is the
    /// command's and not the dissector's: The command's time limit, or a
    /// signal. A dissector that handed back what it had keeps the status it
    /// returned with, and its records are in the capture. One that gave
    /// nothing back, or was never started, has the status `timed_out`, and a
    /// reader can tell that from a dissector whose own protocol gave no
    /// answer without reading the wording of `detail`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cut_short_by: Option<CutShortBy>,
}

/// What ended a dissector from outside.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CutShortBy {
    /// The command's own `--timeout` ran out while the dissector was running,
    /// or before its turn came.
    CommandTimeLimit,
    /// The command was interrupted (`SIGINT`, which is what Ctrl-C sends).
    Interrupted,
    /// The command was asked to end (`SIGTERM`).
    Terminated,
    /// A long run's file reached the size it was capped at, and the run
    /// ended itself there.
    SizeCap,
    /// A long run's file could no longer be written, and the run ended
    /// itself there.
    WriteFailed,
    /// The file named with `--until-file` appeared, which is how a capture
    /// is told that what it ran beside has ended. The run ended as it was
    /// asked to, and its command exits 0.
    UntilFile,
}

impl CutShortBy {
    /// What ended the command, for a message.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::CommandTimeLimit => "the command's working time limit (--timeout)",
            Self::Interrupted => "an interrupt (SIGINT)",
            Self::Terminated => "a termination signal (SIGTERM)",
            Self::SizeCap => "the size cap of its capture file (--soak-cap)",
            Self::WriteFailed => "its capture file, which could no longer be written",
            Self::UntilFile => "the file named with --until-file, which appeared",
        }
    }
}

/// What taking the capture cost, beyond the wall time the window gives.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct InstrumentCost {
    /// CPU time the instrument's own process had used when the capture was
    /// closed, counted from the start of the process. Programs it ran
    /// (`pw-dump` and the like) are separate processes and are not in it.
    pub process_cpu_ns: Option<u64>,
    /// Whether the contents of captured buffers were read, and what reading
    /// them cost. Absent from a capture an earlier build wrote, which read
    /// none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pixel_reading: Option<PixelReading>,
}

/// The member a capture route writes for each buffer whose pixels it looked
/// at, and the member that says it was asked to.
pub(crate) const MARKER_READ_MEMBER: &str = "marker_read";
pub(crate) const PIXEL_READING_MEMBER: &str = "pixel_reading";

/// Whether a capture read the contents of buffers, which no capture does
/// unless it is asked to, and what that added to the instrument's own cost.
/// The figures are sums over the capture's `marker_read` records, each of
/// which holds its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PixelReading {
    /// A dissector was asked to read pixels. When false, no buffer's
    /// contents were touched.
    pub on: bool,
    /// Buffers whose pixels were read and searched, and buffers that were to
    /// be and whose memory could not be read.
    pub buffers_searched: usize,
    pub buffers_not_read: usize,
    /// Bytes copied out of buffers to read them.
    pub bytes_copied: u64,
    /// The time the reading and searching took, added up, on the
    /// instrument's clock.
    pub read_ns: u64,
}

impl PixelReading {
    /// No pixel reading, before any record was looked at.
    pub(crate) fn none() -> Self {
        Self {
            on: false,
            buffers_searched: 0,
            buffers_not_read: 0,
            bytes_copied: 0,
            read_ns: 0,
        }
    }

    /// Count one record. A run that writes its records as it goes counts
    /// each on its way out, since they are not in memory when it closes.
    pub(crate) fn add(&mut self, record: &Record) {
        if record.member == PIXEL_READING_MEMBER {
            self.on = true;
        }
        if record.member != MARKER_READ_MEMBER {
            return;
        }
        self.on = true;
        let not_read = record
            .field("outcome")
            .and_then(crate::record::Native::as_str)
            == Some("not_read");
        if not_read {
            self.buffers_not_read += 1;
        } else {
            self.buffers_searched += 1;
        }
        self.bytes_copied += record
            .field("bytes_copied")
            .and_then(crate::record::Native::as_u64)
            .unwrap_or(0);
        if let (Some(started), Some(ended)) =
            (record.stamp("read_started"), record.stamp("observed"))
        {
            self.read_ns += ended.value_ns.saturating_sub(started.value_ns);
        }
    }

    /// What a set of records says of pixel reading.
    pub(crate) fn of(records: &[Record]) -> Self {
        let mut cost = Self::none();
        for record in records {
            cost.add(record);
        }
        cost
    }
}

/// A set of records with the header that makes their times usable.
///
/// The header names the clock the arrival stamps were read from, so a reader
/// can tell whether two captures share a machine and a boot before comparing
/// anything in them.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Capture {
    pub schema_version: String,
    pub tool: String,
    pub tool_version: String,
    /// The wall-clock time the capture was closed, for a person. No record is
    /// stamped with it.
    #[serde(default)]
    pub timestamp: Option<String>,
    /// The kernel's host name.
    #[serde(default)]
    pub host: Option<String>,
    pub clock: ClockIdentity,
    /// From the instrument starting to observe until it stopped, on the
    /// instrument's clock.
    pub window: MeasuredDuration,
    #[serde(default)]
    pub instrument: Option<InstrumentCost>,
    #[serde(default)]
    pub environment: Option<Environment>,
    #[serde(default)]
    pub dissectors: Vec<DissectorOutcome>,
    pub records: Vec<Record>,
    /// Present on a capture that was read from a stream, the form a long run
    /// writes as it goes: Whether the stream was closed, and how its run
    /// ended. Absent from a capture written as one document.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<crate::capture_stream::StreamNote>,
}

impl Capture {
    /// The capture with what a command worked out from it. The summary sits
    /// beside the records it was computed from and never in their place.
    pub(crate) fn with_summary<'a, S: Serialize>(&'a self, summary: &'a S) -> Summarized<'a, S> {
        Summarized {
            capture: self,
            summary,
        }
    }

    /// The outcome of one dissector, by its mechanism identifier.
    pub(crate) fn dissector(&self, mechanism_id: &str) -> Option<&DissectorOutcome> {
        self.dissectors
            .iter()
            .find(|d| d.mechanism_id == mechanism_id)
    }
}

/// A capture and a command's summary of it, as one JSON document.
#[derive(Serialize)]
pub(crate) struct Summarized<'a, S: Serialize> {
    #[serde(flatten)]
    capture: &'a Capture,
    summary: &'a S,
}

/// Create a file to write a capture to, readable and writable by its owner
/// only (mode 0600).
///
/// A capture holds what the machine said: Names, identifiers, paths and the
/// content of what was asked for. The mode is given when the file is created,
/// so the process's umask can only take bits away from it, and no other user
/// can open the file at any moment, which a `set_permissions` after the write
/// could not promise. A file that exists already keeps the mode it has, since
/// the mode applies on creation only: Writing over a file somebody made on
/// purpose changes who can read it no more than it did before. Where there are
/// no Unix modes the file is created as usual.
pub(crate) fn create_private(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(path)
}

/// Where a command's capture goes, besides its text report.
#[derive(Debug, Clone, Default)]
pub(crate) struct CaptureSink {
    /// JSON on standard output in place of text.
    pub json: bool,
    /// A file that receives the same JSON document.
    pub out: Option<PathBuf>,
    /// Whether the file is made to be passed on, as a redacted copy is. It is
    /// then created with the ordinary mode, which the umask decides. By
    /// default it is created readable by its owner only: A capture as it was
    /// taken holds what the machine said, and is not made to be shared.
    pub shareable: bool,
}

impl CaptureSink {
    /// Write the document to the file, when one was named, and to standard
    /// output in JSON mode. Returns whether standard output now holds the
    /// document, in which case the caller prints no text.
    pub(crate) fn emit<D: Serialize>(&self, document: &D) -> Result<bool> {
        if !self.json && self.out.is_none() {
            return Ok(false);
        }
        let text = serde_json::to_string_pretty(document)?;
        if let Some(path) = &self.out {
            let written = if self.shareable {
                std::fs::write(path, format!("{text}\n"))
            } else {
                create_private(path).and_then(|mut file| {
                    use std::io::Write as _;
                    writeln!(file, "{text}")
                })
            };
            written.with_context(|| format!("writing the capture to '{}'", path.display()))?;
            if !self.json {
                eprintln!("capture written to {}", path.display());
            }
        }
        if self.json {
            println!("{text}");
        }
        Ok(self.json)
    }
}

/// Why a file could not be read as a capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReadFault {
    /// There is no file of that name.
    Absent { source: String },
    /// The file could not be opened or read.
    Unreadable { source: String, reason: String },
    /// It was read and holds nothing, or nothing but white space.
    Empty { source: String },
    /// It was read and its JSON ends before the document does, which is what
    /// the first part of a capture is.
    CutOff { source: String, reason: String },
    /// It was read and is not a capture.
    NotACapture { source: String, reason: String },
    /// It is a capture in a format version this build does not know.
    UnknownSchema {
        source: String,
        found: String,
        /// The program and version the document says wrote it, when it says.
        written_by: Option<String>,
    },
}

impl ReadFault {
    /// The kind, as the JSON error document names it. A file that is not
    /// there was not read, and one that is empty or cut off was read and is
    /// no capture, so the three have the kinds those had before they were
    /// told apart.
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::Absent { .. } | Self::Unreadable { .. } => "unreadable",
            Self::Empty { .. } | Self::CutOff { .. } | Self::NotACapture { .. } => "not_a_capture",
            Self::UnknownSchema { .. } => "unknown_schema_version",
        }
    }

    /// A failure to open or read `source`. Only the system's own word that
    /// the file is not there makes it absent.
    pub(crate) fn of_io(source: &str, error: &std::io::Error) -> Self {
        if error.kind() == std::io::ErrorKind::NotFound {
            return Self::Absent {
                source: source.to_owned(),
            };
        }
        Self::Unreadable {
            source: source.to_owned(),
            reason: error.to_string(),
        }
    }
}

impl fmt::Display for ReadFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Absent { source } => write!(f, "{source}: there is no such file"),
            Self::Unreadable { source, reason } => write!(f, "{source}: cannot be read: {reason}"),
            Self::Empty { source } => write!(f, "{source}: it is empty, so it holds no capture"),
            Self::CutOff { source, reason } => write!(
                f,
                "{source}: not a whole capture: Its JSON ends before the document does ({reason})"
            ),
            Self::NotACapture { source, reason } => {
                write!(f, "{source}: not a capture: {reason}")
            }
            Self::UnknownSchema {
                source,
                found,
                written_by,
            } => write!(
                f,
                "{source}: a capture with schema version \"{found}\"{}, and this build ({}) reads \
                 {}. A capture is read by a build that knows its format: Read it with the \
                 release of the toolkit that wrote it, or a later one",
                written_by
                    .as_ref()
                    .map_or_else(String::new, |by| format!(", written by {by}")),
                env!("CARGO_PKG_VERSION"),
                READABLE_SCHEMA_VERSIONS
                    .iter()
                    .map(|version| format!("\"{version}\""))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }
}

impl std::error::Error for ReadFault {}

/// The name standard input goes by on a command line.
pub(crate) const STANDARD_INPUT: &str = "-";

/// Read a capture from a file, or from standard input when the path is `-`.
pub(crate) fn read(path: &Path) -> Result<Capture, ReadFault> {
    let (source, text) = read_text(path)?;
    parse(&text, &source)
}

/// The text of a file, or of standard input when the path is `-`, with the
/// name it is reported under. For a command that reads more of the document
/// than the capture: A reading an earlier command stored beside the records.
pub(crate) fn read_text(path: &Path) -> Result<(String, String), ReadFault> {
    let source = if path.as_os_str() == STANDARD_INPUT {
        "standard input".to_owned()
    } else {
        path.display().to_string()
    };
    let text = if path.as_os_str() == STANDARD_INPUT {
        std::io::read_to_string(std::io::stdin())
    } else {
        std::fs::read_to_string(path)
    }
    .map_err(|e| ReadFault::of_io(&source, &e))?;
    Ok((source, text))
}

/// Read a capture from its text. `source` names where the text came from, for
/// the message. A text that begins as a stream does is read as one, every
/// record of it into memory.
pub(crate) fn parse(text: &str, source: &str) -> Result<Capture, ReadFault> {
    if text.trim().is_empty() {
        return Err(ReadFault::Empty {
            source: source.to_owned(),
        });
    }
    if crate::capture_stream::is_stream(text) {
        return crate::capture_stream::assemble(text, source);
    }
    let not_a_capture = |reason: String| ReadFault::NotACapture {
        source: source.to_owned(),
        reason,
    };
    let value: serde_json::Value = serde_json::from_str(text).map_err(|e| {
        // A text that is JSON as far as it goes is told apart from one that
        // is no JSON: The first is what a capture is while it is written.
        if e.is_eof() {
            return ReadFault::CutOff {
                source: source.to_owned(),
                reason: e.to_string(),
            };
        }
        not_a_capture(format!("it is not JSON ({e})"))
    })?;
    let Some(fields) = value.as_object() else {
        return Err(not_a_capture(
            "the document is not a JSON object".to_owned(),
        ));
    };
    // The version is checked before the shape, so that a capture in a later
    // format is reported as that and not as a malformed file.
    let Some(version) = fields.get("schema_version").and_then(|v| v.as_str()) else {
        return Err(not_a_capture("it has no schema_version member".to_owned()));
    };
    if !fields.contains_key("records") || !fields.contains_key("clock") {
        return Err(not_a_capture(
            "it has no records or no clock member, so it is some other document".to_owned(),
        ));
    }
    if !READABLE_SCHEMA_VERSIONS.contains(&version) {
        let member = |key: &str| fields.get(key).and_then(|v| v.as_str());
        return Err(ReadFault::UnknownSchema {
            source: source.to_owned(),
            found: version.to_owned(),
            written_by: member("tool")
                .zip(member("tool_version"))
                .map(|(tool, version)| format!("{tool} {version}")),
        });
    }
    serde_json::from_value(value).map_err(|e| not_a_capture(e.to_string()))
}

#[cfg(test)]
mod tests {
    use std::fs::Permissions;
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;
    use crate::timing::Stamp;

    fn empty_capture() -> Capture {
        Capture {
            schema_version: CAPTURE_SCHEMA_VERSION.to_owned(),
            tool: "watcher".to_owned(),
            tool_version: "test".to_owned(),
            timestamp: None,
            host: None,
            clock: ClockIdentity {
                machine_id: None,
                boot_id: Some("b".to_owned()),
                instrument_clock_id: None,
            },
            window: MeasuredDuration::between(
                Stamp::instrument_now("capture_start"),
                Stamp::instrument_now("capture_end"),
            ),
            instrument: None,
            environment: None,
            dissectors: Vec::new(),
            records: Vec::new(),
            stream: None,
        }
    }

    #[test]
    fn an_ungated_dissector_always_runs() {
        assert_eq!(Gates::NONE.reason_to_skip(false), None);
        assert_eq!(Gates::NONE.reason_to_skip(true), None);
    }

    #[test]
    fn a_dialog_is_the_only_gate_the_user_can_open() {
        let dialog = Gates {
            permission_dialog: true,
            ..Gates::NONE
        };
        assert!(
            dialog
                .reason_to_skip(false)
                .unwrap()
                .contains("--allow-dialogs")
        );
        assert_eq!(dialog.reason_to_skip(true), None);

        let privileged = Gates {
            needs_privilege: true,
            ..Gates::NONE
        };
        assert!(privileged.reason_to_skip(true).is_some());

        let changes_things = Gates {
            side_effects: true,
            permission_dialog: true,
            ..Gates::NONE
        };
        assert!(
            changes_things
                .reason_to_skip(true)
                .unwrap()
                .contains("side effects")
        );
    }

    #[test]
    fn a_need_is_met_only_by_what_was_found() {
        let env = Environment {
            wayland_display: None,
            xdg_runtime_dir: None,
            present: vec![Need::SessionBus, Need::PwDump],
        };
        assert!(env.has(Need::Nothing));
        assert!(env.has(Need::SessionBus) && env.has(Need::PwDump));
        assert!(!env.has(Need::WaylandSocket));
        assert!(!env.has(Need::SystemBus));
        assert!(!env.has(Need::PwProfiler));

        let json = serde_json::to_value(&env).unwrap();
        assert_eq!(json["present"][0], "session_bus");
        assert_eq!(json["present"][1], "pw_dump");
    }

    #[test]
    fn a_summary_prints_beside_the_records_and_under_the_capture_header() {
        let capture = empty_capture();
        let json =
            serde_json::to_value(capture.with_summary(&serde_json::json!({"total": 0}))).unwrap();
        assert_eq!(json["schema_version"], "v1");
        assert_eq!(json["summary"]["total"], 0);
        assert!(json["records"].is_array());
        assert!(json["clock"].is_object());
    }

    #[test]
    fn a_capture_reads_back_as_it_was_written_and_a_summary_is_passed_over() {
        let capture = empty_capture();
        let text = serde_json::to_string(&capture.with_summary(&"anything")).unwrap();
        let read = parse(&text, "test").unwrap();
        assert_eq!(read.tool, "watcher");
        assert_eq!(read.clock, capture.clock);
        assert_eq!(read.window.elapsed_ns(), capture.window.elapsed_ns());
    }

    /// What a reader finds of a capture whose command has not ended: No file,
    /// an empty one, or the first part of the document. Each is said as what
    /// it is, under the kind it had before the three were told apart.
    #[test]
    fn a_file_that_is_absent_empty_or_cut_off_is_said_to_be_that() {
        let absent = read(Path::new("/nonexistent/captures/witness.json")).unwrap_err();
        assert_eq!(
            absent,
            ReadFault::Absent {
                source: "/nonexistent/captures/witness.json".to_owned()
            }
        );
        assert_eq!(absent.kind(), "unreadable");
        assert!(absent.to_string().ends_with("there is no such file"));

        // A path that is there and cannot be read as a file is not absent.
        let directory = read(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap_err();
        assert!(
            matches!(directory, ReadFault::Unreadable { .. }),
            "{directory:?}"
        );

        for nothing in ["", "\n", "  \n\n"] {
            let empty = parse(nothing, "w.json").unwrap_err();
            assert_eq!(
                empty,
                ReadFault::Empty {
                    source: "w.json".to_owned()
                }
            );
            assert_eq!(empty.kind(), "not_a_capture");
        }

        let whole = serde_json::to_string_pretty(&empty_capture()).unwrap();
        assert!(parse(&whole, "w.json").is_ok());
        for upto in [1, whole.len() / 2, whole.len() - 2] {
            let cut = parse(&whole[..upto], "w.json").unwrap_err();
            assert!(matches!(cut, ReadFault::CutOff { .. }), "{upto}: {cut:?}");
            assert_eq!(cut.kind(), "not_a_capture");
            assert!(cut.to_string().starts_with("w.json: not a whole capture"));
        }

        // A text that is no JSON at all is not the first part of a capture.
        let other = parse("sh: command not found", "w.json").unwrap_err();
        assert!(matches!(other, ReadFault::NotACapture { .. }));
    }

    #[test]
    fn what_is_not_a_capture_is_told_apart_from_a_capture_in_another_version() {
        let not_json = parse("sh: command not found", "a.json").unwrap_err();
        assert_eq!(not_json.kind(), "not_a_capture");
        assert!(not_json.to_string().starts_with("a.json: not a capture"));

        for other in ["[]", "{}", r#"{"schema_version": "v1", "layers": []}"#] {
            assert_eq!(
                parse(other, "x").unwrap_err().kind(),
                "not_a_capture",
                "{other}"
            );
        }

        let mut later = serde_json::to_value(empty_capture()).unwrap();
        later["schema_version"] = "v2".into();
        let fault = parse(&later.to_string(), "later.json").unwrap_err();
        assert_eq!(
            fault,
            ReadFault::UnknownSchema {
                source: "later.json".to_owned(),
                found: "v2".to_owned(),
                written_by: Some("watcher test".to_owned()),
            }
        );
        // The refusal names the version found, who wrote it, and what this
        // build reads.
        let said = fault.to_string();
        assert!(said.contains("\"v2\"") && said.contains("written by watcher test"));
        assert!(said.contains("reads \"v1\""), "{said}");

        // A document that does not say who wrote it is refused the same way.
        let mut anonymous = later.clone();
        anonymous.as_object_mut().unwrap().remove("tool");
        let fault = parse(&anonymous.to_string(), "x").unwrap_err();
        assert_eq!(fault.kind(), "unknown_schema_version");
        assert!(!fault.to_string().contains("written by"));

        // The right version with a member of the wrong shape is not a capture.
        let mut bent = serde_json::to_value(empty_capture()).unwrap();
        bent["records"] = "none".into();
        assert_eq!(
            parse(&bent.to_string(), "x").unwrap_err().kind(),
            "not_a_capture"
        );
    }

    #[test]
    fn pixel_reading_is_off_unless_a_record_says_it_was_on_and_its_cost_is_added_up() {
        use crate::record::{Kind, Native};

        let record = |member: &str, fields: Vec<(&str, Native)>, started_ns: u64, ended_ns: u64| {
            let mut record = Record::observed_at(
                ("wlr-screencopy", "capture.wlr_screencopy"),
                member,
                Kind::Derived,
                Native::Map(
                    fields
                        .into_iter()
                        .map(|(key, value)| (key.to_owned(), value))
                        .collect(),
                ),
                ended_ns,
            );
            record.stamps.insert(
                0,
                Stamp {
                    clock: crate::timing::ClockSource::InstrumentArrival,
                    value_ns: started_ns,
                    role: "read_started".to_owned(),
                },
            );
            record
        };
        let read = |outcome: &str, copied: u64, started_ns: u64, ended_ns: u64| {
            record(
                MARKER_READ_MEMBER,
                vec![
                    ("outcome", Native::Str(outcome.to_owned())),
                    ("bytes_copied", Native::U64(copied)),
                ],
                started_ns,
                ended_ns,
            )
        };

        let untouched = PixelReading::of(&[record("ready", Vec::new(), 1, 2)]);
        assert!(!untouched.on);
        assert_eq!(
            (
                untouched.buffers_searched,
                untouched.bytes_copied,
                untouched.read_ns
            ),
            (0, 0, 0)
        );

        // Asked for, and no buffer came: On, with nothing read.
        let asked = PixelReading::of(&[record(PIXEL_READING_MEMBER, Vec::new(), 1, 1)]);
        assert!(asked.on);
        assert_eq!(asked.buffers_searched, 0);

        let cost = PixelReading::of(&[
            record(PIXEL_READING_MEMBER, Vec::new(), 1, 1),
            read("decoded", 4_000, 100, 400),
            read("not_found", 9_000, 1_000, 1_900),
            read("not_read", 0, 2_000, 2_010),
        ]);
        assert_eq!(
            cost,
            PixelReading {
                on: true,
                buffers_searched: 2,
                buffers_not_read: 1,
                bytes_copied: 13_000,
                read_ns: 1_210,
            }
        );

        // A capture of a build before pixel reading has no such member, and
        // reads back as not saying.
        let mut capture = empty_capture();
        capture.instrument = Some(InstrumentCost {
            process_cpu_ns: Some(5),
            pixel_reading: None,
        });
        let json = serde_json::to_value(&capture).unwrap();
        assert!(json["instrument"].get("pixel_reading").is_none());
        capture.instrument.as_mut().unwrap().pixel_reading = Some(cost.clone());
        let text = serde_json::to_string(&capture).unwrap();
        let back = parse(&text, "test").unwrap();
        assert_eq!(back.instrument.unwrap().pixel_reading, Some(cost));
    }

    #[test]
    fn a_file_that_is_not_there_is_unreadable() {
        let fault = read(Path::new("/nonexistent/dsi-tools/capture.json")).unwrap_err();
        assert_eq!(fault.kind(), "unreadable");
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

    /// What the umask leaves of the ordinary mode of a new file, 0666.
    fn ordinary_mode(umask: &str) -> u32 {
        0o666 & !u32::from_str_radix(umask, 8).unwrap()
    }

    #[test]
    fn a_capture_file_is_private_whatever_the_umask_unless_it_is_made_shareable() {
        const NAME: &str = "capture::tests::a_capture_file_is_private_whatever_the_umask_unless_it_is_made_shareable";
        let Some(umask) = child_umask() else {
            let scratch = std::env::temp_dir().join(format!("capture-mode-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&scratch);
            std::fs::create_dir_all(&scratch).unwrap();
            for umask in ["022", "002", "000"] {
                rerun_under_umask(NAME, umask, &scratch);
            }
            std::fs::remove_dir_all(&scratch).unwrap();
            return;
        };
        let scratch = PathBuf::from(std::env::var_os("LAMCO_CAPTURE_MODE_TEST_DIR").unwrap());
        let document = serde_json::json!({ "a": 1 });

        let private = scratch.join(format!("private-{umask}.json"));
        CaptureSink {
            json: false,
            out: Some(private.clone()),
            shareable: false,
        }
        .emit(&document)
        .unwrap();
        assert_eq!(mode_of(&private), 0o600);
        assert!(std::fs::read_to_string(&private).unwrap().ends_with("}\n"));

        let shareable = scratch.join(format!("shareable-{umask}.json"));
        CaptureSink {
            json: false,
            out: Some(shareable.clone()),
            shareable: true,
        }
        .emit(&document)
        .unwrap();
        assert_eq!(mode_of(&shareable), ordinary_mode(&umask));

        // A file that is there keeps its mode, and is written over whole.
        let existing = scratch.join(format!("existing-{umask}.json"));
        std::fs::write(
            &existing,
            "a longer text than the capture that replaces it\n",
        )
        .unwrap();
        std::fs::set_permissions(&existing, Permissions::from_mode(0o640)).unwrap();
        CaptureSink {
            json: false,
            out: Some(existing.clone()),
            shareable: false,
        }
        .emit(&document)
        .unwrap();
        assert_eq!(mode_of(&existing), 0o640);
        assert!(
            !std::fs::read_to_string(&existing)
                .unwrap()
                .contains("longer")
        );

        std::fs::write(scratch.join(format!("finished-{umask}")), "").unwrap();
    }
}
