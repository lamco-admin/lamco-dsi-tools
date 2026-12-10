//! Input to pixels: A frame a window committed, paired with the captured
//! buffer that shows it, and the times between.
//!
//! A window of the toolkit draws a screen marker whose counter is the number
//! of the frame it commits, and records that commit with its frame callback
//! and its presentation feedback. A capture taken with pixel reading on
//! records the counter it read in each buffer. The two pair by counter. They
//! are on one clock only when both captures name one machine and one boot,
//! which is checked before anything here is called.
//!
//! Two forms. The animation of `dsido screen animate` and a capture give, for
//! each frame, the time from its commit to the buffer that shows it arriving,
//! and which frames the capture route did not deliver or delivered twice.
//! An injection, the witness of `dsisee input witness --markers` and a
//! capture give the whole path of an input event: From the step being
//! requested, to the event being delivered, to the frame committed in answer,
//! to the captured buffer that shows that frame.
//!
//! Every figure names its clock. The instrument's own stamps (a step
//! requested, an event arriving, a commit, a buffer arriving) are on one
//! clock and give lengths. The time the compositor says a frame was presented
//! is on the clock the compositor names, so the two legs that end or begin
//! there are computed in one case only, the one `timing::OneClock` checks:
//! The compositor named that clock by the id the instrument stamps with, as
//! the headers of the captures record it, on one machine and boot. Each
//! figure computed that way says that it rests on the check. In every other
//! case the two legs are asked for and refused with the reason, as the
//! closed loop refuses the same, and what stands in their place is the time
//! the window was told of the presentation, which is an upper bound, and the
//! whole from the commit to the captured buffer. The whole path is measured
//! from its two end stamps and never added up from its legs.
//!
//! A frame is paired with the first buffer that was decoded, shows its
//! counter and its emitter, and arrived at or after the frame was committed.
//! Nothing else ties the two: Two windows of the toolkit showing markers of
//! one emitter at once would be taken for one another.

use std::collections::BTreeMap;
use std::fmt::Write;

use serde::Serialize;

use super::closed_loop::{self, Refused};
use super::frame_timing;
use super::injection;
use super::timing_report::LeftOut;
use crate::capture::Capture;
use crate::record::{Native, Record};
use crate::timing::{ClockIdentity, Distribution, MeasuredDuration, OneClock, Stamp};

/// The records of one capture with the clock its header names, which is
/// what a time of the compositor's is checked against.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Taken<'a> {
    pub clock: &'a ClockIdentity,
    pub records: &'a [Record],
}

impl<'a> Taken<'a> {
    pub(crate) fn of(capture: &'a Capture) -> Self {
        Self {
            clock: &capture.clock,
            records: &capture.records,
        }
    }
}

/// Whether the time a `presented` record holds is on the clock the
/// instrument stamps with: The clock id the record says the compositor
/// named, against the header of the capture that holds it and, for an
/// arrival in another capture, that capture's header.
pub(crate) fn presented_on_instrument_clock(
    presented: Option<&Record>,
    beside: &ClockIdentity,
    against: Option<&ClockIdentity>,
) -> Result<OneClock, String> {
    OneClock::check(
        presented.and_then(|record| number(record, "clock_id")),
        beside,
        against,
    )
}

/// Whether the time a `presented` record holds cannot be on the clock the
/// compositor named for it: The record names `CLOCK_MONOTONIC` by id, and
/// the time is later than the record's own arrival
/// (`timing::OneClock::NOT_AFTER_ARRIVAL`). A record that names another
/// clock, or none, is not held to the rule, since nothing says what its
/// times may be.
pub(crate) fn presented_after_arrival(record: &Record) -> bool {
    OneClock::names_monotonic(number(record, "clock_id"))
        && record.stamp("presented").is_some_and(|presented| {
            !OneClock::could_be_monotonic(presented.value_ns, record.instrument_arrival_ns)
        })
}

/// The `presented` record of a frame, where its time may be used, and
/// whether one was there and was left out.
fn presented_kept(presented: Option<&Record>) -> (Option<&Record>, bool) {
    match presented {
        Some(record) if presented_after_arrival(record) => (None, true),
        other => (other, false),
    }
}

/// The animation's mechanism identifier, which is a driver's.
pub(crate) const ANIMATION: &str = "animate-screen";

/// The member a capture route records what it read of a buffer under.
pub(crate) const MARKER_READ: &str = crate::capture::MARKER_READ_MEMBER;

/// The capture routes that read markers, each with the member whose arrival
/// is the arrival of a buffer.
pub(crate) const ROUTES: [(&str, &str); 3] = [
    ("ext-image-copy", "ready"),
    ("wlr-screencopy", "ready"),
    ("portal-screencast", "buffer"),
];

/// The names of the figures.
pub(crate) const REQUESTED_TO_DELIVERED: &str = "glass.requested_to_delivered";
pub(crate) const DELIVERED_TO_COMMITTED: &str = "glass.delivered_to_committed";
pub(crate) const COMMITTED_TO_PRESENTED: &str = "glass.committed_to_presented";
pub(crate) const COMMITTED_TO_PRESENTED_TOLD: &str = "glass.committed_to_presented_told";
pub(crate) const PRESENTED_TO_CAPTURED: &str = "glass.presented_to_captured";
pub(crate) const COMMITTED_TO_CAPTURED: &str = "glass.committed_to_captured";
pub(crate) const REQUESTED_TO_CAPTURED: &str = "glass.requested_to_captured";

/// What each figure is, for a line of a report.
const ABOUT: [(&str, &str); 7] = [
    (
        REQUESTED_TO_DELIVERED,
        "from a step being requested to its event arriving at the witness",
    ),
    (
        DELIVERED_TO_COMMITTED,
        "from the event arriving to the witness committing the frame that answers it",
    ),
    (
        COMMITTED_TO_PRESENTED,
        "from a frame being committed to the time the compositor says it was presented",
    ),
    (
        COMMITTED_TO_PRESENTED_TOLD,
        "from a frame being committed to its window being told it was presented (an upper bound)",
    ),
    (
        PRESENTED_TO_CAPTURED,
        "from the time the compositor says a frame was presented to the captured buffer that \
         shows it arriving",
    ),
    (
        COMMITTED_TO_CAPTURED,
        "from a frame being committed to the captured buffer that shows it arriving",
    ),
    (
        REQUESTED_TO_CAPTURED,
        "from a step being requested to the captured buffer that shows its effect arriving: \
         Input to pixels",
    ),
];

fn about(name: &str) -> &'static str {
    ABOUT
        .iter()
        .find(|(known, _)| *known == name)
        .map_or("", |(_, about)| about)
}

fn number(record: &Record, key: &str) -> Option<u64> {
    record.field(key).and_then(Native::as_u64)
}

fn text<'a>(record: &'a Record, key: &str) -> Option<&'a str> {
    record.field(key).and_then(Native::as_str)
}

/// Whether a record is a window's commit of a frame that carries a marker.
fn is_marked_commit(record: &Record) -> bool {
    record.member == "commit" && number(record, "marker").is_some()
}

/// Whether a set of records holds frames a window marked.
pub(crate) fn holds_marked_frames(records: &[Record], mechanism: &str) -> bool {
    records
        .iter()
        .any(|r| r.mechanism_id == mechanism && is_marked_commit(r))
}

/// One frame a window committed with a marker.
struct Frame<'a> {
    commit: u64,
    counter: u64,
    record: &'a Record,
    /// The time the compositor says it was presented, on the compositor's
    /// clock, and when the window was told, on the instrument's.
    presented: Option<&'a Record>,
    discarded: bool,
}

fn frames<'a>(records: &'a [Record], mechanism: &str) -> Vec<Frame<'a>> {
    let own = || records.iter().filter(|r| r.mechanism_id == mechanism);
    let mut by_commit: BTreeMap<(&str, u64), &Record> = BTreeMap::new();
    for record in own() {
        if let Some(commit) = number(record, "commit")
            && matches!(record.member.as_str(), "presented" | "discarded")
        {
            by_commit
                .entry((record.member.as_str(), commit))
                .or_insert(record);
        }
    }
    own()
        .filter(|r| is_marked_commit(r))
        .filter_map(|record| {
            let commit = number(record, "commit")?;
            Some(Frame {
                commit,
                counter: number(record, "marker")?,
                record,
                presented: by_commit.get(&("presented", commit)).copied(),
                discarded: by_commit.contains_key(&("discarded", commit)),
            })
        })
        .collect()
}

/// One buffer a capture looked for a marker in.
struct Read<'a> {
    index: usize,
    record: &'a Record,
    /// When the buffer arrived, on the instrument's clock.
    arrived: Option<&'a Stamp>,
}

impl Read<'_> {
    fn outcome(&self) -> &str {
        text(self.record, "outcome").unwrap_or("")
    }

    fn shows(&self, counter: u64, emitter: &str) -> bool {
        self.outcome() == "decoded"
            && number(self.record, "counter") == Some(counter)
            && text(self.record, "emitter") == Some(emitter)
    }
}

/// The buffers of one route, in the order they arrived.
fn reads<'a>(records: &'a [Record], route: &str) -> Vec<Read<'a>> {
    let arrival_member = ROUTES
        .iter()
        .find(|(mechanism, _)| *mechanism == route)
        .map_or("ready", |(_, member)| member);
    let stream_of = |record: &Record| record.resource.as_ref().map(|resource| resource.id);
    let mut arrivals: BTreeMap<(Option<u64>, u64), &Stamp> = BTreeMap::new();
    for record in records
        .iter()
        .filter(|r| r.mechanism_id == route && r.member == arrival_member)
    {
        // The frames of a Wayland route are one series; a screen cast has a
        // series for each stream.
        let stream = (arrival_member == "buffer")
            .then(|| stream_of(record))
            .flatten();
        if let (Some(batch), Some(stamp)) = (record.batch_ref, record.stamp("observed")) {
            arrivals.insert((stream, batch), stamp);
        }
    }
    records
        .iter()
        .enumerate()
        .filter(|(_, r)| r.mechanism_id == route && r.member == MARKER_READ)
        .map(|(index, record)| {
            let stream = (arrival_member == "buffer")
                .then(|| stream_of(record))
                .flatten();
            Read {
                index,
                record,
                arrived: record
                    .batch_ref
                    .and_then(|batch| arrivals.get(&(stream, batch)).copied()),
            }
        })
        .collect()
}

/// The routes whose marker reads a set of records holds.
pub(crate) fn routes_read(records: &[Record]) -> Vec<String> {
    let mut routes: Vec<String> = Vec::new();
    for record in records.iter().filter(|r| r.member == MARKER_READ) {
        if !routes.iter().any(|known| *known == record.mechanism_id) {
            routes.push(record.mechanism_id.to_string());
        }
    }
    routes
}

/// What a capture's pixel reading came to, buffer by buffer.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub(crate) struct ReadAccount {
    /// Buffers a marker was looked for in, or would have been.
    pub buffers: usize,
    pub decoded: usize,
    /// A marker's frame was found and its cells carried no valid check value.
    pub not_decodable: usize,
    /// The buffer was read and showed no marker.
    pub not_found: usize,
    /// The buffer's memory was not read, with each reason and how often.
    pub not_read: usize,
    pub not_read_reasons: BTreeMap<String, usize>,
    /// The paths the buffers were read through, or were tried through and
    /// refused, each with how often: The records' `read_path`. Empty for a
    /// route that has one path and names none, which is a Wayland route into
    /// shared memory.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub read_paths: BTreeMap<String, usize>,
    /// Buffers read from the bottom up, as a route that hands them over
    /// upside down has them.
    pub flipped: usize,
    /// The lowest confidence among the buffers decoded.
    pub lowest_confidence: Option<String>,
    /// What the route says it read the pixels from.
    pub memory: Option<String>,
    /// What the rows of the buffers searched with no marker decoded held, as
    /// their records count it. Absent where no record holds the figures,
    /// which is every capture of a build before 2026-12-04.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rows_held: Option<HeldAccount>,
}

/// What the rows of the buffers with no marker decoded held, summed from
/// the `rows_held` of their records. Each buffer is in the first group it
/// fits, in the order of the members. It is what was read and says nothing
/// of why.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub(crate) struct HeldAccount {
    /// Buffers searched with no marker decoded, `not_found` and
    /// `not_decodable` together.
    pub unmarked: usize,
    /// Of those, the buffers whose record counts what their rows held.
    pub counted: usize,
    /// Every byte of every pixel zero.
    pub only_zero: usize,
    /// One value in every pixel, not zero, by its four bytes in the order of
    /// memory, each with how many buffers held it.
    pub one_value: BTreeMap<String, usize>,
    /// Several values, and the three color bytes of every pixel zero.
    pub colors_zero: usize,
    /// More distinct values than the record counted to.
    pub more_values: usize,
    /// The most a record counted to, where one stopped counting.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counted_to: Option<u64>,
    /// From two distinct values to as many as were counted, with the most
    /// any of them held.
    pub few_values: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub most_few: Option<u64>,
    /// Buffers every row of which was byte for byte the first, whatever
    /// group they are in.
    pub rows_alike: usize,
    /// Buffers whose rows were not counted, each reason with how often.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub not_counted: BTreeMap<String, usize>,
}

impl HeldAccount {
    /// Add one record's `rows_held`. A record without one adds nothing.
    fn add(&mut self, held: Option<&Native>) {
        let Some(held) = held else {
            return;
        };
        if let Some(why) = held.why_not_read() {
            *self.not_counted.entry(why.to_owned()).or_default() += 1;
            return;
        }
        self.counted += 1;
        let figure = |name: &str| held.get(name).and_then(Native::as_u64);
        let pixels = figure("pixels");
        if figure("rows").is_some() && figure("rows_like_first") == figure("rows") {
            self.rows_alike += 1;
        }
        if let Some(value) = only_value(held) {
            if value == [0; 4] {
                self.only_zero += 1;
            } else {
                *self
                    .one_value
                    .entry(
                        value
                            .iter()
                            .map(|byte| format!("{byte:02x}"))
                            .collect::<Vec<_>>()
                            .join(" "),
                    )
                    .or_default() += 1;
            }
        } else if pixels.is_some() && figure("color_zero") == pixels {
            self.colors_zero += 1;
        } else if let Some(cap) = figure("distinct_values_more_than") {
            self.more_values += 1;
            self.counted_to = Some(self.counted_to.map_or(cap, |most| most.max(cap)));
        } else if let Some(count) = figure("distinct_values") {
            self.few_values += 1;
            self.most_few = Some(self.most_few.map_or(count, |most| most.max(count)));
        }
    }

