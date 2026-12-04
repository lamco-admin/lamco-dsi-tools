//! The `PipeWire` profiler stream, one record per object it prints.
//!
//! `pw-profiler -J` prints, for every graph cycle, an `info` object, the
//! driver's `clock`, a `driver` object and one `follower` object per node that
//! ran. Each becomes a record holding the object verbatim. The times inside
//! (`signal`, `awake`, `finish` and the rest) are the daemon's own readings in
//! nanoseconds and become the record's native stamps, each named by its field.
//! They are kept apart from the instrument's arrival time, which only says
//! when the text came out of the pipe.
//!
//! With no graph running the profiler prints nothing useful, and the record
//! list is empty or holds an empty object. That is recorded as it is.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use serde_json::Value;

use crate::capture::{CaptureSink, Gates};
use crate::cli::{Bounds, RequestedWindow};
use crate::dissector::{self, Descriptor, Dissector, FellShort};
use crate::lens::cycle_timing::{self, CycleTiming};
use crate::lens::intervals::{self, IntervalSeries};
use crate::record::{Kind, Native, Record, Resource};
use crate::timing::{ClockSource, Stamp};
use crate::transport::pipewire::{self, ProfilerEntry};
use crate::transport::{Fault, FaultKind};

const MECHANISM: (&str, &str) = ("pipewire-profiler", "capture.pipewire_profiler");

/// How long `observe` listens to the profiler.
const UNATTENDED_WINDOW: Duration = Duration::from_secs(2);

/// The fields of a profiler object that hold a time in nanoseconds.
const TIME_FIELDS: [&str; 6] = ["prev", "signal", "awake", "finish", "nsec", "next_nsec"];

#[derive(clap::Parser, Debug, Clone)]
pub(crate) struct PipewireProbeArgs {
    /// How long to collect profiler output (seconds)
    #[arg(short, long, default_value = "15")]
    pub duration: u64,
}

/// One profiler object as a record. The member is `profiler.` and the
/// object's own type, so a driver cycle is `profiler.driver`.
pub(crate) fn entry_record(entry: &ProfilerEntry) -> Record {
    let kind = entry.object.get("type").and_then(Value::as_str);
    let member = kind.map_or_else(|| "profiler.entry".to_owned(), |k| format!("profiler.{k}"));

    // A zero in a time field is the profiler's "not set"; it is kept in the
    // payload as printed and given no stamp, since it is not a time.
    let stamps: Vec<Stamp> = TIME_FIELDS
        .iter()
        .filter_map(|field| {
            let value_ns = entry.object.get(*field)?.as_u64().filter(|ns| *ns > 0)?;
            Some(Stamp {
                clock: ClockSource::KernelMonotonic,
                value_ns,
                role: (*field).to_owned(),
            })
        })
        .collect();

    Record {
        mechanism_id: MECHANISM.0.into(),
        finding_prefix: MECHANISM.1.into(),
        member,
        kind: Kind::Event,
        stamps,
        instrument_arrival_ns: entry.arrival_ns,
        batch_ref: None,
        correlation: None,
        resource: entry
            .object
            .get("id")
            .and_then(Value::as_u64)
            .map(|id| Resource {
                kind: "node".to_owned(),
                id,
                phase: crate::record::Phase::Updated,
            }),
        payload: Native::from_json(&entry.object),
    }
}

struct ProfilerDissector {
    descriptor: Descriptor,
    window: Duration,
    requested: Arc<RequestedWindow>,
}

#[async_trait::async_trait(?Send)]
impl Dissector for ProfilerDissector {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        let entries = pipewire::profile(self.window, &self.requested).await?;
        Ok(entries.iter().map(entry_record).collect())
    }
}

fn dissector_for(window: Duration, requested: Arc<RequestedWindow>) -> Box<dyn Dissector> {
    Box::new(ProfilerDissector {
        descriptor: Descriptor {
            mechanism_id: MECHANISM.0,
            function: "capture",
            transport: "program",
            observability: "passive-evented",
            finding_prefix: MECHANISM.1,
            gates: Gates::NONE,
        },
        window,
        requested,
    })
}

/// The profiler dissector as `observe` runs it: a short listen.
pub(crate) fn dissector(requested: Arc<RequestedWindow>) -> Box<dyn Dissector> {
    dissector_for(UNATTENDED_WINDOW, requested)
}

