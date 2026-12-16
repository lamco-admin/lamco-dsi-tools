//! The `Dissector` trait: one faithful observer per protocol.
//!
//! Each dissector understands exactly one protocol and emits its native
//! behavior as verbatim [`Record`]s. The core never names a protocol; it only
//! ever drives this trait. Health, correlation and comparison are separate
//! layers that read the records a dissector produces.
//!
//! [`Observation`] is the one way a capture is taken: it runs dissectors and
//! closes what they returned under the capture header.

use crate::capture::{
    CAPTURE_SCHEMA_VERSION, Capture, CutShortBy, DissectorOutcome, Environment, Gates,
    InstrumentCost, OutcomeStatus, PixelReading,
};
use crate::capture_stream::{ClosedBy, Ended, Opened, StreamWriter};
use crate::cli::{CUT_GRACE, Interrupted, ReportedShortfall, WorkingTime};
use crate::dissect::session::session_watch::{self, SessionWatch};
use crate::environment;
use crate::fault::{Fault, FaultKind};
use crate::lens::machine_cost;
use crate::record::Record;
use crate::soak::{Compositor, MachineBetween};
use crate::soak::{StreamPlan, StreamReport};
use crate::timing::{self, ClockIdentity, MeasuredDuration, Stamp};
use std::time::Duration;

/// What the instrument can do with a mechanism, and how it is addressed.
///
/// This describes the instrument's relationship to the protocol (its access
/// path and its gates), not the protocol's own semantics, which stay inside
/// the records.
#[derive(Debug, Clone)]
pub(crate) struct Descriptor {
    /// Stable mechanism identity, decoupled from transport endpoint.
    pub mechanism_id: &'static str,
    /// The function served ("capture", "input", "session", ...).
    pub function: &'static str,
    /// The transport the instrument taps ("wayland", "dbus", "program", ...).
    pub transport: &'static str,
    /// How the protocol is observed ("first-party", "passive-evented", "polled").
    pub observability: &'static str,
    /// Dotted id prefix for the report (for example `capture.ext_image_copy`).
    pub finding_prefix: &'static str,
    pub gates: Gates,
}

/// A faithful per-protocol dissector.
///
/// `observe` participates in or taps the protocol and returns one verbatim
/// [`Record`] per native member. It performs no interpretation. When it cannot
/// observe, it says which of the four ways it fell short through the
/// [`Fault`]'s kind, and hands back with the fault whatever it had recorded
/// by then ([`FellShort`]): What was seen before a thing went wrong is still
/// what was seen.
///
/// The trait is `async` so one registry can drive every dissector the same
/// way, whatever the transport underneath. A dissector in front of a blocking
/// event source (the Wayland queue) moves it onto a blocking task inside its
/// `observe`; one over an async transport (D-Bus) awaits directly. `?Send`
/// keeps transport state that is not `Send` usable; the registry drives
/// dissectors on a single task.
#[async_trait::async_trait(?Send)]
pub(crate) trait Dissector {
    /// The instrument's descriptor for this mechanism.
    fn descriptor(&self) -> &Descriptor;

    /// Observe the protocol, returning every faithful record it produced.
    async fn observe(&mut self) -> Result<Vec<Record>, FellShort>;
}

/// A dissector that could not finish: How it fell short, and the records it
/// had gathered until then.
///
/// A plain [`Fault`] converts into one with no records, which is what `?`
/// does for a dissector that fails before it has seen anything.
#[derive(Debug, Clone)]
pub(crate) struct FellShort {
    pub fault: Fault,
    pub records: Vec<Record>,
}

impl FellShort {
    /// A fault that came after these records were gathered.
    pub(crate) fn after(records: Vec<Record>, fault: Fault) -> Self {
        Self { fault, records }
    }
}

impl<F: Into<Fault>> From<F> for FellShort {
    fn from(fault: F) -> Self {
        Self {
            fault: fault.into(),
            records: Vec::new(),
        }
    }
}

impl From<FaultKind> for OutcomeStatus {
    fn from(kind: FaultKind) -> Self {
        match kind {
            FaultKind::NotAvailable => Self::NotAvailable,
            FaultKind::Refused => Self::Refused,
            FaultKind::Failed => Self::Failed,
            FaultKind::TimedOut => Self::TimedOut,
        }
    }
}

fn outcome_of(
    desc: &Descriptor,
    status: OutcomeStatus,
    record_count: usize,
    detail: Option<String>,
    took: Option<MeasuredDuration>,
) -> DissectorOutcome {
    DissectorOutcome {
        mechanism_id: desc.mechanism_id.to_owned(),
        finding_prefix: desc.finding_prefix.to_owned(),
        function: desc.function.to_owned(),
        transport: desc.transport.to_owned(),
        observability: desc.observability.to_owned(),
        gates: desc.gates,
        status,
        record_count,
        detail,
        took,
        cut_short_by: None,
    }
}

/// A capture being taken: the dissectors run so far, with what each returned.
///
/// Every command that emits a capture goes through this, whether it is the
/// front of one dissector or runs them all, so every capture has the same
/// header, the same environment and an outcome for each dissector.
pub(crate) struct Observation {
    tool: &'static str,
    started: Stamp,
    environment: Environment,
    outcomes: Vec<DissectorOutcome>,
    records: Vec<Record>,
    /// The compositor's process, looked up at the first reading of the
    /// machine's state and kept: One connection to the socket and one round
    /// trip are all the instrument does there for it, so the readings that
    /// follow add nothing to what the compositor has to answer.
    compositor: Option<Compositor>,
    /// The readings of the machine's state at the two ends of the run, kept
    /// for the command of a long run, whose records are in its file.
    machine_ends: Vec<Record>,
}

impl Observation {
    /// Start observing: the window opens here.
    pub(crate) fn begin(tool: &'static str) -> Self {
        let started = Stamp::instrument_now("capture_start");
        Self {
            tool,
            started,
            environment: environment::fingerprint(),
            outcomes: Vec::new(),
            records: Vec::new(),
            compositor: None,
            machine_ends: Vec::new(),
        }
    }

    pub(crate) fn environment(&self) -> &Environment {
        &self.environment
    }

