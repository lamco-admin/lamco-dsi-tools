//! `dsido load`: A load the tool puts on the machine itself, and records.
//!
//! Most figures of the toolkit were taken on idle machines. To see what a
//! desktop does under load, the load has to be known: How many processors
//! were kept busy, or how much memory was held, from when to when. A stress
//! tool would give that only by its command line, so the load is made here,
//! plainly: Threads that count in a loop, or memory that is allocated and
//! written to. Each is recorded with both of its stamps, what it got done,
//! and the processor time the instrument's own process used for it.
//!
//! While a load runs, a note of it is kept in the user's runtime directory
//! (`transport::machine`), which is how a long capture taken meanwhile states
//! the load it was taken under.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use anyhow::Result;
use serde::Serialize;

use crate::capture::{CaptureSink, Gates};
use crate::cli::{Bounds, RequestedWindow};
use crate::dissector::{self, Descriptor, Dissector, FellShort};
use crate::record::{Initiative, Kind, Native, Record};
use crate::timing::{self, ClockSource, Stamp};
use crate::transport::{Fault, machine};

/// The mechanisms of the two loads. Both are drivers.
const CPU: (&str, &str) = ("load-cpu", "machine.load_cpu");
const MEMORY: (&str, &str) = ("load-memory", "machine.load_memory");

/// The most workers a line may ask for. A count above it is taken for a
/// slip of the hand and not for a load.
const MOST_WORKERS: u32 = 1024;

/// The size of a page, which is the step at which held memory is written
/// to so that all of it is resident.
const PAGE: usize = 4096;

/// How many steps a worker counts between two looks at whether it is to
/// stop.
const STEPS_PER_LOOK: u64 = 1 << 16;

#[derive(clap::Args, Debug, Clone)]
pub(crate) struct LoadCpuArgs {
    /// How many threads to keep busy
    #[arg(long, value_name = "N")]
    pub workers: u32,

    /// How long the load lasts (as 30s, 5m or 1h)
    #[arg(short, long, value_name = "DURATION", default_value = "30s", value_parser = timing::parse_span)]
    pub duration: Duration,
}

#[derive(clap::Args, Debug, Clone)]
pub(crate) struct LoadMemoryArgs {
    /// How much memory to allocate and write to, in megabytes of 1024 by 1024 bytes
    #[arg(long, value_name = "M")]
    pub mb: u64,

    /// How long the memory is held (as 30s, 5m or 1h)
    #[arg(short, long, value_name = "DURATION", default_value = "30s", value_parser = timing::parse_span)]
    pub duration: Duration,
}

/// What a load is asked to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Load {
    Cpu { workers: u32 },
    Memory { megabytes: u64 },
}

impl Load {
    fn mechanism(self) -> (&'static str, &'static str) {
        match self {
            Self::Cpu { .. } => CPU,
            Self::Memory { .. } => MEMORY,
        }
    }

    fn kind(self) -> &'static str {
        match self {
            Self::Cpu { .. } => "cpu",
            Self::Memory { .. } => "memory",
        }
    }
}

/// The note a running load leaves for a capture taken meanwhile.
#[derive(Debug, Serialize)]
struct Note {
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    workers: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    megabytes: Option<u64>,
    pid: u32,
    started_ns: u64,
    duration_ms: u64,
}

fn note_of(load: Load, duration: Duration, started_ns: u64) -> Note {
    Note {
        kind: load.kind(),
        workers: match load {
            Load::Cpu { workers } => Some(workers),
            Load::Memory { .. } => None,
        },
        megabytes: match load {
            Load::Memory { megabytes } => Some(megabytes),
            Load::Cpu { .. } => None,
        },
        pid: std::process::id(),
        started_ns,
        duration_ms: u64::try_from(duration.as_millis()).unwrap_or(u64::MAX),
    }
}

fn op(
    mechanism: (&'static str, &'static str),
    member: &str,
    fields: Vec<(&str, Native)>,
) -> Record {
    Record::observed_now(
        mechanism,
        member,
        Kind::Op {
            initiative: Initiative::ProtocolPush,
        },
        Native::Map(
            fields
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value))
                .collect(),
        ),
    )
}