    /// The line a report prints: What the rows held, as read.
    pub(crate) fn line(&self) -> Option<String> {
        if self.counted == 0 && self.not_counted.is_empty() {
            return None;
        }
        let mut parts = Vec::new();
        if self.only_zero > 0 {
            parts.push(format!("{} held only zero bytes", self.only_zero));
        }
        if !self.one_value.is_empty() {
            let values: Vec<String> = self
                .one_value
                .iter()
                .map(|(value, count)| format!("{value} in {count}"))
                .collect();
            parts.push(format!(
                "{} held one value in every pixel ({})",
                self.one_value.values().sum::<usize>(),
                values.join(", ")
            ));
        }
        if self.colors_zero > 0 {
            parts.push(format!(
                "{} held several values, each with its three color bytes zero",
                self.colors_zero
            ));
        }
        if let Some(most) = self.most_few {
            parts.push(format!(
                "{} held from 2 to {most} distinct values",
                self.few_values
            ));
        }
        if let Some(cap) = self.counted_to {
            parts.push(format!(
                "{} held more than {cap} distinct values",
                self.more_values
            ));
        }
        if self.counted > 0 {
            parts.push(format!(
                "{} had every row byte for byte the same as the first",
                self.rows_alike
            ));
        }
        for (why, count) in &self.not_counted {
            parts.push(format!("{count} not counted: {why}"));
        }
        Some(format!(
            "What the rows held, as read, of {} of {} buffer(s) with no marker decoded: {}.",
            self.counted,
            self.unmarked,
            parts.join("; ")
        ))
    }
}

/// The four bytes of a `rows_held`'s `only_value`, when it has one.
fn only_value(held: &Native) -> Option<[u8; 4]> {
    let Some(Native::List(bytes)) = held.get("only_value") else {
        return None;
    };
    let bytes: Vec<u8> = bytes
        .iter()
        .filter_map(|byte| u8::try_from(byte.as_u64()?).ok())
        .collect();
    <[u8; 4]>::try_from(bytes).ok()
}

/// Sum up the marker reads of one route.
pub(crate) fn read_account(records: &[Record], route: &str) -> ReadAccount {
    let mut account = ReadAccount::default();
    let mut held = HeldAccount::default();
    let mut lowest: Option<f64> = None;
    for record in records
        .iter()
        .filter(|r| r.mechanism_id == route && r.member == MARKER_READ)
    {
        account.buffers += 1;
        if let Some(path) = text(record, "read_path") {
            *account.read_paths.entry(path.to_owned()).or_default() += 1;
        }
        match text(record, "outcome") {
            Some("decoded") => {
                account.decoded += 1;
                if let Some(Native::F64(confidence)) = record.field("confidence") {
                    lowest = Some(lowest.map_or(*confidence, |low| low.min(*confidence)));
                }
                if text(record, "orientation") == Some("flipped_vertically") {
                    account.flipped += 1;
                }
            }
            Some("not_decodable") => {
                account.not_decodable += 1;
                held.unmarked += 1;
                held.add(record.field("rows_held"));
            }
            Some("not_found") => {
                account.not_found += 1;
                held.unmarked += 1;
                held.add(record.field("rows_held"));
            }
            _ => {
                account.not_read += 1;
                let reason = text(record, "reason").unwrap_or("no reason was recorded");
                *account
                    .not_read_reasons
                    .entry(reason.to_owned())
                    .or_default() += 1;
            }
        }
        if account.memory.is_none() {
            account.memory = text(record, "memory").map(str::to_owned);
        }
    }
    account.lowest_confidence = lowest.map(|low| format!("{low:.3}"));
    account.rows_held = (held.counted > 0 || !held.not_counted.is_empty()).then_some(held);
    account
}

/// How the frames a window committed fared, as far as two captures show.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub(crate) struct FrameAccount {
    /// Frames the window committed with a marker.
    pub committed: usize,
    /// Of those, frames the compositor said it presented, and frames it said
    /// it did not, which a later commit replaced before they were shown.
    pub presented: usize,
    pub discarded: usize,
    /// Frames with neither: The compositor offers no presentation feedback,
    /// or the window was closed before the feedback came.
    pub no_feedback: usize,
    /// Frames a captured buffer showed.
    pub captured: usize,
    /// Frames committed before the first frame the capture showed or after
    /// the last. The capture was not running, or not yet reading, for them.
    pub outside_the_capture: usize,
    /// Frames between the first and the last the capture showed that no
    /// buffer showed, by what the compositor said of each: Presented, so the
    /// capture route did not deliver a frame that was on the screen; not
    /// presented; and nothing said.
    pub dropped_by_the_route: Vec<u64>,
    /// Presented frames no buffer was decoded for, where a buffer that
    /// arrived between those of the frames on either side was searched and
    /// not decoded. That buffer may have shown the frame, so the frame is
    /// not counted as dropped, and not as captured.
    pub presented_and_in_doubt: usize,
    pub skipped_not_presented: usize,
    pub skipped_no_feedback: usize,
    /// Buffers that showed a frame an earlier buffer had shown already.
    pub repeated_buffers: usize,
    /// Buffers decoded that showed no frame of the window's capture: A
    /// marker of another emitter, or a counter the window did not commit.
    pub unpaired_buffers: usize,
    /// Buffers that arrived before the first marked frame was committed, and
    /// buffers that arrived after the last was committed, that showed a
    /// frame again or were not decoded. The window was not presenting then:
    /// A capture that outlasts an animation records the still screen. They
    /// are counted here and not as repeated.
    pub buffers_before_the_frames: usize,
    pub buffers_after_the_frames: usize,
    /// Why no frame was paired with a buffer, when none was: What the
    /// pairing needs and did not find, from the two sets of records. Empty
    /// when a frame was paired.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub nothing_paired_because: Vec<String>,
}

/// One frame and the buffer that showed it.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct FramePair {
    pub commit: u64,
    pub counter: u64,
    /// The index of the `marker_read` record in the capture.
    pub read_record: usize,
    pub committed_to_captured_ns: Option<u64>,
    pub committed_to_presented_told_ns: Option<u64>,
}

/// One input event's path, as far as the three captures show it.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct EventPath {
    /// The step's number in the injection, and its member.
    pub seq: u64,
    pub step: String,
    /// The event's number in the witness capture.
    pub event: u64,
    /// The commit that answered it and the counter its frame carries. Absent
    /// when the witness committed no marked frame after the event.
    pub commit: Option<u64>,
    pub counter: Option<u64>,
    /// Whether a captured buffer showed that frame.
    pub captured: bool,
    pub requested_to_delivered_ns: Option<u64>,
    pub delivered_to_committed_ns: Option<u64>,
    pub committed_to_presented_told_ns: Option<u64>,
    pub committed_to_captured_ns: Option<u64>,
    pub requested_to_captured_ns: Option<u64>,
}

/// One figure of the report: Its name, the clock it is on and its
/// distribution. Absent figures are not listed.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Figure {
    pub name: &'static str,
    /// The clock of the figure's start stamp.
    pub clock: &'static str,
    pub about: &'static str,
    /// For a figure between a time of the compositor's and an arrival: The
    /// check by which the two are one clock, and what it rests on in words.
    /// Absent for a figure whose two stamps carry one clock name.
    pub one_clock: Option<OneClock>,
    pub rests_on: Option<String>,
    pub distribution: Distribution,
    /// Frames whose presentation time this figure left out, since it cannot
    /// be on the clock the compositor named. Absent when none was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left_out: Option<LeftOut>,
}

/// Which two or three captures a report was made from.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Form {
    /// An animation and a capture.
    Animation,
    /// An injection, a witness and a capture.
    InputToPixels,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct GlassReport {
    pub form: Form,
    /// The capture route the buffers came through, by its mechanism.
    pub capture_route: String,
    /// The emitter whose markers were paired.
    pub emitter: &'static str,
    pub reads: ReadAccount,
    pub frames: FrameAccount,
    pub figures: Vec<Figure>,
    pub not_computed: Vec<Refused>,
    /// The animation form: Each frame a buffer showed.
    pub frame_pairs: Vec<FramePair>,
    /// The input form: Each step the witness saw, with how far it got.
    pub events: Vec<EventPath>,
    /// The input form: Steps a window can see, and those the witness saw.
    pub steps: usize,
    pub steps_seen: usize,
    /// The injector's mechanism identifier, in the input form.
    pub injection_route: Option<String>,
}

impl GlassReport {
    /// Whether every frame that was to be captured was: In the animation
    /// form, at least one frame was captured and every presented frame
    /// between the first and the last of those was shown by a buffer that
    /// was decoded; in the input form, every step was seen, answered with a
    /// marked frame, and that frame was captured.
    pub(crate) fn closed(&self) -> bool {
        match self.form {
            Form::Animation => {
                self.frames.captured > 0
                    && self.frames.dropped_by_the_route.is_empty()
                    && self.frames.presented_and_in_doubt == 0
            }
            Form::InputToPixels => {
                self.steps > 0
                    && self.steps_seen == self.steps
                    && self.events.iter().all(|event| event.captured)
            }
        }
    }
}