    /// Run one dissector. Its outcome is kept either way; its fault, when it
    /// has one, is also handed back for a command that cannot go on without
    /// the records.
    pub(crate) async fn run(&mut self, dissector: &mut dyn Dissector) -> Result<(), Fault> {
        let desc = dissector.descriptor().clone();
        let begun = Stamp::instrument_now("dissector_start");
        let observed = dissector.observe().await;
        let took = MeasuredDuration::between(begun, Stamp::instrument_now("dissector_end"));
        match observed {
            Ok(found) => {
                self.outcomes.push(outcome_of(
                    &desc,
                    OutcomeStatus::Ran,
                    found.len(),
                    None,
                    Some(took),
                ));
                self.records.extend(found);
                Ok(())
            }
            Err(FellShort { fault, records }) => {
                self.outcomes.push(outcome_of(
                    &desc,
                    fault.kind.into(),
                    records.len(),
                    Some(fault.message.clone()),
                    Some(took),
                ));
                // What it saw before it fell short is in the capture, under
                // an outcome that says how it ended.
                self.records.extend(records);
                Err(fault)
            }
        }
    }

    /// Run one dissector until it returns or the command is ended from
    /// outside: Its working time runs out, or a signal arrives.
    ///
    /// A dissector that is ended is first asked to stop, through the
    /// requested window, and has a few seconds to hand back what it recorded.
    /// One that does is listed with the outcome it returned and marked as cut
    /// short, with its records in the capture. One that does not is dropped
    /// where it stands and listed as timed out, marked the same way, and
    /// nothing comes back: What it had recorded is inside the work that was
    /// dropped.
    pub(crate) async fn run_within(
        &mut self,
        dissector: &mut dyn Dissector,
        budget: &WorkingTime<'_>,
    ) -> Option<Result<(), Fault>> {
        let desc = dissector.descriptor().clone();
        let begun = Stamp::instrument_now("dissector_start");
        let mut work = Box::pin(self.run(dissector));
        let by = tokio::select! {
            finished = &mut work => {
                drop(work);
                // A signal can have ended the window while the dissector was
                // on its way out by itself.
                if let Some(by) = budget.window().cut() {
                    self.mark_last_cut_short(by);
                }
                return Some(finished);
            }
            by = budget.ended_from_outside() => by,
        };
        budget.window().cut_short(by);
        let handed_back = tokio::time::timeout(CUT_GRACE, &mut work).await;
        drop(work);
        if let Ok(finished) = handed_back {
            self.mark_last_cut_short(by);
            return Some(finished);
        }
        let took = MeasuredDuration::between(begun, Stamp::instrument_now("dissector_end"));
        let mut outcome = outcome_of(
            &desc,
            OutcomeStatus::TimedOut,
            0,
            Some(format!(
                "cut off while it was running, by {}, and it handed nothing back{}",
                by.label(),
                limit_note(by, budget)
            )),
            Some(took),
        );
        outcome.cut_short_by = Some(by);
        self.outcomes.push(outcome);
        None
    }

    fn mark_last_cut_short(&mut self, by: CutShortBy) {
        if let Some(outcome) = self.outcomes.last_mut() {
            outcome.cut_short_by = Some(by);
        }
    }

    /// List a dissector whose turn never came because the command had been
    /// ended from outside.
    pub(crate) fn not_reached(
        &mut self,
        desc: &Descriptor,
        by: CutShortBy,
        budget: &WorkingTime<'_>,
    ) {
        let mut outcome = outcome_of(
            desc,
            OutcomeStatus::TimedOut,
            0,
            Some(format!(
                "not started: The command was ended by {} before its turn{}",
                by.label(),
                limit_note(by, budget)
            )),
            None,
        );
        outcome.cut_short_by = Some(by);
        self.outcomes.push(outcome);
    }

    /// List a reading the instrument makes beside its dissectors, once, and
    /// count `records` more under it. Such a reading is listed like a
    /// dissector and has no `took`.
    fn list_reading(
        &mut self,
        (id, finding_prefix): (&'static str, &'static str),
        function: &'static str,
        transport: &'static str,
        records: usize,
    ) {
        if let Some(listed) = self.outcomes.iter_mut().find(|o| o.mechanism_id == id) {
            listed.record_count += records;
            return;
        }
        self.outcomes.push(outcome_of(
            &Descriptor {
                mechanism_id: id,
                function,
                transport,
                observability: "polled",
                finding_prefix,
                gates: Gates::NONE,
            },
            OutcomeStatus::Ran,
            records,
            None,
            None,
        ));
    }

    /// The compositor's process, as the kernel's answers about a connection
    /// of the instrument's own give it, or why there is none. Looked up once.
    fn compositor(&mut self) -> Compositor {
        self.compositor.get_or_insert_with(Compositor::find).clone()
    }

    /// Record the machine's state, which a command that records for a
    /// window, a long run and a load do when they start and when they end.
    /// It is the instrument's own reading and is listed like a dissector,
    /// once, with every record counted under it.
    fn note_machine_state(&mut self, when: &str) {
        self.list_reading(crate::soak::MECHANISM, "machine", "host", 1);
        let compositor = self.compositor();
        let reading = crate::soak::machine_state_now(when, &compositor);
        self.machine_ends.push(reading.clone());
        self.records.push(reading);
    }

    /// Run one dissector as [`Self::run_within`] does, with the display
    /// session watched beside it where the command's window asks
    /// for that: What the session said of itself at the start and at the
    /// end, and each change, lock and unlock between. The watch is polled on
    /// this task while the dissector runs, hands its records over as it
    /// makes them, and is ended when the dissector has returned. A capture
    /// that fell to a few frames a second then says that the session was
    /// locked meanwhile.
    async fn run_watched(
        &mut self,
        dissector: &mut dyn Dissector,
        budget: &WorkingTime<'_>,
    ) -> Option<Result<(), Fault>> {
        let window = budget.window();
        let mut machine = window
            .machine_every()
            .map(|every| MachineBetween::every(every, self.compositor()));
        let mut watch = if window.session_is_watched() {
            Some(SessionWatch::begin().await)
        } else {
            None
        };
        // Neither reading is there in a window made for a test, and the
        // dissector then runs as it does alone.
        let follow_session = async {
            match watch.as_mut() {
                Some(watch) => watch.follow(window).await,
                None => std::future::pending().await,
            }
        };
        let follow_machine = async {
            match machine.as_mut() {
                Some(machine) => machine.follow(window).await,
                None => std::future::pending().await,
            }
        };
        let ran = tokio::select! {
            ran = self.run_within(dissector, budget) => ran,
            never = follow_session => match never {},
            never = follow_machine => match never {},
        };
        if let Some(watch) = watch {
            let seen = watch.end().await;
            self.list_reading(session_watch::MECHANISM, "session", "dbus", seen.len());
            self.records.extend(seen);
        }
        if let Some(machine) = machine {
            let read = machine.end();
            self.list_reading(crate::soak::MECHANISM, "machine", "host", read.len());
            self.records.extend(read);
        }
        ran
    }