fn stamp(role: &str, value_ns: u64) -> Stamp {
    Stamp {
        clock: ClockSource::InstrumentArrival,
        value_ns,
        role: role.to_owned(),
    }
}

/// What the instrument asks of itself, as the first record of the capture.
fn action_record(load: Load, duration: Duration) -> Record {
    let mut fields = vec![
        ("action", Native::Str("load".to_owned())),
        ("kind", Native::Str(load.kind().to_owned())),
        (
            "duration_ms",
            Native::U64(u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)),
        ),
    ];
    match load {
        Load::Cpu { workers } => fields.push(("workers", Native::U32(workers))),
        Load::Memory { megabytes } => fields.push(("megabytes", Native::U64(megabytes))),
    }
    op(load.mechanism(), "action", fields)
}

/// The processor time the instrument's own process has used, or why it is
/// not known.
fn cpu_time() -> Native {
    timing::process_cpu_ns().map_or_else(
        || Native::not_read("the process CPU time clock could not be read"),
        Native::U64,
    )
}

/// The load's end, with both stamps of the whole and what it cost the
/// instrument's own process.
fn ended_record(
    load: Load,
    how: &str,
    began_ns: u64,
    cpu_before: Option<u64>,
    more: Vec<(&str, Native)>,
) -> Record {
    let cpu_used = cpu_before
        .zip(timing::process_cpu_ns())
        .map(|(before, after)| after.saturating_sub(before));
    let mut fields = vec![
        ("how", Native::Str(how.to_owned())),
        (
            "instrument_cpu_ns",
            cpu_used.map_or_else(
                || Native::not_read("the process CPU time clock could not be read"),
                Native::U64,
            ),
        ),
        ("instrument_cpu_total_ns", cpu_time()),
    ];
    fields.extend(more);
    let mut record = op(load.mechanism(), "load_ended", fields);
    let ended_ns = record.instrument_arrival_ns;
    record.stamps = vec![
        stamp("load_started", began_ns),
        stamp("load_ended", ended_ns),
    ];
    record
}

/// How the load ended, in the word its last record carries.
fn ended_how(window: &RequestedWindow) -> &'static str {
    use crate::capture::CutShortBy;
    match window.cut() {
        Some(CutShortBy::CommandTimeLimit) => "cut_short_by_time_limit",
        Some(CutShortBy::Interrupted) => "cut_short_by_interrupt",
        Some(CutShortBy::Terminated) => "cut_short_by_termination",
        Some(CutShortBy::SizeCap | CutShortBy::WriteFailed) => "cut_short_by_its_capture_file",
        Some(CutShortBy::UntilFile) => "ended_by_until_file",
        None => "duration_elapsed",
    }
}

/// One worker: Count until told to stop. The count says how much of a
/// processor the thread got, and is what two runs are compared by.
fn count_until(stop: &AtomicBool, steps: &AtomicU64) {
    let mut value = 0x9E37_79B9_7F4A_7C15u64;
    while !stop.load(Ordering::Relaxed) {
        for _ in 0..STEPS_PER_LOOK {
            value = std::hint::black_box(
                value
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1),
            );
        }
        steps.fetch_add(STEPS_PER_LOOK, Ordering::Relaxed);
    }
}

