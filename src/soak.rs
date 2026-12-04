//! A long run: The flags that ask for one, the plan of its stream, what it
//! records of the machine it ran on, and what it says when it ends.
//!
//! Most figures of the toolkit rest on a few hundred samples of an idle
//! machine. `--soak <duration>` on a command that records for a window makes
//! the run long and writes its capture as a stream while it goes
//! (`crate::capture_stream`), so that hours fit in bounded memory and a kill
//! keeps what was recorded. Such a run also records the machine's processor
//! count, load average and memory when it starts and when it ends, which
//! `dsido load` commands were running and which commands held an idle
//! inhibitor, so that the capture states what it was taken under.

use std::path::PathBuf;
use std::time::Duration;

use serde::Serialize;

use crate::capture::CaptureSink;
use crate::capture_stream::{Asked, Ended};
use crate::record::{Kind, Native, Record};
use crate::spill::{size_text, span_text};
use crate::timing;
use crate::transport::Fault;
use crate::transport::machine::{self, ProcTexts};

/// The mechanism the machine's state is recorded under. It is the
/// instrument's own reading of `/proc`, and is listed in a capture like a
/// dissector.
pub(crate) const MECHANISM: (&str, &str) = ("machine-state", "machine.state");

/// The member of the two records, one at each end of a run.
pub(crate) const MEMBER: &str = "machine_state";

/// A size as a command line gives it: A number with `K`, `M` or `G` (powers
/// of 1024), or a bare number of bytes.
pub(crate) fn parse_size(text: &str) -> Result<u64, String> {
    let text = text.trim();
    let (digits, unit) = match text.char_indices().find(|(_, c)| !c.is_ascii_digit()) {
        Some((at, _)) => text.split_at(at),
        None => (text, ""),
    };
    let count: u64 = digits
        .parse()
        .map_err(|_| format!("`{text}` is not a size: Give it as 500M or 2G"))?;
    let factor: u64 = match unit {
        "" | "B" => 1,
        "K" | "KiB" => 1 << 10,
        "M" | "MiB" => 1 << 20,
        "G" | "GiB" => 1 << 30,
        _ => {
            return Err(format!(
                "`{text}` has the unit `{unit}`: The units are K, M and G, as powers of 1024"
            ));
        }
    };
    count
        .checked_mul(factor)
        .ok_or_else(|| format!("`{text}` is too large a size"))
}

/// The flags of a long run, for each command that can make one.
#[derive(clap::Args, Debug, Clone)]
pub(crate) struct SoakArgs {
    /// Record for this long (as 90s, 30m or 2h) in the place of --duration, and write the capture to --out as a stream while the run goes
    #[arg(long, value_name = "DURATION", value_parser = timing::parse_span)]
    pub soak: Option<Duration>,

    /// With --soak: End the run when its file reaches this size (as 500M or 4G; 0 for no cap)
    #[arg(long, value_name = "SIZE", default_value = "4G", value_parser = parse_size)]
    pub soak_cap: u64,

    /// With --soak: Say on standard error how far the run is, this often (0 for never)
    #[arg(long, value_name = "DURATION", default_value = "60s", value_parser = timing::parse_span)]
    pub soak_progress: Duration,
}

/// What a long run writes to, and how.
#[derive(Debug, Clone)]
pub(crate) struct StreamPlan {
    pub path: PathBuf,
    pub asked: Asked,
    pub duration: Duration,
    pub progress_every: Option<Duration>,
}

impl SoakArgs {
    /// The plan of the run's stream when `--soak` was given, and nothing
    /// when it was not. A line that asks for a long run and names no file
    /// is refused: A long run has nowhere else to put its records.
    pub(crate) fn plan(
        &self,
        sink: &CaptureSink,
        command: &str,
    ) -> Result<Option<StreamPlan>, Fault> {
        let Some(duration) = self.soak else {
            return Ok(None);
        };
        let Some(path) = &sink.out else {
            return Err(Fault::failed(
                "--soak writes the capture to a file while the run goes, and no file was named: \
                 Give --out <file>",
            ));
        };
        if duration.is_zero() {
            return Err(Fault::failed("--soak 0 asks for a run of no length"));
        }
        Ok(Some(StreamPlan {
            path: path.clone(),
            asked: Asked {
                command: command.to_owned(),
                duration_ms: u64::try_from(duration.as_millis()).unwrap_or(u64::MAX),
                size_cap_bytes: self.soak_cap,
            },
            duration,
            // In JSON mode standard error stays quiet, as for every notice.
            progress_every: (!self.soak_progress.is_zero() && !sink.json)
                .then_some(self.soak_progress),
        }))
    }
}

