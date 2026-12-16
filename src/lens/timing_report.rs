//! Every duration a capture supports, in one form.
//!
//! Each line is a distribution: count, minimum, median, 95th and 99th
//! percentile, maximum and jitter, with the clock its stamps were read from
//! and whether it was measured or estimated. A line with a count of one is a
//! single measured length, shown in the same form so that every line reads the
//! same way.
//!
//! Two things are refused, and said. A duration is never computed across two
//! clocks: the pair is listed under what was refused, with the clocks. And
//! captures are pooled only when they name the same machine and the same boot,
//! since nothing else says their clocks are one clock.

use std::fmt::{self, Write};

use serde::Serialize;

use super::frame_timing::{self, CursorFramesFit, FrameProtocol};
use super::{
    audio_loop, cast_cursor, cast_timing, clipboard, cycle_timing, eis_lifecycle, glass, injection,
    intervals, machine_cost, outputs, restore_token, virtual_monitor,
};
use crate::capture::Capture;
use crate::record::Native;
use crate::timing::{ClockIdentity, ClockSource, Distribution, MeasuredDuration, OneClock, Stamp};

/// How a figure was arrived at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Basis {
    /// The difference of two stamps on one clock, or a clock's own reading.
    Measured,
    /// Derived from another figure, and not counted or timed itself, or a
    /// length the system under observation reported about itself.
    Estimated,
}

/// One duration or set of durations.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct DurationLine {
    pub name: String,
    pub count: usize,
    pub min_ns: u64,
    pub median_ns: u64,
    pub p95_ns: u64,
    pub p99_ns: u64,
    pub max_ns: u64,
    pub jitter_ns: f64,
    pub clock: ClockSource,
    pub basis: Basis,
    /// The time is a person's: how long somebody took to answer a dialog. It
    /// says nothing about the stack and belongs in no latency figure.
    pub waits_for_person: bool,
    pub about: &'static str,
    /// For a figure between a time of the compositor's and an arrival of the
    /// instrument's: The check by which the two are one clock, and the same
    /// in words. Absent for every figure whose stamps carry one clock name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub one_clock: Option<OneClock>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rests_on: Option<String>,
    /// Times of the compositor's that this figure left out, since they
    /// cannot be on the clock they are said to be on. Absent when none was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left_out: Option<LeftOut>,
}

/// Times a figure left out by `timing::OneClock::NOT_AFTER_ARRIVAL`, and
/// why, in the rule's words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct LeftOut {
    pub count: usize,
    pub reason: String,
}

impl LeftOut {
    pub(crate) fn of(count: usize) -> Option<Self> {
        (count > 0).then(|| Self {
            count,
            reason: OneClock::left_out(count),
        })
    }
}

/// A rate derived from a duration line.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct RateLine {
    pub name: &'static str,
    pub per_second: f64,
    pub basis: Basis,
    /// The duration line whose median the rate is one second divided by.
    pub derived_from: &'static str,
    pub about: &'static str,
}

/// A duration that was not computed, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Refusal {
    pub name: String,
    pub reason: String,
}

/// One of the captures a report was made from.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Source {
    #[serde(rename = "source")]
    pub name: String,
    pub tool: String,
    pub tool_version: String,
    pub records: usize,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct TimingReport {
    /// The clock every capture in the report names.
    pub clock: ClockIdentity,
    pub captures: Vec<Source>,
    pub durations: Vec<DurationLine>,
    pub rates: Vec<RateLine>,
    pub refused: Vec<Refusal>,
    /// What the machine and the compositor's process spent while
    /// each capture was taken, for each capture whose `machine_state` records
    /// hold the counters. Counters, and no lengths of time: They are in no
    /// line above and are never pooled across captures.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub machine: Vec<MachineOver>,
    /// What each capture of a screen cast recorded of its stream's
    /// negotiation: The format and the buffers' layout, each `Format` it was
    /// handed, and the states it entered. Figures of time are above; these
    /// are what the figures are of.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub streams: Vec<StreamSeen>,
}

/// How one capture's screen cast stream was negotiated, as the capture's
/// records say it.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct StreamSeen {
    pub source: String,
    pub node_id: Option<u64>,
    pub states: Vec<String>,
    pub negotiation: Option<cast_timing::Negotiation>,
    pub format_history: Vec<cast_timing::FormatStep>,
    pub renegotiations: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub held: Vec<cast_timing::BuffersHeld>,
}

/// The streams of a set of captures that recorded any of a screen cast's
/// negotiation.
fn streams_of(captures: &[(String, Capture)]) -> Vec<StreamSeen> {
    captures
        .iter()
        .filter_map(|(source, capture)| {
            let cast = cast_timing::summarize(&capture.records);
            if cast.states.is_empty() && cast.format_history.is_empty() && cast.buffers == 0 {
                return None;
            }
            Some(StreamSeen {
                source: source.clone(),
                node_id: cast.node_id,
                states: cast.states,
                negotiation: cast.negotiation,
                format_history: cast.format_history,
                renegotiations: cast.renegotiations,
                held: cast.held,
            })
        })
        .collect()
}

/// What one capture's readings of the machine's state say was spent.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct MachineOver {
    /// The capture, by the name it was read under.
    pub source: String,
    #[serde(flatten)]
    pub spent: machine_cost::Spent,
    /// What the compositor spent for each captured frame, against a quiet
    /// window taken before the run. Present for a capture that was asked for
    /// one (`dsisee capture observe --quiet-reference`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub per_frame: Option<machine_cost::FrameCost>,
}

/// Why two captures are not pooled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClockMismatch {
    pub reason: String,
}

impl fmt::Display for ClockMismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "these captures are not combined: {}. Times from two machines or two boots are \
             readings of different clocks. Run `dsitell timing` on each capture by itself.",
            self.reason
        )
    }
}

impl std::error::Error for ClockMismatch {}

/// The lengths gathered under one name, before they are summarized.
struct Series {
    name: String,
    clock: ClockSource,
    waits_for_person: bool,
    /// Whether the lengths were measured here or are another's figures.
    basis: Basis,
    about: &'static str,
    lengths_ns: Vec<u64>,
    /// The check the lengths rest on, when their stamps carry two clock
    /// names that were checked to be one clock.
    one_clock: Option<OneClock>,
}

#[derive(Default)]
struct Gathered {
    series: Vec<Series>,
    refused: Vec<Refusal>,
    /// Times each figure left out by `OneClock::NOT_AFTER_ARRIVAL`, by name.
    left_out: Vec<(String, usize)>,
}

impl Gathered {
    fn series(&mut self, name: &str, clock: ClockSource, about: &'static str) -> &mut Series {
        let position = self.series.iter().position(|s| s.name == name);
        let index = position.unwrap_or_else(|| {
            self.series.push(Series {
                name: name.to_owned(),
                clock,
                waits_for_person: false,
                basis: Basis::Measured,
                about,
                lengths_ns: Vec::new(),
                one_clock: None,
            });
            self.series.len() - 1
        });
        &mut self.series[index]
    }

    fn refuse(&mut self, name: &str, reason: String) {
        let refusal = Refusal {
            name: name.to_owned(),
            reason,
        };
        if !self.refused.contains(&refusal) {
            self.refused.push(refusal);
        }
    }

    /// Add one span. A span across two clocks has no length and is refused; a
    /// span on a clock other than the one its series already uses is refused
    /// too, since pooling them would mix clocks one step removed. A span
    /// whose two clock names were checked to be one clock is kept with its
    /// check, and never pooled with spans that have none.
    fn add(&mut self, name: &str, about: &'static str, span: &MeasuredDuration) -> Option<u64> {
        self.add_or_refuse(name, about, span, None)
    }

    /// As `add`, with why a span's two clocks were not taken for one, which
    /// its refusal then says.
    fn add_or_refuse(
        &mut self,
        name: &str,
        about: &'static str,
        span: &MeasuredDuration,
        not_one_clock: Option<&str>,
    ) -> Option<u64> {
        if span.spans_two_clocks {
            let mut reason = two_clock_reason(&span.start, &span.end);
            if let Some(why) = not_one_clock {
                reason.push_str(&OneClock::not_taken(why));
            }
            self.refuse(name, reason);
            return None;
        }
        let length = span.elapsed_ns()?;
        let fresh = !self.series.iter().any(|known| known.name == name);
        let series = self.series(name, span.start.clock, about);
        if fresh {
            series.one_clock = span.one_clock;
        }
        if series.one_clock != span.one_clock {
            self.refuse(
                name,
                "one span rests on a check that two clocks are one and another does not".to_owned(),
            );
            return None;
        }
        if series.clock != span.start.clock {
            let reason = format!(
                "one span is on the {} clock and the series is on the {} clock",
                span.start.clock.label(),
                series.clock.label()
            );
            self.refuse(name, reason);
            return None;
        }
        series.lengths_ns.push(length);
        Some(length)
    }

    fn add_all(&mut self, name: &str, about: &'static str, spans: &[MeasuredDuration]) {
        for span in spans {
            self.add(name, about, span);
        }
    }

    /// Count times a figure left out, since they cannot be on the clock they
    /// are said to be on.
    fn leave_out(&mut self, name: &str, count: usize) {
        if count == 0 {
            return;
        }
        match self.left_out.iter_mut().find(|(known, _)| known == name) {
            Some((_, total)) => *total += count,
            None => self.left_out.push((name.to_owned(), count)),
        }
    }

    fn left_out_of(&self, name: &str) -> usize {
        self.left_out
            .iter()
            .find(|(known, _)| known == name)
            .map_or(0, |(_, count)| *count)
    }

    /// The lines of every series that has a length, each with what it left
    /// out, and what was refused. A figure every time of which was left out
    /// has no line, and says so where a reader looks for what was not
    /// computed.
    fn into_lines(mut self) -> (Vec<DurationLine>, Vec<Refusal>) {
        let durations: Vec<DurationLine> = self
            .series
            .iter()
            .filter_map(|series| {
                let d = Distribution::of_lengths(&series.lengths_ns)?;
                Some(DurationLine {
                    name: series.name.clone(),
                    count: d.count,
                    min_ns: d.min_ns,
                    median_ns: d.median_ns,
                    p95_ns: d.p95_ns,
                    p99_ns: d.p99_ns,
                    max_ns: d.max_ns,
                    jitter_ns: d.jitter_ns,
                    clock: series.clock,
                    basis: series.basis,
                    waits_for_person: series.waits_for_person,
                    about: series.about,
                    one_clock: series.one_clock,
                    rests_on: series.one_clock.map(OneClock::basis),
                    left_out: LeftOut::of(self.left_out_of(&series.name)),
                })
            })
            .collect();
        for (name, count) in self.left_out.clone() {
            if !durations.iter().any(|line| line.name == name) {
                self.refuse(
                    &name,
                    format!(
                        "{}, and no length was left to compute it from",
                        OneClock::left_out(count)
                    ),
                );
            }
        }
        (durations, self.refused)
    }
}

fn two_clock_reason(start: &Stamp, end: &Stamp) -> String {
    format!(
        "its start (`{}`) is on the {} clock and its end (`{}`) on the {} clock, and a duration \
         across two clocks is not computed",
        start.role,
        start.clock.label(),
        end.role,
        end.clock.label()
    )
}

const ABOUT_WINDOW: &str = "the whole capture, from the instrument starting to observe until it \
                            stopped: what the capture cost in elapsed time";
const ABOUT_CPU: &str = "CPU time the instrument's own process had used when the capture closed; \
                         programs it ran are not counted";
const ABOUT_DISSECTOR: &str = "from one dissector being started until it returned";
const ABOUT_PHASE: &str = "one step of opening the libei connection through the portal";
const ABOUT_DIALOG: &str = "the step that waited for a person to answer the permission dialog";
const ABOUT_START_WITH_TOKEN: &str = "Start of a session that sent a restore token, which the \
                                      portal may answer without asking a person; whether it did \
                                      is judged in the health summary (PORTAL-009, PORTAL-010)";

/// What the name of a session's `Start` ends in when the session sent a
/// restore token. A `start` with no such ending went through the dialog.
pub(crate) const WITH_TOKEN: &str = "_with_token";
const ABOUT_WORKING: &str = "the steps of opening the libei connection that did not wait for a \
                             person, added up";