async fn load_cpu(
    workers: u32,
    duration: Duration,
    window: &RequestedWindow,
    records: &mut Vec<Record>,
) -> Result<(), Fault> {
    let load = Load::Cpu { workers };
    let stop = Arc::new(AtomicBool::new(false));
    let cpu_before = timing::process_cpu_ns();
    let began_ns = timing::monotonic_now_ns();
    let mut running = Vec::new();
    for worker in 0..workers {
        let (told, steps) = (Arc::clone(&stop), Arc::new(AtomicU64::new(0)));
        let counted = Arc::clone(&steps);
        let thread = std::thread::Builder::new()
            .name(format!("dsido-load-{worker}"))
            .spawn(move || count_until(&told, &counted));
        match thread {
            Ok(thread) => running.push((worker, steps, thread, timing::monotonic_now_ns())),
            Err(error) => {
                stop.store(true, Ordering::Relaxed);
                return Err(Fault::failed(format!(
                    "starting worker {worker} of {workers}: {error}"
                )));
            }
        }
    }
    let mut started = op(CPU, "load_started", vec![("workers", Native::U32(workers))]);
    started.stamps = vec![stamp("load_started", began_ns)];
    records.push(started);
    let note = machine::announce_load(
        &serde_json::to_string(&note_of(load, duration, began_ns)).unwrap_or_default(),
    );
    records.push(announced_record(load, note.as_ref()));

    window.elapse(duration).await;

    stop.store(true, Ordering::Relaxed);
    let mut total = 0u64;
    for (worker, steps, thread, started_ns) in running {
        // A worker looks at the flag every few tens of microseconds.
        let _ = thread.join();
        let counted = steps.load(Ordering::Relaxed);
        total += counted;
        let mut ended = op(
            CPU,
            "worker_ended",
            vec![
                ("worker", Native::U32(worker)),
                ("steps", Native::U64(counted)),
            ],
        );
        let ended_ns = ended.instrument_arrival_ns;
        ended.stamps = vec![
            stamp("worker_started", started_ns),
            stamp("worker_ended", ended_ns),
        ];
        records.push(ended);
    }
    if let Ok(note) = &note {
        machine::withdraw_load(note);
    }
    records.push(ended_record(
        load,
        ended_how(window),
        began_ns,
        cpu_before,
        vec![("steps", Native::U64(total))],
    ));
    Ok(())
}

/// Whether the note of the load was written, and where a capture taken
/// meanwhile then reads it.
fn announced_record(load: Load, note: Result<&std::path::PathBuf, &Fault>) -> Record {
    op(
        load.mechanism(),
        "load_announced",
        vec![(
            "announced",
            match note {
                Ok(_) => Native::Bool(true),
                Err(fault) => Native::not_read(fault.message.clone()),
            },
        )],
    )
}

/// Allocate `megabytes` and write to every page of it, so that all of it is
/// resident. This blocks for as long as the kernel takes to hand the pages
/// over.
fn hold(megabytes: u64) -> Result<Vec<u8>, Fault> {
    let bytes = usize::try_from(megabytes)
        .ok()
        .and_then(|megabytes| megabytes.checked_mul(1024 * 1024))
        .ok_or_else(|| {
            Fault::failed(format!(
                "{megabytes} MB is more than this machine can address"
            ))
        })?;
    let mut held: Vec<u8> = Vec::new();
    held.try_reserve_exact(bytes)
        .map_err(|e| Fault::failed(format!("allocating {megabytes} MB: {e}")))?;
    held.resize(bytes, 0);
    for page in held.chunks_mut(PAGE) {
        page[0] = 1;
    }
    Ok(held)
}

/// Why a load of this size is not put on this machine, when it is not: It
/// is more than the kernel says is available, and would push the machine
/// into swap or into its out-of-memory killer.
fn too_much(megabytes: u64, meminfo: &str) -> Option<String> {
    let megabytes_available = meminfo
        .lines()
        .find_map(|line| line.strip_prefix("MemAvailable:"))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|number| number.parse::<u64>().ok())?
        / 1024;
    (megabytes > megabytes_available).then(|| {
        format!(
            "{megabytes} MB is more than the {megabytes_available} MB /proc/meminfo lists as available: \
             Holding it would push the machine into swap or its out-of-memory killer, so it is \
             not allocated"
        )
    })
}