/// What a long run came to, which is what its command prints: The records
/// are in the file, and are not in memory to be summarized.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct StreamReport {
    pub file: String,
    pub ended: Ended,
    pub records_written: u64,
    pub bytes_written: u64,
    pub size_cap_bytes: u64,
    pub asked_ms: u64,
    pub ran_ns: Option<u64>,
    /// How many records of each member were written.
    pub by_member: Vec<(String, u64)>,
    /// Why the file could not be written to its end, when it could not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub write_error: Option<String>,
}

/// The document a long run prints in JSON mode.
#[derive(Debug, Serialize)]
pub(crate) struct StreamDocument<'a> {
    pub soak: &'a StreamReport,
}

impl StreamReport {
    pub(crate) fn to_text(&self) -> String {
        use std::fmt::Write;
        let mut out = String::new();
        let _ = writeln!(
            out,
            "Soak: Ran {} of the {} asked for, and ended because {}.",
            self.ran_ns
                .map_or_else(|| "an unknown time".to_owned(), span_text),
            span_text(self.asked_ms.saturating_mul(1_000_000)),
            self.ended.label()
        );
        let _ = writeln!(
            out,
            "Capture stream: {} ({} records, {}{})",
            self.file,
            self.records_written,
            size_text(self.bytes_written),
            if self.size_cap_bytes == 0 {
                ", no size cap".to_owned()
            } else {
                format!(", size cap {}", size_text(self.size_cap_bytes))
            }
        );
        if self.ended == Ended::SizeCap {
            let _ = writeln!(
                out,
                "The run ended early: The file reached its size cap. A longer run needs a larger \
                 --soak-cap, or 0 for none."
            );
        }
        if let Some(error) = &self.write_error {
            let _ = writeln!(
                out,
                "The run ended early: The file could no longer be written ({error}). It holds \
                 what was written until then."
            );
        }
        out.push_str("By member:\n");
        for (member, count) in &self.by_member {
            let _ = writeln!(out, "  {member:<24} {count}");
        }
        let _ = writeln!(
            out,
            "The records are in the file and were not kept in memory. Read it with `dsitell \
             timing {0}`, `dsitell timing {0} --series <figure> --bucket 1m` and `dsitell health \
             {0}`.",
            self.file
        );
        out
    }
}

/// The first number of a `/proc/meminfo` line, which is in kilobytes.
fn meminfo_kb(text: &str, key: &str) -> Option<u64> {
    text.lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix(':'))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|number| number.parse().ok())
}

fn not_read_because(fault: &Fault) -> Native {
    Native::not_read(fault.message.clone())
}

/// `/proc/loadavg` as a value: The three averages, and the runnable and
/// existing scheduling entities of its fourth field.
fn load_average(text: &str) -> Native {
    let mut fields = text.split_whitespace();
    let mut average = || fields.next().and_then(|field| field.parse::<f64>().ok());
    let (Some(one), Some(five), Some(fifteen)) = (average(), average(), average()) else {
        return Native::not_read("/proc/loadavg did not begin with three numbers");
    };
    let mut entities = fields
        .next()
        .unwrap_or("")
        .split('/')
        .map(|n| n.parse::<u64>().ok());
    let count = |value: Option<Option<u64>>| {
        value.flatten().map_or_else(
            || Native::not_read("the fourth field of /proc/loadavg is not two numbers"),
            Native::U64,
        )
    };
    Native::Map(vec![
        ("one_minute".to_owned(), Native::F64(one)),
        ("five_minutes".to_owned(), Native::F64(five)),
        ("fifteen_minutes".to_owned(), Native::F64(fifteen)),
        ("runnable".to_owned(), count(entities.next())),
        ("entities".to_owned(), count(entities.next())),
    ])
}

fn memory(text: &str) -> Native {
    let kb = |key: &str| {
        meminfo_kb(text, key).map_or_else(
            || Native::not_read(format!("/proc/meminfo has no {key} line")),
            Native::U64,
        )
    };
    Native::Map(vec![
        ("total_kb".to_owned(), kb("MemTotal")),
        ("available_kb".to_owned(), kb("MemAvailable")),
        ("free_kb".to_owned(), kb("MemFree")),
        ("swap_free_kb".to_owned(), kb("SwapFree")),
    ])
}