const ABOUT_ACTIVATION: &str = "from the instrument asking D-Bus to start the portal \
                                (--wake-portal or --wake-services) until D-Bus answered";
const ABOUT_SERVICE_ACTIVATION: &str = "from the instrument asking D-Bus to start a desktop's \
                                        display configuration service (--wake-services) until \
                                        D-Bus answered";
const ABOUT_SEAT: &str = "from the end of the libei handshake to the compositor announcing \
                          the first seat";
const ABOUT_FIRST_DEVICE: &str = "from the end of the libei handshake to the compositor \
                                  announcing the first device";
const ABOUT_FIRST_RESUME: &str = "from the end of the libei handshake to the compositor \
                                  resuming the first device, which is when input can first be \
                                  sent";
const ABOUT_REQUEST_TO_READY: &str = "from a capture request to that frame's ready event";
const ABOUT_READY_INTERVAL: &str = "between successive ready events";
const ABOUT_OUTPUT_REQUEST_TO_READY: &str = "from a capture request to that frame's ready event, \
                                             for the frames of the one output named in brackets";
/// What the two figures of a cursor's own session are. When a frame of a
/// cursor becomes ready is the compositor's to decide, so each is worded by
/// what the capture's frames fit (`frame_timing::CursorFramesFit`).
fn about_cursor_request_to_ready(fit: CursorFramesFit) -> &'static str {
    match fit {
        CursorFramesFit::ReadyOnChange => {
            "from a request for the cursor's image to its ready event. No frame held the bytes \
             of the frame before, which fits a compositor that makes a frame ready when the \
             image changes: The time to the next change, and no latency"
        }
        CursorFramesFit::AnsweredWithoutChange => {
            "from a request for the cursor's image to its ready event. Frames held the bytes of \
             the frame before, which fits a compositor that does not wait for the image to \
             change: Its time to answer a request"
        }
        CursorFramesFit::NotTold => {
            "from a request for the cursor's image to its ready event. The capture does not \
             tell whether the compositor waits for the image to change, so this is read as \
             neither a latency nor a time between changes"
        }
    }
}

fn about_cursor_ready_interval(fit: CursorFramesFit) -> &'static str {
    match fit {
        CursorFramesFit::ReadyOnChange => {
            "between successive ready events of the cursor's own session. No frame held the \
             bytes of the frame before, which fits the time between changes of its image"
        }
        CursorFramesFit::AnsweredWithoutChange => {
            "between successive ready events of the cursor's own session. Frames held the bytes \
             of the frame before, so this is the pace of the instrument's own request loop and \
             not of the image's changes"
        }
        CursorFramesFit::NotTold => {
            "between successive ready events of the cursor's own session. The capture does not \
             tell whether that is between changes of its image"
        }
    }
}
const ABOUT_PRESENTATION: &str = "between successive presentation times the compositor gave";
const ABOUT_DRIVER: &str = "between successive signals of the busiest PipeWire driver";
const ABOUT_WAKE: &str = "the busiest PipeWire follower, from being signaled to waking";
const ABOUT_WORK: &str = "the busiest PipeWire follower, from waking to finishing";

const ABOUT_PRESENTATION_TO_READY: &str = "from a frame's presentation time to its ready event";
const ABOUT_CAST_PHASE: &str = "one step of opening the screen cast session through the portal";
const ABOUT_CAST_WORKING: &str = "the steps of opening the screen cast session that did not wait \
                                  for a person, added up";
const ABOUT_FIRST_BUFFER: &str = "from the portal answering Start to the first buffer of the \
                                  screen cast arriving";
const ABOUT_BUFFER_INTERVAL: &str = "between successive buffers of the screen cast, as they \
                                     arrived";
const ABOUT_PTS_INTERVAL: &str = "between the pts values the producer stamped successive buffers \
                                  of the screen cast with";
const ABOUT_PTS_TO_ARRIVAL: &str = "a frame's age when the instrument had it: From a buffer's pts, \
     read as a time on the clock the compositor named for its presentation times, to its arrival";

const ABOUT_INJECT_PHASE: &str = "one step of opening the libei connection dsido injected \
                                  through";
const ABOUT_INJECT_WORKING: &str = "the steps of opening that connection that did not wait for \
                                    a person, added up";
const ABOUT_CAPTURE_PHASE: &str = "one step of opening the InputCapture session through the \
                                   portal";
const ABOUT_CAPTURE_WORKING: &str = "the steps of opening the InputCapture session that did not \
                                     wait for a person, added up";
const ABOUT_REQUEST_TO_SENT: &str = "from an injected step being requested to its having been \
                                     written, on this route";

const DRIVER_INTERVAL: &str = "pipewire.driver.signal_interval";

/// A portal session a dissector opened, for the lines of its steps.
struct PortalOpen {
    mechanism_id: &'static str,
    /// What the lines are named under, as in `eis.open.create_session`.
    prefix: &'static str,
    about_phase: &'static str,
    about_working: &'static str,
}

const LIBEI_OPEN: PortalOpen = PortalOpen {
    mechanism_id: "eis",
    prefix: "eis.open",
    about_phase: ABOUT_PHASE,
    about_working: ABOUT_WORKING,
};

const SCREEN_CAST_OPEN: PortalOpen = PortalOpen {
    mechanism_id: cast_timing::MECHANISM_ID,
    prefix: cast_timing::OPEN_PREFIX,
    about_phase: ABOUT_CAST_PHASE,
    about_working: ABOUT_CAST_WORKING,
};

const INJECT_EIS_OPEN: PortalOpen = PortalOpen {
    mechanism_id: "inject-eis",
    prefix: "inject_eis.open",
    about_phase: ABOUT_INJECT_PHASE,
    about_working: ABOUT_INJECT_WORKING,
};

const INPUT_CAPTURE_OPEN: PortalOpen = PortalOpen {
    mechanism_id: "input-capture",
    prefix: "input_capture.open",
    about_phase: ABOUT_CAPTURE_PHASE,
    about_working: ABOUT_CAPTURE_WORKING,
};

/// The injected steps of a capture `dsido` wrote: For each route, the time
/// from a step being requested to its having been written. Each route has a
/// name of its own, so steps that went through two routes are never pooled.
fn gather_injection(capture: &Capture, gathered: &mut Gathered) {
    for step in injection::steps(&capture.records) {
        let Some(span) = injection::request_to_sent(step) else {
            continue;
        };
        let name = format!(
            "{}.{}",
            step.mechanism_id.replace('-', "_"),
            injection::REQUEST_TO_SENT
        );
        gathered.add(&name, ABOUT_REQUEST_TO_SENT, &span);
    }
}

/// The steps of opening a portal session: Each by name, the dialog wait kept
/// apart, and the working steps added up.
///
/// A session that sent a restore token has its `Start` under a name of its
/// own, `start_with_token`, so that it is never pooled with a `Start` a
/// person answered. It is marked as a person's time only when it is judged
/// to have shown the dialog after all. It is never added to the working
/// total, whose steps are the ones the instrument did not count as a wait.
fn gather_portal_open(capture: &Capture, open: &PortalOpen, gathered: &mut Gathered) {
    let token =
        restore_token::token_use(&capture.records, open.mechanism_id).filter(|token| token.sent);
    let mut working_ns: Option<u64> = None;
    for record in capture
        .records
        .iter()
        .filter(|r| r.mechanism_id == open.mechanism_id && r.member.starts_with("portal_"))
    {
        let (Some(start), Some(end)) = (record.stamp("phase_start"), record.stamp("phase_end"))
        else {
            continue;
        };
        let span = MeasuredDuration::between(start.clone(), end.clone());
        let phase = record
            .field("phase")
            .and_then(Native::as_str)
            .unwrap_or(&record.member);
        let awaits_person = matches!(record.field("awaits_person"), Some(Native::Bool(true)));
        let with_token = token.as_ref().filter(|_| awaits_person);
        let name = match with_token {
            Some(_) => format!("{}.{phase}{WITH_TOKEN}", open.prefix),
            None => format!("{}.{phase}", open.prefix),
        };
        let about = match (with_token, awaits_person) {
            (Some(_), _) => ABOUT_START_WITH_TOKEN,
            (None, true) => ABOUT_DIALOG,
            (None, false) => open.about_phase,
        };
        let length = gathered.add(&name, about, &span);
        if awaits_person {
            gathered
                .series(&name, span.start.clock, about)
                .waits_for_person = with_token.is_none_or(|token| !token.dialog.token_accepted());
        } else if let Some(length) = length {
            working_ns = Some(working_ns.unwrap_or(0) + length);
        }
    }
    if let Some(total) = working_ns {
        gathered
            .series(
                &format!("{}.working_total", open.prefix),
                ClockSource::InstrumentArrival,
                open.about_working,
            )
            .lengths_ns
            .push(total);
    }
}

/// The buffers of a screen cast through the portal: By arrival on the
/// instrument's clock, by `pts` on the producer's, and how long after the
/// portal answered `Start` the first one came.
fn gather_cast(capture: &Capture, gathered: &mut Gathered) {
    let cast = cast_timing::series(&capture.records);
    if let Some(first) = &cast.start_to_first_buffer {
        gathered.add(
            cast_timing::START_TO_FIRST_BUFFER,
            ABOUT_FIRST_BUFFER,
            first,
        );
    }
    gathered.add_all(
        cast_timing::BUFFER_INTERVAL,
        ABOUT_BUFFER_INTERVAL,
        &intervals::successive(&cast.arrival),
    );
    gathered.add_all(
        cast_timing::PTS_INTERVAL,
        ABOUT_PTS_INTERVAL,
        &intervals::successive(&cast.pts),
    );
    gather_frame_age(capture, gathered);
}

/// How long after the producer's time for a frame the buffer arrived, which
/// is the frame's age when the instrument had it. The `pts` names no clock
/// and the arrival is on the instrument's, so the two are set against each
/// other only where the capture holds the clock the compositor named for its
/// presentation times and that is the clock the instrument stamps with, on
/// one machine and boot (`OneClock`), and a `pts` later than its buffer's
/// arrival, which a time on that clock cannot be, is left out and counted.
/// Otherwise the figure is asked for and refused here, with why, where the
/// reader can see that it was.
fn gather_frame_age(capture: &Capture, gathered: &mut Gathered) {
    let pairs = cast_timing::pts_and_arrival(&capture.records);
    let named = cast_timing::presentation_clock_named(&capture.records);
    let check = OneClock::check(named, &capture.clock, None);
    let Ok(check) = check else {
        if let Some((pts, arrived)) = pairs.first() {
            let across = MeasuredDuration::between((*pts).clone(), (*arrived).clone());
            gathered.add_or_refuse(
                cast_timing::PTS_TO_ARRIVAL,
                ABOUT_PTS_TO_ARRIVAL,
                &across,
                check.err().as_deref(),
            );
        }
        return;
    };
    let mut left_out = 0;
    for (pts, arrived) in pairs {
        if !OneClock::could_be_monotonic(pts.value_ns, arrived.value_ns) {
            left_out += 1;
            continue;
        }
        // The producer's time is on the clock the compositor named, which
        // is the one the arrival was read from: Said by the stamp's name.
        let pts = Stamp {
            clock: ClockSource::KernelMonotonic,
            ..pts.clone()
        };
        let span = MeasuredDuration::on_one_clock(pts, arrived.clone(), check);
        gathered.add(cast_timing::PTS_TO_ARRIVAL, ABOUT_PTS_TO_ARRIVAL, &span);
    }
    gathered.leave_out(cast_timing::PTS_TO_ARRIVAL, left_out);
}

/// How long the bus took to start the portal, when the instrument asked it
/// to. The time is the instrument's doing and is shown as that.
fn gather_portal_activation(capture: &Capture, gathered: &mut Gathered) {
    for record in capture
        .records
        .iter()
        .filter(|r| r.mechanism_id == "portal" && r.member == "frontend_activation")
    {
        if let (Some(start), Some(end)) = (record.stamp("requested"), record.stamp("answered")) {
            gathered.add(
                "portal.frontend_activation",
                ABOUT_ACTIVATION,
                &MeasuredDuration::between(start.clone(), end.clone()),
            );
        }
    }
}