async fn load_memory(
    megabytes: u64,
    duration: Duration,
    window: &RequestedWindow,
    records: &mut Vec<Record>,
) -> Result<(), Fault> {
    let load = Load::Memory { megabytes };
    if let Ok(meminfo) = machine::read_proc().meminfo
        && let Some(why) = too_much(megabytes, &meminfo)
    {
        return Err(Fault::refused(why));
    }
    let cpu_before = timing::process_cpu_ns();
    let began_ns = timing::monotonic_now_ns();
    let held = tokio::task::spawn_blocking(move || hold(megabytes))
        .await
        .map_err(|e| Fault::failed(format!("the allocating task did not finish: {e}")))??;
    let mut started = op(
        MEMORY,
        "load_started",
        vec![
            ("megabytes", Native::U64(megabytes)),
            ("bytes_touched", Native::U64(held.len() as u64)),
            (
                "pages_touched",
                Native::U64(held.len().div_ceil(PAGE) as u64),
            ),
        ],
    );
    // From asking for the memory to every page of it having been written.
    let touched_ns = started.instrument_arrival_ns;
    started.stamps = vec![
        stamp("load_started", began_ns),
        stamp("touched", touched_ns),
    ];
    records.push(started);
    let note = machine::announce_load(
        &serde_json::to_string(&note_of(load, duration, began_ns)).unwrap_or_default(),
    );
    records.push(announced_record(load, note.as_ref()));

    window.elapse(duration).await;

    // Read back, so that the memory is still the process's at the end.
    let still_held = held.chunks(PAGE).filter(|page| page[0] == 1).count() as u64;
    drop(held);
    if let Ok(note) = &note {
        machine::withdraw_load(note);
    }
    records.push(ended_record(
        load,
        ended_how(window),
        began_ns,
        cpu_before,
        vec![("pages_read_back", Native::U64(still_held))],
    ));
    Ok(())
}

struct LoadDriver {
    descriptor: Descriptor,
    load: Load,
    duration: Duration,
    window: Arc<RequestedWindow>,
}

#[async_trait::async_trait(?Send)]
impl Dissector for LoadDriver {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        let mut records = vec![action_record(self.load, self.duration)];
        let ran = match self.load {
            Load::Cpu { workers } => {
                load_cpu(workers, self.duration, &self.window, &mut records).await
            }
            Load::Memory { megabytes } => {
                load_memory(megabytes, self.duration, &self.window, &mut records).await
            }
        };
        match ran {
            Ok(()) => Ok(records),
            Err(fault) => Err(FellShort::after(records, fault)),
        }
    }
}

fn driver(load: Load, duration: Duration, window: Arc<RequestedWindow>) -> LoadDriver {
    let (mechanism_id, finding_prefix) = load.mechanism();
    LoadDriver {
        descriptor: Descriptor {
            mechanism_id,
            function: "machine",
            transport: "host",
            observability: "first-party",
            finding_prefix,
            gates: Gates {
                side_effects: true,
                ..Gates::NONE
            },
        },
        load,
        duration,
        window,
    }
}

/// What a load capture comes to, for the command's own lines.
#[derive(Debug, Serialize)]
struct LoadSummary {
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    workers: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    megabytes: Option<u64>,
    how: Option<String>,
    ran_ns: Option<u64>,
    instrument_cpu_ns: Option<u64>,
    steps: Option<u64>,
}

fn summarize(load: Load, records: &[Record]) -> LoadSummary {
    let ended = records.iter().find(|r| r.member == "load_ended");
    let number = |key: &str| ended.and_then(|r| r.field(key)).and_then(Native::as_u64);
    LoadSummary {
        kind: load.kind(),
        workers: match load {
            Load::Cpu { workers } => Some(workers),
            Load::Memory { .. } => None,
        },
        megabytes: match load {
            Load::Memory { megabytes } => Some(megabytes),
            Load::Cpu { .. } => None,
        },
        how: ended
            .and_then(|r| r.field("how"))
            .and_then(Native::as_str)
            .map(str::to_owned),
        ran_ns: ended.and_then(|r| {
            r.stamp("load_ended")?
                .value_ns
                .checked_sub(r.stamp("load_started")?.value_ns)
        }),
        instrument_cpu_ns: number("instrument_cpu_ns"),
        steps: number("steps"),
    }
}