/// The notes of running commands, each as JSON text, as a list of values.
fn notes_native(notes: &Result<Vec<String>, Fault>) -> Native {
    match notes {
        Ok(notes) => Native::List(
            notes
                .iter()
                .filter_map(|note| serde_json::from_str::<serde_json::Value>(note).ok())
                .map(|note| Native::from_json(&note))
                .collect(),
        ),
        Err(fault) => not_read_because(fault),
    }
}

/// The machine's state as one record. `when` is `start` or `end`. `loads`
/// is the note of each `dsido load` command that was running, as JSON text,
/// and `inhibitors` that of each command that held an idle inhibitor.
pub(crate) fn machine_state_record(
    when: &str,
    proc: &ProcTexts,
    loads: &Result<Vec<String>, Fault>,
    inhibitors: &Result<Vec<String>, Fault>,
    arrival_ns: u64,
) -> Record {
    let processors = match &proc.cpuinfo {
        Ok(text) => Native::U64(
            text.lines()
                .filter(|line| line.starts_with("processor"))
                .count() as u64,
        ),
        Err(fault) => not_read_because(fault),
    };
    Record::observed_at(
        MECHANISM,
        MEMBER,
        Kind::Snapshot,
        Native::Map(vec![
            ("when".to_owned(), Native::Str(when.to_owned())),
            ("processors".to_owned(), processors),
            (
                "processors_available".to_owned(),
                proc.available_parallelism.map_or_else(
                    || Native::not_read("the number of processors this process may use"),
                    Native::U64,
                ),
            ),
            (
                "load_average".to_owned(),
                proc.loadavg
                    .as_ref()
                    .map_or_else(not_read_because, |text| load_average(text)),
            ),
            (
                "memory".to_owned(),
                proc.meminfo
                    .as_ref()
                    .map_or_else(not_read_because, |text| memory(text)),
            ),
            ("loads_running".to_owned(), notes_native(loads)),
            ("inhibitors_running".to_owned(), notes_native(inhibitors)),
        ]),
        arrival_ns,
    )
}