/// How long after the handshake a libei connection was given its seat, its
/// first device and its first resumed device. A capture in which one of them
/// never came has no line for it.
fn gather_libei_arrivals(capture: &Capture, gathered: &mut Gathered) {
    let of_eis = || capture.records.iter().filter(|r| r.mechanism_id == "eis");
    let Some(handshake_end) = of_eis()
        .find(|r| r.member == eis_lifecycle::HANDSHAKE_STEP)
        .and_then(|r| r.stamp("phase_end"))
    else {
        return;
    };
    for (member, name, about) in [
        (
            eis_lifecycle::SEAT_ADDED,
            "eis.handshake_to_seat",
            ABOUT_SEAT,
        ),
        (
            eis_lifecycle::DEVICE_ADDED,
            "eis.handshake_to_first_device",
            ABOUT_FIRST_DEVICE,
        ),
        (
            eis_lifecycle::DEVICE_RESUMED,
            "eis.handshake_to_first_resume",
            ABOUT_FIRST_RESUME,
        ),
    ] {
        let Some(arrived) = of_eis()
            .find(|r| r.member == member)
            .and_then(|r| r.stamp("observed"))
        else {
            continue;
        };
        gathered.add(
            name,
            about,
            &MeasuredDuration::between(handshake_end.clone(), arrived.clone()),
        );
    }
}

/// How long the bus took to start a display configuration service, when the
/// instrument asked it to. Each service has a line of its own.
fn gather_service_activation(capture: &Capture, gathered: &mut Gathered) {
    for (mechanism, name) in [
        (
            "mutter-display-config",
            "mutter_display_config.service_activation",
        ),
        ("kscreen", "kscreen.service_activation"),
    ] {
        for record in capture
            .records
            .iter()
            .filter(|r| r.mechanism_id == mechanism && r.member == "service_activation")
        {
            if let (Some(start), Some(end)) = (record.stamp("requested"), record.stamp("answered"))
            {
                gathered.add(
                    name,
                    ABOUT_SERVICE_ACTIVATION,
                    &MeasuredDuration::between(start.clone(), end.clone()),
                );
            }
        }
    }
}

/// The frames of one capture protocol. Each protocol has its own names, so
/// frames that came through two protocols are never pooled, and so has each
/// kind of buffer the instrument made other than shared memory
/// (`frame_timing::buffers_infix`), so frames copied into DMA-BUFs are never
/// pooled or compared with frames copied into shared memory.
fn gather_frames(capture: &Capture, protocol: &FrameProtocol, gathered: &mut Gathered) {
    let frames = frame_timing::series(&capture.records, protocol);
    let infix = frame_timing::buffers_infix(&capture.records, protocol);
    let named = |name: &str| frame_timing::figure_named(name, infix.as_deref());
    // When a frame of a cursor's own session becomes ready is the
    // compositor's to decide, so its two figures are worded by what the
    // capture's frames fit.
    let of_cursor = !protocol.member_prefix.is_empty();
    let fit = CursorFramesFit::of_records(&capture.records);
    gathered.add_all(
        &named(protocol.request_to_ready),
        if of_cursor {
            about_cursor_request_to_ready(fit)
        } else {
            ABOUT_REQUEST_TO_READY
        },
        &frames.request_to_ready,
    );
    gathered.add_all(
        &named(protocol.ready_interval),
        if of_cursor {
            about_cursor_ready_interval(fit)
        } else {
            ABOUT_READY_INTERVAL
        },
        &intervals::successive(&frames.ready),
    );
    gathered.add_all(
        &named(protocol.presentation_interval),
        ABOUT_PRESENTATION,
        &intervals::successive_kept(&frames.presentation),
    );
    gathered.leave_out(
        &named(protocol.presentation_interval),
        frames.presentation_left_out.len(),
    );
    // Where frames of several outputs were taken, each output's own figure
    // beside the one of them all, so that two monitors that differ are seen
    // to. One output needs no second line.
    let outputs = frame_timing::by_output(&capture.records, protocol);
    if outputs.len() > 1 {
        for output in &outputs {
            gathered.add_all(
                &format!("{}[{}]", named(protocol.request_to_ready), output.label()),
                ABOUT_OUTPUT_REQUEST_TO_READY,
                &output.request_to_ready,
            );
        }
    }
    // The figure a reader would want next is how long after presentation a
    // frame was ready. Its two stamps are on two clocks, so it is asked for
    // and refused here, where the reader can see that it was.
    let first_presented = frames.presentation.iter().flatten().next();
    if let (Some(presented), Some(ready)) = (first_presented, frames.ready.first()) {
        let across = MeasuredDuration::between((*presented).clone(), (*ready).clone());
        gathered.add(
            &named(protocol.presentation_to_ready),
            ABOUT_PRESENTATION_TO_READY,
            &across,
        );
    }
}

fn gather(capture: &Capture, gathered: &mut Gathered) {
    gathered.add("capture.window", ABOUT_WINDOW, &capture.window);
    if let Some(cpu_ns) = capture.instrument.as_ref().and_then(|i| i.process_cpu_ns) {
        gathered
            .series(
                "instrument.process_cpu",
                ClockSource::ProcessCpuTime,
                ABOUT_CPU,
            )
            .lengths_ns
            .push(cpu_ns);
    }
    for dissector in &capture.dissectors {
        if let Some(took) = &dissector.took {
            gathered.add(
                &format!("dissector.{}", dissector.mechanism_id),
                ABOUT_DISSECTOR,
                took,
            );
        }
    }
    gather_portal_activation(capture, gathered);
    gather_service_activation(capture, gathered);
    gather_libei_arrivals(capture, gathered);
    gather_portal_open(capture, &LIBEI_OPEN, gathered);
    for protocol in &frame_timing::PROTOCOLS {
        gather_frames(capture, protocol, gathered);
    }
    gather_portal_open(capture, &SCREEN_CAST_OPEN, gathered);
    gather_portal_open(capture, &INJECT_EIS_OPEN, gathered);
    gather_portal_open(capture, &INPUT_CAPTURE_OPEN, gathered);
    gather_injection(capture, gathered);
    gather_cast(capture, gathered);
    for series in cast_cursor::series(&capture.records) {
        gathered.add_all(series.name, series.about, &series.spans);
    }
    for series in virtual_monitor::series(&capture.records) {
        gathered.add_all(series.name, series.about, &series.spans);
    }
    for series in clipboard::read_series(&capture.records) {
        gathered.add_all(series.name, series.about, &series.spans);
    }
    let sends = clipboard::send_series(&capture.records);
    gathered.add_all(sends.name, sends.about, &sends.spans);
    gather_audio_streams(capture, gathered);
    // An animation's own schedule, and what reading each buffer's pixels
    // cost a capture that was asked to.
    for series in glass::animation_series(&capture.records)
        .into_iter()
        .chain(glass::read_cost_series(&capture.records))
    {
        gathered.add_all(&series.name, series.about, &series.spans);
        gathered.leave_out(&series.name, series.left_out);
    }

    let cycles = cycle_timing::series(&capture.records);
    gathered.add_all(
        DRIVER_INTERVAL,
        ABOUT_DRIVER,
        &cycles.driver_signal_interval,
    );
    gathered.add_all(
        "pipewire.follower.signal_to_awake",
        ABOUT_WAKE,
        &cycles.follower_signal_to_awake,
    );
    gathered.add_all(
        "pipewire.follower.awake_to_finish",
        ABOUT_WORK,
        &cycles.follower_awake_to_finish,
    );
}

/// The audio streams of one capture: The intervals between the buffers of
/// each, each series on its own clock, and the delay `PipeWire` reported for
/// each stream, which is listed as its figure and not as a measurement.
fn gather_audio_streams(capture: &Capture, gathered: &mut Gathered) {
    for series in audio_loop::stream_series(&capture.records) {
        gathered.add_all(series.name, series.about, &series.spans);
    }
    for reported in audio_loop::reported_delays(&capture.records) {
        if reported.lengths_ns.is_empty() {
            continue;
        }
        // The ticks are those of the stream's time report, whose clock is
        // the one PipeWire reports its cycles on.
        let series = gathered.series(reported.name, ClockSource::KernelMonotonic, reported.about);
        series.basis = Basis::Estimated;
        series.lengths_ns.extend(&reported.lengths_ns);
    }
}

/// The audio loop, when the captures hold both halves of it: The markers a
/// driver played and the markers a watcher heard. The captures share a
/// clock, which is checked before anything is gathered.
fn gather_audio_loop(captures: &[(String, Capture)], gathered: &mut Gathered) {
    let all: Vec<crate::record::Record> = captures
        .iter()
        .flat_map(|(_, capture)| capture.records.iter().cloned())
        .collect();
    if !all.iter().any(audio_loop::is_play) || !all.iter().any(audio_loop::is_monitor) {
        return;
    }
    let series = audio_loop::loop_series(&audio_loop::pair(&all, &all));
    gathered.add_all(series.name, series.about, &series.spans);
}

/// The clipboard's closed loop, when the captures hold both halves of it: A
/// driver's set and a watcher's reads. The captures share a clock, which is
/// checked before anything is gathered, so the set of one is paired with the
/// reads of another.
fn gather_clipboard_loop(captures: &[(String, Capture)], gathered: &mut Gathered) {
    let all: Vec<crate::record::Record> = captures
        .iter()
        .flat_map(|(_, capture)| capture.records.iter().cloned())
        .collect();
    if !all.iter().any(clipboard::is_set) {
        return;
    }
    let paired = clipboard::pair(&all, &all);
    for series in clipboard::loop_series(&paired) {
        gathered.add_all(series.name, series.about, &series.spans);
    }
}

/// Frames a window marked against the buffers a capture read them in, when
/// the captures hold both: From a commit, and from the input step that led
/// to it, to the captured buffer that shows the frame. The captures share a
/// clock, which is checked before anything is gathered. Each capture is kept
/// apart, since a frame's number and a buffer's index mean something only
/// inside the capture that holds them.
fn gather_glass(captures: &[(String, Capture)], gathered: &mut Gathered) {
    let each: Vec<glass::Taken<'_>> = captures
        .iter()
        .map(|(_, capture)| glass::Taken::of(capture))
        .collect();
    for series in glass::loop_series(&each) {
        gathered.leave_out(&series.name, series.left_out);
        for span in &series.spans {
            gathered.add_or_refuse(
                &series.name,
                series.about,
                span,
                series.not_one_clock.as_deref(),
            );
        }
    }
}

/// A pointer motion a driver requested against the cursor position a screen
/// cast's buffers carried, when the captures hold both. The captures share a
/// clock, which is checked before anything is gathered.
fn gather_cursor_motion(captures: &[(String, Capture)], gathered: &mut Gathered) {
    let all: Vec<crate::record::Record> = captures
        .iter()
        .flat_map(|(_, capture)| capture.records.iter().cloned())
        .collect();
    if let Some(series) = cast_cursor::series_with_injection(&all) {
        gathered.add_all(series.name, series.about, &series.spans);
    }
}

/// What a change of an output took, when the captures hold one: To the
/// compositor's answer and the events it caused, from the driver's capture,
/// and to what a watcher or a capture running meanwhile saw, from theirs.
fn gather_output_change(captures: &[(String, Capture)], gathered: &mut Gathered) {
    if !captures
        .iter()
        .any(|(_, capture)| outputs::holds_set(&capture.records))
    {
        return;
    }
    let all: Vec<crate::record::Record> = captures
        .iter()
        .flat_map(|(_, capture)| capture.records.iter().cloned())
        .collect();
    for series in outputs::change_series(&all) {
        gathered.add_all(series.name, series.about, &series.spans);
    }
}

/// The clock all the captures name, or why they cannot be pooled. One capture
/// is always accepted: nothing is being combined.
pub(crate) fn shared_clock(captures: &[(String, Capture)]) -> Result<ClockIdentity, ClockMismatch> {
    let named: Vec<(&str, &ClockIdentity)> = captures
        .iter()
        .map(|(source, capture)| (source.as_str(), &capture.clock))
        .collect();
    shared_clock_of(&named)
}