fn summary_text(summary: &LoadSummary) -> String {
    use std::fmt::Write;
    let ms =
        |ns: Option<u64>| ns.map_or_else(|| "?".to_owned(), |ns| format!("{:.1}", ns as f64 / 1e6));
    let mut out = String::new();
    let what = match (summary.workers, summary.megabytes) {
        (Some(workers), _) => format!("{workers} worker(s) kept busy"),
        (None, Some(megabytes)) => format!("{megabytes} MB allocated and written to"),
        (None, None) => String::new(),
    };
    let _ = writeln!(
        out,
        "Load: {what}, for {} ms ({})",
        ms(summary.ran_ns),
        summary.how.as_deref().unwrap_or("it did not reach its end")
    );
    let _ = writeln!(
        out,
        "The instrument's own process used {} ms of processor time for it.",
        ms(summary.instrument_cpu_ns)
    );
    if let Some(steps) = summary.steps {
        let _ = writeln!(
            out,
            "Steps counted by the workers: {steps}. The count is what the threads got done, and \
             compares two runs of one build on one machine; it is no unit of work."
        );
    }
    out
}

/// What a load command prints of a capture, for the sweep of every
/// command's text: The load is read back from the capture's action.
#[cfg(test)]
pub(crate) fn print_text(records: &[Record]) -> String {
    let action = records
        .iter()
        .find(|r| r.member == "action" && r.mechanism_id.starts_with("load-"));
    let number = |key: &str| action.and_then(|r| r.field(key)).and_then(Native::as_u64);
    let load = match (number("workers"), number("megabytes")) {
        (Some(workers), _) => Load::Cpu {
            workers: workers as u32,
        },
        (None, megabytes) => Load::Memory {
            megabytes: megabytes.unwrap_or(0),
        },
    };
    summary_text(&summarize(load, records))
}

async fn run(load: Load, duration: Duration, sink: &CaptureSink, bounds: &Bounds) -> Result<()> {
    if !sink.json {
        println!("=== A load on this machine, made and recorded by the tool ===");
        eprintln!(
            "The load runs for {} seconds, or until it is interrupted.",
            duration.as_secs()
        );
    }
    let mut driver = driver(load, duration, Arc::clone(&bounds.window));
    let budget = bounds.working_time();
    let taken = dissector::capture_with_machine_state("dsido", &mut driver, &budget).await;
    let summary = summarize(load, &taken.capture.records);
    if !sink.emit(&taken.capture.with_summary(&summary))? {
        print!("{}", summary_text(&summary));
    }
    if let Some(note) = taken.cut_short_note().filter(|_| !sink.json) {
        eprintln!("{note}");
    }
    taken.verdict()
}

/// A count of workers that is none or a slip is a usage error.
fn workers_of(args: &LoadCpuArgs) -> Result<u32, String> {
    if args.workers == 0 || args.workers > MOST_WORKERS {
        return Err(format!(
            "--workers {} is no load: It has to be from 1 to {MOST_WORKERS}",
            args.workers
        ));
    }
    Ok(args.workers)
}

fn usage(why: &str) -> ! {
    clap::Error::raw(clap::error::ErrorKind::ValueValidation, format!("{why}\n")).exit()
}

/// `load cpu`: Keep a number of threads busy for a time.
pub(crate) async fn run_cpu(args: &LoadCpuArgs, sink: &CaptureSink, bounds: &Bounds) -> Result<()> {
    let workers = workers_of(args).unwrap_or_else(|why| usage(&why));
    run(Load::Cpu { workers }, args.duration, sink, bounds).await
}