    /// List a dissector that was not started, with the reason.
    pub(crate) fn not_run(&mut self, desc: &Descriptor, status: OutcomeStatus, detail: String) {
        self.outcomes
            .push(outcome_of(desc, status, 0, Some(detail), None));
    }

    /// Stop observing. The end of the window is read here, so call this as
    /// soon as the last dissector has returned.
    pub(crate) fn close(self) -> Capture {
        let window = MeasuredDuration::between(self.started, Stamp::instrument_now("capture_end"));
        Capture {
            schema_version: CAPTURE_SCHEMA_VERSION.to_owned(),
            tool: self.tool.to_owned(),
            tool_version: env!("CARGO_PKG_VERSION").to_owned(),
            timestamp: Some(chrono::Utc::now().to_rfc3339()),
            host: Some(environment::hostname()),
            clock: ClockIdentity::read(),
            window,
            instrument: Some(InstrumentCost {
                process_cpu_ns: timing::process_cpu_ns(),
                pixel_reading: Some(PixelReading::of(&self.records)),
            }),
            environment: Some(self.environment),
            dissectors: self.outcomes,
            records: self.records,
            stream: None,
        }
    }
}

/// The limit in words, when the limit is what ended the command.
fn limit_note(by: CutShortBy, budget: &WorkingTime<'_>) -> String {
    if by == CutShortBy::CommandTimeLimit {
        format!(": {} seconds", budget.limit_secs())
    } else {
        String::new()
    }
}

/// Run one dissector and close its records into a capture. This is what a
/// command does when it is the front of a single dissector that reads once,
/// and such a command has nothing to show when the dissector falls short, so
/// its fault ends it.
pub(crate) async fn capture_from(
    tool: &'static str,
    dissector: &mut dyn Dissector,
) -> Result<Capture, Fault> {
    let mut observation = Observation::begin(tool);
    observation.run(dissector).await?;
    Ok(observation.close())
}

/// What a command that records for a window took: The capture, and how the
/// command ended when it did not end by itself.
pub(crate) struct Taken {
    pub capture: Capture,
    shortfall: Option<Shortfall>,
}

enum Shortfall {
    /// The dissector fell short by itself, and what it had is in the capture.
    Fault(Fault),
    /// The command was ended from outside.
    Cut { by: CutShortBy, limit_secs: u64 },
}

impl Taken {
    /// The capture, unless the dissector fell short by itself with nothing
    /// recorded: A command that only watches has nothing to show then, and
    /// ends with the dissector's fault, as [`capture_from`] does.
    pub(crate) fn or_fault(self) -> Result<Self, Fault> {
        match &self.shortfall {
            Some(Shortfall::Fault(fault)) if self.capture.records.is_empty() => Err(fault.clone()),
            _ => Ok(self),
        }
    }

    /// Whether the dissector ran to its own end. A summary that needs the
    /// whole window (a probe's "no frame arrived") is only said of this.
    pub(crate) fn complete(&self) -> bool {
        self.shortfall.is_none()
    }

    /// A line for a person about a capture that is not whole. Nothing when it
    /// is.
    pub(crate) fn cut_short_note(&self) -> Option<String> {
        match self.shortfall.as_ref()? {
            Shortfall::Fault(fault) => Some(format!(
                "The capture is not whole: Its dissector ended early ({fault}). It holds what                  was recorded until then."
            )),
            Shortfall::Cut {
                by: CutShortBy::UntilFile,
                ..
            } => Some(
                "The capture ended when the file named with --until-file appeared, as it was \
                 asked to."
                    .to_owned(),
            ),
            Shortfall::Cut { by, .. } => Some(format!(
                "The capture was cut short by {}. It holds what was recorded until then.",
                by.label()
            )),
        }
    }

    /// How the command ends, once the capture has been written and printed:
    /// As a success when the dissector ran to its end, and otherwise with the
    /// fault or the signal, already reported, since the capture holds it.
    pub(crate) fn verdict(&self) -> anyhow::Result<()> {
        match &self.shortfall {
            // A run that ended on the file it was told to end on did what
            // it was asked.
            None
            | Some(Shortfall::Cut {
                by: CutShortBy::UntilFile,
                ..
            }) => Ok(()),
            Some(Shortfall::Fault(fault)) => Err(ReportedShortfall(fault.clone()).into()),
            Some(Shortfall::Cut {
                by: CutShortBy::CommandTimeLimit,
                limit_secs,
            }) => Err(ReportedShortfall(Fault::timed_out(format!(
                "the working time limit of {limit_secs} seconds (--timeout) ran out. The                  capture holds what was recorded until then, marked as cut short"
            )))
            .into()),
            Some(Shortfall::Cut {
                by: by @ (CutShortBy::SizeCap | CutShortBy::WriteFailed),
                ..
            }) => Err(ReportedShortfall(Fault::failed(format!(
                "the run was ended by {}, before the time asked for was up. The capture holds \
                 what was recorded until then, marked as cut short",
                by.label()
            )))
            .into()),
            Some(Shortfall::Cut { by, .. }) => Err(Interrupted {
                by: *by,
                message: format!(
                    "ended by {}. The capture holds what was recorded until then, marked as cut \
                     short",
                    by.label()
                ),
            }
            .into()),
        }
    }
}

/// Run one dissector under the command's limits and close what it recorded
/// into a capture, whether or not it reached its own end.
///
/// This is what a command does when it is the front of a single dissector
/// that records for a window or drives the machine. The capture is there to
/// be written when the time limit or a signal ended the command, and when
/// the dissector fell short, with its outcome and whatever it had recorded.
pub(crate) async fn capture_within(
    tool: &'static str,
    dissector: &mut dyn Dissector,
    budget: &WorkingTime<'_>,
) -> Taken {
    capture_within_after(tool, dissector, budget, None).await
}