/// As [`shared_clock`], for captures of which only the headers were read.
pub(crate) fn shared_clock_of(
    captures: &[(&str, &ClockIdentity)],
) -> Result<ClockIdentity, ClockMismatch> {
    let Some(((first_source, first), rest)) = captures.split_first() else {
        return Ok(ClockIdentity {
            machine_id: None,
            boot_id: None,
            instrument_clock_id: None,
        });
    };
    if rest.is_empty() {
        return Ok((*first).clone());
    }
    for (source, clock) in captures {
        let missing = match (&clock.machine_id, &clock.boot_id) {
            (None, _) => "machine identifier",
            (_, None) => "boot identifier",
            _ => continue,
        };
        return Err(ClockMismatch {
            reason: format!(
                "{source} has no {missing}, so nothing says which clock its times were read from"
            ),
        });
    }
    for (source, clock) in rest {
        let differing = if clock.machine_id != first.machine_id {
            "machine identifiers"
        } else if clock.boot_id != first.boot_id {
            "boot identifiers"
        } else {
            continue;
        };
        return Err(ClockMismatch {
            reason: format!("{first_source} and {source} have different {differing}"),
        });
    }
    Ok((*first).clone())
}

fn rate(
    durations: &[DurationLine],
    name: &'static str,
    derived_from: &'static str,
    about: &'static str,
) -> Option<RateLine> {
    let median_ns = durations
        .iter()
        .find(|line| line.name == derived_from)
        .map(|line| line.median_ns)
        .filter(|median| *median > 0)?;
    Some(RateLine {
        name,
        per_second: 1e9 / median_ns as f64,
        basis: Basis::Estimated,
        derived_from,
        about,
    })
}

/// The timing report of one capture, or of several that share a clock. Each
/// capture comes with the name of where it was read from.
pub(crate) fn report(captures: &[(String, Capture)]) -> Result<TimingReport, ClockMismatch> {
    let clock = shared_clock(captures)?;
    let mut gathered = Gathered::default();
    for (_, capture) in captures {
        gather(capture, &mut gathered);
    }
    gather_clipboard_loop(captures, &mut gathered);
    gather_audio_loop(captures, &mut gathered);
    gather_output_change(captures, &mut gathered);
    gather_glass(captures, &mut gathered);
    gather_cursor_motion(captures, &mut gathered);

    let (durations, refused) = gathered.into_lines();
    let rates = frame_timing::PROTOCOLS
        .iter()
        .map(|protocol| {
            rate(
                &durations,
                protocol.estimated_capture_rate,
                protocol.ready_interval,
                if protocol.member_prefix.is_empty() {
                    "the rate the instrument's own request loop reached; not the output's \
                     refresh rate"
                } else {
                    "how often the cursor's image changed while it was captured; no rate of \
                     capture"
                },
            )
        })
        .chain([
            rate(
                &durations,
                cast_timing::ESTIMATED_BUFFER_RATE,
                cast_timing::BUFFER_INTERVAL,
                "the rate the screen cast's buffers arrived at; a compositor sends none while \
                 nothing changes, so it is not the output's refresh rate",
            ),
            rate(
                &durations,
                cast_cursor::ESTIMATED_POSITION_RATE,
                cast_cursor::POSITION_INTERVAL,
                cast_cursor::ABOUT_POSITION_RATE,
            ),
            rate(
                &durations,
                "pipewire.estimated_cycles_per_second",
                DRIVER_INTERVAL,
                "the graph's cycle rate; not a frame rate",
            ),
        ])
        .flatten()
        .collect();

    Ok(TimingReport {
        clock,
        captures: captures
            .iter()
            .map(|(source, capture)| Source {
                name: source.clone(),
                tool: capture.tool.clone(),
                tool_version: capture.tool_version.clone(),
                records: capture.records.len(),
            })
            .collect(),
        durations,
        rates,
        refused,
        streams: streams_of(captures),
        machine: captures
            .iter()
            .filter_map(|(source, capture)| {
                Some(MachineOver {
                    source: source.clone(),
                    spent: machine_cost::over_window(&capture.records)?,
                    per_frame: machine_cost::per_frame(&capture.records),
                })
            })
            .collect(),
    })
}

/// The `Start` of one portal session, as it was timed with the dialog and as
/// it was timed with a restore token sent.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StartPair<'a> {
    /// What the session's steps are named under, as in `eis.open`.
    pub session: &'a str,
    pub with_dialog: Option<&'a DurationLine>,
    pub with_token: Option<&'a DurationLine>,
}

/// Each session whose `Start` was timed with a restore token sent, with its
/// `Start` through the dialog beside it where the lines hold one. A session
/// that never sent a token is not listed: Its `start` line says all there is.
pub(crate) fn start_pairs(durations: &[DurationLine]) -> Vec<StartPair<'_>> {
    let ending = format!(".start{WITH_TOKEN}");
    durations
        .iter()
        .filter_map(|line| Some((line.name.strip_suffix(&ending)?, line)))
        .map(|(session, with_token)| StartPair {
            session,
            with_dialog: durations
                .iter()
                .find(|line| line.name.strip_suffix(".start") == Some(session)),
            with_token: Some(with_token),
        })
        .collect()
}

/// One side of a [`StartPair`], as text.
pub(crate) fn start_text(line: Option<&DurationLine>) -> String {
    line.map_or_else(
        || "not in these captures".to_owned(),
        |line| {
            format!(
                "median {} of {}{}",
                readable(line.median_ns as f64),
                line.count,
                if line.waits_for_person {
                    ", a person's time"
                } else {
                    ""
                }
            )
        },
    )
}

/// A length with the unit that keeps three or four digits in view.
pub(crate) fn readable(ns: f64) -> String {
    if ns < 1e3 {
        format!("{ns:.0} ns")
    } else if ns < 1e6 {
        format!("{:.1} us", ns / 1e3)
    } else if ns < 1e9 {
        format!("{:.2} ms", ns / 1e6)
    } else {
        format!("{:.3} s", ns / 1e9)
    }
}

/// The line under a figure that was computed on the check that its two
/// clock names are one clock, or nothing for every other figure.
fn one_clock_text(line: &DurationLine, width: usize) -> String {
    match (line.one_clock, &line.rests_on) {
        (Some(one), Some(basis)) => format!(
            "{:<width$}   one clock by check: Clock id {}. Its two stamps are named {} and {}, \
             and it rests on this: {basis}\n",
            "",
            one.clock_id,
            ClockSource::KernelMonotonic.label(),
            ClockSource::InstrumentArrival.label()
        ),
        _ => String::new(),
    }
}

/// The line under a figure that left times out, or nothing.
fn left_out_text(line: &DurationLine, width: usize) -> String {
    line.left_out.as_ref().map_or_else(String::new, |left| {
        format!("{:<width$}   left out: {}\n", "", left.reason)
    })
}

/// One stream's negotiation as text: Its format and buffers, each `Format` it
/// was handed, and its states.
fn stream_text(stream: &StreamSeen) -> String {
    let mut out = format!(
        "Stream of {}{}:\n",
        stream.source,
        stream
            .node_id
            .map_or_else(String::new, |node| format!(" (PipeWire node {node})"))
    );
    let negotiation = stream
        .negotiation
        .iter()
        .flat_map(cast_timing::negotiation_text);
    let history = cast_timing::history_text_of(
        &stream.format_history,
        stream.renegotiations,
        &stream.states,
    );
    let held = cast_timing::held_text(&stream.held);
    for line in negotiation.chain(history).chain(held) {
        let _ = writeln!(out, "  {line}");
    }
    out
}

/// What each capture recorded of its stream's negotiation and of what the
/// machine and the compositor spent, which follow the figures.
fn write_streams_and_machine(out: &mut String, report: &TimingReport) {
    for stream in &report.streams {
        let _ = write!(out, "\n{}", stream_text(stream));
    }
    for over in &report.machine {
        let _ = write!(out, "\n{}: {}", over.source, over.spent.to_text());
        if let Some(per_frame) = &over.per_frame {
            let _ = write!(out, "{}", per_frame.to_text());
        }
    }
}