pub(crate) fn print_text(timing: &CycleTiming) {
    if let Some(driver) = &timing.driver {
        println!(
            "Driver: {} (id {})",
            driver.name.as_deref().unwrap_or("(no name)"),
            driver.id
        );
    }
    println!("Driver cycles: {}", timing.cycles);
    if let Some(xruns) = timing.xrun_count {
        println!("Xruns (the profiler's own counter, last cycle): {xruns}");
    }

    println!();
    intervals::print(
        &IntervalSeries {
            distribution: timing.signal_interval.clone(),
            gap_threshold_ns: timing.gap_threshold_ns,
            gaps: timing.gaps.clone(),
        },
        "driver signals",
    );
    if let Some(rate) = timing.estimated_cycles_per_second {
        println!(
            "Estimated cycles per second: {rate:.1} (an estimate, computed from the median \
             interval; it is the graph's cycle rate, not a frame rate)"
        );
    }

    if let Some(follower) = &timing.follower {
        println!(
            "\nFollower seen most often: {} (id {}), {} cycles",
            follower.name.as_deref().unwrap_or("(no name)"),
            follower.id,
            follower.cycles
        );
        if let Some(wake) = &follower.signal_to_awake {
            println!(
                "  signal to awake:  median {:.1} us  p95 {:.1} us  max {:.1} us",
                wake.median_ns as f64 / 1e3,
                wake.p95_ns as f64 / 1e3,
                wake.max_ns as f64 / 1e3
            );
        }
        if let Some(process) = &follower.awake_to_finish {
            println!(
                "  awake to finish:  median {:.1} us  p95 {:.1} us  max {:.1} us",
                process.median_ns as f64 / 1e3,
                process.p95_ns as f64 / 1e3,
                process.max_ns as f64 / 1e3
            );
        }
    }
}

/// `pipewire probe`: listen to the profiler, then summarize the driver's
/// cycles. With no driver cycle there is nothing to summarize and the command
/// fails, since measuring cycles is what it was asked to do.
pub(crate) async fn run(
    tool: &'static str,
    args: &PipewireProbeArgs,
    sink: &CaptureSink,
    bounds: &Bounds,
) -> Result<()> {
    if !sink.json {
        println!("=== PipeWire driver timing ===");
        println!("Listening to pw-profiler for {} seconds.\n", args.duration);
    }
    let window = Duration::from_secs(args.duration);
    let budget = bounds.working_time();
    let mut profiler = dissector_for(window, Arc::clone(&bounds.window));
    let taken = dissector::capture_within(tool, profiler.as_mut(), &budget)
        .await
        .or_fault()?;
    let capture = &taken.capture;
    let timing = cycle_timing::summarize(&capture.records);
    if timing.cycles == 0 && taken.complete() {
        return Err(Fault {
            kind: FaultKind::NotAvailable,
            message: format!(
                "pw-profiler reported no driver cycle in {} seconds ({} objects read): a graph \
                 has to be running, for example a screen cast",
                args.duration,
                capture.records.len()
            ),
            bus_error: None,
        }
        .into());
    }

    if !sink.emit(&capture.with_summary(&timing))? {
        print_text(&timing);
    }
    if let Some(note) = taken.cut_short_note().filter(|_| !sink.json) {
        eprintln!("{note}");
    }
    taken.verdict()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::pipewire::{ObjectSplitter, parse_profiler_object};

    /// The multi-line fixture as profiler entries, each given the arrival time
    /// in `arrival_ns`.
    fn fixture_records(arrival_ns: u64) -> Vec<Record> {
        let mut splitter = ObjectSplitter::default();
        splitter
            .push(include_str!(
                "../../../tests/fixtures/pw-profiler-multiline.json"
            ))
            .iter()
            .map(|text| ProfilerEntry {
                arrival_ns,
                object: parse_profiler_object(text).unwrap(),
            })
            .map(|entry| entry_record(&entry))
            .collect()
    }

    #[test]
    fn a_driver_cycle_keeps_its_native_times_apart_from_the_arrival_time() {
        let records = fixture_records(42);
        let driver = records
            .iter()
            .find(|r| r.member == "profiler.driver")
            .unwrap();

        assert_eq!(driver.instrument_arrival_ns, 42);
        let roles: Vec<&str> = driver.stamps.iter().map(|s| s.role.as_str()).collect();
        assert_eq!(roles, ["prev", "signal", "awake", "finish"]);
        assert!(
            driver
                .stamps
                .iter()
                .all(|s| s.clock == ClockSource::KernelMonotonic)
        );
        assert_eq!(driver.stamp("signal").unwrap().value_ns, 5_000_016_000_000);
        // The whole object is in the payload, including what no summary reads.
        assert_eq!(
            driver.field("latency").and_then(Native::as_str),
            Some("0/0")
        );
        assert_eq!(driver.resource.as_ref().map(|r| r.id), Some(52));
    }

    #[test]
    fn every_object_becomes_a_record_named_by_its_type() {
        let members: Vec<String> = fixture_records(0).into_iter().map(|r| r.member).collect();
        assert_eq!(
            members,
            [
                "profiler.info",
                "profiler.clock",
                "profiler.driver",
                "profiler.follower",
                "profiler.info",
                "profiler.clock",
                "profiler.driver",
                "profiler.follower",
            ]
        );
    }

    #[test]
    fn an_object_without_a_type_or_a_time_is_recorded_as_it_is() {
        // What the profiler prints for an idle graph.
        let record = entry_record(&ProfilerEntry {
            arrival_ns: 5,
            object: serde_json::json!({}),
        });
        assert_eq!(record.member, "profiler.entry");
        assert!(record.stamps.is_empty());
        assert_eq!(record.instrument_arrival_ns, 5);

        let unset = entry_record(&ProfilerEntry {
            arrival_ns: 5,
            object: serde_json::json!({"type": "driver", "id": 3, "signal": 0}),
        });
        assert!(unset.stamps.is_empty());
        assert!(matches!(unset.field("signal"), Some(Native::U64(0))));
    }
}