/// As [`capture_within`], with a quiet window first when `quiet` is given:
/// The command holds still for that long with nothing capturing, and the
/// machine's state is read at both ends of it (`reference_start` and
/// `reference_end`), so that what the compositor spent on the capture can be
/// told from what it spends unasked over the same time. The wait is the
/// command's window and not its working time, and it is part of the
/// capture's own window. A window made for a test reads no state, and then
/// waits for nothing.
pub(crate) async fn capture_within_after(
    tool: &'static str,
    dissector: &mut dyn Dissector,
    budget: &WorkingTime<'_>,
    quiet: Option<Duration>,
) -> Taken {
    let mut observation = Observation::begin(tool);
    // A program's command line asks for the machine's state at both ends of
    // every such capture; a window made for a test asks for none.
    let machine_read = budget.window().machine_is_read();
    if let Some(quiet) = quiet.filter(|_| machine_read) {
        observation.note_machine_state(machine_cost::REFERENCE_START);
        budget.window().elapse(quiet).await;
        observation.note_machine_state(machine_cost::REFERENCE_END);
    }
    if machine_read {
        observation.note_machine_state("start");
    }
    let ran = observation.run_watched(dissector, budget).await;
    if machine_read {
        observation.note_machine_state("end");
    }
    let capture = observation.close();
    Taken {
        capture,
        shortfall: shortfall_of(ran, budget),
    }
}

/// As [`capture_within`], with the machine's state recorded before the
/// dissector starts and after it has returned whatever the window asks for.
/// This is what a command that loads the machine does, since its capture is
/// read for what the machine was doing.
pub(crate) async fn capture_with_machine_state(
    tool: &'static str,
    dissector: &mut dyn Dissector,
    budget: &WorkingTime<'_>,
) -> Taken {
    let mut observation = Observation::begin(tool);
    observation.note_machine_state("start");
    let ran = observation.run_watched(dissector, budget).await;
    observation.note_machine_state("end");
    let capture = observation.close();
    Taken {
        capture,
        shortfall: shortfall_of(ran, budget),
    }
}

/// How a command that ran one dissector under its limits fell short, when
/// it did.
fn shortfall_of(ran: Option<Result<(), Fault>>, budget: &WorkingTime<'_>) -> Option<Shortfall> {
    let cut = budget.window().cut().map(|by| Shortfall::Cut {
        by,
        limit_secs: budget.limit_secs(),
    });
    match (ran, cut) {
        (_, Some(cut)) => Some(cut),
        (Some(Err(fault)), None) => Some(Shortfall::Fault(fault)),
        (Some(Ok(())), None) => None,
        // Nothing came back and nothing asked for the end: Not reachable,
        // and reported as the limit if it ever is.
        (None, None) => Some(Shortfall::Cut {
            by: CutShortBy::CommandTimeLimit,
            limit_secs: budget.limit_secs(),
        }),
    }
}

/// A long run that was taken as a stream: How it ended, and what its
/// command says of it. The records are in the file.
pub(crate) struct Streamed {
    pub taken: Taken,
    pub report: StreamReport,
}

/// Run one dissector under the command's limits and write what it records
/// to a stream while it runs.
///
/// The first line of the file is written before the dissector starts, each
/// batch the dissector hands over (`RequestedWindow::spill`) is written as
/// it comes, and the closing line is written when the dissector has
/// returned, however it ended. The machine's state is recorded before and
/// after. A run that is killed leaves the file without its closing line,
/// which a reader accepts and says.
pub(crate) async fn stream_within(
    tool: &'static str,
    dissector: &mut dyn Dissector,
    budget: &WorkingTime<'_>,
    plan: &StreamPlan,
) -> Result<Streamed, Fault> {
    let mut observation = Observation::begin(tool);
    let opened = Opened {
        tool: tool.to_owned(),
        tool_version: env!("CARGO_PKG_VERSION").to_owned(),
        host: Some(environment::hostname()),
        clock: ClockIdentity::read(),
        started: observation.started.clone(),
        environment: Some(observation.environment.clone()),
        soak: plan.asked.clone(),
    };
    let writer = StreamWriter::create(&plan.path, &opened).map_err(Fault::failed)?;
    let window = budget.window();
    window.stream().begin(
        writer,
        plan.asked.size_cap_bytes,
        plan.progress_every,
        plan.duration,
    );
    observation.note_machine_state("start");
    window.spill(&mut observation.records);

    let ran = observation.run_watched(dissector, budget).await;
    observation.note_machine_state("end");
    let fell_short = matches!(ran, Some(Err(_)));
    let shortfall = shortfall_of(ran, budget);
    let machine_ends = std::mem::take(&mut observation.machine_ends);
    let mut capture = observation.close();

    let Some(spilled) = window.stream().end(&mut capture.records) else {
        return Err(Fault::failed("the stream of the run was closed twice"));
    };
    for outcome in &mut capture.dissectors {
        outcome.record_count = spilled
            .by_mechanism
            .get(&outcome.mechanism_id)
            .map_or(0, |count| *count as usize);
    }
    if let Some(cost) = &mut capture.instrument {
        cost.pixel_reading = Some(spilled.pixels.clone());
    }
    let ended = match budget.window().cut() {
        Some(CutShortBy::SizeCap) => Ended::SizeCap,
        Some(CutShortBy::UntilFile) => Ended::UntilFile,
        Some(_) => Ended::CutShort,
        None if fell_short => Ended::FellShort,
        None => Ended::RanItsLength,
    };
    let closing = ClosedBy {
        timestamp: capture.timestamp.clone(),
        window: capture.window.clone(),
        instrument: capture.instrument.clone(),
        dissectors: capture.dissectors.clone(),
        ended,
    };
    let records_written = spilled.writer.records_written();
    let bytes_written = spilled.writer.bytes_written();
    let mut write_error = spilled.write_error;
    if let Err(error) = spilled.writer.close(&closing) {
        write_error.get_or_insert(error.to_string());
    }
    let report = StreamReport {
        file: plan.path.display().to_string(),
        ended,
        records_written,
        bytes_written,
        size_cap_bytes: spilled.cap_bytes,
        asked_ms: plan.asked.duration_ms,
        ran_ns: capture.window.elapsed_ns(),
        by_member: spilled.by_member.into_iter().collect(),
        // The first record of the file is the reading at the start and its
        // last the reading at the end, which is written also when the file
        // had reached its cap. A file that could not be written to its end
        // may not hold it, and then nothing is said that rests on it.
        machine: (write_error.is_none() && records_written >= 2)
            .then(|| machine_cost::over_window(&machine_ends))
            .flatten()
            .map(|spent| spent.at_records(0, (records_written - 1) as usize)),
        write_error,
    };
    Ok(Streamed {
        taken: Taken { capture, shortfall },
        report,
    })
}