/// The report as text for a person.
pub(crate) fn to_text(report: &TimingReport) -> String {
    let mut out = String::with_capacity(4096);
    for source in &report.captures {
        let _ = writeln!(
            out,
            "capture: {} ({} {}, {} records)",
            source.name, source.tool, source.tool_version, source.records
        );
    }
    let _ = writeln!(
        out,
        "clock: machine={} boot={}",
        report.clock.machine_id.as_deref().unwrap_or("absent"),
        report.clock.boot_id.as_deref().unwrap_or("absent")
    );

    let width = report
        .durations
        .iter()
        .map(|line| line.name.len())
        .max()
        .unwrap_or(4)
        .max(4);
    let _ = writeln!(
        out,
        "\n{:<width$} {:>6} {:>10} {:>10} {:>10} {:>10} {:>10} {:>10}  {:<20} basis",
        "name", "count", "min", "median", "p95", "p99", "max", "jitter", "clock"
    );
    for line in &report.durations {
        let _ = writeln!(
            out,
            "{:<width$} {:>6} {:>10} {:>10} {:>10} {:>10} {:>10} {:>10}  {:<20} {}{}",
            line.name,
            line.count,
            readable(line.min_ns as f64),
            readable(line.median_ns as f64),
            readable(line.p95_ns as f64),
            readable(line.p99_ns as f64),
            readable(line.max_ns as f64),
            readable(line.jitter_ns),
            line.clock.label(),
            match line.basis {
                Basis::Measured => "measured",
                Basis::Estimated => "estimated",
            },
            if line.waits_for_person {
                "  (time spent waiting for a person)"
            } else {
                ""
            }
        );
        out.push_str(&one_clock_text(line, width));
        out.push_str(&left_out_text(line, width));
    }
    if report.durations.is_empty() {
        out.push_str("(the capture supports no duration)\n");
    }

    let starts = start_pairs(&report.durations);
    if !starts.is_empty() {
        out.push_str("\nStart of a portal session, with the dialog and with a restore token:\n");
        for pair in &starts {
            let _ = writeln!(
                out,
                "  {}: with the dialog, {}; with a restore token, {}",
                pair.session,
                start_text(pair.with_dialog),
                start_text(pair.with_token)
            );
        }
        out.push_str(
            "  A Start with a token is marked as a person's time when it is judged to have shown \
             the dialog after all, which `dsitell health` says (PORTAL-009).\n",
        );
    }

    if !report.rates.is_empty() {
        out.push_str("\nRates (estimated: one second divided by a median above):\n");
        for rate in &report.rates {
            let _ = writeln!(
                out,
                "  {:<44} {:>10.2} per second  from {}; {}",
                rate.name, rate.per_second, rate.derived_from, rate.about
            );
        }
    }
    if !report.refused.is_empty() {
        out.push_str("\nNot computed:\n");
        for refusal in &report.refused {
            let _ = writeln!(out, "  {}: {}", refusal.name, refusal.reason);
        }
    }
    write_streams_and_machine(&mut out, report);
    out.push_str(
        "\nJitter is the standard deviation. Percentiles use the nearest rank. A line with a \
         count of 1 is one measured length.\n",
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::{CAPTURE_SCHEMA_VERSION, DissectorOutcome, Gates, OutcomeStatus};

    fn stamp(clock: ClockSource, value_ns: u64, role: &str) -> Stamp {
        Stamp {
            clock,
            value_ns,
            role: role.to_owned(),
        }
    }

    fn span(start_ns: u64, end_ns: u64) -> MeasuredDuration {
        MeasuredDuration::between(
            stamp(ClockSource::InstrumentArrival, start_ns, "start"),
            stamp(ClockSource::InstrumentArrival, end_ns, "end"),
        )
    }

    fn capture(machine: Option<&str>, boot: Option<&str>, window: MeasuredDuration) -> Capture {
        Capture {
            schema_version: CAPTURE_SCHEMA_VERSION.to_owned(),
            tool: "dsisee".to_owned(),
            tool_version: "test".to_owned(),
            timestamp: None,
            host: None,
            clock: ClockIdentity {
                machine_id: machine.map(str::to_owned),
                boot_id: boot.map(str::to_owned),
                instrument_clock_id: None,
            },
            window,
            instrument: None,
            environment: None,
            dissectors: Vec::new(),
            records: Vec::new(),
            stream: None,
        }
    }

    fn dissector(id: &str, took: Option<MeasuredDuration>) -> DissectorOutcome {
        DissectorOutcome {
            cut_short_by: None,
            mechanism_id: id.to_owned(),
            finding_prefix: String::new(),
            function: String::new(),
            transport: String::new(),
            observability: String::new(),
            gates: Gates::NONE,
            status: OutcomeStatus::Ran,
            record_count: 0,
            detail: None,
            took,
        }
    }

    fn named(captures: Vec<Capture>) -> Vec<(String, Capture)> {
        captures
            .into_iter()
            .enumerate()
            .map(|(i, c)| (format!("capture-{i}.json"), c))
            .collect()
    }

    #[test]
    fn one_capture_gives_its_window_and_each_dissectors_time_in_one_form() {
        let mut one = capture(Some("m"), Some("b"), span(1_000, 9_000));
        one.dissectors = vec![
            dissector("portal", Some(span(1_500, 4_500))),
            dissector("eis", None),
        ];
        one.instrument = Some(crate::capture::InstrumentCost {
            pixel_reading: None,
            process_cpu_ns: Some(700),
        });
        let report = report(&named(vec![one])).unwrap();

        let names: Vec<&str> = report.durations.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "capture.window",
                "instrument.process_cpu",
                "dissector.portal"
            ]
        );
        let window = &report.durations[0];
        assert_eq!(
            (window.count, window.min_ns, window.max_ns),
            (1, 8_000, 8_000)
        );
        assert_eq!(window.clock, ClockSource::InstrumentArrival);
        assert_eq!(window.basis, Basis::Measured);
        assert_eq!(report.durations[1].clock, ClockSource::ProcessCpuTime);
        assert_eq!(report.durations[2].median_ns, 3_000);
        assert_eq!(report.refused, []);

        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["durations"][0]["clock"], "instrument_arrival");
        assert_eq!(json["durations"][0]["basis"], "measured");
        assert_eq!(json["durations"][1]["clock"], "process_cpu_time");
    }

    #[test]
    fn a_duration_across_two_clocks_is_refused_and_named() {
        let across = MeasuredDuration::between(
            stamp(ClockSource::CompositorMonotonic, 10, "capture_start"),
            stamp(ClockSource::InstrumentArrival, 90, "capture_end"),
        );
        let report = report(&named(vec![capture(Some("m"), Some("b"), across)])).unwrap();
        assert!(report.durations.is_empty());
        assert_eq!(report.refused.len(), 1);
        assert_eq!(report.refused[0].name, "capture.window");
        assert!(report.refused[0].reason.contains("compositor_monotonic"));
        assert!(report.refused[0].reason.contains("instrument_arrival"));
        assert!(to_text(&report).contains("Not computed:"));
    }

    #[test]
    fn captures_of_one_boot_are_pooled() {
        let captures = named(vec![
            capture(Some("m"), Some("b"), span(0, 100)),
            capture(Some("m"), Some("b"), span(500, 800)),
        ]);
        let report = report(&captures).unwrap();
        let window = &report.durations[0];
        assert_eq!((window.count, window.min_ns, window.max_ns), (2, 100, 300));
        assert_eq!(report.captures.len(), 2);
    }

    #[test]
    fn captures_of_two_boots_or_two_machines_are_not_combined() {
        let other_boot = report(&named(vec![
            capture(Some("m"), Some("b1"), span(0, 1)),
            capture(Some("m"), Some("b2"), span(0, 1)),
        ]))
        .unwrap_err();
        assert!(other_boot.reason.contains("different boot identifiers"));
        assert!(other_boot.reason.contains("capture-0.json"));
        assert!(other_boot.to_string().contains("not combined"));

        let other_machine = report(&named(vec![
            capture(Some("m1"), Some("b"), span(0, 1)),
            capture(Some("m2"), Some("b"), span(0, 1)),
        ]))
        .unwrap_err();
        assert!(
            other_machine
                .reason
                .contains("different machine identifiers")
        );
    }

    #[test]
    fn a_capture_that_does_not_name_its_clock_is_read_alone_and_never_pooled() {
        let unnamed = || capture(Some("m"), None, span(0, 1));
        assert!(report(&named(vec![unnamed()])).is_ok());
        let refused = report(&named(vec![unnamed(), unnamed()])).unwrap_err();
        assert!(refused.reason.contains("no boot identifier"));
    }

    fn fixture(text: &str) -> Capture {
        crate::capture::parse(text, "fixture").unwrap()
    }

    fn line<'a>(report: &'a TimingReport, name: &str) -> &'a DurationLine {
        report
            .durations
            .iter()
            .find(|l| l.name == name)
            .unwrap_or_else(|| panic!("no line named {name}"))
    }

    const OUTPUT_SET: &str = include_str!("../../tests/fixtures/captures/sway-output-set.json");
    const CLIPBOARD_SET: &str =
        include_str!("../../tests/fixtures/captures/sway-clipboard-set.json");
    const CLIPBOARD_WATCH: &str =
        include_str!("../../tests/fixtures/captures/sway-clipboard-outputs.json");

    const AUDIO_PLAY: &str = include_str!("../../tests/fixtures/captures/sway-audio-play.json");
    const AUDIO_STREAM: &str = include_str!("../../tests/fixtures/captures/sway-audio-stream.json");

    #[test]
    fn an_audio_loop_is_timed_from_its_two_captures_and_a_reported_delay_is_not_called_measured() {
        let load =
            |name: &str, text: &str| (name.to_owned(), crate::capture::parse(text, name).unwrap());
        let line = |report: &TimingReport, name: &str| {
            report.durations.iter().find(|d| d.name == name).cloned()
        };

        // The watcher's capture alone: Its buffers, each series on its own
        // clock, PipeWire's own figure marked as that, and no loop.
        let alone = report(&[load("stream.json", AUDIO_STREAM)]).unwrap();
        let arrivals = line(&alone, audio_loop::MONITOR_BUFFER_INTERVAL).unwrap();
        assert_eq!(arrivals.count, 46);
        assert_eq!(arrivals.clock, ClockSource::InstrumentArrival);
        assert_eq!(arrivals.basis, Basis::Measured);
        let reports = line(&alone, audio_loop::MONITOR_STREAM_TIME_INTERVAL).unwrap();
        assert_eq!(reports.clock, ClockSource::KernelMonotonic);
        assert_eq!(reports.median_ns, 21_333_333);
        let delay = line(&alone, audio_loop::MONITOR_REPORTED_DELAY).unwrap();
        assert_eq!(delay.basis, Basis::Estimated);
        assert_eq!(delay.clock, ClockSource::KernelMonotonic);
        // 1024 ticks of 1/48000 s, with every one of the 47 buffers.
        assert_eq!((delay.count, delay.median_ns), (47, 21_333_333));
        assert!(delay.about.contains("PipeWire's figure"));
        assert!(line(&alone, audio_loop::PLAYED_TO_HEARD).is_none());
        // From a time PipeWire gave to the instrument's arrival: Two clocks.
        let refused = alone
            .refused
            .iter()
            .find(|refusal| refusal.name == audio_loop::MONITOR_STREAM_TIME_TO_ARRIVAL)
            .unwrap();
        assert!(refused.reason.contains("kernel_monotonic clock"));
        assert!(refused.reason.contains("instrument_arrival clock"));
        assert!(line(&alone, audio_loop::MONITOR_STREAM_TIME_TO_ARRIVAL).is_none());

        // The driver's alone: Its own buffers and the delay of its stream.
        let drive = report(&[load("play.json", AUDIO_PLAY)]).unwrap();
        assert_eq!(
            line(&drive, audio_loop::PLAY_REQUESTED_TO_WRITTEN)
                .unwrap()
                .median_ns,
            38_000
        );
        assert_eq!(
            line(&drive, audio_loop::PLAY_BUFFER_INTERVAL)
                .unwrap()
                .count,
            32
        );
        let delay = line(&drive, audio_loop::PLAY_REPORTED_DELAY).unwrap();
        // 2560 ticks, with each of the three buffers that began a marker.
        assert_eq!((delay.count, delay.median_ns), (3, 53_333_333));
        assert_eq!(delay.basis, Basis::Estimated);
        assert!(line(&drive, audio_loop::PLAYED_TO_HEARD).is_none());

        // Both, which share a clock: The loop, as a distribution.
        let both = report(&[
            load("play.json", AUDIO_PLAY),
            load("stream.json", AUDIO_STREAM),
        ])
        .unwrap();
        let heard = line(&both, audio_loop::PLAYED_TO_HEARD).unwrap();
        assert_eq!(heard.clock, ClockSource::InstrumentArrival);
        assert_eq!(heard.basis, Basis::Measured);
        assert_eq!(
            (heard.count, heard.min_ns, heard.median_ns, heard.max_ns),
            (3, 20_792_446, 20_809_866, 20_848_066)
        );
        assert!(heard.about.contains("uncertain by one buffer period"));
        // No line mixes the two kinds: The measured one is on the
        // instrument's clock and the reported ones are not.
        let text = to_text(&both);
        assert!(text.contains("audio.played_to_heard"));
        assert!(text.contains("Not computed:"));
    }

    #[test]
    fn an_output_change_and_a_clipboard_loop_are_timed_from_their_captures() {
        let load =
            |name: &str, text: &str| (name.to_owned(), crate::capture::parse(text, name).unwrap());
        let change = report(&[load("resize.json", OUTPUT_SET)]).unwrap();
        let line = |report: &TimingReport, name: &str| {
            report.durations.iter().find(|d| d.name == name).cloned()
        };
        let applied = line(&change, outputs::APPLY_TO_ANSWERED).unwrap();
        assert_eq!((applied.count, applied.median_ns), (1, 9_400_000));
        assert_eq!(
            line(&change, outputs::TEST_TO_ANSWERED).unwrap().median_ns,
            1_900_000
        );
        // The apply and the restore each caused a head event.
        assert_eq!(
            line(&change, outputs::APPLY_TO_HEAD_EVENT).unwrap().count,
            2
        );
        // Nothing watched meanwhile, so nothing is said about a watcher.
        assert!(line(&change, outputs::APPLY_TO_WL_OUTPUT).is_none());

        // The set alone has no loop; with the watcher's capture it has.
        let alone = report(&[load("set.json", CLIPBOARD_SET)]).unwrap();
        assert!(line(&alone, clipboard::SET_TO_RECEIVED).is_none());
        assert_eq!(
            line(&alone, clipboard::SEND_ASKED_TO_WRITTEN)
                .unwrap()
                .count,
            1
        );
        let both = report(&[
            load("set.json", CLIPBOARD_SET),
            load("watch.json", CLIPBOARD_WATCH),
        ])
        .unwrap();
        let round_trip = line(&both, clipboard::SET_TO_RECEIVED).unwrap();
        assert_eq!(round_trip.count, 1);
        assert_eq!(round_trip.clock, ClockSource::InstrumentArrival);
        let asked = line(&both, clipboard::READ_TO_SEND_ASKED).unwrap();
        assert_eq!(asked.median_ns, 180_000);
        assert_eq!(
            line(&both, clipboard::READ_TO_END).unwrap().median_ns,
            640_000
        );
    }

    const VIRTUAL: &str = include_str!("../../tests/fixtures/captures/gnome-virtual-monitor.json");
    const VIRTUAL_RESTORED: &str =
        include_str!("../../tests/fixtures/captures/gnome-virtual-monitor-restored.json");
    const GNOME_OUTPUT_SET: &str =
        include_str!("../../tests/fixtures/captures/gnome-output-set.json");
    const KDE_OUTPUT_SET: &str = include_str!("../../tests/fixtures/captures/kde-output-set.json");

    #[test]
    fn a_start_with_a_restore_token_is_timed_apart_from_one_through_the_dialog() {
        let load =
            |name: &str, text: &str| (name.to_owned(), crate::capture::parse(text, name).unwrap());
        let find = |report: &TimingReport, name: &str| {
            report.durations.iter().find(|d| d.name == name).cloned()
        };
        let first = report(&[load("first.json", VIRTUAL)]).unwrap();
        let dialog = find(&first, "portal_screencast.open.start").unwrap();
        assert_eq!(dialog.median_ns, 6_240_000_000);
        assert!(dialog.waits_for_person);
        assert!(find(&first, "portal_screencast.open.start_with_token").is_none());
        // A session that sent no token has no pair to show.
        assert!(start_pairs(&first.durations).is_empty());

        let restored = report(&[load("restored.json", VIRTUAL_RESTORED)]).unwrap();
        let token = find(&restored, "portal_screencast.open.start_with_token").unwrap();
        assert_eq!(token.median_ns, 212_000_000);
        // Judged as answered with no dialog, so it is the stack's time. It is
        // still not added to the steps the instrument did not count as a wait.
        assert!(!token.waits_for_person);
        assert!(token.about.contains("restore token"));
        assert!(find(&restored, "portal_screencast.open.start").is_none());
        let working = find(&restored, "portal_screencast.open.working_total").unwrap();
        assert!(working.median_ns < 30_000_000, "{}", working.median_ns);

        // The two runs are of one boot, and are listed side by side.
        let both = report(&[
            load("first.json", VIRTUAL),
            load("restored.json", VIRTUAL_RESTORED),
        ])
        .unwrap();
        let pairs = start_pairs(&both.durations);
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].session, "portal_screencast.open");
        assert_eq!(pairs[0].with_dialog.unwrap().median_ns, 6_240_000_000);
        assert_eq!(pairs[0].with_token.unwrap().median_ns, 212_000_000);
        let said = to_text(&both);
        assert!(
            said.contains(
                "portal_screencast.open: with the dialog, median 6.240 s of 1, a person's time; \
                 with a restore token, median 212.00 ms of 1"
            ),
            "{said}"
        );
    }

    #[test]
    fn a_virtual_monitor_is_timed_to_its_output_and_from_close_to_its_removal() {
        let load =
            |name: &str, text: &str| (name.to_owned(), crate::capture::parse(text, name).unwrap());
        let seen = report(&[load("virtual.json", VIRTUAL)]).unwrap();
        let find = |name: &str| seen.durations.iter().find(|d| d.name == name).cloned();
        let appeared = find(virtual_monitor::START_TO_OUTPUT).unwrap();
        assert_eq!((appeared.count, appeared.median_ns), (1, 18_400_000));
        assert_eq!(appeared.clock, ClockSource::InstrumentArrival);
        let removed = find(virtual_monitor::CLOSE_TO_REMOVED).unwrap();
        assert_eq!(removed.median_ns, 24_600_000);
        // The output came after the answer, so the other figure has nothing.
        assert!(find(virtual_monitor::OUTPUT_TO_START).is_none());
    }

    #[test]
    fn a_change_on_gnome_and_on_kwin_is_timed_to_its_answer_and_to_the_desktops_own_events() {
        let load =
            |name: &str, text: &str| (name.to_owned(), crate::capture::parse(text, name).unwrap());
        let gnome = report(&[load("gnome.json", GNOME_OUTPUT_SET)]).unwrap();
        let line = |report: &TimingReport, name: &str| {
            report.durations.iter().find(|d| d.name == name).cloned()
        };
        assert_eq!(
            line(&gnome, outputs::TEST_TO_ANSWERED).unwrap().median_ns,
            2_300_000
        );
        assert_eq!(
            line(&gnome, outputs::APPLY_TO_ANSWERED).unwrap().median_ns,
            41_800_000
        );
        assert_eq!(
            line(&gnome, outputs::RESTORE_TO_ANSWERED)
                .unwrap()
                .median_ns,
            39_500_000
        );
        // The apply and the restore each caused a MonitorsChanged.
        let changed = line(&gnome, outputs::APPLY_TO_MONITORS_CHANGED).unwrap();
        assert_eq!(changed.count, 2);
        assert_eq!(changed.max_ns, 38_200_000);
        assert!(line(&gnome, outputs::APPLY_TO_HEAD_EVENT).is_none());

        let kwin = report(&[load("kwin.json", KDE_OUTPUT_SET)]).unwrap();
        // No test on KWin, so no time to its answer.
        assert!(line(&kwin, outputs::TEST_TO_ANSWERED).is_none());
        assert_eq!(
            line(&kwin, outputs::APPLY_TO_ANSWERED).unwrap().median_ns,
            27_400_000
        );
        let device = line(&kwin, outputs::APPLY_TO_DEVICE_EVENT).unwrap();
        assert_eq!(device.count, 2);
        // KWin sends the device's new state before its answer.
        assert!(device.max_ns < 27_400_000);
        assert!(line(&kwin, outputs::APPLY_TO_MONITORS_CHANGED).is_none());
    }

    const SWAY: &str = include_str!("../../tests/fixtures/captures/wlroots-sway.json");
    const GNOME: &str = include_str!("../../tests/fixtures/captures/gnome.json");

    #[test]
    fn frames_and_cycles_are_timed_each_on_its_own_clock() {
        let report = report(&named(vec![fixture(SWAY)])).unwrap();

        let request_to_ready = line(&report, "ext_image_copy.request_to_ready");
        assert_eq!(request_to_ready.count, 3);
        assert_eq!(request_to_ready.clock, ClockSource::InstrumentArrival);
        // Each frame took a little longer than the one before, by design of
        // the fixture, so the distribution has a spread.
        assert!(request_to_ready.min_ns < request_to_ready.max_ns);
        assert!(request_to_ready.min_ns > 15_000_000 && request_to_ready.max_ns < 17_000_000);
        assert_eq!(line(&report, "ext_image_copy.ready_interval").count, 2);

        let presented = line(&report, "ext_image_copy.presentation_interval");
        assert_eq!(presented.clock, ClockSource::CompositorMonotonic);
        assert_eq!(presented.median_ns, 16_666_667);

        let cycles = line(&report, "pipewire.driver.signal_interval");
        assert_eq!((cycles.count, cycles.median_ns), (5, 21_333_333));
        assert_eq!(cycles.clock, ClockSource::KernelMonotonic);
        assert_eq!(line(&report, "pipewire.follower.signal_to_awake").count, 6);

        // A dissector that was skipped took no time and has no line.
        assert!(
            report
                .durations
                .iter()
                .any(|l| l.name == "dissector.ext-image-copy")
        );
        assert!(!report.durations.iter().any(|l| l.name == "dissector.eis"));
        assert!(report.durations.iter().all(|l| l.basis == Basis::Measured));
    }

    #[test]
    fn presentation_to_ready_is_asked_for_and_refused() {
        let report = report(&named(vec![fixture(SWAY)])).unwrap();
        let refused = report
            .refused
            .iter()
            .find(|r| r.name == "ext_image_copy.presentation_to_ready")
            .unwrap();
        assert!(refused.reason.contains("compositor_monotonic"));
        assert!(refused.reason.contains("instrument_arrival"));
        assert!(refused.reason.contains("is not computed"));
        assert!(
            !report
                .durations
                .iter()
                .any(|l| l.name == "ext_image_copy.presentation_to_ready")
        );
    }

    const WALL_CLOCK: &str =
        include_str!("../../tests/fixtures/captures/cosmic-capture-wall-clock.json");
    const PAIR_BEFORE: &str = include_str!("../../tests/fixtures/captures/pair-sway-before.json");

    #[test]
    fn presentation_times_later_than_their_arrival_are_left_out_counted_and_said() {
        // One of eight times moved past its record's arrival: The intervals
        // on either side of it go, and the line says why.
        let mut capture = fixture(PAIR_BEFORE);
        let moved = capture
            .records
            .iter_mut()
            .filter(|r| r.member == "presentation_time")
            .nth(3)
            .unwrap();
        moved.stamps[0].value_ns = moved.instrument_arrival_ns + 1;
        let moved_report = report(&named(vec![capture])).unwrap();
        let presented = line(&moved_report, "ext_image_copy.presentation_interval");
        assert_eq!(presented.count, 5);
        assert_eq!(presented.min_ns, 16_666_667);
        let left = presented.left_out.as_ref().unwrap();
        assert_eq!(left.count, 1);
        assert_eq!(left.reason, OneClock::left_out(1));
        let said = to_text(&moved_report);
        assert!(said.contains("left out: 1 time(s) left out, since a time on CLOCK_MONOTONIC"));
        // The other lines leave nothing out and say nothing of it.
        assert!(
            line(&moved_report, "ext_image_copy.ready_interval")
                .left_out
                .is_none()
        );

        // Every time but the first left out: No interval is left, and the
        // figure is listed as not computed, with the rule.
        let report = report(&named(vec![fixture(WALL_CLOCK)])).unwrap();
        assert!(
            !report
                .durations
                .iter()
                .any(|l| l.name == "ext_image_copy.presentation_interval")
        );
        let refused = report
            .refused
            .iter()
            .find(|r| r.name == "ext_image_copy.presentation_interval")
            .unwrap();
        assert!(
            refused.reason.starts_with("5 time(s) left out"),
            "{refused:?}"
        );
        assert!(refused.reason.contains(OneClock::NOT_AFTER_ARRIVAL));
        // The ready events are the instrument's own and are all timed.
        assert_eq!(line(&report, "ext_image_copy.ready_interval").count, 5);
    }

    #[test]
    fn rates_are_derived_from_medians_and_called_estimates() {
        let report = report(&named(vec![fixture(SWAY)])).unwrap();
        let names: Vec<&str> = report.rates.iter().map(|r| r.name).collect();
        assert_eq!(
            names,
            [
                "ext_image_copy.estimated_capture_rate",
                "wlr_screencopy.estimated_capture_rate",
                "pipewire.estimated_cycles_per_second"
            ]
        );
        assert!(report.rates.iter().all(|r| r.basis == Basis::Estimated));
        assert!((report.rates[2].per_second - 46.875).abs() < 0.001);
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["rates"][0]["basis"], "estimated");
        assert_eq!(
            json["rates"][1]["derived_from"],
            "wlr_screencopy.ready_interval"
        );
        assert_eq!(
            json["rates"][2]["derived_from"],
            "pipewire.driver.signal_interval"
        );
    }

    #[test]
    fn the_time_the_bus_took_to_start_the_portal_is_a_duration_of_its_own() {
        let mut capture = fixture(SWAY);
        let stamp = |role: &str, value_ns: u64| Stamp {
            clock: ClockSource::InstrumentArrival,
            value_ns,
            role: role.to_owned(),
        };
        let mut woke = crate::record::Record::observed_at(
            ("portal", "protocols.portal"),
            "frontend_activation",
            crate::record::Kind::Snapshot,
            Native::Map(Vec::new()),
            2_412_500_000,
        );
        woke.stamps = vec![
            stamp("requested", 2_000_000_000),
            stamp("answered", 2_412_500_000),
        ];
        capture.records.push(woke);

        let report = report(&named(vec![capture])).unwrap();
        let activation = line(&report, "portal.frontend_activation");
        assert_eq!(activation.count, 1);
        assert_eq!(activation.median_ns, 412_500_000);
        assert_eq!(activation.clock, ClockSource::InstrumentArrival);
        assert!(activation.about.contains("--wake-portal"));

        // A capture in which nothing was woken has no such line.
        let plain = super::report(&named(vec![fixture(SWAY)])).unwrap();
        assert!(
            !plain
                .durations
                .iter()
                .any(|l| l.name == "portal.frontend_activation")
        );
    }

    #[test]
    fn frames_of_the_two_capture_protocols_are_timed_apart_and_never_pooled() {
        // The fixture's compositor offers both protocols, and three frames
        // came through each.
        let report = report(&named(vec![fixture(SWAY)])).unwrap();
        for name in [
            "ext_image_copy.request_to_ready",
            "wlr_screencopy.request_to_ready",
        ] {
            assert_eq!(line(&report, name).count, 3, "{name}");
        }
        for name in [
            "ext_image_copy.ready_interval",
            "wlr_screencopy.ready_interval",
        ] {
            assert_eq!(line(&report, name).count, 2, "{name}");
        }
        // The ready event's own time is the compositor's, and its intervals
        // stay on that clock.
        let presented = line(&report, "wlr_screencopy.presentation_interval");
        assert_eq!(presented.clock, ClockSource::CompositorMonotonic);
        assert_eq!(presented.count, 2);
        assert!(
            report
                .refused
                .iter()
                .any(|r| r.name == "wlr_screencopy.presentation_to_ready")
        );
        assert!(
            report
                .durations
                .iter()
                .any(|l| l.name == "dissector.wlr-screencopy")
        );
    }

    const GNOME_CAST: &str = include_str!("../../tests/fixtures/captures/gnome-screencast.json");
    const KDE_CAST: &str = include_str!("../../tests/fixtures/captures/kde-screencast.json");
    const CAST_UNREAD: &str =
        include_str!("../../tests/fixtures/captures/screencast-stream-unread.json");

    #[test]
    fn a_screen_cast_is_timed_under_its_own_names_each_series_on_its_own_clock() {
        let report = report(&named(vec![fixture(GNOME_CAST)])).unwrap();

        let arrivals = line(&report, "portal_screencast.buffer_interval");
        assert_eq!(arrivals.count, 5);
        assert_eq!(arrivals.clock, ClockSource::InstrumentArrival);
        assert!(arrivals.min_ns > 16_600_000 && arrivals.max_ns < 16_750_000);

        // The producer stamped the buffers exactly a sixtieth of a second
        // apart, on its own clock.
        let pts = line(&report, "portal_screencast.pts_interval");
        assert_eq!(pts.clock, ClockSource::CompositorMonotonic);
        assert_eq!((pts.count, pts.median_ns), (5, 16_666_667));

        let first = line(&report, "portal_screencast.start_to_first_buffer");
        assert_eq!(first.count, 1);
        assert_eq!(first.clock, ClockSource::InstrumentArrival);
        assert!(first.about.contains("answering Start"));
        assert!(first.median_ns > 40_000_000 && first.median_ns < 60_000_000);
        assert!(!first.waits_for_person);

        // No frame came through a capture protocol, and none is claimed.
        assert!(!report.durations.iter().any(
            |l| l.name.starts_with("ext_image_copy.") || l.name.starts_with("wlr_screencopy.")
        ));
        assert!(
            report
                .durations
                .iter()
                .any(|l| l.name == "dissector.portal-screencast")
        );
    }

    #[test]
    fn the_gap_between_a_buffers_pts_and_its_arrival_is_asked_for_and_refused() {
        let report = report(&named(vec![fixture(GNOME_CAST)])).unwrap();
        let refused = report
            .refused
            .iter()
            .find(|r| r.name == "portal_screencast.pts_to_arrival")
            .unwrap();
        assert!(refused.reason.contains("`pts`"));
        assert!(refused.reason.contains("compositor_monotonic"));
        assert!(refused.reason.contains("instrument_arrival"));
        assert!(
            !report
                .durations
                .iter()
                .any(|l| l.name == "portal_screencast.pts_to_arrival")
        );
    }

    /// A screen cast capture whose compositor named `named` as the clock of
    /// its presentation times, taken with an instrument that stamps with
    /// `CLOCK_MONOTONIC`.
    fn cast_naming_the_clock(named: Option<Native>) -> Capture {
        let mut capture = fixture(GNOME_CAST);
        capture.clock.instrument_clock_id = Some(1);
        if let Some(clock_id) = named {
            let mut record = capture
                .records
                .iter()
                .find(|r| r.mechanism_id == cast_timing::MECHANISM_ID && r.member == "stream")
                .unwrap()
                .clone();
            record.member = cast_timing::PRESENTATION_CLOCK_MEMBER.to_owned();
            record.payload = Native::Map(vec![("clock_id".to_owned(), clock_id)]);
            capture.records.push(record);
        }
        capture
    }

    #[test]
    fn a_frames_age_is_computed_when_the_compositors_clock_is_the_instruments() {
        let report = report(&named(vec![cast_naming_the_clock(Some(Native::U32(1)))])).unwrap();
        let age = line(&report, "portal_screencast.pts_to_arrival");
        // The fixture's six buffers came 382 ms after their pts.
        assert_eq!(age.count, 6);
        assert!(
            (age.median_ns as f64 - 382.2e6).abs() < 0.1e6,
            "{}",
            age.median_ns
        );
        assert_eq!(age.clock, ClockSource::KernelMonotonic);
        assert_eq!(age.one_clock, Some(OneClock { clock_id: 1 }));
        assert!(age.rests_on.as_deref().unwrap().contains("clock id 1"));
        assert!(age.left_out.is_none());
        assert!(
            !report
                .refused
                .iter()
                .any(|r| r.name == "portal_screencast.pts_to_arrival")
        );
    }

    #[test]
    fn a_pts_later_than_its_buffers_arrival_is_left_out_and_counted() {
        let mut capture = cast_naming_the_clock(Some(Native::U32(1)));
        let mut changed = false;
        for record in &mut capture.records {
            if record.member != "buffer" || changed {
                continue;
            }
            let arrival = record.instrument_arrival_ns;
            for stamp in &mut record.stamps {
                if stamp.role == "pts" {
                    stamp.value_ns = arrival + 5;
                    changed = true;
                }
            }
        }
        assert!(changed);
        let report = report(&named(vec![capture])).unwrap();
        let age = line(&report, "portal_screencast.pts_to_arrival");
        assert_eq!(age.count, 5);
        assert!(
            age.left_out
                .as_ref()
                .unwrap()
                .reason
                .starts_with("1 time(s) left out")
        );
    }

    #[test]
    fn a_frames_age_is_refused_when_the_clock_is_another_or_was_not_named() {
        for (named_clock, why) in [
            (Some(Native::U32(4)), "named clock id 4"),
            (
                Some(Native::not_read("no wp_presentation")),
                "is not recorded",
            ),
            (None, "is not recorded"),
        ] {
            let report = report(&named(vec![cast_naming_the_clock(named_clock)])).unwrap();
            let refused = report
                .refused
                .iter()
                .find(|r| r.name == "portal_screencast.pts_to_arrival")
                .unwrap();
            assert!(refused.reason.contains(why), "{}", refused.reason);
            assert!(
                !report
                    .durations
                    .iter()
                    .any(|l| l.name == "portal_screencast.pts_to_arrival")
            );
        }
    }

    #[test]
    fn buffers_the_consumer_held_are_in_the_streams_part_of_the_report() {
        let mut capture = fixture(GNOME_CAST);
        let mut record = capture
            .records
            .iter()
            .rfind(|r| r.member == "buffer")
            .unwrap()
            .clone();
        record.member = "buffers_released".to_owned();
        record.batch_ref = None;
        let number = |name: &str, value: u64| (name.to_owned(), Native::U64(value));
        record.payload = Native::Map(vec![
            number("held", 3),
            ("asked".to_owned(), Native::Str("3".to_owned())),
            number("hold_for_ms", 500),
            number("held_for_ns", 501_000_000),
            number("none_arrived_for_ns", 480_000_000),
            number("returned_meanwhile", 2),
            ("why".to_owned(), Native::Str("hold_time_over".to_owned())),
        ]);
        capture.records.push(record);
        let report = report(&named(vec![capture])).unwrap();
        let [stream] = &report.streams[..] else {
            panic!("{:?}", report.streams);
        };
        assert_eq!(stream.held.len(), 1);
        assert_eq!(stream.held[0].held, 3);
        assert_eq!(stream.held[0].returned_meanwhile, 2);
        let text = to_text(&report);
        assert!(
            text.contains(
                "  Buffers held: 3 (asked for 3) were kept 501.0 ms, of the 500 ms asked"
            ),
            "{text}"
        );
        assert!(
            text.contains("and 2 more arrived meanwhile and went back at once"),
            "{text}"
        );
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(
            json["streams"][0]["held"][0]["none_arrived_for_ns"],
            480_000_000
        );
    }

    #[test]
    fn a_screen_casts_negotiation_is_in_the_report_beside_its_figures() {
        let report = report(&named(vec![fixture(GNOME_CAST)])).unwrap();
        let [stream] = &report.streams[..] else {
            panic!("one stream: {:?}", report.streams);
        };
        assert_eq!(stream.node_id, Some(87));
        assert_eq!(stream.states, ["connecting", "paused", "streaming"]);
        assert_eq!(stream.renegotiations, 0);
        let negotiation = stream.negotiation.as_ref().unwrap();
        assert_eq!(negotiation.spa_format.as_deref(), Some("BGRx"));
        assert_eq!(negotiation.buffer_kind.as_deref(), Some("DmaBuf"));
        let text = to_text(&report);
        assert!(
            text.contains("Stream of capture-0.json (PipeWire node 87):"),
            "{text}"
        );
        assert!(
            text.contains(
                "  Negotiated: BGRx (DRM XR24, DRM_FORMAT_XRGB8888), modifier 0x100000000000002"
            ),
            "{text}"
        );
        assert!(
            text.contains("  Stream states: connecting, paused, streaming"),
            "{text}"
        );
        assert!(text.contains("renegotiated 0 time(s)"), "{text}");

        // A capture with no screen cast has no stream section.
        let none = report_of_a_capture_with_no_cast();
        assert!(none.streams.is_empty());
        assert!(!to_text(&none).contains("Stream of"));
    }

    fn report_of_a_capture_with_no_cast() -> TimingReport {
        let mut capture = fixture(GNOME_CAST);
        capture
            .records
            .retain(|record| record.mechanism_id != cast_timing::MECHANISM_ID);
        report(&named(vec![capture])).unwrap()
    }

    #[test]
    fn the_screen_casts_buffer_rate_is_an_estimate_and_says_what_it_is_not() {
        let report = report(&named(vec![fixture(GNOME_CAST)])).unwrap();
        let rate = report
            .rates
            .iter()
            .find(|r| r.name == "portal_screencast.estimated_buffer_rate")
            .unwrap();
        assert_eq!(rate.basis, Basis::Estimated);
        assert_eq!(rate.derived_from, "portal_screencast.buffer_interval");
        assert!(rate.about.contains("not the output's refresh rate"));
        assert!((rate.per_second - 60.0).abs() < 0.2);
    }

    #[test]
    fn the_screen_cast_dialog_wait_is_shown_apart_and_left_out_of_the_working_total() {
        let report = report(&named(vec![fixture(GNOME_CAST)])).unwrap();
        let waited = line(&report, "portal_screencast.open.start");
        assert!(waited.waits_for_person);
        assert_eq!(waited.median_ns, 4_180_000_000);

        let steps = [
            "portal_screencast.open.connect_portal",
            "portal_screencast.open.create_session",
            "portal_screencast.open.select_sources",
            "portal_screencast.open.open_pipewire_remote",
        ];
        let working: u64 = steps.iter().map(|s| line(&report, s).median_ns).sum();
        assert!(steps.iter().all(|s| !line(&report, s).waits_for_person));
        let total = line(&report, "portal_screencast.open.working_total");
        assert_eq!(total.median_ns, working);
        assert_eq!(total.median_ns, 12_500_000);
        assert!(total.about.contains("screen cast session"));
        // The libei steps keep their own names, and this capture has none.
        assert!(!report.durations.iter().any(|l| l.name.starts_with("eis.")));
    }

    #[test]
    fn a_long_wait_between_two_buffers_shows_in_the_interval_line() {
        let report = report(&named(vec![fixture(KDE_CAST)])).unwrap();
        let arrivals = line(&report, "portal_screencast.buffer_interval");
        assert_eq!(arrivals.count, 4);
        assert_eq!(arrivals.max_ns, 216_700_000);
        assert!(arrivals.median_ns < 17_000_000);
        // The producer's own times show the same hole, on its clock.
        let pts = line(&report, "portal_screencast.pts_interval");
        assert_eq!(pts.max_ns, 216_667_000);
    }

    #[test]
    fn a_screen_cast_whose_stream_was_not_read_has_its_steps_and_no_buffer_line() {
        let report = report(&named(vec![fixture(CAST_UNREAD)])).unwrap();
        assert_eq!(
            line(&report, "portal_screencast.open.start").median_ns,
            4_180_000_000
        );
        for name in [
            "portal_screencast.buffer_interval",
            "portal_screencast.pts_interval",
            "portal_screencast.start_to_first_buffer",
        ] {
            assert!(!report.durations.iter().any(|l| l.name == name), "{name}");
        }
        assert!(
            !report
                .rates
                .iter()
                .any(|r| r.name == "portal_screencast.estimated_buffer_rate")
        );
        assert_eq!(report.refused, []);
    }

    #[test]
    fn the_dialog_wait_is_shown_apart_and_left_out_of_the_working_total() {
        let report = report(&named(vec![fixture(GNOME)])).unwrap();
        let waited = line(&report, "eis.open.start");
        assert!(waited.waits_for_person);
        assert_eq!(waited.median_ns, 3_260_000_000);

        let steps = [
            "eis.open.connect_portal",
            "eis.open.create_session",
            "eis.open.select_devices",
            "eis.open.connect_to_eis",
            "eis.open.handshake",
        ];
        let working: u64 = steps.iter().map(|s| line(&report, s).median_ns).sum();
        assert!(steps.iter().all(|s| !line(&report, s).waits_for_person));
        let total = line(&report, "eis.open.working_total");
        assert_eq!(total.median_ns, working);
        assert!(total.median_ns < 20_000_000);
        assert!(!total.waits_for_person);

        let text = to_text(&report);
        assert!(text.contains("(time spent waiting for a person)"));
        // The dissector's own line holds the wait too, so it is long.
        assert!(line(&report, "dissector.eis").median_ns > waited.median_ns);
    }

    #[test]
    fn a_libei_connections_seat_device_and_resume_each_have_a_time_from_the_handshake() {
        let report = report(&named(vec![fixture(GNOME)])).unwrap();
        assert_eq!(line(&report, "eis.handshake_to_seat").median_ns, 1_813_000);
        assert_eq!(
            line(&report, "eis.handshake_to_first_device").median_ns,
            2_773_000
        );
        assert_eq!(
            line(&report, "eis.handshake_to_first_resume").median_ns,
            4_073_000
        );
        assert!(
            line(&report, "eis.handshake_to_first_resume")
                .about
                .contains("when input can first be sent")
        );

        // What never came has no line, and is not a zero.
        let mut no_seat = fixture(GNOME);
        no_seat.records.retain(|r| {
            r.mechanism_id != "eis"
                || !matches!(
                    r.member.as_str(),
                    "seat_added" | "seat_bound" | "device_added" | "device_resumed"
                )
        });
        let report = super::report(&named(vec![no_seat])).unwrap();
        for name in [
            "eis.handshake_to_seat",
            "eis.handshake_to_first_device",
            "eis.handshake_to_first_resume",
        ] {
            assert!(!report.durations.iter().any(|l| l.name == name), "{name}");
        }
        assert_eq!(line(&report, "eis.open.handshake").count, 1);
    }

    const LEGS: [&str; 2] = [
        "glass.animation.wlr_screencopy.committed_to_presented",
        "glass.animation.wlr_screencopy.presented_to_captured",
    ];

    #[test]
    fn input_to_pixels_is_timed_and_the_compositors_legs_only_on_the_clock_id_check() {
        let animate = fixture(include_str!(
            "../../tests/fixtures/captures/sway-screen-animate.json"
        ));
        let capture = fixture(include_str!(
            "../../tests/fixtures/captures/sway-capture-markers.json"
        ));
        // The animation alone: Its own schedule, and no loop figure.
        let alone = report(&named(vec![animate.clone()])).unwrap();
        let lateness = line(&alone, "animation.deadline_to_commit");
        assert_eq!((lateness.count, lateness.median_ns), (15, 60_000));
        assert_eq!(lateness.clock, ClockSource::InstrumentArrival);
        assert_eq!(
            line(&alone, "animation.presented_interval").clock,
            ClockSource::KernelMonotonic
        );
        assert!(
            alone
                .durations
                .iter()
                .all(|l| !l.name.starts_with("glass."))
        );

        // The capture alone: What reading each buffer cost.
        let read = report(&named(vec![capture.clone()])).unwrap();
        let cost = line(&read, "wlr_screencopy.marker_read");
        assert_eq!(
            (cost.count, cost.min_ns, cost.max_ns),
            (14, 350_000, 1_900_000)
        );
        assert_eq!(cost.basis, Basis::Measured);

        // Both: From a commit to the buffer that shows it, named for the
        // route. Both headers record that the instrument stamps with clock
        // id 1, which is the id the compositor named, so the two legs
        // through the compositor's time are computed and say what they rest
        // on.
        let both = report(&named(vec![animate.clone(), capture.clone()])).unwrap();
        let captured = line(
            &both,
            "glass.animation.wlr_screencopy.committed_to_captured",
        );
        assert_eq!((captured.count, captured.min_ns), (12, 12_400_000));
        assert_eq!(captured.clock, ClockSource::InstrumentArrival);
        assert_eq!(captured.one_clock, None);
        let to_presented = line(&both, LEGS[0]);
        assert_eq!(
            (to_presented.count, to_presented.median_ns),
            (14, 10_200_000)
        );
        let to_captured = line(&both, LEGS[1]);
        assert_eq!((to_captured.count, to_captured.min_ns), (12, 2_200_000));
        assert_eq!(to_captured.clock, ClockSource::KernelMonotonic);
        for leg in [to_presented, to_captured] {
            assert_eq!(leg.one_clock, Some(OneClock { clock_id: 1 }));
            assert!(leg.rests_on.as_ref().unwrap().contains("clock id 1"));
            assert!(both.refused.iter().all(|r| r.name != leg.name));
        }
        let said = to_text(&both);
        assert!(said.contains("one clock by check: Clock id 1"), "{said}");

        // The same pair with a header that does not say which clock the
        // instrument stamps with, as an older build wrote it, or says
        // another: Both legs that touch that capture are refused, with why.
        for (clock_id, why) in [
            (None, "does not record the id of the clock"),
            (Some(4), "stamps with clock id 4"),
        ] {
            let mut older = capture.clone();
            older.clock.instrument_clock_id = clock_id;
            let report = report(&named(vec![animate.clone(), older])).unwrap();
            assert!(line(&report, LEGS[0]).one_clock.is_some());
            assert!(report.durations.iter().all(|l| l.name != LEGS[1]));
            let refusal = report.refused.iter().find(|r| r.name == LEGS[1]).unwrap();
            assert!(refusal.reason.contains("kernel_monotonic"));
            assert!(refusal.reason.contains(why), "{}", refusal.reason);
        }
    }

    #[test]
    fn the_input_form_is_timed_and_its_legs_through_the_compositors_time_are_refused() {
        let input = report(&named(vec![
            fixture(include_str!(
                "../../tests/fixtures/captures/sway-inject-keys.json"
            )),
            fixture(include_str!(
                "../../tests/fixtures/captures/sway-witness-markers.json"
            )),
            fixture(include_str!(
                "../../tests/fixtures/captures/sway-capture-witness-markers.json"
            )),
        ]))
        .unwrap();
        let whole = line(&input, "glass.input.wlr_screencopy.requested_to_captured");
        assert_eq!(
            (whole.count, whole.min_ns, whole.max_ns),
            (4, 15_150_000, 15_540_000)
        );
        assert_eq!(
            line(&input, "glass.input.wlr_screencopy.delivered_to_committed").median_ns,
            250_000
        );
        // These three are of a build that did not record the instrument's
        // clock id, so the legs through the compositor's time stay refused.
        for refused in [
            "glass.input.wlr_screencopy.committed_to_presented",
            "glass.input.wlr_screencopy.presented_to_captured",
        ] {
            let refusal = input.refused.iter().find(|r| r.name == refused).unwrap();
            assert!(
                refusal.reason.contains("kernel_monotonic")
                    && refusal.reason.contains("not taken for one clock"),
                "{}",
                refusal.reason
            );
            assert!(input.durations.iter().all(|l| l.name != refused));
        }
    }

    /// What the machine spent is given for each capture that holds the
    /// counters, by itself and with its two records, and is no line among
    /// the durations. A capture of a build before the counters has none,
    /// and the report then says nothing of it.
    #[test]
    fn what_the_machine_spent_is_given_for_each_capture_that_holds_the_counters() {
        const LOAD: &str = include_str!("../../tests/fixtures/captures/sway-load-cpu.json");
        const KWIN: &str = include_str!("../../tests/fixtures/captures/kwin-witness-by-peer.json");
        const LISTENER: &str =
            include_str!("../../tests/fixtures/captures/kwin-witness-by-listener.json");
        let with = report(&named(vec![fixture(LOAD)])).unwrap();
        let [over] = &with.machine[..] else {
            panic!(
                "one capture, one reading of what was spent: {:?}",
                with.machine
            );
        };
        let process = over.spent.compositor_process.as_ref().unwrap();
        assert_eq!((process.user_ticks, process.system_ticks), (310, 95));
        assert_eq!(over.spent.machine.as_ref().unwrap().total_ticks, 480_000);
        assert!(with.durations.iter().all(|l| !l.name.contains("machine")));
        let said = to_text(&with);
        assert!(
            said.contains("The process at the Wayland socket (pid 1211, `sway`)"),
            "{said}"
        );
        let document = serde_json::to_value(&with).unwrap();
        assert_eq!(document["machine"][0]["from"]["record"], 0);
        assert_eq!(
            document["machine"][0]["compositor_process"]["user_ticks"],
            310
        );

        // A build that found the compositor as the holder of its connection's
        // server end names it, and the wrapper that made the socket beside it.
        let kwin = report(&named(vec![fixture(KWIN)])).unwrap();
        let said = to_text(&kwin);
        assert!(
            said.contains(
                "The compositor's process, which holds the server end of the instrument's Wayland \
                 connection (pid 1317, `kwin_wayland`): 28 ticks in user mode and 36 in system mode"
            ),
            "{said}"
        );
        assert!(
            said.contains(
                "The Wayland socket was made by another process, pid 1309 (`kwin_wayland_wr`)"
            ),
            "{said}"
        );
        let document = serde_json::to_value(&kwin).unwrap();
        assert_eq!(
            document["machine"][0]["compositor_found_by"],
            "connection_peer"
        );
        assert_eq!(document["machine"][0]["socket_creator"]["pid"], 1309);
        assert!(
            serde_json::to_value(&with).unwrap()["machine"][0]
                .get("socket_creator")
                .is_none()
        );

        // Where unix_diag was not loaded, a build that looks up the holders of
        // the listening socket names the compositor found that way and says
        // why the first lookup took none.
        let listener = report(&named(vec![fixture(LISTENER)])).unwrap();
        let said = to_text(&listener);
        assert!(
            said.contains(
                "The compositor's process, which holds the listening Wayland socket (pid 1311, \
                 `kwin_wayland`), taken since no holder of the connection's server end was (the \
                 kernel's unix_diag is not in /proc/modules nor in modules.builtin"
            ),
            "{said}"
        );
        assert!(
            said.contains("23 ticks in user mode and 8 in system mode"),
            "{said}"
        );
        assert!(
            said.contains(
                "The Wayland socket was made by another process, pid 1305 (`kwin_wayland_wr`)"
            ),
            "{said}"
        );
        let document = serde_json::to_value(&listener).unwrap();
        assert_eq!(
            document["machine"][0]["compositor_found_by"],
            "listening_holder"
        );
        assert!(
            document["machine"][0]
                .get("why_not_listening_holder")
                .is_none()
        );

        let without = report(&named(vec![fixture(SWAY)])).unwrap();
        assert!(without.machine.is_empty());
        assert!(!to_text(&without).contains("Processor time"));
        assert!(
            serde_json::to_value(&without)
                .unwrap()
                .get("machine")
                .is_none()
        );
    }

    #[test]
    fn the_fixtures_of_two_machines_are_not_combined_and_one_twice_is() {
        let refused = report(&named(vec![fixture(SWAY), fixture(GNOME)])).unwrap_err();
        assert!(refused.reason.contains("different machine identifiers"));

        let pooled = report(&named(vec![fixture(GNOME), fixture(GNOME)])).unwrap();
        assert_eq!(line(&pooled, "capture.window").count, 2);
        assert_eq!(line(&pooled, "eis.open.handshake").count, 2);
    }

    #[test]
    fn lengths_read_in_the_unit_that_fits() {
        assert_eq!(readable(950.0), "950 ns");
        assert_eq!(readable(12_400.0), "12.4 us");
        assert_eq!(readable(16_670_000.0), "16.67 ms");
        assert_eq!(readable(2_500_000_000.0), "2.500 s");
    }
}