/// The spans of the figures, gathered before they are summarized.
#[derive(Default)]
struct Spans {
    series: Vec<(&'static str, Vec<MeasuredDuration>)>,
    /// The first span of each figure whose stamps are on two clocks, with
    /// why the two were not taken for one. It has no length, and is what
    /// the figure is refused with.
    across: Vec<(&'static str, MeasuredDuration, Option<String>)>,
    /// Spans of each figure not taken, since the compositor's time they
    /// would start or end at cannot be on the clock it named.
    left_out: Vec<(&'static str, usize)>,
}

/// Why a span on two clocks has no length, in the words of the refusal.
pub(crate) fn two_clock_reason(span: &MeasuredDuration, not_one: Option<&str>) -> String {
    let mut reason = format!(
        "its start (`{}`) is on the {} clock and its end (`{}`) on the {} clock, and a duration \
         across two clocks is not computed",
        span.start.role,
        span.start.clock.label(),
        span.end.role,
        span.end.clock.label()
    );
    if let Some(why) = not_one {
        reason.push_str(&OneClock::not_taken(why));
    }
    reason
}

impl Spans {
    /// Count a span of a figure that was not taken, since its time of the
    /// compositor's was left out.
    fn leave_out(&mut self, name: &'static str) {
        match self.left_out.iter_mut().find(|(known, _)| *known == name) {
            Some((_, count)) => *count += 1,
            None => self.left_out.push((name, 1)),
        }
    }

    fn left_out_of(&self, name: &str) -> usize {
        self.left_out
            .iter()
            .find(|(known, _)| *known == name)
            .map_or(0, |(_, count)| *count)
    }

    /// Keep a span under a name. One whose stamps are on two clocks has no
    /// length: It is kept once, to be listed as refused with its clocks.
    fn add(
        &mut self,
        name: &'static str,
        start: Option<&Stamp>,
        end: Option<&Stamp>,
    ) -> Option<u64> {
        self.keep(
            name,
            MeasuredDuration::between(start?.clone(), end?.clone()),
            None,
        )
    }

    /// Keep a span between a time of the compositor's and an arrival. It has
    /// a length only when `check` found the two to be one clock, and is
    /// refused with the check's reason otherwise.
    fn add_checked(
        &mut self,
        name: &'static str,
        start: Option<&Stamp>,
        end: Option<&Stamp>,
        check: &Result<OneClock, String>,
    ) -> Option<u64> {
        let (start, end) = (start?.clone(), end?.clone());
        match check {
            Ok(one) => self.keep(name, MeasuredDuration::on_one_clock(start, end, *one), None),
            Err(why) => self.keep(name, MeasuredDuration::between(start, end), Some(why)),
        }
    }

    fn keep(
        &mut self,
        name: &'static str,
        span: MeasuredDuration,
        not_one: Option<&String>,
    ) -> Option<u64> {
        if span.spans_two_clocks {
            if !self.across.iter().any(|(known, _, _)| *known == name) {
                self.across.push((name, span, not_one.cloned()));
            }
            return None;
        }
        let length = span.elapsed_ns();
        match self.series.iter_mut().find(|(known, _)| *known == name) {
            Some((_, spans)) => spans.push(span),
            None => self.series.push((name, vec![span])),
        }
        length
    }

    fn not_computed(&self) -> Vec<Refused> {
        let every_time_left_out = self
            .left_out
            .iter()
            .filter(|(name, _)| !self.series.iter().any(|(known, _)| known == name))
            .map(|(name, count)| Refused {
                name,
                reason: format!(
                    "{}, and no span was left to compute it from",
                    OneClock::left_out(*count)
                ),
            });
        self.across
            .iter()
            .map(|(name, span, not_one)| Refused {
                name,
                reason: two_clock_reason(span, not_one.as_deref()),
            })
            .chain(every_time_left_out)
            .collect()
    }

    fn figures(&self) -> Vec<Figure> {
        // In the order of the path, whatever order the spans came in.
        ABOUT
            .iter()
            .filter_map(|(name, about)| {
                let (_, spans) = self.series.iter().find(|(known, _)| known == name)?;
                let one_clock = spans.first()?.one_clock;
                Some(Figure {
                    name,
                    clock: spans.first()?.start.clock.label(),
                    about,
                    one_clock,
                    rests_on: one_clock.map(OneClock::basis),
                    distribution: Distribution::of_durations(spans)?,
                    left_out: LeftOut::of(self.left_out_of(name)),
                })
            })
            .collect()
    }
}

/// The durations of one figure, as they were measured, for the timing
/// report.
#[derive(Debug, Clone)]
pub(crate) struct Series {
    pub name: String,
    pub about: &'static str,
    pub spans: Vec<MeasuredDuration>,
    /// For a series that holds the one span a figure is refused with: Why
    /// its two clocks were not taken for one.
    pub not_one_clock: Option<String>,
    /// Spans not taken, since a time of the compositor's they would rest
    /// on cannot be on the clock it named (`OneClock::NOT_AFTER_ARRIVAL`).
    pub left_out: usize,
}

/// The buffer that shows a frame: The first one decoded with the frame's
/// counter and emitter that arrived at or after the commit, and before the
/// counter came round again. `from` is where the search starts, so that a
/// buffer is the first showing of one frame only.
fn showing(
    reads: &[Read<'_>],
    frame: &Frame<'_>,
    emitter: &str,
    reused_at_ns: Option<u64>,
) -> Option<usize> {
    let committed_ns = frame.record.stamp("requested")?.value_ns;
    reads.iter().position(|read| {
        read.shows(frame.counter, emitter)
            && read.arrived.is_some_and(|arrived| {
                arrived.value_ns >= committed_ns
                    && reused_at_ns.is_none_or(|reused| arrived.value_ns < reused)
            })
    })
}

/// A counter is the frame's number modulo this, so the frame this many
/// commits later shows it again.
const COUNTER_SPAN: usize = 65_536;

/// Pair every frame with the buffer that showed it, and account for the
/// frames no buffer showed and the buffers that showed no new frame.
fn pair_frames(
    frames: &[Frame<'_>],
    reads: &[Read<'_>],
    emitter: &str,
) -> (Vec<Option<usize>>, FrameAccount) {
    let paired: Vec<Option<usize>> = frames
        .iter()
        .enumerate()
        .map(|(index, frame)| {
            let reused_at_ns = frames
                .get(index + COUNTER_SPAN)
                .and_then(|later| later.record.stamp("requested"))
                .map(|stamp| stamp.value_ns);
            showing(reads, frame, emitter, reused_at_ns)
        })
        .collect();
    let mut account = FrameAccount {
        committed: frames.len(),
        presented: frames.iter().filter(|f| f.presented.is_some()).count(),
        discarded: frames
            .iter()
            .filter(|f| f.presented.is_none() && f.discarded)
            .count(),
        captured: paired.iter().flatten().count(),
        ..FrameAccount::default()
    };
    account.no_feedback = account.committed - account.presented - account.discarded;

    let first = paired.iter().position(Option::is_some);
    let last = paired.iter().rposition(Option::is_some);
    // Whether a buffer that was searched and not decoded arrived between the
    // buffers of the frames on either side of this one.
    let undecoded_beside = |index: usize| {
        let before = paired[..index].iter().rev().flatten().next();
        let after = paired[index + 1..].iter().flatten().next();
        match (before, after) {
            (Some(before), Some(after)) if before < after => reads[before + 1..*after]
                .iter()
                .any(|read| read.outcome() != "decoded"),
            _ => false,
        }
    };
    for (index, frame) in frames.iter().enumerate() {
        if paired[index].is_some() {
            continue;
        }
        let inside =
            matches!((first, last), (Some(first), Some(last)) if index > first && index < last);
        if !inside {
            account.outside_the_capture += 1;
        } else if frame.presented.is_some() && undecoded_beside(index) {
            account.presented_and_in_doubt += 1;
        } else if frame.presented.is_some() {
            account.dropped_by_the_route.push(frame.counter);
        } else if frame.discarded {
            account.skipped_not_presented += 1;
        } else {
            account.skipped_no_feedback += 1;
        }
    }

    // A buffer that is no frame's first showing either arrived while the
    // window was not presenting, or shows a frame again, or shows none of
    // this window's.
    let committed_ns = |frame: &Frame<'_>| frame.record.stamp("requested").map(|s| s.value_ns);
    let first_commit_ns = frames.first().and_then(committed_ns);
    let last_commit_ns = frames.last().and_then(committed_ns);
    let mut is_first_showing = vec![false; reads.len()];
    for position in paired.iter().flatten() {
        is_first_showing[*position] = true;
    }
    for (position, read) in reads.iter().enumerate() {
        if is_first_showing[position] {
            continue;
        }
        let decoded = read.outcome() == "decoded";
        let counter = number(read.record, "counter");
        let again = decoded
            && text(read.record, "emitter") == Some(emitter)
            && frames
                .iter()
                .zip(&paired)
                .any(|(frame, showing)| Some(frame.counter) == counter && showing.is_some());
        // What a buffer shows comes first: One decoded that shows no frame
        // of this window's is that, whenever it arrived.
        if decoded && !again {
            account.unpaired_buffers += 1;
            continue;
        }
        let arrived_ns = read.arrived.map(|stamp| stamp.value_ns);
        if let (Some(arrived), Some(first)) = (arrived_ns, first_commit_ns)
            && arrived < first
        {
            account.buffers_before_the_frames += 1;
        } else if let (Some(arrived), Some(last)) = (arrived_ns, last_commit_ns)
            && arrived > last
        {
            account.buffers_after_the_frames += 1;
        } else if again {
            account.repeated_buffers += 1;
        }
    }
    if account.captured == 0 {
        account.nothing_paired_because = why_nothing_paired(frames, reads, emitter);
    }
    (paired, account)
}

/// What a capture's buffers were of, as its route recorded the source: The
/// window a source was made from, or the output. Nothing for a route that
/// records no source, which is the portal's, where a person chose it.
fn source_taken(records: &[Record], route: &str) -> Option<String> {
    let source = records.iter().find(|r| {
        r.mechanism_id == route && (r.member == "create_source" || r.field("output_name").is_some())
    })?;
    let named = |key: &str| text(source, key).unwrap_or("-");
    Some(if source.field("toplevel").is_some() {
        format!(
            "The capture's source was the window with the app id `{}` and the title `{}` (asked \
             for as `{}`).",
            named("app_id"),
            named("title"),
            named("asked_for")
        )
    } else {
        format!(
            "The capture's source was the output `{}`.",
            named("output_name")
        )
    })
}

/// Counters as a range for a person: `7`, or `300 to 311`.
fn counter_range(counters: impl Iterator<Item = u64>) -> String {
    let all: Vec<u64> = counters.collect();
    match (all.iter().min(), all.iter().max()) {
        (Some(low), Some(high)) if low == high => low.to_string(),
        (Some(low), Some(high)) => format!("{low} to {high}"),
        _ => "none".to_owned(),
    }
}

/// What is said of buffers none of which was decoded: How many of each
/// outcome, and what each outcome points at.
fn none_decoded(reads: &[Read<'_>]) -> Vec<String> {
    let mut why = Vec::new();
    let count = |outcome: &str| reads.iter().filter(|r| r.outcome() == outcome).count();
    let (not_found, not_decodable) = (count("not_found"), count("not_decodable"));
    let not_read = reads.len() - not_found - not_decodable;
    why.push(format!(
        "None of the {} buffer(s) was decoded: {not_found} showed no marker, {not_decodable} \
         showed one whose cells carried no valid check value, and {not_read} were not read.",
        reads.len()
    ));
    if not_found > 0 {
        why.push(
            "A buffer that shows no marker is of something else than the window that drew \
             them: Another window or another output was captured, the window was covered \
             or not yet mapped, or it was shown with cells under the five buffer pixels the \
             reader finds. A capture of a window (--window) names the window it took in \
             its create_source record."
                .to_owned(),
        );
    }
    if not_read > 0 {
        why.push(
            "The reasons the buffers were not read are listed with the capture route \
             above."
                .to_owned(),
        );
    }
    why
}

/// Why no frame was paired with a buffer. A frame is paired with a buffer
/// that was decoded, carries its emitter and its counter, and arrived at or
/// after its commit. The first of those that no buffer met is named, with
/// what the records hold in its place, so that a report with nothing paired
/// says which half to look at.
fn why_nothing_paired(frames: &[Frame<'_>], reads: &[Read<'_>], emitter: &str) -> Vec<String> {
    let mut why = Vec::new();
    if frames.is_empty() {
        why.push(format!(
            "The capture of the window holds no frame of the {emitter} committed with a marker."
        ));
        return why;
    }
    if reads.is_empty() {
        why.push("The capture holds no buffer a marker was looked for in.".to_owned());
        return why;
    }
    let decoded: Vec<&Read<'_>> = reads.iter().filter(|r| r.outcome() == "decoded").collect();
    if decoded.is_empty() {
        return none_decoded(reads);
    }
    let of_emitter: Vec<&Read<'_>> = decoded
        .iter()
        .copied()
        .filter(|r| text(r.record, "emitter") == Some(emitter))
        .collect();
    if of_emitter.is_empty() {
        let other = text(decoded[0].record, "emitter").unwrap_or("not recorded");
        why.push(format!(
            "The {} buffer(s) decoded carry markers of the emitter `{other}`, and the frames are \
             the {emitter}'s: The capture showed the other window of the toolkit.",
            decoded.len()
        ));
        return why;
    }
    let committed = |counter: u64| frames.iter().any(|frame| frame.counter == counter);
    let known: Vec<&Read<'_>> = of_emitter
        .iter()
        .copied()
        .filter(|r| number(r.record, "counter").is_some_and(committed))
        .collect();
    if known.is_empty() {
        why.push(format!(
            "The buffers decoded carry the counters {}, and the window committed {}: The two \
             captures are not of one run of the window.",
            counter_range(
                of_emitter
                    .iter()
                    .filter_map(|r| number(r.record, "counter"))
            ),
            counter_range(frames.iter().map(|frame| frame.counter))
        ));
        return why;
    }
    let unstamped = known.iter().filter(|r| r.arrived.is_none()).count();
    if unstamped == known.len() {
        why.push(format!(
            "The {unstamped} buffer(s) that carry a counter the window committed have no \
             arrival: The capture holds no record of the buffer's arrival in the batch of its \
             reading, so nothing says when it came."
        ));
        return why;
    }
    // Each such buffer arrived before the frame it shows was committed, by
    // the two captures' stamps. The nearest says by how much.
    let early_by_ns = known
        .iter()
        .filter_map(|r| {
            let arrived = r.arrived?.value_ns;
            let counter = number(r.record, "counter")?;
            frames
                .iter()
                .filter(|frame| frame.counter == counter)
                .filter_map(|frame| frame.record.stamp("requested"))
                .filter_map(|commit| commit.value_ns.checked_sub(arrived))
                .min()
        })
        .min();
    why.push(format!(
        "The {} buffer(s) that carry a counter the window committed each arrived before the \
         commit of that frame{}: The two captures are not of one run of the window, or the \
         counter had come round (it is the frame's number modulo {COUNTER_SPAN}).",
        known.len(),
        early_by_ns.map_or_else(String::new, |ns| format!(
            ", the nearest by {:.3} ms",
            ms(ns)
        ))
    ));
    why
}

/// An animation's frames against a capture's buffers: Each pair, the account
/// of the frames, and the spans.
fn animation_paths(
    animation: Taken<'_>,
    capture: Taken<'_>,
    route: &str,
) -> (Vec<FramePair>, FrameAccount, Spans) {
    let frames = frames(animation.records, ANIMATION);
    let reads = reads(capture.records, route);
    let (paired, account) = pair_frames(&frames, &reads, "animation");
    let mut spans = Spans::default();
    let mut frame_pairs = Vec::new();
    for (frame, showing) in frames.iter().zip(&paired) {
        let committed = frame.record.stamp("requested");
        let told = frame.presented.and_then(|record| record.stamp("observed"));
        let (kept, left_out) = presented_kept(frame.presented);
        let shown = kept.and_then(|record| record.stamp("presented"));
        let told_ns = spans.add(COMMITTED_TO_PRESENTED_TOLD, committed, told);
        if left_out {
            spans.leave_out(COMMITTED_TO_PRESENTED);
        }
        spans.add_checked(
            COMMITTED_TO_PRESENTED,
            committed,
            shown,
            &presented_on_instrument_clock(kept, animation.clock, None),
        );
        let Some(read) = showing.map(|position| &reads[position]) else {
            continue;
        };
        if left_out {
            spans.leave_out(PRESENTED_TO_CAPTURED);
        }
        spans.add_checked(
            PRESENTED_TO_CAPTURED,
            shown,
            read.arrived,
            &presented_on_instrument_clock(kept, animation.clock, Some(capture.clock)),
        );
        frame_pairs.push(FramePair {
            commit: frame.commit,
            counter: frame.counter,
            read_record: read.index,
            committed_to_captured_ns: spans.add(COMMITTED_TO_CAPTURED, committed, read.arrived),
            committed_to_presented_told_ns: told_ns,
        });
    }
    (frame_pairs, account, spans)
}

/// Pair an animation's frames with the buffers of a capture. `route` is the
/// capture route whose reads are used. Both sets of records have to be on one
/// clock, which the caller has checked.
pub(crate) fn pair_animation(animation: Taken<'_>, capture: Taken<'_>, route: &str) -> GlassReport {
    let (frame_pairs, mut account, spans) = animation_paths(animation, capture, route);
    if !account.nothing_paired_because.is_empty() {
        account
            .nothing_paired_because
            .extend(source_taken(capture.records, route));
    }
    GlassReport {
        form: Form::Animation,
        capture_route: route.to_owned(),
        emitter: "animation",
        reads: read_account(capture.records, route),
        frames: account,
        figures: spans.figures(),
        not_computed: spans.not_computed(),
        frame_pairs,
        events: Vec::new(),
        steps: 0,
        steps_seen: 0,
        injection_route: None,
    }
}

/// An injection's steps followed through a witness's events and marked
/// frames to a capture's buffers: Each step's path, the account of the
/// frames, and the spans.
fn input_paths(
    closed: &closed_loop::LoopReport,
    drive: &[Record],
    taken: Taken<'_>,
    capture: Taken<'_>,
    route: &str,
) -> (Vec<EventPath>, FrameAccount, Spans) {
    let witness = taken.records;
    let frames = frames(witness, closed_loop::WITNESS);
    let reads = reads(capture.records, route);
    let (paired, account) = pair_frames(&frames, &reads, "witness");
    let mut spans = Spans::default();
    let mut events = Vec::new();

    for pair in &closed.pairs {
        let step = injection::steps(drive).find(|step| number(step, "seq") == Some(pair.seq));
        let event = witness.iter().find(|record| {
            closed_loop::is_input_event(record) && number(record, "event") == Some(pair.event)
        });
        let requested = step.and_then(|step| step.stamp("requested"));
        let delivered = event.and_then(|event| event.stamp("observed"));
        let answer = closed_loop::answering_commit(witness, pair.event)
            .and_then(|commit| number(commit, "commit"))
            .and_then(|commit| frames.iter().position(|frame| frame.commit == commit));
        let frame = answer.map(|position| &frames[position]);
        let committed = frame.and_then(|frame| frame.record.stamp("requested"));
        let presented = frame.and_then(|frame| frame.presented);
        let told = presented.and_then(|record| record.stamp("observed"));
        let (kept, left_out) = presented_kept(presented);
        let shown = kept.and_then(|record| record.stamp("presented"));
        let read = answer
            .and_then(|position| paired[position])
            .map(|position| &reads[position]);
        let arrived = read.and_then(|read| read.arrived);

        if left_out {
            spans.leave_out(COMMITTED_TO_PRESENTED);
            if arrived.is_some() {
                spans.leave_out(PRESENTED_TO_CAPTURED);
            }
        }
        spans.add_checked(
            COMMITTED_TO_PRESENTED,
            committed,
            shown,
            &presented_on_instrument_clock(kept, taken.clock, None),
        );
        spans.add_checked(
            PRESENTED_TO_CAPTURED,
            shown,
            arrived,
            &presented_on_instrument_clock(kept, taken.clock, Some(capture.clock)),
        );
        events.push(EventPath {
            seq: pair.seq,
            step: pair.step.clone(),
            event: pair.event,
            commit: frame.map(|frame| frame.commit),
            counter: frame.map(|frame| frame.counter),
            captured: read.is_some(),
            requested_to_delivered_ns: spans.add(REQUESTED_TO_DELIVERED, requested, delivered),
            delivered_to_committed_ns: spans.add(DELIVERED_TO_COMMITTED, delivered, committed),
            committed_to_presented_told_ns: spans.add(COMMITTED_TO_PRESENTED_TOLD, committed, told),
            committed_to_captured_ns: spans.add(COMMITTED_TO_CAPTURED, committed, arrived),
            requested_to_captured_ns: spans.add(REQUESTED_TO_CAPTURED, requested, arrived),
        });
    }
    (events, account, spans)
}

/// Pair an injection's steps with a witness's events, each event with the
/// marked frame committed in answer, and each such frame with the buffer of a
/// capture that showed it. The three sets of records have to be on one clock,
/// which the caller has checked.
pub(crate) fn pair_input(
    drive: &[Record],
    witness: Taken<'_>,
    capture: Taken<'_>,
    route: &str,
) -> GlassReport {
    let closed = closed_loop::pair(drive, witness.records, witness.clock);
    let (events, mut account, spans) = input_paths(&closed, drive, witness, capture, route);
    if !account.nothing_paired_because.is_empty() {
        account
            .nothing_paired_because
            .extend(source_taken(capture.records, route));
    }
    GlassReport {
        form: Form::InputToPixels,
        capture_route: route.to_owned(),
        emitter: "witness",
        reads: read_account(capture.records, route),
        frames: account,
        figures: spans.figures(),
        not_computed: spans.not_computed(),
        frame_pairs: Vec::new(),
        events,
        steps: closed.steps,
        steps_seen: closed.paired,
        injection_route: closed.route,
    }
}

/// The figures of a set of captures that holds both halves, for the timing
/// report: Each under its name with the form and the capture route in it, so
/// that buffers that came through two routes are never pooled. Every capture
/// with marker reads is set against every capture with an animation's
/// frames, and against every pair of an injection and a witness's marked
/// frames. A figure whose stamps are on two clocks that were not checked to
/// be one comes with the one span that shows it and the reason, for the
/// report to refuse where a reader can see that it was asked for. The
/// captures have to share a clock, which the caller has checked.
pub(crate) fn loop_series(captures: &[Taken<'_>]) -> Vec<Series> {
    let mut all = Vec::new();
    let mut keep = |form: &str, stem: &str, spans: Spans| {
        let within = format!("glass.{form}.{stem}.");
        let left_out: Vec<(&'static str, usize)> = spans.left_out.clone();
        let measured = spans
            .series
            .into_iter()
            .map(|(name, spans)| (name, spans, None));
        let refused = spans
            .across
            .into_iter()
            .map(|(name, span, not_one)| (name, vec![span], not_one));
        // A figure every span of which was left out is handed over with no
        // span, so that the report says it was.
        let only_left_out = left_out.iter().map(|(name, _)| (*name, Vec::new(), None));
        let mut counted: Vec<&'static str> = Vec::new();
        for (name, spans, not_one_clock) in measured.chain(refused).chain(only_left_out) {
            if spans.is_empty() && counted.contains(&name) {
                continue;
            }
            // The count goes with the first series of a name, once.
            let count = if counted.contains(&name) {
                0
            } else {
                counted.push(name);
                left_out
                    .iter()
                    .find(|(known, _)| *known == name)
                    .map_or(0, |(_, count)| *count)
            };
            all.push(Series {
                name: name.replacen("glass.", &within, 1),
                about: about(name),
                spans,
                not_one_clock,
                left_out: count,
            });
        }
    };
    for capture in captures {
        for route in routes_read(capture.records) {
            // The route's name in a figure says the kind of buffer too, so
            // that buffers copied into DMA-BUFs are never pooled with ones
            // copied into shared memory.
            let stem = frame_timing::route_stem(capture.records, &route);
            for animation in captures
                .iter()
                .filter(|taken| holds_marked_frames(taken.records, ANIMATION))
            {
                keep(
                    "animation",
                    &stem,
                    animation_paths(*animation, *capture, &route).2,
                );
            }
            for witness in captures
                .iter()
                .filter(|taken| holds_marked_frames(taken.records, closed_loop::WITNESS))
            {
                for drive in captures
                    .iter()
                    .filter(|taken| taken.records.iter().any(injection::is_injection))
                {
                    let closed = closed_loop::pair(drive.records, witness.records, witness.clock);
                    keep(
                        "input",
                        &stem,
                        input_paths(&closed, drive.records, *witness, *capture, &route).2,
                    );
                }
            }
        }
    }
    all
}

/// What an animation capture holds, summed up: The summary `dsido screen
/// animate` prints of its own capture, which is in a build with the command.
#[cfg(any(test, feature = "input"))]
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Animated {
    /// What was asked for.
    pub rate_hz: Option<u64>,
    pub pattern: Option<String>,
    pub commits: usize,
    /// Commits with a marker. A window too small for one commits without.
    pub marked_commits: usize,
    pub presented: usize,
    pub discarded: usize,
    /// Ticks of the schedule that got no frame, by the reason recorded.
    pub ticks_missed: u64,
    pub ticks_missed_by_reason: BTreeMap<String, u64>,
    /// From a tick being due to its frame being committed.
    pub deadline_to_commit: Option<Distribution>,
    /// Between the times the compositor says successive frames were
    /// presented, on the compositor's clock.
    pub presented_interval: Option<Distribution>,
    pub presentation_clock_id: Option<u64>,
    /// The refresh period the compositor's feedback names, when it names one.
    pub refresh_ns: Option<u64>,
    /// Presented frames that came more than one and a half refresh periods
    /// after the one before: A frame the animation committed in time was not
    /// on the screen for the refresh it was due in.
    pub presented_late: Option<usize>,
    /// Presentation times left out of `presented_interval` and
    /// `presented_late`, since they cannot be on the clock the compositor
    /// named (`timing::OneClock::NOT_AFTER_ARRIVAL`).
    pub presented_left_out: usize,
    pub ended: Option<String>,
}

fn of_animation(records: &[Record]) -> impl Iterator<Item = &Record> {
    records.iter().filter(|r| r.mechanism_id == ANIMATION)
}

/// The name of the interval between the times an animation's frames were
/// presented.
pub(crate) const ANIMATION_PRESENTED_INTERVAL: &str = "animation.presented_interval";

/// The spans of an animation capture, for the timing report.
pub(crate) fn animation_series(records: &[Record]) -> Vec<Series> {
    let commits: Vec<&Record> = of_animation(records)
        .filter(|r| r.member == "commit")
        .collect();
    let requested: Vec<&Stamp> = commits
        .iter()
        .filter_map(|r| r.stamp("requested"))
        .collect();
    // A time that cannot be on the clock the compositor named is left out
    // in its place, so that no interval reaches across it.
    let carried: Vec<&Record> = of_animation(records)
        .filter(|r| r.member == "presented" && r.stamp("presented").is_some())
        .collect();
    let presented: Vec<Option<&Stamp>> = carried
        .iter()
        .map(|r| {
            presented_kept(Some(r))
                .0
                .and_then(|kept| kept.stamp("presented"))
        })
        .collect();
    let presented_left_out = carried
        .iter()
        .filter(|r| presented_after_arrival(r))
        .count();
    let series = [
        (
            "animation.deadline_to_commit",
            "from a tick of the animation's schedule being due to its frame being committed",
            commits
                .iter()
                .filter_map(|r| {
                    Some(MeasuredDuration::between(
                        r.stamp("deadline")?.clone(),
                        r.stamp("requested")?.clone(),
                    ))
                })
                .collect::<Vec<_>>(),
        ),
        (
            "animation.commit_interval",
            "between successive commits of the animation",
            super::intervals::successive(&requested),
        ),
        (
            ANIMATION_PRESENTED_INTERVAL,
            "between the times the compositor says successive frames of the animation were \
             presented",
            super::intervals::successive_kept(&presented),
        ),
    ];
    series
        .into_iter()
        .map(|(name, about, spans)| {
            let left_out = if name == ANIMATION_PRESENTED_INTERVAL {
                presented_left_out
            } else {
                0
            };
            (name, about, spans, left_out)
        })
        .filter(|(_, _, spans, left_out)| !spans.is_empty() || *left_out > 0)
        .map(|(name, about, spans, left_out)| Series {
            name: name.to_owned(),
            about,
            spans,
            not_one_clock: None,
            left_out,
        })
        .collect()
}

/// What reading each buffer cost a capture, for the timing report: One
/// series for each route, from the read beginning to its result.
pub(crate) fn read_cost_series(records: &[Record]) -> Vec<Series> {
    routes_read(records)
        .into_iter()
        .filter_map(|route| {
            let spans: Vec<MeasuredDuration> = records
                .iter()
                .filter(|r| r.mechanism_id == route && r.member == MARKER_READ)
                .filter_map(|r| {
                    Some(MeasuredDuration::between(
                        r.stamp("read_started")?.clone(),
                        r.stamp("observed")?.clone(),
                    ))
                })
                .collect();
            (!spans.is_empty()).then(|| Series {
                name: format!("{}.marker_read", frame_timing::route_stem(records, &route)),
                about: "what looking for a marker in one buffer took: Reading its memory and \
                        decoding, which is the instrument's own cost",
                spans,
                not_one_clock: None,
                left_out: 0,
            })
        })
        .collect()
}

/// Summarize the animation records of a capture.
#[cfg(any(test, feature = "input"))]
pub(crate) fn animated(records: &[Record]) -> Animated {
    let count = |member: &str| of_animation(records).filter(|r| r.member == member).count();
    let action = of_animation(records).find(|r| r.member == "action");
    let mut by_reason: BTreeMap<String, u64> = BTreeMap::new();
    for missed in of_animation(records).filter(|r| r.member == "deadline_missed") {
        *by_reason
            .entry(text(missed, "reason").unwrap_or("").to_owned())
            .or_default() += number(missed, "ticks").unwrap_or(1);
    }
    let series = animation_series(records);
    let distribution = |name: &str| {
        series
            .iter()
            .find(|one| one.name == name)
            .and_then(|one| Distribution::of_durations(&one.spans))
    };
    let refresh_ns = of_animation(records)
        .filter(|r| r.member == "presented")
        .filter_map(|r| number(r, "refresh_ns"))
        .find(|refresh| *refresh > 0);
    let presented_late = refresh_ns.map(|refresh| {
        series
            .iter()
            .find(|one| one.name == ANIMATION_PRESENTED_INTERVAL)
            .map_or(0, |one| {
                one.spans
                    .iter()
                    .filter_map(MeasuredDuration::elapsed_ns)
                    .filter(|interval| *interval > refresh + refresh / 2)
                    .count()
            })
    });
    Animated {
        rate_hz: action.and_then(|r| number(r, "rate_hz")),
        pattern: action.and_then(|r| text(r, "pattern")).map(str::to_owned),
        commits: count("commit"),
        marked_commits: of_animation(records)
            .filter(|r| is_marked_commit(r))
            .count(),
        presented: count("presented"),
        discarded: count("discarded"),
        ticks_missed: by_reason.values().sum(),
        ticks_missed_by_reason: by_reason,
        deadline_to_commit: distribution("animation.deadline_to_commit"),
        presented_interval: distribution(ANIMATION_PRESENTED_INTERVAL),
        presented_left_out: series
            .iter()
            .find(|one| one.name == ANIMATION_PRESENTED_INTERVAL)
            .map_or(0, |one| one.left_out),
        presentation_clock_id: of_animation(records)
            .find(|r| r.member == "presentation_clock")
            .and_then(|r| number(r, "clock_id")),
        refresh_ns,
        presented_late,
        ended: of_animation(records)
            .find(|r| r.member == "animation_ended")
            .and_then(|r| text(r, "how"))
            .map(str::to_owned),
    }
}

fn ms(ns: u64) -> f64 {
    ns as f64 / 1e6
}

#[cfg(any(test, feature = "input"))]
fn distribution_line(out: &mut String, label: &str, d: &Distribution) {
    let _ = writeln!(
        out,
        "{label}: count {}  min {:.3}  median {:.3}  p95 {:.3}  max {:.3} ms  jitter {:.3} ms",
        d.count,
        ms(d.min_ns),
        ms(d.median_ns),
        ms(d.p95_ns),
        ms(d.max_ns),
        d.jitter_ns / 1e6
    );
}

/// The animation summary as text for a person.
#[cfg(any(test, feature = "input"))]
pub(crate) fn animated_text(seen: &Animated) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Asked for: {} frames a second, pattern {}.",
        seen.rate_hz
            .map_or_else(|| "?".to_owned(), |rate| rate.to_string()),
        seen.pattern.as_deref().unwrap_or("?")
    );
    let _ = writeln!(
        out,
        "Frames committed: {} ({} with a marker). The compositor said it presented {} and did \
         not present {}.",
        seen.commits, seen.marked_commits, seen.presented, seen.discarded
    );
    if seen.commits > 0 && seen.presented == 0 && seen.discarded == 0 {
        out.push_str(
            "No presentation feedback came: The compositor offers none, or the window was never \
             on a screen.\n",
        );
    }
    if seen.ticks_missed == 0 {
        out.push_str("Deadlines missed by the animation itself: None.\n");
    } else {
        let reasons: Vec<String> = seen
            .ticks_missed_by_reason
            .iter()
            .map(|(reason, ticks)| format!("{reason} {ticks}"))
            .collect();
        let _ = writeln!(
            out,
            "Deadlines missed by the animation itself: {} tick(s) of its schedule got no frame \
             ({}).",
            seen.ticks_missed,
            reasons.join(", ")
        );
    }
    if let Some(d) = &seen.deadline_to_commit {
        distribution_line(
            &mut out,
            "From a tick being due to its commit (the instrument's clock)",
            d,
        );
    }
    if let Some(d) = &seen.presented_interval {
        distribution_line(
            &mut out,
            "Between presented frames (the compositor's clock)",
            d,
        );
    }
    if let (Some(late), Some(refresh)) = (seen.presented_late, seen.refresh_ns) {
        let _ = writeln!(
            out,
            "Presented more than one and a half refresh periods ({:.3} ms each) after the frame \
             before: {late}.",
            ms(refresh)
        );
    }
    if seen.presented_left_out > 0 {
        let _ = writeln!(
            out,
            "Presentation times not used above: {}.",
            OneClock::left_out(seen.presented_left_out)
        );
    }
    if let Some(ended) = &seen.ended {
        let _ = writeln!(out, "Ended: {ended}");
    }
    out.push_str(
        "Pair this capture with one taken meanwhile with `dsisee capture probe --read-markers`, \
         with `dsitell glass <this capture> <that capture>`.\n",
    );
    out
}

fn reads_text(out: &mut String, route: &str, reads: &ReadAccount) {
    let _ = writeln!(
        out,
        "Capture route: {route}. Buffers a marker was looked for in: {} (decoded {}, found and \
         not decodable {}, no marker found {}, not read {}).",
        reads.buffers, reads.decoded, reads.not_decodable, reads.not_found, reads.not_read
    );
    if let Some(memory) = &reads.memory {
        let _ = writeln!(out, "  Pixels were read from: {memory}.");
    }
    for (path, count) in &reads.read_paths {
        let _ = writeln!(out, "  Read path, {count} buffer(s): {path}");
    }
    for (reason, count) in &reads.not_read_reasons {
        let _ = writeln!(out, "  Not read, {count} buffer(s): {reason}");
    }
    if let Some(line) = reads.rows_held.as_ref().and_then(HeldAccount::line) {
        let _ = writeln!(out, "  {line}");
    }
    if let Some(lowest) = &reads.lowest_confidence {
        let _ = writeln!(
            out,
            "  Lowest confidence among the buffers decoded: {lowest} (1 is cells of pure black \
             and white).{}",
            if reads.flipped > 0 {
                format!(" {} buffer(s) were read from the bottom up.", reads.flipped)
            } else {
                String::new()
            }
        );
    }
}

fn frames_text(out: &mut String, frames: &FrameAccount) {
    let _ = writeln!(
        out,
        "Frames committed with a marker: {}. The compositor said it presented {} and did not \
         present {}; of {} it said nothing.",
        frames.committed, frames.presented, frames.discarded, frames.no_feedback
    );
    let _ = writeln!(
        out,
        "Frames a captured buffer showed: {}. Committed before the first of those or after the \
         last, so outside what the capture saw: {}.",
        frames.captured, frames.outside_the_capture
    );
    if frames.dropped_by_the_route.is_empty() {
        out.push_str("Frames dropped by the capture route: None.\n");
    } else {
        let shown: Vec<String> = frames
            .dropped_by_the_route
            .iter()
            .take(20)
            .map(u64::to_string)
            .collect();
        let _ = writeln!(
            out,
            "Frames dropped by the capture route: {} (the compositor said it presented each, and \
             no buffer showed it). Counters: {}{}",
            frames.dropped_by_the_route.len(),
            shown.join(", "),
            if frames.dropped_by_the_route.len() > shown.len() {
                ", and more"
            } else {
                ""
            }
        );
    }
    if frames.presented_and_in_doubt > 0 {
        let _ = writeln!(
            out,
            "Presented frames no buffer was decoded for, with a buffer between their neighbors' \
             that was searched and not decoded: {}. Such a buffer may have shown the frame, so \
             these are not counted as dropped.",
            frames.presented_and_in_doubt
        );
    }
    if frames.skipped_not_presented + frames.skipped_no_feedback > 0 {
        let _ = writeln!(
            out,
            "Frames between those that no buffer showed and that are not the route's to answer \
             for: {} the compositor said it did not present, {} it said nothing of.",
            frames.skipped_not_presented, frames.skipped_no_feedback
        );
    }
    let _ = writeln!(
        out,
        "Buffers that showed a frame an earlier buffer had shown: {}. Buffers decoded that \
         showed no frame of this window's capture: {}.",
        frames.repeated_buffers, frames.unpaired_buffers
    );
    if frames.buffers_before_the_frames + frames.buffers_after_the_frames > 0 {
        let _ = writeln!(
            out,
            "Buffers that arrived while the window was not presenting, and showed a frame again \
             or were not decoded: {} before the first marked frame was committed, and {} after \
             the last was committed. They are not counted as repeated.",
            frames.buffers_before_the_frames, frames.buffers_after_the_frames
        );
    }
}

/// What the captures' watch of the session says of a pairing: The spans in
/// which the session was locked or idle, and what of the pairing's evidence
/// lies in them.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct SessionDuring {
    /// Which capture's watch this is read from.
    pub from_capture: String,
    pub seen: super::session_state::SessionSeen,
    /// Buffers a marker was looked for in while the session was locked or
    /// idle, and of those the ones decoded and the ones that showed none.
    pub buffers_while_away: usize,
    pub decoded_while_away: usize,
    pub unmarked_while_away: usize,
    /// Marked frames the window committed in such a span.
    pub frames_committed_while_away: usize,
}

/// Set a pairing against the session. The watch is the reading capture's
/// own, and the marked capture's where the reading one has none; both name
/// one machine and boot, which the caller has checked. Nothing for two
/// captures with no watch.
pub(crate) fn session_during(
    marked: (&str, &Capture),
    read: (&str, &Capture),
    route: &str,
) -> Option<SessionDuring> {
    use super::session_state::SessionSeen;
    let (from_capture, seen) = [read, marked]
        .into_iter()
        .map(|(source, capture)| {
            (
                source,
                SessionSeen::of(&capture.records, capture.window.start.value_ns),
            )
        })
        .find(|(_, seen)| seen.in_capture())?;
    let away = |at_ns: u64| seen.away_at(at_ns).is_some();
    let read_while_away: Vec<&Record> = read
        .1
        .records
        .iter()
        .filter(|r| r.mechanism_id == route && r.member == MARKER_READ)
        .filter(|r| away(r.instrument_arrival_ns))
        .collect();
    let with = |outcome: &str| {
        read_while_away
            .iter()
            .filter(|r| text(r, "outcome") == Some(outcome))
            .count()
    };
    Some(SessionDuring {
        from_capture: from_capture.to_owned(),
        buffers_while_away: read_while_away.len(),
        decoded_while_away: with("decoded"),
        unmarked_while_away: with("not_found"),
        frames_committed_while_away: marked
            .1
            .records
            .iter()
            .filter(|r| is_marked_commit(r))
            .filter_map(|r| r.stamp("requested"))
            .filter(|stamp| away(stamp.value_ns))
            .count(),
        seen,
    })
}

/// What a report says of the session, as lines.
pub(crate) fn session_text(during: &SessionDuring) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "\nFrom the watch of {}:", during.from_capture);
    out.push_str(&during.seen.to_text());
    if !during.seen.away.is_empty() {
        let _ = writeln!(
            out,
            "  While the session was so: {} marked frame(s) were committed, and {} buffer(s) \
             were read (decoded {}, no marker found {}). A frame that was not captured and a \
             buffer that showed no marker in such a span are the session's and not the capture \
             route's: A lock screen or a blank display is what there was to capture.",
            during.frames_committed_while_away,
            during.buffers_while_away,
            during.decoded_while_away,
            during.unmarked_while_away
        );
    }
    out
}

/// The report as text for a person.
pub(crate) fn to_text(report: &GlassReport) -> String {
    let mut out = String::new();
    if report.form == Form::InputToPixels {
        let _ = writeln!(
            out,
            "Injection route: {}. Steps a window can see: {}. Seen by the witness: {}. Shown by \
             a captured buffer: {}.",
            report.injection_route.as_deref().unwrap_or("?"),
            report.steps,
            report.steps_seen,
            report.events.iter().filter(|event| event.captured).count()
        );
        let unanswered = report
            .events
            .iter()
            .filter(|event| event.counter.is_none())
            .count();
        if unanswered > 0 {
            let _ = writeln!(
                out,
                "  {unanswered} event(s) were answered by no frame with a marker. Take the \
                 witness capture with `dsisee input witness --markers`."
            );
        }
    }
    reads_text(&mut out, &report.capture_route, &report.reads);
    frames_text(&mut out, &report.frames);

    out.push_str("\nMeasured, each on the clock named:\n");
    for figure in &report.figures {
        let d = &figure.distribution;
        let rests_on = figure.rests_on.as_ref().map_or_else(String::new, |basis| {
            format!("\n    Computed on a check, and rests on it: {basis}")
        });
        let _ = writeln!(
            out,
            "  {} ({})\n    {}{rests_on}\n    count {}  min {:.3}  median {:.3}  p95 {:.3}  max \
             {:.3} ms  jitter {:.3} ms",
            figure.name,
            match figure.one_clock {
                Some(one) => format!("one clock by check: Clock id {}", one.clock_id),
                None => figure.clock.to_owned(),
            },
            figure.about,
            d.count,
            ms(d.min_ns),
            ms(d.median_ns),
            ms(d.p95_ns),
            ms(d.max_ns),
            d.jitter_ns / 1e6
        );
        if let Some(left) = &figure.left_out {
            let _ = writeln!(out, "    Left out: {}", left.reason);
        }
    }
    if report.figures.is_empty() {
        out.push_str("  (no frame was paired with a buffer, so nothing was measured)\n");
    }
    if !report.frames.nothing_paired_because.is_empty() {
        out.push_str("\nNo frame was paired with a buffer:\n");
        for line in &report.frames.nothing_paired_because {
            let _ = writeln!(out, "  {line}");
        }
    }
    if !report.not_computed.is_empty() {
        out.push_str("\nNot computed:\n");
        for refused in &report.not_computed {
            let _ = writeln!(out, "  {}: {}", refused.name, refused.reason);
        }
    }
    if report.form == Form::InputToPixels && !report.events.is_empty() {
        out.push_str("\nEach step the witness saw (milliseconds; - is not measured):\n");
        out.push_str(
            "  step        event counter  requested>delivered  delivered>committed  \
             committed>captured  requested>captured\n",
        );
        let cell =
            |ns: Option<u64>| ns.map_or_else(|| "-".to_owned(), |ns| format!("{:.3}", ms(ns)));
        for event in &report.events {
            let _ = writeln!(
                out,
                "  {:<11} {:>5} {:>7}  {:>19}  {:>19}  {:>18}  {:>18}",
                format!("{} {}", event.step, event.seq),
                event.event,
                event
                    .counter
                    .map_or_else(|| "-".to_owned(), |counter| counter.to_string()),
                cell(event.requested_to_delivered_ns),
                cell(event.delivered_to_committed_ns),
                cell(event.committed_to_captured_ns),
                cell(event.requested_to_captured_ns)
            );
        }
    }
    out.push_str(
        "\nA frame is paired with the first buffer decoded with its counter that arrived at or \
         after its commit. The time a buffer arrived is when the instrument was handed it, so a \
         figure that ends there includes the capture route's own delivery. The whole is measured \
         from its two end stamps, and no figure is a sum of others.\n",
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::{Initiative, Kind, Phase, Resource};
    use crate::timing::ClockSource;

    const MS: u64 = 1_000_000;

    fn stamp(clock: ClockSource, role: &str, value_ns: u64) -> Stamp {
        Stamp {
            clock,
            value_ns,
            role: role.to_owned(),
        }
    }

    fn record(
        mechanism: (&'static str, &'static str),
        member: &str,
        fields: Vec<(&str, Native)>,
        arrival_ns: u64,
    ) -> Record {
        Record::observed_at(
            mechanism,
            member,
            Kind::Event,
            Native::Map(
                fields
                    .into_iter()
                    .map(|(key, value)| (key.to_owned(), value))
                    .collect(),
            ),
            arrival_ns,
        )
    }

    /// The header clock of a capture from a build that did not record which
    /// clock the instrument stamps with, and of one that does.
    const NO_CLOCK_ID: ClockIdentity = ClockIdentity {
        machine_id: None,
        boot_id: None,
        instrument_clock_id: None,
    };

    fn old(records: &[Record]) -> Taken<'_> {
        Taken {
            clock: &NO_CLOCK_ID,
            records,
        }
    }

    fn header(boot: &str, clock_id: u32) -> ClockIdentity {
        ClockIdentity {
            machine_id: Some("machine".to_owned()),
            boot_id: Some(boot.to_owned()),
            instrument_clock_id: Some(clock_id),
        }
    }

    const ANIMATE: (&str, &str) = (ANIMATION, "capture.animate_screen");
    const WITNESS: (&str, &str) = ("input-witness", "input.witness");
    const SCREENCOPY: (&str, &str) = ("wlr-screencopy", "capture.wlr_screencopy");
    const CAST: (&str, &str) = ("portal-screencast", "capture.portal_screencast");

    /// A frame of the animation committed at `at_ns`, with what the
    /// compositor said of it: Presented 9 ms later by its own clock, of which
    /// the window was told 10 ms later, or discarded, or nothing.
    fn animated_frame(commit: u64, at_ns: u64, fate: &str) -> Vec<Record> {
        let mut commit_record = record(
            ANIMATE,
            "commit",
            vec![
                ("commit", Native::U64(commit)),
                ("tick", Native::U64(commit)),
                ("marker", Native::U64(commit % 65_536)),
            ],
            at_ns,
        );
        commit_record.kind = Kind::Op {
            initiative: Initiative::ProtocolPush,
        };
        commit_record.stamps = vec![
            stamp(ClockSource::InstrumentArrival, "deadline", at_ns - 100_000),
            stamp(ClockSource::InstrumentArrival, "requested", at_ns),
        ];
        let mut all = vec![commit_record];
        match fate {
            "presented" => {
                let mut presented = record(
                    ANIMATE,
                    "presented",
                    vec![
                        ("commit", Native::U64(commit)),
                        ("clock_id", Native::U32(1)),
                        ("refresh_ns", Native::U32(16_666_666)),
                    ],
                    at_ns + 10 * MS,
                );
                presented.stamps.insert(
                    0,
                    stamp(ClockSource::KernelMonotonic, "presented", at_ns + 9 * MS),
                );
                all.push(presented);
            }
            "discarded" => all.push(record(
                ANIMATE,
                "discarded",
                vec![("commit", Native::U64(commit))],
                at_ns + 10 * MS,
            )),
            _ => {}
        }
        all
    }

    /// One frame of a Wayland capture route that arrived at `at_ns`, and what
    /// was read of it.
    fn captured(
        serial: u64,
        at_ns: u64,
        outcome: &str,
        counter: u64,
        emitter: &str,
    ) -> Vec<Record> {
        let mut ready = record(SCREENCOPY, "ready", Vec::new(), at_ns);
        ready.batch_ref = Some(serial);
        let mut fields = vec![("outcome", Native::Str(outcome.to_owned()))];
        if outcome == "decoded" {
            fields.push(("counter", Native::U64(counter)));
            fields.push(("emitter", Native::Str(emitter.to_owned())));
            fields.push(("confidence", Native::F64(0.9)));
            fields.push(("orientation", Native::Str("as_stored".to_owned())));
        }
        if outcome == "not_read" {
            fields.push(("reason", Native::Str("DMA-BUF not mappable".to_owned())));
        }
        fields.push((
            "memory",
            Native::Str("the instrument's own wl_shm pool, read through its file".to_owned()),
        ));
        let mut read = record(SCREENCOPY, MARKER_READ, fields, at_ns + 400_000);
        read.kind = Kind::Derived;
        read.batch_ref = Some(serial);
        read.stamps.insert(
            0,
            stamp(
                ClockSource::InstrumentArrival,
                "read_started",
                at_ns + 50_000,
            ),
        );
        vec![ready, read]
    }

    fn figure<'a>(report: &'a GlassReport, name: &str) -> &'a Distribution {
        &report
            .figures
            .iter()
            .find(|figure| figure.name == name)
            .unwrap_or_else(|| panic!("no figure {name}"))
            .distribution
    }

    /// Ten frames 16 ms apart from 1 s, all presented.
    fn ten_frames() -> Vec<Record> {
        (0..10)
            .flat_map(|commit| animated_frame(commit, 1_000 * MS + commit * 16 * MS, "presented"))
            .collect()
    }

    /// A buffer searched with no marker decoded whose record says what its
    /// rows held: `only` the one value, or `distinct` values counted, or
    /// more than 256 with `None`.
    fn held(
        serial: u64,
        outcome: &str,
        only: Option<[u8; 4]>,
        distinct: Option<u32>,
        rows_alike: bool,
    ) -> Vec<Record> {
        let four =
            |bytes: [u8; 4]| Native::List(bytes.map(|byte| Native::U32(u32::from(byte))).to_vec());
        let mut fields = vec![
            ("rows".to_owned(), Native::U32(4)),
            ("pixels".to_owned(), Native::U64(16)),
            (
                "all_zero".to_owned(),
                Native::U64(if only == Some([0; 4]) { 16 } else { 0 }),
            ),
            ("color_zero".to_owned(), Native::U64(0)),
        ];
        if let Some(value) = only {
            fields.push(("only_value".to_owned(), four(value)));
        }
        fields.push(match distinct {
            Some(count) => ("distinct_values".to_owned(), Native::U32(count)),
            None => ("distinct_values_more_than".to_owned(), Native::U32(256)),
        });
        fields.extend([
            ("byte_min".to_owned(), four([0; 4])),
            ("byte_max".to_owned(), four([0xFF; 4])),
            (
                "rows_like_first".to_owned(),
                Native::U32(if rows_alike { 4 } else { 1 }),
            ),
        ]);
        let mut records = captured(serial, serial * 16 * MS, outcome, 0, "");
        if let Native::Map(payload) = &mut records[1].payload {
            payload.push(("rows_held".to_owned(), Native::Map(fields)));
        }
        records
    }

    #[test]
    fn what_the_rows_of_buffers_with_no_marker_held_is_summed_and_said_in_one_line() {
        let mut capture: Vec<Record> = (0..3)
            .flat_map(|serial| held(serial, "not_found", Some([0; 4]), Some(1), true))
            .collect();
        capture.extend(held(3, "not_found", Some([0, 0, 0, 0xFF]), Some(1), true));
        capture.extend(held(4, "not_decodable", None, Some(12), false));
        capture.extend(held(5, "not_found", None, Some(40), false));
        capture.extend(held(6, "not_found", None, None, false));
        // A buffer of an earlier build, which counted nothing, and one whose
        // rows were not counted.
        capture.extend(captured(7, 7 * 16 * MS, "not_found", 0, ""));
        let mut short = captured(8, 8 * 16 * MS, "not_found", 0, "");
        if let Native::Map(payload) = &mut short[1].payload {
            payload.push((
                "rows_held".to_owned(),
                Native::not_read("the rows in hand are 64 bytes"),
            ));
        }
        capture.extend(short);
        capture.extend(captured(9, 9 * 16 * MS, "decoded", 9, "animation"));

        let account = read_account(&capture, SCREENCOPY.0);
        let rows = account.rows_held.clone().unwrap();
        assert_eq!((rows.unmarked, rows.counted), (9, 7));
        assert_eq!(rows.only_zero, 3);
        assert_eq!(rows.one_value.get("00 00 00 ff"), Some(&1));
        assert_eq!((rows.few_values, rows.most_few), (2, Some(40)));
        assert_eq!((rows.more_values, rows.counted_to), (1, Some(256)));
        assert_eq!(rows.rows_alike, 4);
        assert_eq!(
            rows.line().unwrap(),
            "What the rows held, as read, of 7 of 9 buffer(s) with no marker decoded: 3 held \
             only zero bytes; 1 held one value in every pixel (00 00 00 ff in 1); 2 held from 2 \
             to 40 distinct values; 1 held more than 256 distinct values; 4 had every row byte \
             for byte the same as the first; 1 not counted: the rows in hand are 64 bytes."
        );
        let mut out = String::new();
        reads_text(&mut out, SCREENCOPY.0, &account);
        assert!(
            out.contains("\n  What the rows held, as read, of 7 of 9"),
            "{out}"
        );

        // The case of 2026-12-04, as a capture of only zero bytes would say it.
        let blank: Vec<Record> = (0..121)
            .flat_map(|serial| held(serial, "not_found", Some([0; 4]), Some(1), true))
            .collect();
        assert_eq!(
            read_account(&blank, SCREENCOPY.0)
                .rows_held
                .unwrap()
                .line()
                .unwrap(),
            "What the rows held, as read, of 121 of 121 buffer(s) with no marker decoded: 121 \
             held only zero bytes; 121 had every row byte for byte the same as the first."
        );

        // No record that counts: No account, and no line.
        let earlier: Vec<Record> = (0..3)
            .flat_map(|serial| captured(serial, serial * MS, "not_found", 0, ""))
            .collect();
        let account = read_account(&earlier, SCREENCOPY.0);
        assert_eq!(account.rows_held, None);
        let mut out = String::new();
        reads_text(&mut out, SCREENCOPY.0, &account);
        assert!(!out.contains("rows held"), "{out}");
        assert!(
            !serde_json::to_string(&account)
                .unwrap()
                .contains("rows_held")
        );
    }

    #[test]
    fn each_frame_is_paired_with_the_buffer_that_shows_its_counter() {
        let animation = ten_frames();
        // The capture began at the third frame and saw each one 12 ms after
        // its commit.
        let capture: Vec<Record> = (2..10)
            .flat_map(|commit| {
                captured(
                    commit - 2,
                    1_000 * MS + commit * 16 * MS + 12 * MS,
                    "decoded",
                    commit,
                    "animation",
                )
            })
            .collect();
        let report = pair_animation(old(&animation), old(&capture), "wlr-screencopy");
        assert_eq!(report.form, Form::Animation);
        assert_eq!(report.capture_route, "wlr-screencopy");
        assert_eq!(report.frames.committed, 10);
        assert_eq!(report.frames.presented, 10);
        assert_eq!(report.frames.captured, 8);
        assert_eq!(report.frames.outside_the_capture, 2);
        assert_eq!(report.frames.dropped_by_the_route, [] as [u64; 0]);
        assert_eq!(report.frames.repeated_buffers, 0);
        assert!(report.closed());

        let whole = figure(&report, COMMITTED_TO_CAPTURED);
        assert_eq!(
            (whole.count, whole.min_ns, whole.max_ns),
            (8, 12 * MS, 12 * MS)
        );
        let told = figure(&report, COMMITTED_TO_PRESENTED_TOLD);
        assert_eq!((told.count, told.median_ns), (10, 10 * MS));
        assert_eq!(report.frame_pairs[0].counter, 2);
        assert_eq!(
            report.frame_pairs[0].committed_to_captured_ns,
            Some(12 * MS)
        );
        assert_eq!(report.reads.decoded, 8);
        assert_eq!(report.reads.lowest_confidence.as_deref(), Some("0.900"));
    }

    #[test]
    fn the_two_legs_are_computed_when_the_compositors_clock_is_the_instruments_by_id() {
        let animation = ten_frames();
        let capture = captured(0, 1_000 * MS + 12 * MS, "decoded", 0, "animation");
        let clock = header("boot", 1);
        let taken = |records| Taken {
            clock: &clock,
            records,
        };
        let report = pair_animation(taken(&animation), taken(&capture), "wlr-screencopy");
        assert!(report.not_computed.is_empty(), "{:?}", report.not_computed);
        let figure = |name: &str| report.figures.iter().find(|f| f.name == name).unwrap();
        // Presented 9 ms after each commit, and the one buffer came 12 ms
        // after the commit it shows.
        let to_presented = figure(COMMITTED_TO_PRESENTED);
        assert_eq!(to_presented.distribution.count, 10);
        assert_eq!(to_presented.distribution.median_ns, 9 * MS);
        assert_eq!(to_presented.one_clock, Some(OneClock { clock_id: 1 }));
        let to_captured = figure(PRESENTED_TO_CAPTURED);
        assert_eq!(to_captured.distribution.count, 1);
        assert_eq!(to_captured.distribution.median_ns, 3 * MS);
        assert_eq!(to_captured.clock, "kernel_monotonic");
        // A figure on one clock name rests on no check.
        assert_eq!(figure(COMMITTED_TO_CAPTURED).rests_on, None);
        let said = to_text(&report);
        assert!(
            said.contains("glass.presented_to_captured (one clock by check: Clock id 1)"),
            "{said}"
        );
        assert!(said.contains("rests on it: The compositor named clock id 1"));
        assert!(!said.contains("Not computed:"));

        let series = loop_series(&[taken(&animation), taken(&capture)]);
        assert!(series.iter().all(|one| one.not_one_clock.is_none()));
        let checked = series
            .iter()
            .find(|one| one.name.ends_with("presented_to_captured"))
            .unwrap();
        assert_eq!(checked.spans[0].elapsed_ns(), Some(3 * MS));
    }

    /// Ten frames whose presented times for `on_wall` are read from the wall
    /// clock, as cosmic-comp 1.0.0 sent for frames with no damage: Later
    /// than the arrival of the record that carries them.
    fn frames_partly_on_the_wall_clock(on_wall: &[u64]) -> Vec<Record> {
        let mut animation = ten_frames();
        for presented in animation.iter_mut().filter(|r| r.member == "presented") {
            let commit = number(presented, "commit").unwrap();
            if on_wall.contains(&commit) {
                presented.stamps[0].value_ns = 1_796_406_660_000_000_000 + commit * 16 * MS;
            }
        }
        animation
    }

    #[test]
    fn a_presented_time_later_than_its_arrival_is_left_out_and_counted() {
        let animation = frames_partly_on_the_wall_clock(&[0, 4, 5]);
        let capture: Vec<Record> = [0, 4, 7]
            .into_iter()
            .flat_map(|commit| {
                captured(
                    commit,
                    1_000 * MS + commit * 16 * MS + 12 * MS,
                    "decoded",
                    commit,
                    "animation",
                )
            })
            .collect();
        let clock = header("boot", 1);
        let taken = |records| Taken {
            clock: &clock,
            records,
        };
        let report = pair_animation(taken(&animation), taken(&capture), "wlr-screencopy");
        let figure = |name: &str| report.figures.iter().find(|f| f.name == name).unwrap();
        let to_presented = figure(COMMITTED_TO_PRESENTED);
        assert_eq!(to_presented.distribution.count, 7);
        assert_eq!(to_presented.distribution.max_ns, 9 * MS);
        assert_eq!(to_presented.left_out.as_ref().unwrap().count, 3);
        // Of the three buffers, two show a frame whose time was left out.
        let to_captured = figure(PRESENTED_TO_CAPTURED);
        assert_eq!(to_captured.distribution.count, 1);
        assert_eq!(to_captured.left_out.as_ref().unwrap().count, 2);
        // The window being told is the instrument's own stamp, and stays.
        assert_eq!(figure(COMMITTED_TO_PRESENTED_TOLD).distribution.count, 10);
        assert!(report.not_computed.is_empty(), "{:?}", report.not_computed);
        let said = to_text(&report);
        assert!(
            said.contains(&format!("Left out: {}", OneClock::left_out(3))),
            "{said}"
        );

        // A figure every time of which was left out is refused with the rule.
        let first_on_wall = frames_partly_on_the_wall_clock(&[0]);
        let first_captured = captured(0, 1_012 * MS, "decoded", 0, "animation");
        let report = pair_animation(
            taken(&first_on_wall),
            taken(&first_captured),
            "wlr-screencopy",
        );
        let refused = report
            .not_computed
            .iter()
            .find(|refused| refused.name == PRESENTED_TO_CAPTURED)
            .unwrap();
        assert!(
            refused
                .reason
                .starts_with("1 time(s) left out, since a time on CLOCK_MONOTONIC")
        );
        let series = loop_series(&[taken(&first_on_wall), taken(&first_captured)]);
        let handed = series
            .iter()
            .find(|one| one.name.ends_with("presented_to_captured"))
            .unwrap();
        assert_eq!((handed.spans.len(), handed.left_out), (0, 1));

        // The interval between presented frames takes none that reaches
        // across a time left out: 1-2, 2-3, 6-7, 7-8, 8-9.
        let series = animation_series(&animation);
        let presented = series
            .iter()
            .find(|one| one.name == ANIMATION_PRESENTED_INTERVAL)
            .unwrap();
        assert_eq!((presented.spans.len(), presented.left_out), (5, 3));
        assert!(
            presented
                .spans
                .iter()
                .all(|span| span.elapsed_ns() == Some(16 * MS))
        );
        let summed = animated(&animation);
        assert_eq!(summed.presented_left_out, 3);
        assert!(animated_text(&summed).contains("3 time(s) left out"));

        // A time on a clock the compositor named otherwise is not held to it.
        let mut raw = frames_partly_on_the_wall_clock(&[4]);
        for presented in raw.iter_mut().filter(|r| r.member == "presented") {
            if let Native::Map(fields) = &mut presented.payload {
                for (key, value) in fields.iter_mut() {
                    if key == "clock_id" {
                        *value = Native::U32(4);
                    }
                }
            }
        }
        assert!(raw.iter().all(|r| !presented_after_arrival(r)));
    }

    #[test]
    fn the_legs_stay_refused_for_another_boot_another_id_or_no_id() {
        let animation = ten_frames();
        let capture = captured(0, 1_000 * MS + 12 * MS, "decoded", 0, "animation");
        let here = header("boot", 1);
        let refused = |animation: &[Record], beside: &ClockIdentity, against: &ClockIdentity| {
            let report = pair_animation(
                Taken {
                    clock: beside,
                    records: animation,
                },
                Taken {
                    clock: against,
                    records: &capture,
                },
                "wlr-screencopy",
            );
            report
                .not_computed
                .iter()
                .map(|r| (r.name, r.reason.clone()))
                .collect::<Vec<_>>()
        };
        // The capture is of another boot: The leg inside the animation's
        // own capture is computed, and the one across the two is not.
        let rebooted = refused(&animation, &here, &header("later", 1));
        assert_eq!(rebooted.len(), 1);
        assert_eq!(rebooted[0].0, PRESENTED_TO_CAPTURED);
        assert!(rebooted[0].1.contains("one machine and one boot"));
        // The capture's instrument stamped with another clock.
        let other = refused(&animation, &here, &header("boot", 4));
        assert_eq!(other.len(), 1);
        assert!(other[0].1.contains("stamps with clock id 4"));
        // A header with no clock id on either side.
        assert_eq!(refused(&animation, &NO_CLOCK_ID, &here).len(), 2);
        assert_eq!(refused(&animation, &here, &NO_CLOCK_ID).len(), 1);
        // The compositor named no clock, or another.
        for clock_id in [None, Some(Native::U32(4))] {
            let mut unnamed = animation.clone();
            for record in unnamed.iter_mut().filter(|r| r.member == "presented") {
                let Native::Map(fields) = &mut record.payload else {
                    panic!("a presented record is a map");
                };
                fields.retain(|(key, _)| key != "clock_id");
                fields.extend(clock_id.clone().map(|id| ("clock_id".to_owned(), id)));
            }
            let both = refused(&unnamed, &here, &here);
            assert_eq!(both.len(), 2, "{clock_id:?}");
            assert!(both[0].1.contains("not taken for one clock"));
        }
    }

    #[test]
    fn the_two_legs_through_the_compositors_time_are_asked_for_and_refused() {
        let animation = ten_frames();
        let capture = captured(0, 1_000 * MS + 12 * MS, "decoded", 0, "animation");
        let report = pair_animation(old(&animation), old(&capture), "wlr-screencopy");
        let refused: Vec<&str> = report.not_computed.iter().map(|r| r.name).collect();
        assert_eq!(refused, [COMMITTED_TO_PRESENTED, PRESENTED_TO_CAPTURED]);
        assert!(
            report.not_computed[0]
                .reason
                .contains("instrument_arrival clock")
        );
        assert!(
            report.not_computed[1]
                .reason
                .contains("its start (`presented`) is on the kernel_monotonic clock")
        );
        assert!(
            report.not_computed[1]
                .reason
                .contains("does not record the id of the clock the instrument stamps with")
        );
        assert!(
            report
                .figures
                .iter()
                .all(|figure| figure.name != PRESENTED_TO_CAPTURED
                    && figure.clock == "instrument_arrival")
        );
        let said = to_text(&report);
        assert!(said.contains("Not computed:"), "{said}");
        assert!(said.contains("glass.committed_to_captured (instrument_arrival)"));
    }

    #[test]
    fn a_presented_frame_no_buffer_showed_is_the_routes_and_a_discarded_one_is_not() {
        let mut animation = Vec::new();
        for (commit, fate) in [
            (0, "presented"),
            (1, "presented"),
            (2, "discarded"),
            (3, "presented"),
            (4, "none"),
            (5, "presented"),
        ] {
            animation.extend(animated_frame(commit, 1_000 * MS + commit * 16 * MS, fate));
        }
        // The capture showed frames 0, 3 and 5, and frame 3 twice.
        let mut capture = Vec::new();
        for (serial, commit) in [(0, 0), (1, 3), (2, 3), (3, 5)] {
            capture.extend(captured(
                serial,
                1_000 * MS + commit * 16 * MS + 5 * MS + serial * MS,
                "decoded",
                commit,
                "animation",
            ));
        }
        let report = pair_animation(old(&animation), old(&capture), "wlr-screencopy");
        assert_eq!(report.frames.captured, 3);
        assert_eq!(report.frames.dropped_by_the_route, [1]);
        assert_eq!(report.frames.skipped_not_presented, 1);
        assert_eq!(report.frames.skipped_no_feedback, 1);
        assert_eq!(report.frames.repeated_buffers, 1);
        assert_eq!(report.frames.outside_the_capture, 0);
        assert_eq!(
            (
                report.frames.presented,
                report.frames.discarded,
                report.frames.no_feedback
            ),
            (4, 1, 1)
        );
        assert!(!report.closed());
        let said = to_text(&report);
        assert!(
            said.contains("Frames dropped by the capture route: 1"),
            "{said}"
        );
        assert!(said.contains("Counters: 1"), "{said}");
    }

    #[test]
    fn a_presented_frame_beside_a_buffer_that_was_not_decoded_is_in_doubt_and_not_dropped() {
        let animation: Vec<Record> = (0..4)
            .flat_map(|commit| animated_frame(commit, 1_000 * MS + commit * 16 * MS, "presented"))
            .collect();
        // Frame 1's buffer arrived and could not be decoded; frame 2 has no
        // buffer at all between those of frames 1 and 3.
        let mut capture = captured(0, 1_005 * MS, "decoded", 0, "animation");
        capture.extend(captured(1, 1_021 * MS, "not_decodable", 0, ""));
        capture.extend(captured(2, 1_053 * MS, "decoded", 3, "animation"));
        let report = pair_animation(old(&animation), old(&capture), "wlr-screencopy");
        assert_eq!(report.frames.captured, 2);
        // Either of the two may be what the undecoded buffer showed, so
        // neither is called dropped.
        assert_eq!(report.frames.presented_and_in_doubt, 2);
        assert_eq!(report.frames.dropped_by_the_route, [] as [u64; 0]);
        assert!(!report.closed());
        let said = to_text(&report);
        assert!(
            said.contains("Frames dropped by the capture route: None"),
            "{said}"
        );
        assert!(said.contains("not counted as dropped"), "{said}");
    }

    #[test]
    fn a_buffer_that_arrived_before_the_commit_or_shows_another_emitter_is_not_the_frames() {
        let animation = animated_frame(7, 2_000 * MS, "presented");
        let mut capture = captured(0, 1_990 * MS, "decoded", 7, "animation");
        capture.extend(captured(1, 2_010 * MS, "decoded", 7, "witness"));
        capture.extend(captured(2, 2_020 * MS, "not_decodable", 0, ""));
        capture.extend(captured(3, 2_030 * MS, "not_found", 0, ""));
        capture.extend(captured(4, 2_040 * MS, "not_read", 0, ""));
        let report = pair_animation(old(&animation), old(&capture), "wlr-screencopy");
        assert_eq!(report.frames.captured, 0);
        assert_eq!(report.frames.unpaired_buffers, 2);
        // The three that were not decoded came after the one commit.
        assert_eq!(
            (
                report.frames.buffers_before_the_frames,
                report.frames.buffers_after_the_frames
            ),
            (0, 3)
        );
        assert!(!report.closed());
        assert_eq!(
            (
                report.reads.buffers,
                report.reads.decoded,
                report.reads.not_decodable,
                report.reads.not_found,
                report.reads.not_read
            ),
            (5, 2, 1, 1, 1)
        );
        assert_eq!(
            report.reads.not_read_reasons.get("DMA-BUF not mappable"),
            Some(&1)
        );
        assert!(
            report
                .figures
                .iter()
                .all(|f| f.name != COMMITTED_TO_CAPTURED)
        );
        let said = to_text(&report);
        assert!(
            said.contains("Not read, 1 buffer(s): DMA-BUF not mappable"),
            "{said}"
        );
    }

    #[test]
    fn buffers_of_the_still_screen_after_the_last_commit_are_not_counted_as_repeated() {
        let animation = ten_frames();
        // Each frame captured 5 ms after its commit, frame 4 twice while the
        // animation ran, and then the last frame three more times, a second
        // apart, after the animation had ended.
        let mut capture = Vec::new();
        for commit in 0..10 {
            capture.extend(captured(
                commit,
                1_000 * MS + commit * 16 * MS + 5 * MS,
                "decoded",
                commit,
                "animation",
            ));
        }
        capture.extend(captured(
            10,
            1_000 * MS + 4 * 16 * MS + 9 * MS,
            "decoded",
            4,
            "animation",
        ));
        for tail in 0..3 {
            capture.extend(captured(
                11 + tail,
                2_200 * MS + tail * 1_000 * MS,
                "decoded",
                9,
                "animation",
            ));
        }
        let report = pair_animation(old(&animation), old(&capture), "wlr-screencopy");
        assert_eq!(report.frames.captured, 10);
        assert_eq!(report.frames.repeated_buffers, 1);
        assert_eq!(report.frames.buffers_after_the_frames, 3);
        assert_eq!(report.frames.buffers_before_the_frames, 0);
        assert!(report.closed());
        let said = to_text(&report);
        assert!(
            said.contains("0 before the first marked frame was committed, and 3 after the last"),
            "{said}"
        );
    }

    fn why(animation: &[Record], capture: &[Record]) -> (Vec<String>, String) {
        let report = pair_animation(old(animation), old(capture), "wlr-screencopy");
        assert_eq!(report.frames.captured, 0);
        let said = to_text(&report);
        assert!(
            said.contains("No frame was paired with a buffer:"),
            "{said}"
        );
        (report.frames.nothing_paired_because.clone(), said)
    }

    #[test]
    fn a_report_that_paired_nothing_says_which_of_the_things_pairing_needs_was_missing() {
        let animation = ten_frames();
        let at = |commit: u64| 1_000 * MS + commit * 16 * MS + 5 * MS;

        // No buffer showed a marker: The capture was of something else.
        let mut blank = captured(0, at(0), "not_found", 0, "");
        blank.extend(captured(1, at(1), "not_found", 0, ""));
        blank.extend(captured(2, at(2), "not_decodable", 0, ""));
        let (because, said) = why(&animation, &blank);
        assert!(
            because[0].contains("None of the 3 buffer(s) was decoded"),
            "{because:?}"
        );
        assert!(because[0].contains("2 showed no marker, 1 showed one whose cells"));
        assert!(because[1].contains("Another window or another output was captured"));
        assert!(said.contains("its create_source record"), "{said}");

        // Buffers that were not read point at their reasons.
        let unread = captured(0, at(0), "not_read", 0, "");
        let (because, _) = why(&animation, &unread);
        assert!(because[0].contains("1 were not read"), "{because:?}");
        assert!(
            because[1].contains("listed with the capture route"),
            "{because:?}"
        );

        // Markers of the other window of the toolkit.
        let other = captured(0, at(0), "decoded", 0, "witness");
        let (because, _) = why(&animation, &other);
        assert!(
            because[0]
                .contains("markers of the emitter `witness`, and the frames are the animation's"),
            "{because:?}"
        );

        // Counters the animation never committed: Another run.
        let mut another_run = captured(0, at(0), "decoded", 300, "animation");
        another_run.extend(captured(1, at(1), "decoded", 311, "animation"));
        let (because, _) = why(&animation, &another_run);
        assert!(
            because[0].contains("carry the counters 300 to 311, and the window committed 0 to 9"),
            "{because:?}"
        );

        // The right counters, each before its frame was committed.
        let mut early = captured(0, 900 * MS, "decoded", 0, "animation");
        early.extend(captured(1, 1_010 * MS, "decoded", 1, "animation"));
        let (because, _) = why(&animation, &early);
        assert!(
            because[0]
                .contains("each arrived before the commit of that frame, the nearest by 6.000 ms"),
            "{because:?}"
        );

        // A reading with no record of its buffer's arrival.
        let mut unstamped = captured(0, at(0), "decoded", 0, "animation");
        unstamped.retain(|record| record.member != "ready");
        let (because, _) = why(&animation, &unstamped);
        assert!(because[0].contains("have no arrival"), "{because:?}");

        // A report that paired a frame gives no such reason.
        let paired = pair_animation(
            old(&animation),
            old(&captured(0, at(0), "decoded", 0, "animation")),
            "wlr-screencopy",
        );
        assert_eq!(paired.frames.nothing_paired_because, [] as [String; 0]);
        assert!(!to_text(&paired).contains("No frame was paired"));
    }

    #[test]
    fn a_counter_that_came_round_again_is_not_paired_with_the_earlier_frame() {
        // Frame 0 was never captured, and the frame 65536 commits later
        // carries the same counter.
        let mut animation = Vec::new();
        for commit in 0..=65_536u64 {
            animation.extend(animated_frame(commit, 1_000 * MS + commit * MS, "none"));
        }
        let capture = captured(
            0,
            1_000 * MS + 65_536 * MS + 3 * MS,
            "decoded",
            0,
            "animation",
        );
        let report = pair_animation(old(&animation), old(&capture), "wlr-screencopy");
        assert_eq!(report.frames.captured, 1);
        assert_eq!(report.frame_pairs[0].commit, 65_536);
        assert_eq!(report.frame_pairs[0].committed_to_captured_ns, Some(3 * MS));
    }

    #[test]
    fn the_buffers_of_a_screen_cast_are_found_by_their_stream_and_their_index() {
        let animation = ten_frames();
        let stream = |node: u64| {
            Some(Resource {
                kind: "stream".to_owned(),
                id: node,
                phase: Phase::Updated,
            })
        };
        let mut capture = Vec::new();
        for (node, index, at_ns, counter) in [
            (87u64, 0u64, 1_020 * MS, 1u64),
            (91, 0, 1_500 * MS, 9),
            (87, 1, 1_040 * MS, 2),
        ] {
            let mut buffer = record(CAST, "buffer", Vec::new(), at_ns);
            buffer.batch_ref = Some(index);
            buffer.resource = stream(node);
            let mut read = record(
                CAST,
                MARKER_READ,
                vec![
                    ("outcome", Native::Str("decoded".to_owned())),
                    ("counter", Native::U64(counter)),
                    ("emitter", Native::Str("animation".to_owned())),
                ],
                at_ns + 1,
            );
            read.batch_ref = Some(index);
            read.resource = stream(node);
            capture.extend([buffer, read]);
        }
        let report = pair_animation(old(&animation), old(&capture), "portal-screencast");
        assert_eq!(report.frames.captured, 3);
        let counters: Vec<u64> = report.frame_pairs.iter().map(|pair| pair.counter).collect();
        assert_eq!(counters, [1, 2, 9]);
        // Frame 1 was committed at 1016 ms and its buffer of node 87 came at
        // 1020 ms, not the buffer with the same index of node 91.
        assert_eq!(report.frame_pairs[0].committed_to_captured_ns, Some(4 * MS));
        assert_eq!(routes_read(&capture), ["portal-screencast"]);
    }

    fn key_step(seq: u64, code: u32, requested_ns: u64) -> Record {
        let mut step = record(
            ("inject-wlr", "input.inject_wlr"),
            "key",
            vec![
                ("seq", Native::U64(seq)),
                (
                    "key",
                    Native::Map(vec![("raw".to_owned(), Native::U32(code))]),
                ),
                ("state", Native::Str("pressed".to_owned())),
            ],
            requested_ns + 50_000,
        );
        step.kind = Kind::Op {
            initiative: Initiative::ProtocolPush,
        };
        step.stamps = vec![
            stamp(ClockSource::InstrumentArrival, "requested", requested_ns),
            stamp(
                ClockSource::InstrumentArrival,
                "sent",
                requested_ns + 50_000,
            ),
        ];
        step
    }

    /// A key event of the witness at `at_ns`, answered 1 ms later by a
    /// commit whose frame carries `marker`, when one is given.
    fn witnessed_key(
        event: u64,
        code: u32,
        at_ns: u64,
        commit: u64,
        marker: Option<u64>,
    ) -> Vec<Record> {
        let key = record(
            WITNESS,
            "key",
            vec![
                ("event", Native::U64(event)),
                ("key", Native::U32(code)),
                ("state", Native::Str("pressed".to_owned())),
            ],
            at_ns,
        );
        let mut fields = vec![
            ("commit", Native::U64(commit)),
            ("after_event", Native::U64(event)),
        ];
        if let Some(marker) = marker {
            fields.push(("marker", Native::U64(marker)));
        }
        let mut commit_record = record(WITNESS, "commit", fields, at_ns + MS);
        "requested".clone_into(&mut commit_record.stamps[0].role);
        let mut presented = record(
            WITNESS,
            "presented",
            vec![("commit", Native::U64(commit))],
            at_ns + 9 * MS,
        );
        presented.stamps.insert(
            0,
            stamp(ClockSource::KernelMonotonic, "presented", at_ns + 8 * MS),
        );
        vec![key, commit_record, presented]
    }

    #[test]
    fn an_input_event_is_followed_to_the_buffer_that_shows_its_frame() {
        let drive = vec![key_step(0, 30, 100 * MS), key_step(1, 31, 200 * MS)];
        let mut witness = vec![record(WITNESS, "keyboard_enter", Vec::new(), 10 * MS)];
        witness.extend(witnessed_key(0, 30, 104 * MS, 1, Some(1)));
        witness.extend(witnessed_key(1, 31, 203 * MS, 2, Some(2)));
        let mut capture = captured(0, 125 * MS, "decoded", 1, "witness");
        capture.extend(captured(1, 221 * MS, "decoded", 2, "witness"));

        let report = pair_input(&drive, old(&witness), old(&capture), "wlr-screencopy");
        assert_eq!(report.form, Form::InputToPixels);
        assert_eq!((report.steps, report.steps_seen), (2, 2));
        assert_eq!(report.injection_route.as_deref(), Some("inject-wlr"));
        assert!(report.closed());
        let first = &report.events[0];
        assert_eq!(
            (first.seq, first.event, first.commit, first.counter),
            (0, 0, Some(1), Some(1))
        );
        assert_eq!(first.requested_to_delivered_ns, Some(4 * MS));
        assert_eq!(first.delivered_to_committed_ns, Some(MS));
        assert_eq!(first.committed_to_presented_told_ns, Some(8 * MS));
        assert_eq!(first.committed_to_captured_ns, Some(20 * MS));
        assert_eq!(first.requested_to_captured_ns, Some(25 * MS));

        // The whole is measured, and is not the sum of what is listed.
        let whole = figure(&report, REQUESTED_TO_CAPTURED);
        assert_eq!(
            (whole.count, whole.min_ns, whole.max_ns),
            (2, 21 * MS, 25 * MS)
        );
        let names: Vec<&str> = report.figures.iter().map(|figure| figure.name).collect();
        assert_eq!(
            names,
            [
                REQUESTED_TO_DELIVERED,
                DELIVERED_TO_COMMITTED,
                COMMITTED_TO_PRESENTED_TOLD,
                COMMITTED_TO_CAPTURED,
                REQUESTED_TO_CAPTURED
            ]
        );
        let refused: Vec<&str> = report.not_computed.iter().map(|r| r.name).collect();
        assert_eq!(refused, [COMMITTED_TO_PRESENTED, PRESENTED_TO_CAPTURED]);
        let said = to_text(&report);
        assert!(said.contains("Injection route: inject-wlr"), "{said}");
        assert!(said.contains("Shown by a captured buffer: 2"), "{said}");
        assert!(said.contains("key 0"), "{said}");
    }

    #[test]
    fn a_step_whose_frame_was_not_captured_or_carried_no_marker_leaves_the_loop_open() {
        let drive = vec![key_step(0, 30, 100 * MS), key_step(1, 31, 200 * MS)];
        let mut witness = witnessed_key(0, 30, 104 * MS, 1, Some(1));
        witness.extend(witnessed_key(1, 31, 203 * MS, 2, Some(2)));
        let capture = captured(0, 125 * MS, "decoded", 1, "witness");
        let report = pair_input(&drive, old(&witness), old(&capture), "wlr-screencopy");
        assert!(!report.closed());
        assert!(report.events[0].captured && !report.events[1].captured);
        assert_eq!(report.events[1].requested_to_captured_ns, None);
        assert_eq!(report.events[1].delivered_to_committed_ns, Some(MS));

        // A witness taken without --markers answers with frames that carry
        // none, and nothing is paired through them.
        let mut plain = witnessed_key(0, 30, 104 * MS, 1, None);
        plain.extend(witnessed_key(1, 31, 203 * MS, 2, None));
        let report = pair_input(&drive, old(&plain), old(&capture), "wlr-screencopy");
        assert!(!report.closed());
        assert!(report.events.iter().all(|event| event.counter.is_none()));
        assert_eq!(report.frames.committed, 0);
        assert!(to_text(&report).contains("--markers"));

        // A step the witness never saw is not closed either.
        let report = pair_input(&drive, old(&[]), old(&capture), "wlr-screencopy");
        assert_eq!((report.steps, report.steps_seen), (2, 0));
        assert!(!report.closed());
    }

    #[test]
    fn the_timing_series_name_the_route_and_hold_only_one_clock() {
        let animation = ten_frames();
        let capture: Vec<Record> = (0..10u64)
            .flat_map(|commit| {
                captured(
                    commit,
                    1_000 * MS + commit * 16 * MS + 7 * MS,
                    "decoded",
                    commit,
                    "animation",
                )
            })
            .collect();
        let series = loop_series(&[old(&animation), old(&capture)]);
        let names: Vec<&str> = series.iter().map(|one| one.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "glass.animation.wlr_screencopy.committed_to_presented_told",
                "glass.animation.wlr_screencopy.committed_to_captured",
                "glass.animation.wlr_screencopy.committed_to_presented",
                "glass.animation.wlr_screencopy.presented_to_captured"
            ]
        );
        assert_eq!(series[1].spans.len(), 10);
        assert_eq!(series[1].spans[0].elapsed_ns(), Some(7 * MS));
        // The two through the compositor's time come as one span each, which
        // has no length and is what the timing report refuses them with.
        for across in &series[2..] {
            assert_eq!(across.spans.len(), 1);
            assert!(across.spans[0].spans_two_clocks);
        }

        let cost = read_cost_series(&capture);
        assert_eq!(cost[0].name, "wlr_screencopy.marker_read");
        assert_eq!(cost[0].spans[0].elapsed_ns(), Some(350_000));

        // Neither half alone gives a loop figure.
        assert!(loop_series(&[old(&animation)]).is_empty());
        assert!(loop_series(&[old(&capture)]).is_empty());
    }

    #[test]
    fn an_animation_capture_is_summed_up_with_the_deadlines_it_missed() {
        let mut records = vec![record(
            ANIMATE,
            "action",
            vec![
                ("rate_hz", Native::U32(60)),
                ("pattern", Native::Str("marker".to_owned())),
            ],
            900 * MS,
        )];
        records.extend(ten_frames());
        // One frame came 33 ms after the one before, by the compositor.
        records.extend(animated_frame(
            10,
            1_000 * MS + 11 * 16 * MS + MS,
            "presented",
        ));
        records.push(record(
            ANIMATE,
            "deadline_missed",
            vec![
                ("first_tick", Native::U64(10)),
                ("ticks", Native::U64(2)),
                ("reason", Native::Str("woke_late".to_owned())),
            ],
            1_200 * MS,
        ));
        records.push(record(
            ANIMATE,
            "deadline_missed",
            vec![
                ("first_tick", Native::U64(13)),
                ("ticks", Native::U64(1)),
                ("reason", Native::Str("no_free_buffer".to_owned())),
            ],
            1_300 * MS,
        ));
        records.push(record(
            ANIMATE,
            "animation_ended",
            vec![("how", Native::Str("duration_elapsed".to_owned()))],
            1_400 * MS,
        ));
        let seen = animated(&records);
        assert_eq!(
            (seen.rate_hz, seen.pattern.as_deref()),
            (Some(60), Some("marker"))
        );
        assert_eq!(
            (seen.commits, seen.marked_commits, seen.presented),
            (11, 11, 11)
        );
        assert_eq!(seen.ticks_missed, 3);
        assert_eq!(seen.ticks_missed_by_reason.get("woke_late"), Some(&2));
        assert_eq!(seen.deadline_to_commit.as_ref().unwrap().median_ns, 100_000);
        assert_eq!(seen.presented_interval.as_ref().unwrap().count, 10);
        assert_eq!(seen.refresh_ns, Some(16_666_666));
        assert_eq!(seen.presented_late, Some(1));
        let said = animated_text(&seen);
        assert!(
            said.contains("3 tick(s) of its schedule got no frame"),
            "{said}"
        );
        assert!(said.contains("no_free_buffer 1, woke_late 2"), "{said}");
        assert!(said.contains("dsitell glass"), "{said}");

        let quiet = animated_text(&animated(&ten_frames()));
        assert!(quiet.contains("Deadlines missed by the animation itself: None"));
    }
}