impl Streamed {
    /// Print what the run came to, as a document in JSON mode and as text
    /// otherwise, and end as the run ended.
    pub(crate) fn finish(self, json: bool) -> anyhow::Result<()> {
        if json {
            crate::report::print_json(&crate::soak::StreamDocument { soak: &self.report })?;
        } else {
            print!("{}", self.report.to_text());
            if let Some(note) = self.taken.cut_short_note() {
                eprintln!("{note}");
            }
        }
        self.taken.verdict()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scripted {
        descriptor: Descriptor,
        answer: Result<usize, Fault>,
    }

    #[async_trait::async_trait(?Send)]
    impl Dissector for Scripted {
        fn descriptor(&self) -> &Descriptor {
            &self.descriptor
        }

        async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
            let count = self.answer.clone()?;
            Ok(facts(count))
        }
    }

    fn facts(count: usize) -> Vec<Record> {
        (0..count)
            .map(|_| {
                Record::observed_now(
                    ("scripted", "test.scripted"),
                    "fact",
                    crate::record::Kind::Snapshot,
                    crate::record::Native::Null,
                )
            })
            .collect()
    }

    /// A dissector that records, then waits out a window, and hands back what
    /// it has when the window ends or is cut. `stubborn` is one that ignores
    /// the request to stop; `working` is one whose time is its own work and
    /// no window, and that still stops when asked; `short_after` is one that
    /// falls short with its records.
    struct Windowed {
        descriptor: Descriptor,
        window: std::sync::Arc<crate::cli::RequestedWindow>,
        length: std::time::Duration,
        stubborn: bool,
        working: bool,
        short_after: bool,
    }

    #[async_trait::async_trait(?Send)]
    impl Dissector for Windowed {
        fn descriptor(&self) -> &Descriptor {
            &self.descriptor
        }

        async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
            let records = facts(2);
            if self.short_after {
                return Err(FellShort::after(records, Fault::refused("declined midway")));
            }
            if self.stubborn {
                tokio::time::sleep(self.length).await;
            } else if self.working {
                let until = std::time::Instant::now() + self.length;
                while std::time::Instant::now() < until && !self.window.is_cut() {
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
            } else {
                self.window.elapse(self.length).await;
            }
            Ok(records)
        }
    }

    fn windowed(bounds: &crate::cli::Bounds, length_ms: u64) -> Windowed {
        Windowed {
            descriptor: scripted(Ok(0)).descriptor,
            window: std::sync::Arc::clone(&bounds.window),
            length: std::time::Duration::from_millis(length_ms),
            stubborn: false,
            working: false,
            short_after: false,
        }
    }

    fn bounds(timeout_secs: u64) -> crate::cli::Bounds {
        crate::cli::Bounds {
            timeout_secs,
            person: std::sync::Arc::default(),
            window: std::sync::Arc::default(),
        }
    }

    /// A dissector that records in turns and hands each turn over, as one
    /// that records for a window does, until its turns are done or it is
    /// told to end.
    struct Turns {
        descriptor: Descriptor,
        window: std::sync::Arc<crate::cli::RequestedWindow>,
        count: usize,
        /// The most records it held at once, which is what a long run's
        /// memory is bounded by.
        most_held: usize,
    }

    #[async_trait::async_trait(?Send)]
    impl Dissector for Turns {
        fn descriptor(&self) -> &Descriptor {
            &self.descriptor
        }