/// `load memory`: Allocate memory, write to all of it, and hold it for a
/// time.
pub(crate) async fn run_memory(
    args: &LoadMemoryArgs,
    sink: &CaptureSink,
    bounds: &Bounds,
) -> Result<()> {
    if args.mb == 0 {
        usage("--mb 0 is no load");
    }
    run(
        Load::Memory { megabytes: args.mb },
        args.duration,
        sink,
        bounds,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_drivers_declare_that_they_change_the_machine() {
        for load in [Load::Cpu { workers: 2 }, Load::Memory { megabytes: 8 }] {
            let driver = driver(load, Duration::from_secs(1), Arc::default());
            let descriptor = driver.descriptor();
            assert!(descriptor.gates.side_effects);
            assert!(!descriptor.gates.permission_dialog && !descriptor.gates.needs_privilege);
            assert!(descriptor.mechanism_id.starts_with("load-"));
            assert_eq!(descriptor.function, "machine");
        }
    }

    #[test]
    fn a_count_of_workers_that_is_none_or_a_slip_is_refused() {
        let asked = |workers| LoadCpuArgs {
            workers,
            duration: Duration::from_secs(1),
        };
        assert!(
            workers_of(&asked(0))
                .unwrap_err()
                .contains("from 1 to 1024")
        );
        assert!(workers_of(&asked(1025)).is_err());
        assert_eq!(workers_of(&asked(4)), Ok(4));
    }

    #[test]
    fn memory_beyond_what_is_available_is_not_allocated() {
        let meminfo = "MemTotal:  8000000 kB\nMemAvailable:  2048000 kB\n";
        assert!(too_much(1999, meminfo).is_none());
        let why = too_much(4096, meminfo).unwrap();
        assert!(why.contains("more than the 2000 MB"), "{why}");
        // A file that does not say is no reason to refuse.
        assert!(too_much(4096, "MemTotal: 1 kB\n").is_none());
    }

    #[test]
    fn held_memory_is_written_to_on_every_page() {
        let held = hold(1).unwrap();
        assert_eq!(held.len(), 1024 * 1024);
        assert_eq!(held.chunks(PAGE).filter(|page| page[0] == 1).count(), 256);
    }

    #[test]
    fn the_note_names_the_load_and_the_process_that_makes_it() {
        let note = note_of(Load::Cpu { workers: 4 }, Duration::from_secs(60), 77);
        let text = serde_json::to_string(&note).unwrap();
        assert!(text.contains("\"kind\":\"cpu\""), "{text}");
        assert!(text.contains("\"workers\":4"), "{text}");
        assert!(!text.contains("megabytes"), "{text}");
        assert!(text.contains(&format!("\"pid\":{}", std::process::id())));
    }

    #[tokio::test]
    async fn a_short_cpu_load_records_its_workers_and_its_own_processor_time() {
        // One worker for a twentieth of a second: Enough to be a load and
        // to be recorded, and no load on the machine that runs the tests.
        let window = RequestedWindow::default();
        let mut records = Vec::new();
        load_cpu(1, Duration::from_millis(50), &window, &mut records)
            .await
            .unwrap();
        let members: Vec<&str> = records.iter().map(|r| r.member.as_str()).collect();
        assert_eq!(
            members,
            [
                "load_started",
                "load_announced",
                "worker_ended",
                "load_ended"
            ]
        );
        let ended = records.last().unwrap();
        assert_eq!(
            ended.field("how").and_then(Native::as_str),
            Some("duration_elapsed")
        );
        let ran_ns = ended.stamp("load_ended").unwrap().value_ns
            - ended.stamp("load_started").unwrap().value_ns;
        assert!(ran_ns >= 50_000_000);
        assert!(ended.field("steps").and_then(Native::as_u64).unwrap() > 0);
        assert!(
            ended
                .field("instrument_cpu_ns")
                .and_then(Native::as_u64)
                .is_some()
        );

        let summary = summarize(Load::Cpu { workers: 1 }, &records);
        let said = summary_text(&summary);
        assert!(said.contains("1 worker(s) kept busy"), "{said}");
        assert!(said.contains("duration_elapsed"), "{said}");
    }

    #[tokio::test]
    async fn a_load_that_is_interrupted_ends_at_once_and_says_how() {
        let window = RequestedWindow::default();
        window.cut_short(crate::capture::CutShortBy::Interrupted);
        let mut records = Vec::new();
        load_memory(1, Duration::from_secs(600), &window, &mut records)
            .await
            .unwrap();
        let ended = records.last().unwrap();
        assert_eq!(
            ended.field("how").and_then(Native::as_str),
            Some("cut_short_by_interrupt")
        );
        assert_eq!(
            ended.field("pages_read_back").and_then(Native::as_u64),
            Some(256)
        );
    }
}