/// The machine's state, read now.
pub(crate) fn machine_state_now(when: &str) -> Record {
    machine_state_record(
        when,
        &machine::read_proc(),
        &machine::loads_announced(),
        &machine::inhibitors_announced(),
        timing::monotonic_now_ns(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_is_read_in_powers_of_1024() {
        assert_eq!(parse_size("0").unwrap(), 0);
        assert_eq!(parse_size("4096").unwrap(), 4096);
        assert_eq!(parse_size("500M").unwrap(), 500 << 20);
        assert_eq!(parse_size("2G").unwrap(), 2 << 30);
        assert_eq!(parse_size("64K").unwrap(), 64 << 10);
        assert!(parse_size("2T").unwrap_err().contains("K, M and G"));
        assert!(parse_size("99999999999999999999G").is_err());
    }

    fn sink(out: Option<&str>, json: bool) -> CaptureSink {
        CaptureSink {
            json,
            out: out.map(PathBuf::from),
        }
    }

    fn asked(soak: Option<u64>) -> SoakArgs {
        SoakArgs {
            soak: soak.map(Duration::from_secs),
            soak_cap: 1 << 20,
            soak_progress: Duration::from_secs(60),
        }
    }

    #[test]
    fn a_long_run_needs_a_file_and_no_flag_means_no_long_run() {
        assert!(
            asked(None)
                .plan(&sink(None, false), "capture observe")
                .unwrap()
                .is_none()
        );
        let refused = asked(Some(600))
            .plan(&sink(None, false), "capture observe")
            .unwrap_err();
        assert!(refused.message.contains("--out <file>"), "{refused}");

        let plan = asked(Some(600))
            .plan(&sink(Some("soak.jsonl"), false), "capture observe")
            .unwrap()
            .unwrap();
        assert_eq!(plan.asked.duration_ms, 600_000);
        assert_eq!(plan.asked.size_cap_bytes, 1 << 20);
        assert_eq!(plan.asked.command, "capture observe");
        assert_eq!(plan.progress_every, Some(Duration::from_secs(60)));

        // With --json nothing is said on standard error while it runs.
        let quiet = asked(Some(600))
            .plan(&sink(Some("soak.jsonl"), true), "capture observe")
            .unwrap()
            .unwrap();
        assert_eq!(quiet.progress_every, None);
    }

    fn texts() -> ProcTexts {
        ProcTexts {
            loadavg: Ok("4.02 2.50 1.10 5/1234 99887\n".to_owned()),
            meminfo: Ok("MemTotal:       32000000 kB\nMemFree:         1000000 kB\n\
                         MemAvailable:   20000000 kB\nSwapFree:        2000000 kB\n"
                .to_owned()),
            cpuinfo: Ok("processor\t: 0\nmodel name\t: x\n\nprocessor\t: 1\n".to_owned()),
            available_parallelism: Some(2),
        }
    }

    #[test]
    fn the_machine_state_holds_what_proc_said_and_the_loads_that_were_running() {
        let loads = Ok(vec![
            r#"{"kind":"cpu","workers":4,"pid":4242,"started_ns":77}"#.to_owned(),
        ]);
        let inhibitors = Ok(vec![
            r#"{"command":"session inhibit","what":"idle","interfaces":"logind","pid":77}"#
                .to_owned(),
        ]);
        let record = machine_state_record("start", &texts(), &loads, &inhibitors, 9);
        let held = record
            .field("inhibitors_running")
            .and_then(Native::as_list)
            .unwrap();
        assert_eq!(
            held[0].get("interfaces").and_then(Native::as_str),
            Some("logind")
        );
        assert_eq!(record.mechanism_id, "machine-state");
        assert_eq!(record.member, MEMBER);
        assert_eq!(record.field("when").and_then(Native::as_str), Some("start"));
        assert_eq!(record.field("processors").and_then(Native::as_u64), Some(2));
        assert!(matches!(
            record.payload.at(&["load_average", "one_minute"]),
            Some(Native::F64(one)) if (*one - 4.02).abs() < 1e-9
        ));
        assert_eq!(
            record
                .payload
                .at(&["load_average", "runnable"])
                .and_then(Native::as_u64),
            Some(5)
        );
        assert_eq!(
            record
                .payload
                .at(&["memory", "available_kb"])
                .and_then(Native::as_u64),
            Some(20_000_000)
        );
        let running = record
            .field("loads_running")
            .and_then(Native::as_list)
            .unwrap();
        assert_eq!(running.len(), 1);
        assert_eq!(running[0].get("kind").and_then(Native::as_str), Some("cpu"));
        assert_eq!(running[0].get("workers").and_then(Native::as_u64), Some(4));
    }

    #[test]
    fn what_could_not_be_read_is_said_and_never_made_up() {
        let mut proc = texts();
        proc.loadavg = Err(Fault::not_available("/proc/loadavg does not exist"));
        proc.meminfo = Ok("Nothing: 1 kB\n".to_owned());
        proc.available_parallelism = None;
        let no_place = Err(Fault::not_available("XDG_RUNTIME_DIR is not set"));
        let record = machine_state_record("end", &proc, &no_place, &no_place, 9);
        assert!(
            record
                .field("inhibitors_running")
                .and_then(Native::why_not_read)
                .is_some()
        );
        assert_eq!(
            record.field("load_average").and_then(Native::why_not_read),
            Some("/proc/loadavg does not exist")
        );
        assert!(
            record
                .payload
                .at(&["memory", "total_kb"])
                .and_then(Native::why_not_read)
                .is_some()
        );
        assert!(
            record
                .field("loads_running")
                .and_then(Native::why_not_read)
                .is_some()
        );
        assert!(
            record
                .field("processors_available")
                .and_then(Native::why_not_read)
                .is_some()
        );
    }

    #[test]
    fn the_report_says_how_the_run_ended_and_names_the_cap_when_it_was_hit() {
        let report = StreamReport {
            file: "soak.jsonl".to_owned(),
            ended: Ended::SizeCap,
            records_written: 1200,
            bytes_written: 1 << 20,
            size_cap_bytes: 1 << 20,
            asked_ms: 3_600_000,
            ran_ns: Some(125_000_000_000),
            by_member: vec![("ready".to_owned(), 300)],
            write_error: None,
        };
        let said = report.to_text();
        assert!(
            said.contains("Ran 2 min 5 s of the 1 h 0 min asked for"),
            "{said}"
        );
        assert!(said.contains("The file reached its size cap"), "{said}");
        assert!(said.contains("--soak-cap"), "{said}");
        assert!(said.contains("ready"), "{said}");
    }
}