        async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
            let mut records = Vec::new();
            for _ in 0..self.count {
                if self.window.is_cut() {
                    break;
                }
                records.extend(facts(3));
                self.most_held = self.most_held.max(records.len());
                self.window.spill(&mut records);
                tokio::task::yield_now().await;
            }
            records.extend(facts(1));
            Ok(records)
        }
    }

    fn turns(bounds: &crate::cli::Bounds, turns: usize) -> Turns {
        Turns {
            descriptor: scripted(Ok(0)).descriptor,
            window: std::sync::Arc::clone(&bounds.window),
            count: turns,
            most_held: 0,
        }
    }

    /// A file for a stream beside the test's own program, which is somewhere
    /// a test may always write.
    fn stream_plan(name: &str, cap_bytes: u64) -> StreamPlan {
        let path = std::env::current_exe()
            .unwrap()
            .with_file_name(format!("{name}-{}.jsonl", std::process::id()));
        StreamPlan {
            path,
            asked: crate::capture_stream::Asked {
                command: "scripted".to_owned(),
                duration_ms: 60_000,
                size_cap_bytes: cap_bytes,
            },
            duration: std::time::Duration::from_secs(60),
            progress_every: None,
        }
    }

    #[tokio::test]
    async fn a_long_run_is_written_as_it_goes_and_reads_back_whole() {
        let bounds = bounds(0);
        let budget = bounds.working_time();
        let plan = stream_plan("whole", 0);
        let mut dissector = turns(&bounds, 40);
        let streamed = stream_within("dsisee", &mut dissector, &budget, &plan)
            .await
            .unwrap();
        // Never more than one turn's records in memory, whatever the run.
        assert_eq!(dissector.most_held, 3);
        assert_eq!(streamed.report.ended, Ended::RanItsLength);
        // 40 turns of 3, the one at the end, and the machine's state twice.
        assert_eq!(streamed.report.records_written, 123);
        assert!(streamed.taken.capture.records.is_empty());
        assert!(streamed.report.write_error.is_none());

        let text = std::fs::read_to_string(&plan.path).unwrap();
        std::fs::remove_file(&plan.path).unwrap();
        let read = crate::capture::parse(&text, "stream").unwrap();
        assert_eq!(read.records.len(), 123);
        assert_eq!(read.records[0].mechanism_id, crate::soak::MECHANISM.0);
        assert_eq!(read.records[122].mechanism_id, crate::soak::MECHANISM.0);
        let note = read.stream.as_ref().unwrap();
        assert!(note.closed);
        assert_eq!(note.ended, Some(Ended::RanItsLength));
        // The outcome counts what was written, and not what was left in
        // memory at the end.
        let listed = read.dissector("scripted").unwrap();
        assert_eq!(listed.record_count, 121);
        assert_eq!(listed.cut_short_by, None);
        assert_eq!(
            read.dissector(crate::soak::MECHANISM.0)
                .unwrap()
                .record_count,
            2
        );
        assert!(streamed.taken.verdict().is_ok());

        // What the run's own report says was spent rests on the first and
        // the last record of the file, which are the two readings.
        let spent = streamed.report.machine.as_ref().unwrap();
        assert_eq!((spent.from.record, spent.to.record), (0, 122));
        assert_eq!(
            (spent.from.when.as_str(), spent.to.when.as_str()),
            ("start", "end")
        );
        for at in [0, 122] {
            let reading = &read.records[at];
            assert_eq!(
                reading.instrument_arrival_ns,
                if at == 0 {
                    spent.from.arrival_ns
                } else {
                    spent.to.arrival_ns
                }
            );
            assert!(reading.field("cpu_ticks").is_some());
            assert!(reading.field("compositor_process").is_some());
            assert!(
                reading
                    .field("clock_ticks_per_second")
                    .and_then(crate::record::Native::as_u64)
                    .is_some_and(|rate| rate > 0)
            );
        }
        assert!(streamed.report.to_text().contains("[records 0, 122]"));
    }

    /// A window a program's command line made has the machine's state read
    /// at both ends of a capture, around the dissector's records, and a
    /// window made for a test has none, which the tests beside this one
    /// rest on.
    #[tokio::test]
    async fn a_windowed_capture_holds_the_machines_state_at_both_ends_when_the_window_asks() {
        let bounds = bounds(0);
        bounds.window.read_machine(None);
        let budget = bounds.working_time();
        let taken = capture_within("dsisee", &mut windowed(&bounds, 40), &budget).await;
        let members: Vec<&str> = taken
            .capture
            .records
            .iter()
            .map(|r| r.member.as_str())
            .collect();
        assert_eq!(
            members,
            [crate::soak::MEMBER, "fact", "fact", crate::soak::MEMBER]
        );
        let when = |at: usize| {
            taken.capture.records[at]
                .field("when")
                .and_then(crate::record::Native::as_str)
        };
        assert_eq!((when(0), when(3)), (Some("start"), Some("end")));
        assert_eq!(
            taken
                .capture
                .dissector(crate::soak::MECHANISM.0)
                .unwrap()
                .record_count,
            2
        );
        let spent = machine_cost::over_window(&taken.capture.records).unwrap();
        assert_eq!((spent.from.record, spent.to.record), (0, 3));
        assert!(spent.elapsed_ns >= 40_000_000);
    }

    /// A quiet window asked for comes first: The machine's state is read at
    /// both ends of a wait in which nothing records, then at both ends of the
    /// run, and the figures of the run leave the quiet window's two readings
    /// out. A window made for a test reads no state and waits for nothing.
    #[tokio::test]
    async fn a_quiet_window_is_read_at_both_ends_before_the_run_and_belongs_to_no_run() {
        let asked = bounds(0);
        asked.window.read_machine(None);
        let budget = asked.working_time();
        let quiet = std::time::Duration::from_millis(60);
        let taken =
            capture_within_after("dsisee", &mut windowed(&asked, 40), &budget, Some(quiet)).await;
        let when: Vec<Option<&str>> = taken
            .capture
            .records
            .iter()
            .filter(|r| r.member == crate::soak::MEMBER)
            .map(|r| r.field("when").and_then(crate::record::Native::as_str))
            .collect();
        assert_eq!(
            when,
            [
                Some("reference_start"),
                Some("reference_end"),
                Some("start"),
                Some("end")
            ]
        );
        let records = &taken.capture.records;
        // The dissector's own records come after the quiet window.
        assert_eq!(records[0].member, crate::soak::MEMBER);
        assert_eq!(records[1].member, crate::soak::MEMBER);
        assert!(records[1].instrument_arrival_ns - records[0].instrument_arrival_ns >= 60_000_000);
        let spent = machine_cost::over_window(records).unwrap();
        assert_eq!(
            (spent.from.when.as_str(), spent.to.when.as_str()),
            ("start", "end")
        );
        assert_eq!(spent.readings, 2);
        assert!(machine_cost::per_frame(records).is_some());

        // Without a window that reads the machine's state nothing is read
        // and nothing waited for.
        let no_reading = bounds(0);
        let budget = no_reading.working_time();
        let before = std::time::Instant::now();
        let taken = capture_within_after(
            "dsisee",
            &mut windowed(&no_reading, 0),
            &budget,
            Some(std::time::Duration::from_secs(5)),
        )
        .await;
        assert!(before.elapsed() < std::time::Duration::from_secs(4));
        assert!(
            taken
                .capture
                .records
                .iter()
                .all(|r| r.member != crate::soak::MEMBER)
        );
    }

    /// With an interval, readings are taken between the two ends while the
    /// dissector runs, each marked as one, and all are counted under the
    /// one listing.
    #[tokio::test]
    async fn an_interval_adds_readings_of_the_machines_state_between_the_two_ends() {
        let bounds = bounds(0);
        bounds
            .window
            .read_machine(Some(std::time::Duration::from_millis(100)));
        let budget = bounds.working_time();
        let taken = capture_within("dsisee", &mut windowed(&bounds, 450), &budget).await;
        let readings: Vec<&Record> = taken
            .capture
            .records
            .iter()
            .filter(|r| r.member == crate::soak::MEMBER)
            .collect();
        let between = readings
            .iter()
            .filter(|r| r.field("when").and_then(crate::record::Native::as_str) == Some("interval"))
            .count();
        assert!((2..=5).contains(&between), "{between}");
        assert_eq!(readings.len(), between + 2);
        assert_eq!(
            taken
                .capture
                .dissector(crate::soak::MECHANISM.0)
                .unwrap()
                .record_count,
            readings.len()
        );
        // In a capture written whole the readings between follow the
        // dissector's records, and a reader takes them by arrival.
        let spent = machine_cost::over_window(&taken.capture.records).unwrap();
        assert_eq!(spent.readings, readings.len());
        assert_eq!(
            (spent.from.when.as_str(), spent.to.when.as_str()),
            ("start", "end")
        );
        assert_eq!(spent.from.record, 0);
        assert_eq!(spent.to.record, taken.capture.records.len() - 1);
    }

    #[tokio::test]
    async fn a_run_whose_file_reaches_its_cap_ends_itself_and_says_so() {
        let bounds = bounds(0);
        let budget = bounds.working_time();
        // Room for the header, the machine's state and a few turns.
        let plan = stream_plan("capped", 3_000);
        let mut dissector = turns(&bounds, 10_000);
        let streamed = stream_within("dsisee", &mut dissector, &budget, &plan)
            .await
            .unwrap();
        assert_eq!(streamed.report.ended, Ended::SizeCap);
        assert!(streamed.report.records_written < 200);
        assert!(streamed.report.to_text().contains("reached its size cap"));
        let verdict = streamed.taken.verdict().unwrap_err();
        assert!(verdict.to_string().contains("size cap"), "{verdict}");
        assert!(verdict.downcast_ref::<ReportedShortfall>().is_some());

        let text = std::fs::read_to_string(&plan.path).unwrap();
        std::fs::remove_file(&plan.path).unwrap();
        let read = crate::capture::parse(&text, "stream").unwrap();
        // The records of the turn that reached the cap, the one after it
        // and the machine's state at the end are in the file all the same.
        assert_eq!(read.records.len() as u64, streamed.report.records_written);
        assert_eq!(read.stream.as_ref().unwrap().ended, Some(Ended::SizeCap));
        assert_eq!(
            read.dissector("scripted").unwrap().cut_short_by,
            Some(CutShortBy::SizeCap)
        );
        assert_eq!(read.records.last().unwrap().member, crate::soak::MEMBER);
    }

    #[tokio::test]
    async fn a_run_ended_by_the_file_it_was_told_to_end_on_did_what_it_was_asked() {
        let bounds = bounds(0);
        let budget = bounds.working_time();
        let plan = stream_plan("until-file", 0);
        let mut dissector = windowed(&bounds, 30_000);
        let window = std::sync::Arc::clone(&bounds.window);
        let ((), streamed) = tokio::join!(
            async {
                tokio::time::sleep(std::time::Duration::from_millis(40)).await;
                window.cut_short(CutShortBy::UntilFile);
            },
            stream_within("dsisee", &mut dissector, &budget, &plan)
        );
        let streamed = streamed.unwrap();
        assert_eq!(streamed.report.ended, Ended::UntilFile);
        assert!(
            streamed
                .report
                .to_text()
                .contains("the file named with --until-file appeared")
        );
        // It is no failure and no interrupt: The run ended as asked.
        assert!(streamed.taken.verdict().is_ok());
        let note = streamed.taken.cut_short_note().unwrap();
        assert!(note.contains("as it was asked to"), "{note}");

        let text = std::fs::read_to_string(&plan.path).unwrap();
        std::fs::remove_file(&plan.path).unwrap();
        let read = crate::capture::parse(&text, "stream").unwrap();
        assert_eq!(read.stream.as_ref().unwrap().ended, Some(Ended::UntilFile));
        let listed = read.dissector("scripted").unwrap();
        assert_eq!(listed.cut_short_by, Some(CutShortBy::UntilFile));
        // It handed back what it had, and keeps the status it returned with.
        assert_eq!(listed.status, OutcomeStatus::Ran);
        assert_eq!(listed.record_count, 2);
    }

    #[tokio::test]
    async fn a_run_that_is_killed_leaves_what_it_had_written() {
        let bounds = bounds(0);
        let plan = stream_plan("killed", 0);
        let written = {
            let budget = bounds.working_time();
            let mut dissector = turns(&bounds, 1_000_000);
            // Dropped where it stands, which is as near as a test comes to a
            // kill: No closing line is written.
            let run = stream_within("dsisee", &mut dissector, &budget, &plan);
            let _ = tokio::time::timeout(std::time::Duration::from_millis(60), run).await;
            std::fs::read_to_string(&plan.path).unwrap()
        };
        std::fs::remove_file(&plan.path).unwrap();
        let read = crate::capture::parse(&written, "stream").unwrap();
        assert!(read.records.len() > 3);
        let note = read.stream.unwrap();
        assert!(!note.closed);
        assert_eq!(note.ended, None);
        assert!(read.dissectors.is_empty());
    }

    #[tokio::test]
    async fn a_window_longer_than_the_time_limit_runs_to_its_end() {
        // The witness that asked for 75 seconds under a limit of 30, scaled
        // down: A window of 1.6 seconds under a limit of one.
        let bounds = bounds(1);
        let budget = bounds.working_time();
        let taken = capture_within("dsisee", &mut windowed(&bounds, 1_600), &budget).await;
        assert!(taken.complete());
        assert!(taken.verdict().is_ok());
        assert!(taken.cut_short_note().is_none());
        assert_eq!(taken.capture.records.len(), 2);
        assert_eq!(taken.capture.dissectors[0].status, OutcomeStatus::Ran);
        assert_eq!(taken.capture.dissectors[0].cut_short_by, None);
    }

    #[tokio::test]
    async fn a_dissector_that_is_cut_short_hands_back_what_it_had() {
        let bounds = bounds(0);
        let budget = bounds.working_time();
        let mut dissector = windowed(&bounds, 60_000);
        let cut = async {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            bounds.window.cut_short(CutShortBy::Interrupted);
        };
        let (taken, ()) = tokio::join!(capture_within("dsisee", &mut dissector, &budget), cut);
        assert!(!taken.complete());
        assert_eq!(taken.capture.records.len(), 2);
        let outcome = &taken.capture.dissectors[0];
        assert_eq!(outcome.status, OutcomeStatus::Ran);
        assert_eq!(outcome.record_count, 2);
        assert_eq!(outcome.cut_short_by, Some(CutShortBy::Interrupted));
        assert!(taken.cut_short_note().unwrap().contains("SIGINT"));
        let error = taken.verdict().unwrap_err();
        assert!(error.downcast_ref::<Interrupted>().is_some());
        let json = serde_json::to_value(&taken.capture).unwrap();
        assert_eq!(json["dissectors"][0]["cut_short_by"], "interrupted");
    }

    #[tokio::test]
    async fn the_time_limit_cuts_a_dissector_that_works_too_long_and_keeps_its_records() {
        // A minute of work that is no requested window runs into the limit.
        let bounds = bounds(1);
        let budget = bounds.working_time();
        let mut dissector = windowed(&bounds, 60_000);
        dissector.working = true;
        let taken = capture_within("dsisee", &mut dissector, &budget).await;
        assert_eq!(taken.capture.records.len(), 2);
        assert_eq!(
            taken.capture.dissectors[0].cut_short_by,
            Some(CutShortBy::CommandTimeLimit)
        );
        let error = taken.verdict().unwrap_err();
        let short = error.downcast_ref::<ReportedShortfall>().unwrap();
        assert_eq!(short.0.kind, FaultKind::TimedOut);
    }

    #[tokio::test]
    async fn a_dissector_that_ignores_the_request_to_stop_is_dropped_and_listed() {
        let bounds = bounds(1);
        let budget = bounds.working_time();
        let mut dissector = windowed(&bounds, 60_000);
        dissector.stubborn = true;
        let taken = capture_within("dsisee", &mut dissector, &budget).await;
        assert!(taken.capture.records.is_empty());
        let outcome = &taken.capture.dissectors[0];
        assert_eq!(outcome.status, OutcomeStatus::TimedOut);
        assert_eq!(outcome.cut_short_by, Some(CutShortBy::CommandTimeLimit));
        let detail = outcome.detail.as_deref().unwrap();
        assert!(detail.contains("handed nothing back"), "{detail}");
        assert!(taken.verdict().is_err());
        // It is still a capture to write, and not the dissector's own fault.
        assert!(taken.or_fault().is_ok());
    }

    #[tokio::test]
    async fn a_fault_keeps_the_records_gathered_before_it() {
        let bounds = bounds(0);
        let budget = bounds.working_time();
        let mut dissector = windowed(&bounds, 0);
        dissector.short_after = true;
        let taken = capture_within("dsido", &mut dissector, &budget).await;
        assert_eq!(taken.capture.records.len(), 2);
        let outcome = &taken.capture.dissectors[0];
        assert_eq!(outcome.status, OutcomeStatus::Refused);
        assert_eq!(outcome.record_count, 2);
        assert_eq!(outcome.detail.as_deref(), Some("declined midway"));
        assert_eq!(outcome.cut_short_by, None);
        assert!(taken.cut_short_note().unwrap().contains("declined midway"));
        let error = taken.verdict().unwrap_err();
        assert_eq!(
            error.downcast_ref::<ReportedShortfall>().unwrap().0.kind,
            FaultKind::Refused
        );

        assert!(taken.or_fault().is_ok());

        // A fault with nothing recorded ends a watching command, as it always
        // did, and is still an outcome in the capture for one that drives.
        let nothing = capture_within(
            "dsisee",
            &mut scripted(Err(Fault::not_available("no display"))),
            &budget,
        )
        .await;
        assert_eq!(
            nothing.capture.dissectors[0].status,
            OutcomeStatus::NotAvailable
        );
        let fault = nothing.or_fault().err().unwrap();
        assert_eq!(fault.kind, FaultKind::NotAvailable);
    }

    fn scripted(answer: Result<usize, Fault>) -> Scripted {
        Scripted {
            descriptor: Descriptor {
                mechanism_id: "scripted",
                function: "session",
                transport: "host",
                observability: "polled",
                finding_prefix: "test.scripted",
                gates: Gates::NONE,
            },
            answer,
        }
    }

    #[tokio::test]
    async fn a_capture_lists_every_dissector_with_its_outcome_and_how_long_it_took() {
        let mut observation = Observation::begin("dsisee");
        assert!(observation.run(&mut scripted(Ok(2))).await.is_ok());
        let fault = observation
            .run(&mut scripted(Err(Fault::timed_out("no answer"))))
            .await
            .unwrap_err();
        assert_eq!(fault.kind, FaultKind::TimedOut);
        observation.not_run(
            &scripted(Ok(0)).descriptor,
            OutcomeStatus::Skipped,
            "a gate is closed".to_owned(),
        );
        let capture = observation.close();

        assert_eq!(capture.schema_version, "v1");
        assert_eq!(capture.tool, "dsisee");
        assert_eq!(capture.records.len(), 2);
        let statuses: Vec<OutcomeStatus> = capture.dissectors.iter().map(|d| d.status).collect();
        assert_eq!(
            statuses,
            [
                OutcomeStatus::Ran,
                OutcomeStatus::TimedOut,
                OutcomeStatus::Skipped
            ]
        );
        assert_eq!(capture.dissectors[0].record_count, 2);
        assert_eq!(capture.dissectors[1].detail.as_deref(), Some("no answer"));
        // A dissector that was started has a length; one that was not has none.
        assert!(
            capture.dissectors[0]
                .took
                .as_ref()
                .unwrap()
                .elapsed_ns()
                .is_some()
        );
        assert!(capture.dissectors[1].took.is_some());
        assert!(capture.dissectors[2].took.is_none());
        assert!(capture.environment.is_some());
        assert!(capture.window.elapsed_ns().is_some());
        assert!(!capture.window.spans_two_clocks);

        let json = serde_json::to_value(&capture).unwrap();
        assert!(json["clock"].get("machine_id").is_some());
        assert!(json["clock"].get("boot_id").is_some());
        assert_eq!(json["window"]["start"]["clock"], "instrument_arrival");
        assert_eq!(json["dissectors"][1]["status"], "timed_out");
        assert_eq!(json["dissectors"][0]["gates"]["permission_dialog"], false);
        assert!(json["instrument"].get("process_cpu_ns").is_some());
        // No dissector here read a buffer's pixels, and the header says so.
        assert_eq!(json["instrument"]["pixel_reading"]["on"], false);
        assert_eq!(json["instrument"]["pixel_reading"]["buffers_searched"], 0);
    }

    #[tokio::test]
    async fn a_single_dissector_command_ends_with_its_dissectors_fault() {
        let fault = capture_from("dsisee", &mut scripted(Err(Fault::refused("declined"))))
            .await
            .unwrap_err();
        assert_eq!(fault.kind, FaultKind::Refused);

        let capture = capture_from("dsisee", &mut scripted(Ok(1))).await.unwrap();
        assert_eq!(capture.dissectors.len(), 1);
        assert_eq!(capture.records.len(), 1);
    }

    #[test]
    fn every_fault_kind_has_its_own_status() {
        assert_eq!(
            OutcomeStatus::from(FaultKind::NotAvailable),
            OutcomeStatus::NotAvailable
        );
        assert_eq!(
            OutcomeStatus::from(FaultKind::Refused),
            OutcomeStatus::Refused
        );
        assert_eq!(
            OutcomeStatus::from(FaultKind::Failed),
            OutcomeStatus::Failed
        );
        assert_eq!(
            OutcomeStatus::from(FaultKind::TimedOut),
            OutcomeStatus::TimedOut
        );
    }
}
