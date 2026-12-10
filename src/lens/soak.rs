//! A long run, read: One figure over time, its stalls, and the machine it
//! ran on.
//!
//! The timing report gives a figure as one distribution of the whole
//! capture. Over a run of hours that hides what a long run is taken to find:
//! A rate that drifts, and stalls that come round. Here a figure is followed
//! record by record and cut into buckets of time, each with its own count,
//! median, 95th percentile and maximum, beside the whole run's distribution,
//! the count of lengths over stated thresholds and the longest ones with
//! when they happened.
//!
//! Everything here takes the records one at a time and in the order they
//! were recorded, so a stream is read without being held in memory. What is
//! kept is one number for each length of the figure (eight bytes), which is
//! what an exact percentile of the whole run needs, and the lengths of the
//! one bucket that is open.

use std::collections::BTreeMap;
use std::fmt::Write;

use serde::Serialize;

use super::session_state::SessionSeen;
use crate::capture::Capture;
use crate::capture_stream::{Ended, StreamNote};
use crate::record::{Native, Record};

/// How a figure's lengths are found among the records of its mechanism.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum How {
    /// Between one stamp of successive records of a member. Records that
    /// name a resource are followed for the first resource seen, so that two
    /// streams are never one series.
    Interval {
        member: &'static str,
        role: &'static str,
    },
    /// Between two stamps of one record.
    Within {
        member: &'static str,
        from: &'static str,
        to: &'static str,
    },
    /// From a stamp of one record to a stamp of the next record of another
    /// member in the same batch.
    Paired {
        from_member: &'static str,
        from_role: &'static str,
        to_member: &'static str,
        to_role: &'static str,
    },
}

/// Which buffers' frames a figure follows, by the kind the instrument's
/// last `create_buffer` of the mechanism named: The timing report names the
/// frames of a DMA-BUF apart (`frame_timing::buffers_infix`), and a figure
/// followed over time is named as it is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OfBuffers {
    /// Every record of the mechanism, which has no buffers of its own.
    Any,
    /// Frames copied into shared memory, or into a buffer whose record
    /// names no kind, which is what a capture from before the member holds.
    Shared,
    /// Frames copied into a buffer of this kind.
    Kind(&'static str),
}

/// A figure that can be followed over time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Figure {
    /// The name the timing report lists the same lengths under.
    pub name: &'static str,
    pub mechanism: &'static str,
    pub buffers: OfBuffers,
    pub how: How,
    pub about: &'static str,
    /// Whether the figure is the arrival of something a capture delivers,
    /// so that its count in a bucket is a rate of capture.
    pub is_capture_rate: bool,
    /// Whether each time is a presentation time of the compositor's held to
    /// `timing::OneClock::NOT_AFTER_ARRIVAL` (`glass::presented_after_arrival`)
    /// before it is used, as the timing report's line of the same name holds
    /// it: One that cannot be on the clock it is said to be on is left out,
    /// counted, and ends the interval it would have closed.
    pub held_to_arrival: bool,
}

const READY: How = How::Interval {
    member: "ready",
    role: "observed",
};

/// Every figure that can be followed. Each has the name and the definition
/// of a line of `dsitell timing`, and a test holds the two to one count.
/// From a request of ext-image-copy to its frame's ready event.
const EXT_REQUEST_TO_READY: How = How::Paired {
    from_member: "capture",
    from_role: "requested",
    to_member: "ready",
    to_role: "observed",
};

pub(crate) const FIGURES: [Figure; 11] = [
    Figure {
        name: "ext_image_copy.ready_interval",
        mechanism: "ext-image-copy",
        buffers: OfBuffers::Shared,
        how: READY,
        about: "between successive ready events",
        is_capture_rate: true,
        held_to_arrival: false,
    },
    Figure {
        name: "ext_image_copy.request_to_ready",
        mechanism: "ext-image-copy",
        buffers: OfBuffers::Shared,
        how: EXT_REQUEST_TO_READY,
        about: "from a capture request to that frame's ready event",
        is_capture_rate: false,
        held_to_arrival: false,
    },
    Figure {
        name: "ext_image_copy.dmabuf.ready_interval",
        mechanism: "ext-image-copy",
        buffers: OfBuffers::Kind("dmabuf"),
        how: READY,
        about: "between successive ready events, of frames copied into DMA-BUFs",
        is_capture_rate: true,
        held_to_arrival: false,
    },
    Figure {
        name: "ext_image_copy.dmabuf.request_to_ready",
        mechanism: "ext-image-copy",
        buffers: OfBuffers::Kind("dmabuf"),
        how: EXT_REQUEST_TO_READY,
        about: "from a capture request to that frame's ready event, of frames copied into \
                DMA-BUFs",
        is_capture_rate: false,
        held_to_arrival: false,
    },
    Figure {
        name: "wlr_screencopy.ready_interval",
        buffers: OfBuffers::Any,
        mechanism: "wlr-screencopy",
        how: READY,
        about: "between successive ready events",
        is_capture_rate: true,
        held_to_arrival: false,
    },
    Figure {
        name: "wlr_screencopy.request_to_ready",
        buffers: OfBuffers::Any,
        mechanism: "wlr-screencopy",
        how: How::Paired {
            from_member: "capture_output",
            from_role: "requested",
            to_member: "ready",
            to_role: "observed",
        },
        about: "from a capture request to that frame's ready event",
        is_capture_rate: false,
        held_to_arrival: false,
    },
    Figure {
        name: "portal_screencast.buffer_interval",
        buffers: OfBuffers::Any,
        mechanism: "portal-screencast",
        how: How::Interval {
            member: "buffer",
            role: "observed",
        },
        about: "between successive buffers of the screen cast, as they arrived, for the first \
                stream that delivered one",
        is_capture_rate: true,
        held_to_arrival: false,
    },
    Figure {
        name: "animation.commit_interval",
        buffers: OfBuffers::Any,
        mechanism: "animate-screen",
        how: How::Interval {
            member: "commit",
            role: "requested",
        },
        about: "between successive commits of the animation",
        is_capture_rate: false,
        held_to_arrival: false,
    },
    Figure {
        name: "animation.deadline_to_commit",
        buffers: OfBuffers::Any,
        mechanism: "animate-screen",
        how: How::Within {
            member: "commit",
            from: "deadline",
            to: "requested",
        },
        about: "from a tick of the animation's schedule being due to its frame being committed",
        is_capture_rate: false,
        held_to_arrival: false,
    },
    Figure {
        name: "animation.presented_interval",
        buffers: OfBuffers::Any,
        mechanism: "animate-screen",
        how: How::Interval {
            member: "presented",
            role: "presented",
        },
        about: "between the times the compositor says successive frames of the animation were \
                presented",
        is_capture_rate: false,
        held_to_arrival: true,
    },
    Figure {
        name: "animation.frame_callback_interval",
        buffers: OfBuffers::Any,
        mechanism: "animate-screen",
        how: How::Interval {
            member: "frame_callback",
            role: "observed",
        },
        about: "between successive frame callbacks of the animation's window",
        is_capture_rate: false,
        held_to_arrival: false,
    },
];

pub(crate) fn figure(name: &str) -> Option<&'static Figure> {
    FIGURES.iter().find(|figure| figure.name == name)
}

/// One length of a figure: When it ended, on the instrument's clock, how
/// long it was, and the record that ended it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sample {
    pub at_ns: u64,
    pub length_ns: u64,
    pub record: usize,
}

/// A span of the instrument's clock outside which a figure's lengths are not
/// counted: The time in which an animation that ran beside the capture was
/// presenting, or the offsets a command line gave. A bound that is absent is
/// open.
///
/// A length is counted when it began at or after the span's start and ended
/// at or before its end. One that reaches across a bound is left out, so the
/// capture interval that ends just after an animation's last commit is not
/// counted either: The rule leaves out a little that was real and nothing
/// that was not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Span {
    pub from_ns: Option<u64>,
    pub until_ns: Option<u64>,
    /// Where the bounds come from, in words.
    pub basis: String,
}

/// Where a length is against a span.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Placed {
    Before,
    Inside,
    After,
}

impl Span {
    fn places(&self, sample: &Sample) -> Placed {
        if self.until_ns.is_some_and(|until| sample.at_ns > until) {
            Placed::After
        } else if self
            .from_ns
            .is_some_and(|from| sample.at_ns.saturating_sub(sample.length_ns) < from)
        {
            Placed::Before
        } else {
            Placed::Inside
        }
    }

    /// The span both this one and `other` allow.
    pub(crate) fn narrowed_by(&self, other: &Self) -> Self {
        let later = |a: Option<u64>, b: Option<u64>| match (a, b) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (one, other) => one.or(other),
        };
        let earlier = |a: Option<u64>, b: Option<u64>| match (a, b) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (one, other) => one.or(other),
        };
        Self {
            from_ns: later(self.from_ns, other.from_ns),
            until_ns: earlier(self.until_ns, other.until_ns),
            basis: format!("{}, and {}", self.basis, other.basis),
        }
    }
}

/// The mechanism and member whose records say when an animation presented.
const ANIMATION: &str = "animate-screen";
const COMMIT: &str = "commit";

/// The time in which an animation was presenting, followed one record at a
/// time: From its first commit to its last, each as the instrument stamped
/// the request. After the last commit the screen is still, and a capture that
/// outlasts the animation records intervals of that stillness.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Presenting {
    first_ns: Option<u64>,
    last_ns: Option<u64>,
    pub commits: u64,
}

impl Presenting {
    pub(crate) fn feed(&mut self, record: &Record) {
        if record.mechanism_id != ANIMATION || record.member != COMMIT {
            return;
        }
        let Some(at_ns) = record.stamp("requested").map(|stamp| stamp.value_ns) else {
            return;
        };
        self.commits += 1;
        self.first_ns.get_or_insert(at_ns);
        self.last_ns = Some(at_ns);
    }

    pub(crate) fn of(records: &[Record]) -> Self {
        let mut presenting = Self::default();
        for record in records {
            presenting.feed(record);
        }
        presenting
    }

    /// The span, for a capture named `source`. Nothing for records that hold
    /// no commit of an animation.
    pub(crate) fn span(&self, source: &str) -> Option<Span> {
        Some(Span {
            from_ns: Some(self.first_ns?),
            until_ns: Some(self.last_ns?),
            basis: format!(
                "the time in which the animation of {source} was presenting, from the first of \
                 its {} commits to the last",
                self.commits
            ),
        })
    }
}

/// How many requests may wait for their end at once before the oldest is
/// let go. A frame that failed has no end, and without this its request
/// would be held for the rest of the run.
const OPEN_PAIRS: usize = 64;

/// A figure being followed through the records, one at a time.
#[derive(Debug)]
pub(crate) struct Tracker {
    figure: &'static Figure,
    /// The kind of the last buffer the instrument made for the mechanism's
    /// frames, as its record named it.
    buffers_now: Option<String>,
    /// The resource whose records an interval follows, once one was seen.
    followed: Option<u64>,
    last_ns: Option<u64>,
    open: BTreeMap<u64, u64>,
    /// Times left out by the figure's `held_to_arrival`.
    pub(crate) left_out: usize,
}

impl Tracker {
    pub(crate) fn of(figure: &'static Figure) -> Self {
        Self {
            figure,
            buffers_now: None,
            followed: None,
            last_ns: None,
            open: BTreeMap::new(),
            left_out: 0,
        }
    }

    /// Take the next record. A length comes back when the record ends one.
    pub(crate) fn feed(&mut self, index: usize, record: &Record) -> Option<Sample> {
        if record.mechanism_id != self.figure.mechanism {
            return None;
        }
        if record.member == "create_buffer" {
            self.buffers_now = record
                .field("buffer_kind")
                .and_then(crate::record::Native::as_str)
                .map(str::to_owned);
        }
        let follows = match self.figure.buffers {
            OfBuffers::Any => true,
            OfBuffers::Shared => self.buffers_now.as_deref().is_none_or(|kind| kind == "shm"),
            OfBuffers::Kind(kind) => self.buffers_now.as_deref() == Some(kind),
        };
        if !follows {
            return None;
        }
        let stamp_ns = |role: &str| record.stamp(role).map(|stamp| stamp.value_ns);
        let sample = |length_ns: u64| Sample {
            at_ns: record.instrument_arrival_ns,
            length_ns,
            record: index,
        };
        match self.figure.how {
            How::Interval { member, role } => {
                if record.member != member {
                    return None;
                }
                let resource = record.resource.as_ref().map_or(0, |resource| resource.id);
                // A frame's records name the frame, which changes with each:
                // Only a stream is a resource to hold to.
                let holds_to = record
                    .resource
                    .as_ref()
                    .is_some_and(|resource| resource.kind == "stream");
                if holds_to && *self.followed.get_or_insert(resource) != resource {
                    return None;
                }
                if self.figure.held_to_arrival && super::glass::presented_after_arrival(record) {
                    self.left_out += 1;
                    self.last_ns = None;
                    return None;
                }
                let now_ns = stamp_ns(role)?;
                let before_ns = self.last_ns.replace(now_ns)?;
                now_ns.checked_sub(before_ns).map(sample)
            }
            How::Within { member, from, to } => {
                if record.member != member {
                    return None;
                }
                stamp_ns(to)?.checked_sub(stamp_ns(from)?).map(sample)
            }
            How::Paired {
                from_member,
                from_role,
                to_member,
                to_role,
            } => {
                let batch = record.batch_ref?;
                if record.member == from_member {
                    self.open.insert(batch, stamp_ns(from_role)?);
                    while self.open.len() > OPEN_PAIRS {
                        self.open.pop_first();
                    }
                    return None;
                }
                if record.member != to_member {
                    return None;
                }
                let began_ns = self.open.remove(&batch)?;
                stamp_ns(to_role)?.checked_sub(began_ns).map(sample)
            }
        }
    }
}

/// The count from which a 99th percentile is quoted: Below it the nearest
/// rank is the largest or the second largest value, and says no more than
/// the maximum does.
pub(crate) const P99_FROM: usize = 100;

/// The count from which a 99.9th percentile is quoted, for the same reason.
pub(crate) const P99_9_FROM: usize = 1000;

/// A length this many times the median or longer is a stall, where no
/// threshold is given. It is a definition and not a judgment.
pub(crate) const STALL_FACTOR: u64 = 10;

/// How many of the longest lengths are listed.
const LONGEST_LISTED: usize = 5;

/// The run is cut into this many parts to see whether its rate fell, and the
/// first is set against the last.
const RATE_PARTS: usize = 4;

/// The fewest whole buckets a run needs for its rate to be compared.
pub(crate) const RATE_BUCKETS_NEEDED: usize = 8;

/// The rate of the last part is said to have fallen when it is under this
/// share of the first part's, in percent.
pub(crate) const RATE_FELL_UNDER_PERCENT: u64 = 80;

/// Nearest-rank percentile of an ascending, non-empty list, in tenths of a
/// percent.
fn nearest_rank_per_mille(sorted: &[u64], per_mille: usize) -> u64 {
    let rank = (sorted.len() * per_mille).div_ceil(1000).max(1);
    sorted[rank - 1]
}

/// One figure over the whole run.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Whole {
    pub count: usize,
    pub min_ns: u64,
    pub median_ns: u64,
    pub p95_ns: u64,
    /// Absent under 100 lengths.
    pub p99_ns: Option<u64>,
    /// Absent under 1000 lengths.
    pub p99_9_ns: Option<u64>,
    pub max_ns: u64,
    pub jitter_ns: f64,
}

/// The lengths of one bucket of time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Bucket {
    pub index: u64,
    /// From the start of the capture's window to the start of the bucket.
    pub offset_ns: u64,
    pub count: usize,
    /// Absent for a bucket in which no length ended.
    pub median_ns: Option<u64>,
    pub p95_ns: Option<u64>,
    pub max_ns: Option<u64>,
}

/// How many lengths were longer than a threshold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Over {
    pub threshold_ns: u64,
    /// Where the threshold comes from: Given on the command line, or the
    /// stated multiple of the median.
    pub basis: String,
    pub count: usize,
    /// Of those, the lengths that reached into a span in which the session
    /// was locked or idle. Absent for a capture with no watch of its
    /// session.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count_while_session_away: Option<usize>,
}

/// One of the longest lengths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Stall {
    /// From the start of the capture's window to the end of the length.
    pub offset_ns: u64,
    pub length_ns: u64,
    /// The record that ended it.
    pub record: usize,
    /// It reached into a span in which the session was locked or idle.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub while_session_away: bool,
}

/// What a capture's watch of its session says of a figure over the run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SessionOverRun {
    pub seen: SessionSeen,
    /// Lengths of the figure that reached into a span in which the session
    /// was locked, idle, not active or had an output switched off.
    pub lengths_while_away: usize,
    /// Whether those lengths were left out of everything the report counts,
    /// as `--exclude-locked` asks.
    pub excluded: bool,
    /// For a rate that fell: Whether the session was so in the part of the
    /// run the rate fell in. Absent when the rate did not fall.
    pub rate_fell_while_away: Option<bool>,
}

/// The rate at the start of a run set against the rate at its end.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct RateOverRun {
    /// Lengths that ended in a bucket, as the median over the first quarter
    /// of the whole buckets and over the last.
    pub first_per_bucket: f64,
    pub last_per_bucket: f64,
    /// The whole buckets each of the two rests on.
    pub buckets_each: usize,
    pub fell: bool,
    /// Where the last part begins, as an offset from the start of the
    /// capture's window.
    pub last_part_from_offset_ns: u64,
}

/// One figure of one capture, over time.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct SeriesReport {
    pub source: String,
    pub figure: &'static str,
    pub about: &'static str,
    pub bucket_ns: u64,
    /// The start of the capture's window, which every offset counts from.
    pub window_start_ns: u64,
    pub window_ns: Option<u64>,
    /// Absent when the capture holds no length of the figure.
    pub whole: Option<Whole>,
    pub over: Vec<Over>,
    pub longest: Vec<Stall>,
    pub buckets: Vec<Bucket>,
    /// Absent when the run has too few whole buckets to compare.
    pub rate: Option<RateOverRun>,
    /// The span outside which no length was counted, and how many were left
    /// out on each side. Absent when every length was counted.
    pub span: Option<SpanApplied>,
    /// What the capture's watch of its session says of the run. Absent for
    /// a capture with no such watch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionOverRun>,
    /// What the first and the last bucket listed cover, when that is less
    /// than a whole bucket: The span began, or the run or the span ended,
    /// inside it. Its count is then not that of a whole bucket.
    pub first_bucket_covers_ns: Option<u64>,
    pub last_bucket_covers_ns: Option<u64>,
    /// What the capture says of its stream, when it was read from one.
    pub stream: Option<StreamNote>,
    pub records_read: u64,
    /// Times of the compositor's left out, since they cannot be on the
    /// clock they are said to be on. Absent when none was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left_out: Option<super::timing_report::LeftOut>,
}

/// A span as a report states it: Its bounds as offsets from the start of
/// the capture's window, and the lengths it left out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SpanApplied {
    /// Absent for a bound that is open. A start before the capture's own is
    /// an offset of 0.
    pub from_offset_ns: Option<u64>,
    pub until_offset_ns: Option<u64>,
    pub basis: String,
    /// Lengths that began before the span's start, and lengths that ended
    /// after its end.
    pub left_out_before: usize,
    pub left_out_after: usize,
}

/// A figure being gathered into a report.
#[derive(Debug)]
pub(crate) struct Gathering {
    tracker: Tracker,
    bucket_ns: u64,
    start_ns: u64,
    lengths: Vec<u64>,
    /// The bucket that is open and its lengths.
    open: Option<(u64, Vec<u64>)>,
    buckets: Vec<Bucket>,
    longest: Vec<Stall>,
    records_read: u64,
    span: Option<Span>,
    left_out_before: usize,
    left_out_after: usize,
    /// What the capture's watch says of its session, when it has one.
    session: Option<SessionSeen>,
    /// Whether a length that reached into a span of the session's is left
    /// out.
    exclude_away: bool,
    /// Every length that reached into such a span, counted or not.
    while_away: Vec<u64>,
}

fn bucket_of(index: u64, bucket_ns: u64, mut lengths: Vec<u64>) -> Bucket {
    lengths.sort_unstable();
    Bucket {
        index,
        offset_ns: index.saturating_mul(bucket_ns),
        count: lengths.len(),
        median_ns: (!lengths.is_empty()).then(|| nearest_rank_per_mille(&lengths, 500)),
        p95_ns: (!lengths.is_empty()).then(|| nearest_rank_per_mille(&lengths, 950)),
        max_ns: lengths.last().copied(),
    }
}

impl Gathering {
    /// Follow `figure` from `start_ns`, the start of the capture's window,
    /// in buckets of `bucket_ns`.
    pub(crate) fn of(figure: &'static Figure, start_ns: u64, bucket_ns: u64) -> Self {
        Self {
            tracker: Tracker::of(figure),
            bucket_ns: bucket_ns.max(1),
            start_ns,
            lengths: Vec::new(),
            open: None,
            buckets: Vec::new(),
            longest: Vec::new(),
            records_read: 0,
            span: None,
            left_out_before: 0,
            left_out_after: 0,
            session: None,
            exclude_away: false,
            while_away: Vec::new(),
        }
    }

    /// Set each length against what the capture's watch says of its
    /// session, and with `exclude` leave out the ones that reached into a
    /// span in which the session was locked or idle. A capture with no
    /// watch has nothing to set a length against.
    #[must_use]
    pub(crate) fn beside_session(mut self, seen: SessionSeen, exclude: bool) -> Self {
        self.session = seen.in_capture().then_some(seen);
        self.exclude_away = exclude;
        self
    }

    /// Count only the lengths inside `span`.
    #[must_use]
    pub(crate) fn within(mut self, span: Option<Span>) -> Self {
        self.span = span;
        self
    }

    /// The span's bounds as offsets from the start of the window.
    fn span_offsets(&self) -> (Option<u64>, Option<u64>) {
        let offset = |at: Option<u64>| at.map(|at_ns| at_ns.saturating_sub(self.start_ns));
        self.span.as_ref().map_or((None, None), |span| {
            (offset(span.from_ns), offset(span.until_ns))
        })
    }

    fn close_until(&mut self, index: u64) {
        while let Some((open, _)) = &self.open
            && *open < index
        {
            let Some((open, lengths)) = self.open.take() else {
                return;
            };
            self.buckets.push(bucket_of(open, self.bucket_ns, lengths));
            self.open = Some((open + 1, Vec::new()));
        }
    }

    pub(crate) fn feed(&mut self, index: usize, record: &Record) {
        self.records_read += 1;
        let Some(sample) = self.tracker.feed(index, record) else {
            return;
        };
        match self.span.as_ref().map(|span| span.places(&sample)) {
            Some(Placed::Before) => {
                self.left_out_before += 1;
                return;
            }
            Some(Placed::After) => {
                self.left_out_after += 1;
                return;
            }
            Some(Placed::Inside) | None => {}
        }
        // A length is taken to have begun its own length before it ended.
        let while_away = self.session.as_ref().is_some_and(|session| {
            session
                .away_during(sample.at_ns.saturating_sub(sample.length_ns), sample.at_ns)
                .is_some()
        });
        if while_away {
            self.while_away.push(sample.length_ns);
            if self.exclude_away {
                return;
            }
        }
        self.lengths.push(sample.length_ns);
        let offset_ns = sample.at_ns.saturating_sub(self.start_ns);
        let bucket = offset_ns / self.bucket_ns;
        if self.open.is_none() {
            // The buckets before the first length are whole and empty, back
            // to the start of the capture or of the span.
            let first = self.span_offsets().0.unwrap_or(0) / self.bucket_ns;
            self.open = Some((first.min(bucket), Vec::new()));
        }
        self.close_until(bucket);
        if let Some((_, lengths)) = &mut self.open {
            lengths.push(sample.length_ns);
        }
        self.longest.push(Stall {
            offset_ns,
            length_ns: sample.length_ns,
            record: sample.record,
            while_session_away: while_away,
        });
        self.longest
            .sort_by(|a, b| b.length_ns.cmp(&a.length_ns).then(a.record.cmp(&b.record)));
        self.longest.truncate(LONGEST_LISTED);
    }

    /// Close the gathering into its report. `thresholds_ns` are the ones a
    /// command line gave; with none, the stated multiple of the median is
    /// the one threshold.
    pub(crate) fn report(
        mut self,
        source: &str,
        header: &Capture,
        thresholds_ns: &[u64],
    ) -> SeriesReport {
        if let Some((open, lengths)) = self.open.take() {
            self.buckets.push(bucket_of(open, self.bucket_ns, lengths));
        }
        let whole = whole_of(&self.lengths);
        // Counted only where the lengths that reached into a span are among
        // those the report counts.
        let while_away = |threshold_ns: u64| {
            (self.session.is_some() && !self.exclude_away).then(|| {
                self.while_away
                    .iter()
                    .filter(|l| **l > threshold_ns)
                    .count()
            })
        };
        let mut over: Vec<Over> = thresholds_ns
            .iter()
            .map(|&threshold_ns| Over {
                threshold_ns,
                basis: "given with --over".to_owned(),
                count: self.lengths.iter().filter(|l| **l > threshold_ns).count(),
                count_while_session_away: while_away(threshold_ns),
            })
            .collect();
        if let (true, Some(whole)) = (over.is_empty(), &whole) {
            let stall_from_ns = whole.median_ns.saturating_mul(STALL_FACTOR);
            over.push(Over {
                threshold_ns: stall_from_ns,
                basis: format!("{STALL_FACTOR} times the median"),
                count: self.lengths.iter().filter(|l| **l > stall_from_ns).count(),
                count_while_session_away: while_away(stall_from_ns),
            });
        }
        let figure = self.tracker.figure;
        let (from_offset_ns, until_offset_ns) = self.span_offsets();
        // Where what was counted ends: The window's end, or the span's when
        // that comes first. Not known for a stream with no closing line and
        // no span.
        let end_offset_ns = match (header.window.elapsed_ns(), until_offset_ns) {
            (Some(window), Some(until)) => Some(window.min(until)),
            (window, until) => window.or(until),
        };
        // With the lengths of the session's spans left out, a bucket that
        // lies in one holds none by the rule and is no bucket of the rate.
        let left_out: Vec<(u64, Option<u64>)> = match &self.session {
            Some(session) if self.exclude_away => session
                .away
                .iter()
                .map(|span| (span.from_offset_ns, span.until_offset_ns))
                .collect(),
            _ => Vec::new(),
        };
        let covered = Covered {
            from: from_offset_ns.unwrap_or(0),
            end: end_offset_ns,
            bucket: self.bucket_ns,
            left_out,
        };
        let rate = rate_over_run(&self.buckets, &covered);
        let session = self.session.take().map(|seen| {
            let rate_fell_while_away = rate.as_ref().filter(|rate| rate.fell).map(|rate| {
                seen.away.iter().any(|span| {
                    span.until_offset_ns
                        .is_none_or(|until| until >= rate.last_part_from_offset_ns)
                        && end_offset_ns.is_none_or(|end| span.from_offset_ns <= end)
                })
            });
            SessionOverRun {
                seen,
                lengths_while_away: self.while_away.len(),
                excluded: self.exclude_away,
                rate_fell_while_away,
            }
        });
        SeriesReport {
            source: source.to_owned(),
            figure: figure.name,
            about: figure.about,
            bucket_ns: self.bucket_ns,
            window_start_ns: self.start_ns,
            window_ns: header.window.elapsed_ns(),
            rate,
            session,
            first_bucket_covers_ns: self.buckets.first().and_then(|b| covered.part_of(b)),
            last_bucket_covers_ns: self.buckets.last().and_then(|b| covered.part_of(b)),
            span: self.span.map(|span| SpanApplied {
                from_offset_ns,
                until_offset_ns,
                basis: span.basis,
                left_out_before: self.left_out_before,
                left_out_after: self.left_out_after,
            }),
            whole,
            over,
            longest: self.longest,
            buckets: self.buckets,
            stream: header.stream.clone(),
            records_read: self.records_read,
            left_out: super::timing_report::LeftOut::of(self.tracker.left_out),
        }
    }
}

fn whole_of(lengths: &[u64]) -> Option<Whole> {
    let mut sorted = lengths.to_vec();
    sorted.sort_unstable();
    let (&min_ns, &max_ns) = (sorted.first()?, sorted.last()?);
    let count = sorted.len();
    let mean = sorted.iter().map(|&v| v as f64).sum::<f64>() / count as f64;
    let variance = sorted
        .iter()
        .map(|&v| (v as f64 - mean).powi(2))
        .sum::<f64>()
        / count as f64;
    Some(Whole {
        count,
        min_ns,
        median_ns: nearest_rank_per_mille(&sorted, 500),
        p95_ns: nearest_rank_per_mille(&sorted, 950),
        p99_ns: (count >= P99_FROM).then(|| nearest_rank_per_mille(&sorted, 990)),
        p99_9_ns: (count >= P99_9_FROM).then(|| nearest_rank_per_mille(&sorted, 999)),
        max_ns,
        jitter_ns: variance.sqrt(),
    })
}

fn median_count(buckets: &[Bucket]) -> f64 {
    let mut counts: Vec<usize> = buckets.iter().map(|bucket| bucket.count).collect();
    counts.sort_unstable();
    let middle = counts.len() / 2;
    if counts.len() % 2 == 1 {
        counts[middle] as f64
    } else {
        (counts[middle - 1] + counts[middle]) as f64 / 2.0
    }
}

/// What of the capture's window the counted lengths can lie in, as offsets
/// from its start in nanoseconds, and the length of a bucket.
struct Covered {
    from: u64,
    /// Absent when nothing says where the run ended.
    end: Option<u64>,
    bucket: u64,
    /// Spans whose lengths were left out, as offsets. A bucket that reaches
    /// into one is not whole.
    left_out: Vec<(u64, Option<u64>)>,
}

impl Covered {
    /// Whether a bucket reaches into a span that was left out.
    fn reaches_left_out(&self, index: u64) -> bool {
        let start = index.saturating_mul(self.bucket);
        let end = start.saturating_add(self.bucket);
        self.left_out
            .iter()
            .any(|(from, until)| end > *from && until.is_none_or(|until| start <= until))
    }

    /// How much of a bucket is covered, when that is less than all of it.
    fn part_of(&self, bucket: &Bucket) -> Option<u64> {
        let (start, end) = (
            bucket.offset_ns,
            bucket.offset_ns.saturating_add(self.bucket),
        );
        let from = self.from.clamp(start, end);
        let until = self.end.map_or(end, |end_ns| end_ns.clamp(start, end));
        let covers = until.saturating_sub(from);
        (covers < self.bucket).then_some(covers)
    }

    /// The indexes of the buckets that are covered whole, as a range. The
    /// first bucket of a capture is left out, in which it was still being
    /// set up.
    fn whole_buckets(&self) -> Option<std::ops::Range<u64>> {
        let first = self.from.div_ceil(self.bucket).max(1);
        Some(first..self.end? / self.bucket)
    }
}

/// The rate of the first quarter of a run's whole buckets against the last.
/// A bucket the window or the span ended in is not whole and is left out, and
/// so is the first, in which the capture was still being set up.
fn rate_over_run(buckets: &[Bucket], covered: &Covered) -> Option<RateOverRun> {
    let whole_buckets = covered.whole_buckets()?;
    let whole: Vec<Bucket> = buckets
        .iter()
        .filter(|bucket| whole_buckets.contains(&bucket.index))
        .filter(|bucket| !covered.reaches_left_out(bucket.index))
        .cloned()
        .collect();
    if whole.len() < RATE_BUCKETS_NEEDED {
        return None;
    }
    let each = whole.len() / RATE_PARTS;
    let first = median_count(&whole[..each]);
    let last = median_count(&whole[whole.len() - each..]);
    Some(RateOverRun {
        first_per_bucket: first,
        last_per_bucket: last,
        buckets_each: each,
        fell: first > 0.0 && last * 100.0 < first * RATE_FELL_UNDER_PERCENT as f64,
        last_part_from_offset_ns: whole[whole.len() - each].offset_ns,
    })
}

/// Which lengths of a figure a report counts, beyond the figure itself.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Counted<'a> {
    /// Only the lengths inside this span.
    pub span: Option<&'a Span>,
    /// Not the lengths that reached into a span in which the capture's own
    /// watch says the session was locked or idle.
    pub exclude_session_away: bool,
}

/// One figure of a capture that is in memory, set against what the capture
/// says of its session.
pub(crate) fn series(
    source: &str,
    capture: &Capture,
    figure: &'static Figure,
    bucket_ns: u64,
    thresholds_ns: &[u64],
    counted: Counted<'_>,
) -> SeriesReport {
    let start_ns = capture.window.start.value_ns;
    let mut gathering = Gathering::of(figure, start_ns, bucket_ns)
        .within(counted.span.cloned())
        .beside_session(
            SessionSeen::of(&capture.records, start_ns),
            counted.exclude_session_away,
        );
    for (index, record) in capture.records.iter().enumerate() {
        gathering.feed(index, record);
    }
    gathering.report(source, capture, thresholds_ns)
}

/// The figures a capture holds a length of, by name, for a reader who asked
/// for one it does not hold.
pub(crate) fn figures_held(records: &[Record]) -> Vec<&'static str> {
    FIGURES
        .iter()
        .filter(|figure| {
            let mut tracker = Tracker::of(figure);
            records
                .iter()
                .enumerate()
                .any(|(index, record)| tracker.feed(index, record).is_some())
        })
        .map(|figure| figure.name)
        .collect()
}

fn readable(ns: u64) -> String {
    super::timing_report::readable(ns as f64)
}

fn offset_text(ns: u64) -> String {
    let ms = ns / 1_000_000;
    let (hours, minutes, seconds, millis) = (
        ms / 3_600_000,
        (ms / 60_000) % 60,
        (ms / 1000) % 60,
        ms % 1000,
    );
    if hours > 0 {
        format!("+{hours}:{minutes:02}:{seconds:02}.{millis:03}")
    } else {
        format!("+{minutes}:{seconds:02}.{millis:03}")
    }
}

fn optional(ns: Option<u64>) -> String {
    ns.map_or_else(|| "-".to_owned(), readable)
}

/// What the report says of the capture's stream, when it has one.
fn stream_lines(note: &StreamNote) -> String {
    let mut out = String::new();
    if !note.closed {
        out.push_str(
            "The capture stream has no closing line: Its run was killed, crashed, or is still \
             going. What follows is of the records that were written.\n",
        );
    }
    if note.torn_last_line {
        out.push_str("The last line of the stream was not whole and was left out.\n");
    }
    match note.ended {
        Some(Ended::SizeCap) => out.push_str(
            "The run ended early: Its file reached the size cap. The time asked for was not \
             recorded to its end.\n",
        ),
        Some(Ended::CutShort) => {
            out.push_str("The run was ended from outside before its time was up.\n");
        }
        Some(Ended::FellShort) => out.push_str("The run's dissector fell short.\n"),
        Some(Ended::UntilFile) => out.push_str(
            "The run ended when the file named with --until-file appeared, as it was asked to.\n",
        ),
        Some(Ended::RanItsLength) | None => {}
    }
    out
}

/// What the report says of the span it counted in, when it has one.
pub(crate) fn span_line(span: &SpanApplied) -> String {
    let bound =
        |offset: Option<u64>, open: &str| offset.map_or_else(|| open.to_owned(), offset_text);
    format!(
        "Counted: Only the lengths that began and ended between {} and {} of the capture ({}). \
         Left out: {} that began before it and {} that ended after it.\n",
        bound(span.from_offset_ns, "its start"),
        bound(span.until_offset_ns, "its end"),
        span.basis,
        span.left_out_before,
        span.left_out_after
    )
}

/// What the report says of a first or a last bucket that is not whole.
fn partial_bucket_lines(report: &SeriesReport) -> String {
    let mut out = String::new();
    let mut say = |which: &str, covers_ns: Option<u64>| {
        if let Some(covers_ns) = covers_ns {
            let _ = writeln!(
                out,
                "The {which} bucket is partial: It covers {} of {}, so its count is not that of a \
                 whole bucket.",
                readable(covers_ns),
                readable(report.bucket_ns)
            );
        }
    };
    if report.buckets.len() > 1 {
        say("first", report.first_bucket_covers_ns);
    }
    say("last", report.last_bucket_covers_ns);
    if report.window_ns.is_none()
        && report
            .span
            .as_ref()
            .is_none_or(|s| s.until_offset_ns.is_none())
    {
        out.push_str(
            "Whether the last bucket is whole is not known: The capture does not say when its \
             run ended.\n",
        );
    }
    out
}

/// What is said when no length of the figure was counted.
fn no_length_line(report: &SeriesReport) -> &'static str {
    match &report.span {
        Some(span) if span.left_out_before + span.left_out_after > 0 => {
            "No length of this figure lies inside the span.\n"
        }
        _ => "The capture holds no length of this figure.\n",
    }
}

/// The report as text for a person.
pub(crate) fn to_text(report: &SeriesReport) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "capture: {} ({} records read)",
        report.source, report.records_read
    );
    if let Some(note) = &report.stream {
        out.push_str(&stream_lines(note));
    }
    let _ = writeln!(out, "figure: {} ({})", report.figure, report.about);
    if let Some(span) = &report.span {
        out.push_str(&span_line(span));
    }
    if let Some(left) = &report.left_out {
        let _ = writeln!(out, "Left out: {}.", left.reason);
    }
    if let Some(session) = &report.session {
        out.push_str(&session_lines(session));
    }
    let Some(whole) = &report.whole else {
        out.push_str(no_length_line(report));
        return out;
    };
    let _ = writeln!(
        out,
        "\n{}: {} lengths; min {}, median {}, p95 {}, p99 {}, p99.9 {}, max {}, jitter {}",
        if report.span.is_some() {
            "Inside the span"
        } else {
            "Whole run"
        },
        whole.count,
        readable(whole.min_ns),
        readable(whole.median_ns),
        readable(whole.p95_ns),
        optional(whole.p99_ns),
        optional(whole.p99_9_ns),
        readable(whole.max_ns),
        super::timing_report::readable(whole.jitter_ns)
    );
    let _ = writeln!(
        out,
        "  p99 is given from {P99_FROM} lengths and p99.9 from {P99_9_FROM}: Below that a \
         nearest-rank percentile says no more than the maximum."
    );
    for over in &report.over {
        let _ = writeln!(
            out,
            "Longer than {} ({}): {}{}",
            readable(over.threshold_ns),
            over.basis,
            over.count,
            while_away_note(over)
        );
    }
    out.push_str("Longest:\n");
    for stall in &report.longest {
        let _ = writeln!(
            out,
            "  {} at {} (record {}){}",
            readable(stall.length_ns),
            offset_text(stall.offset_ns),
            stall.record,
            if stall.while_session_away {
                ", while the session was locked or idle"
            } else {
                ""
            }
        );
    }
    match &report.rate {
        Some(rate) => {
            let _ = writeln!(
                out,
                "Rate over the run: {:.1} per bucket at its start and {:.1} at its end (the \
                 median of {} whole buckets each){}",
                rate.first_per_bucket,
                rate.last_per_bucket,
                rate.buckets_each,
                if rate.fell {
                    format!(
                        ": It fell, by the stated rule of under {RATE_FELL_UNDER_PERCENT} \
                         percent{}",
                        fell_while_away_note(report)
                    )
                } else {
                    String::new()
                }
            );
        }
        None => {
            let _ = writeln!(
                out,
                "Rate over the run: Not compared (fewer than {RATE_BUCKETS_NEEDED} whole buckets)"
            );
        }
    }
    out.push_str(&buckets_text(report));
    out
}

/// How many of the lengths over a threshold reached into a span of the
/// session's, in words. Nothing where that was not counted or is none.
fn while_away_note(over: &Over) -> String {
    match over.count_while_session_away {
        Some(count) if count > 0 => format!(
            " ({count} of them reached into a span in which the session was locked or idle)"
        ),
        _ => String::new(),
    }
}

/// What is said of a rate that fell where the session was locked or idle.
fn fell_while_away_note(report: &SeriesReport) -> &'static str {
    match report
        .session
        .as_ref()
        .and_then(|session| session.rate_fell_while_away)
    {
        Some(true) => {
            ". The session was locked or idle in the part of the run it fell in, which a \
             capture route delivers little from"
        }
        _ => "",
    }
}

/// What the report says of the capture's session.
fn session_lines(session: &SessionOverRun) -> String {
    let mut out = session.seen.to_text();
    if session.seen.away.is_empty() {
        return out;
    }
    let _ = writeln!(
        out,
        "  Lengths of the figure that reached into such a span: {}. {}",
        session.lengths_while_away,
        if session.excluded {
            "They were left out of everything below, as --exclude-locked asks, and the buckets \
             that lie in a span are no part of the rate over the run."
        } else {
            "They are counted below; --exclude-locked leaves them out."
        }
    );
    out
}

/// The row of each bucket, as text.
fn buckets_text(report: &SeriesReport) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "\nBuckets of {}, from the start of the capture:\n{:>14} {:>7} {:>10} {:>10} {:>10}",
        readable(report.bucket_ns),
        "start",
        "count",
        "median",
        "p95",
        "max"
    );
    for bucket in &report.buckets {
        let _ = writeln!(
            out,
            "{:>14} {:>7} {:>10} {:>10} {:>10}",
            offset_text(bucket.offset_ns),
            bucket.count,
            optional(bucket.median_ns),
            optional(bucket.p95_ns),
            optional(bucket.max_ns)
        );
    }
    out.push_str(
        "\nA length is counted in the bucket it ended in. A bucket with a count of 0 is one in \
         which none ended. Percentiles use the nearest rank.\n",
    );
    out.push_str(&partial_bucket_lines(report));
    out
}

/// The report as a Markdown document.
pub(crate) fn to_markdown(report: &SeriesReport) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "# {} over time\n", report.figure);
    let _ = writeln!(
        out,
        "Capture `{}`, {} records read. The figure: {}.\n",
        report.source, report.records_read, report.about
    );
    if let Some(note) = &report.stream {
        for line in stream_lines(note).lines() {
            let _ = writeln!(out, "{line}\n");
        }
    }
    if let Some(span) = &report.span {
        let _ = writeln!(out, "{}", span_line(span));
    }
    if let Some(session) = &report.session {
        for line in session_lines(session).lines() {
            let _ = writeln!(out, "{}\n", line.trim_start());
        }
    }
    let Some(whole) = &report.whole else {
        out.push_str(no_length_line(report));
        return out;
    };
    out.push_str("| count | min | median | p95 | p99 | p99.9 | max | jitter |\n");
    out.push_str("|---|---|---|---|---|---|---|---|\n");
    let _ = writeln!(
        out,
        "| {} | {} | {} | {} | {} | {} | {} | {} |\n",
        whole.count,
        readable(whole.min_ns),
        readable(whole.median_ns),
        readable(whole.p95_ns),
        optional(whole.p99_ns),
        optional(whole.p99_9_ns),
        readable(whole.max_ns),
        super::timing_report::readable(whole.jitter_ns)
    );
    for over in &report.over {
        let _ = writeln!(
            out,
            "- Longer than {} ({}): {}{}",
            readable(over.threshold_ns),
            over.basis,
            over.count,
            while_away_note(over)
        );
    }
    for stall in &report.longest {
        let _ = writeln!(
            out,
            "- One of the longest: {} at {} (record {}){}",
            readable(stall.length_ns),
            offset_text(stall.offset_ns),
            stall.record,
            if stall.while_session_away {
                ", while the session was locked or idle"
            } else {
                ""
            }
        );
    }
    if let Some(rate) = &report.rate {
        let _ = writeln!(
            out,
            "- Rate: {:.1} per bucket at the start, {:.1} at the end{}",
            rate.first_per_bucket,
            rate.last_per_bucket,
            if rate.fell {
                format!(" (it fell{})", fell_while_away_note(report))
            } else {
                String::new()
            }
        );
    }
    let _ = writeln!(
        out,
        "\n| bucket of {} | count | median | p95 | max |\n|---|---|---|---|---|",
        readable(report.bucket_ns)
    );
    for bucket in &report.buckets {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} |",
            offset_text(bucket.offset_ns),
            bucket.count,
            optional(bucket.median_ns),
            optional(bucket.p95_ns),
            optional(bucket.max_ns)
        );
    }
    for line in partial_bucket_lines(report).lines() {
        let _ = writeln!(out, "\n{line}");
    }
    out
}

// ── The machine a run was taken on ──────────────────────────────────────────

/// The mechanism and member of the records a long run and a load write of
/// the machine's state.
pub(crate) const MACHINE_MECHANISM: &str = "machine-state";
pub(crate) const MACHINE_MEMBER: &str = "machine_state";

/// A load that was running, as its note described it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct LoadSeen {
    pub kind: String,
    pub workers: Option<u64>,
    pub megabytes: Option<u64>,
}

impl LoadSeen {
    pub(crate) fn label(&self) -> String {
        match (self.workers, self.megabytes) {
            (Some(workers), _) => format!("{} load of {workers} worker(s)", self.kind),
            (None, Some(megabytes)) => format!("{} load of {megabytes} MB", self.kind),
            (None, None) => format!("{} load", self.kind),
        }
    }
}

/// The machine's state at one end of a run.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct MachineState {
    pub when: String,
    pub record: usize,
    pub processors: Option<u64>,
    pub load_one_minute: Option<f64>,
    pub memory_available_kb: Option<u64>,
    pub memory_total_kb: Option<u64>,
    /// The loads of this toolkit that were running. Absent when the capture
    /// could not look for them.
    pub loads: Option<Vec<LoadSeen>>,
    /// The idle inhibitors commands of this toolkit were holding, each in a
    /// line. Empty for a capture that lists none, one of an older build too.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub inhibitors: Vec<String>,
}

fn float(value: Option<&Native>) -> Option<f64> {
    match value? {
        Native::F64(value) => Some(*value),
        other => other.as_u64().map(|value| value as f64),
    }
}

/// Every reading of the machine's state in a set of records, in order.
pub(crate) fn machine_states(records: &[Record]) -> Vec<MachineState> {
    records
        .iter()
        .enumerate()
        .filter(|(_, r)| r.mechanism_id == MACHINE_MECHANISM && r.member == MACHINE_MEMBER)
        .map(|(index, r)| MachineState {
            when: r
                .field("when")
                .and_then(Native::as_str)
                .unwrap_or("")
                .to_owned(),
            record: index,
            processors: r.field("processors").and_then(Native::as_u64),
            load_one_minute: float(r.payload.at(&["load_average", "one_minute"])),
            memory_available_kb: r
                .payload
                .at(&["memory", "available_kb"])
                .and_then(Native::as_u64),
            memory_total_kb: r
                .payload
                .at(&["memory", "total_kb"])
                .and_then(Native::as_u64),
            loads: r
                .field("loads_running")
                .and_then(Native::as_list)
                .map(|loads| {
                    loads
                        .iter()
                        .map(|load| LoadSeen {
                            kind: load
                                .get("kind")
                                .and_then(Native::as_str)
                                .unwrap_or("unnamed")
                                .to_owned(),
                            workers: load.get("workers").and_then(Native::as_u64),
                            megabytes: load.get("megabytes").and_then(Native::as_u64),
                        })
                        .collect()
                }),
            inhibitors: r
                .field("inhibitors_running")
                .and_then(Native::as_list)
                .map(|held| {
                    held.iter()
                        .map(|note| {
                            let field = |key: &str| {
                                note.get(key)
                                    .map_or_else(|| "?".to_owned(), Native::to_text)
                            };
                            format!(
                                "an idle inhibitor through {} held by `dsido {}`",
                                field("interfaces"),
                                field("command")
                            )
                        })
                        .collect()
                })
                .unwrap_or_default(),
        })
        .collect()
}

/// The load a capture was taken under, in a sentence, from the readings of
/// the machine it holds. A capture that holds none says that, and is never
/// called idle.
pub(crate) fn taken_under(states: &[MachineState]) -> String {
    if states.is_empty() {
        return "the machine's state was not recorded (it is recorded by a command that records \
                for a window, by a run with --soak and by `dsido load`)"
            .to_owned();
    }
    let mut seen: Vec<String> = states
        .iter()
        .filter_map(|state| state.loads.as_ref())
        .flatten()
        .map(LoadSeen::label)
        .collect();
    seen.sort();
    seen.dedup();
    let looked = states.iter().any(|state| state.loads.is_some());
    let loads = match (looked, seen.is_empty()) {
        (false, _) => "whether a load of this toolkit was running could not be read".to_owned(),
        (true, true) => "no load of this toolkit was running".to_owned(),
        (true, false) => format!("running meanwhile was a {}", seen.join(", and a ")),
    };
    // The readings between the two ends, where an interval was asked for,
    // are for the counters. The load average is said of the two ends.
    let averages: Vec<String> = states
        .iter()
        .filter(|state| state.when != "interval")
        .map(|state| {
            format!(
                "{} at the {}",
                state
                    .load_one_minute
                    .map_or_else(|| "not read".to_owned(), |load| format!("{load:.2}")),
                state.when
            )
        })
        .collect();
    let processors = states
        .iter()
        .find_map(|state| state.processors)
        .map_or_else(|| "not read".to_owned(), |count| count.to_string());
    let mut held: Vec<&str> = states
        .iter()
        .flat_map(|state| &state.inhibitors)
        .map(String::as_str)
        .collect();
    held.sort_unstable();
    held.dedup();
    let inhibitors = if held.is_empty() {
        String::new()
    } else {
        format!("; held meanwhile was {}", held.join(", and "))
    };
    format!(
        "{loads}; one-minute load average {}; processors {processors}{inhibitors}",
        averages.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::CAPTURE_SCHEMA_VERSION;
    use crate::record::{Kind, Phase, Resource};
    use crate::timing::{ClockIdentity, ClockSource, MeasuredDuration, Stamp};

    const MS: u64 = 1_000_000;
    const S: u64 = 1_000_000_000;

    fn stamp(role: &str, value_ns: u64) -> Stamp {
        Stamp {
            clock: ClockSource::InstrumentArrival,
            value_ns,
            role: role.to_owned(),
        }
    }

    fn ready(serial: u64, at_ns: u64) -> Record {
        let mut record = Record::observed_at(
            ("wlr-screencopy", "capture.wlr_screencopy"),
            "ready",
            Kind::Event,
            Native::Map(vec![]),
            at_ns,
        );
        record.batch_ref = Some(serial);
        record.resource = Some(Resource {
            kind: "frame".to_owned(),
            id: serial,
            phase: Phase::Updated,
        });
        record
    }

    fn request(serial: u64, at_ns: u64) -> Record {
        let mut record = ready(serial, at_ns);
        record.member = "capture_output".to_owned();
        record.stamps = vec![stamp("requested", at_ns)];
        record
    }

    fn capture(records: Vec<Record>, window_ns: u64) -> Capture {
        Capture {
            schema_version: CAPTURE_SCHEMA_VERSION.to_owned(),
            tool: "dsisee".to_owned(),
            tool_version: "test".to_owned(),
            timestamp: None,
            host: None,
            clock: ClockIdentity {
                machine_id: None,
                boot_id: None,
                instrument_clock_id: None,
            },
            window: MeasuredDuration::between(
                stamp("capture_start", 0),
                stamp("capture_end", window_ns),
            ),
            instrument: None,
            environment: None,
            dissectors: Vec::new(),
            records,
            stream: None,
        }
    }

    /// Frames every `period_ms` from `from_s` to `to_s`, numbered from
    /// `first`.
    fn frames(first: u64, from_s: u64, to_s: u64, period_ms: u64) -> Vec<Record> {
        let mut out = Vec::new();
        let mut at = from_s * S;
        let mut serial = first;
        while at < to_s * S {
            out.push(request(serial, at.saturating_sub(4 * MS)));
            out.push(ready(serial, at));
            at += period_ms * MS;
            serial += 1;
        }
        out
    }

    fn the(name: &str) -> &'static Figure {
        figure(name).unwrap()
    }

    /// A figure of a capture inside a span, with nothing left out for the
    /// session.
    fn series(
        source: &str,
        capture: &Capture,
        figure: &'static Figure,
        bucket_ns: u64,
        thresholds_ns: &[u64],
        span: Option<&Span>,
    ) -> SeriesReport {
        super::series(
            source,
            capture,
            figure,
            bucket_ns,
            thresholds_ns,
            Counted {
                span,
                exclude_session_away: false,
            },
        )
    }

    /// The live run of 2026-11-28 in small: Frames at a steady rate for five
    /// minutes, then the session locks and the display goes off, and two
    /// frames a second arrive for five more.
    fn locked_halfway() -> Capture {
        use crate::lens::session_state::tests::{began, changed};
        let mut records = vec![began(0)];
        records.extend(frames(0, 1, 300, 100));
        records.push(changed("LockedHint", true, 300 * S));
        records.extend(frames(10_000, 301, 600, 500));
        capture(records, 600 * S)
    }

    #[test]
    fn a_fall_and_the_stalls_in_a_locked_session_are_said_to_lie_in_its_span() {
        let taken = locked_halfway();
        let report = series(
            "soak",
            &taken,
            the("wlr_screencopy.ready_interval"),
            10 * S,
            &[],
            None,
        );
        let session = report.session.as_ref().expect("a watch of the session");
        assert_eq!(session.seen.away.len(), 1);
        assert_eq!(session.seen.away[0].from_offset_ns, 300 * S);
        assert!(!session.excluded);
        // Every interval after the lock, and the one that reaches across it.
        assert!(session.lengths_while_away >= 598, "{session:?}");
        let rate = report.rate.as_ref().unwrap();
        assert!(rate.fell);
        assert_eq!(session.rate_fell_while_away, Some(true));
        let over = &report.over[0];
        assert!(over.count > 0);
        assert_eq!(over.count_while_session_away, Some(over.count));
        assert!(report.longest.iter().all(|stall| stall.while_session_away));

        let said = to_text(&report);
        assert!(
            said.contains("from +5:00.000 to the end of what was recorded"),
            "{said}"
        );
        assert!(said.contains("--exclude-locked leaves them out"), "{said}");
        assert!(
            said.contains("The session was locked or idle in the part of the run it fell in"),
            "{said}"
        );
        assert!(
            said.contains("while the session was locked or idle"),
            "{said}"
        );
        assert!(to_markdown(&report).contains("locked (LockedHint)"));
    }

    #[test]
    fn the_lengths_of_a_locked_span_can_be_left_out_and_the_rate_is_then_of_the_rest() {
        let taken = locked_halfway();
        let report = super::series(
            "soak",
            &taken,
            the("wlr_screencopy.ready_interval"),
            10 * S,
            &[],
            Counted {
                span: None,
                exclude_session_away: true,
            },
        );
        let session = report.session.as_ref().unwrap();
        assert!(session.excluded);
        let whole = report.whole.as_ref().unwrap();
        // Ten a second from the first to the 300th second, less the one
        // interval that reaches the lock.
        assert_eq!((whole.count, session.lengths_while_away), (2989, 598));
        assert_eq!(whole.max_ns, 100 * MS);
        assert_eq!(report.over[0].count, 0);
        assert_eq!(report.over[0].count_while_session_away, None);
        // What is left is steady, and the buckets of the span are no part
        // of the comparison.
        let rate = report.rate.as_ref().unwrap();
        assert!(!rate.fell, "{rate:?}");
        assert_eq!(session.rate_fell_while_away, None);
        assert!(
            to_text(&report).contains("They were left out of everything below"),
            "{}",
            to_text(&report)
        );
    }

    #[test]
    fn a_capture_with_no_watch_of_its_session_has_no_session_in_its_report() {
        let taken = capture(frames(0, 1, 100, 100), 100 * S);
        let report = super::series(
            "soak",
            &taken,
            the("wlr_screencopy.ready_interval"),
            10 * S,
            &[],
            Counted {
                span: None,
                exclude_session_away: true,
            },
        );
        assert!(report.session.is_none());
        assert_eq!(report.whole.unwrap().count, 989);
        assert_eq!(report.over[0].count_while_session_away, None);
    }

    #[test]
    fn an_interval_is_cut_into_buckets_with_the_empty_ones_kept() {
        // Ten frames a second for five seconds, nothing for three, then on.
        let mut records = frames(0, 0, 5, 100);
        records.extend(frames(1000, 8, 10, 100));
        let taken = capture(records, 10 * S);
        let report = series(
            "soak",
            &taken,
            the("wlr_screencopy.ready_interval"),
            S,
            &[],
            None,
        );
        let whole = report.whole.as_ref().unwrap();
        assert_eq!(whole.count, 69);
        assert_eq!(whole.median_ns, 100 * MS);
        assert_eq!(whole.max_ns, 3100 * MS);
        // Fewer than a hundred lengths: No p99 is quoted.
        assert_eq!((whole.p99_ns, whole.p99_9_ns), (None, None));

        let counts: Vec<usize> = report.buckets.iter().map(|b| b.count).collect();
        assert_eq!(counts, [9, 10, 10, 10, 10, 0, 0, 0, 10, 10]);
        assert_eq!(report.buckets[6].median_ns, None);
        assert_eq!(report.buckets[8].max_ns, Some(3100 * MS));

        // The stall is the one length over ten times the median, and the
        // first of the longest, with when it ended.
        assert_eq!(report.over.len(), 1);
        assert_eq!(report.over[0].threshold_ns, 1000 * MS);
        assert_eq!(report.over[0].count, 1);
        assert_eq!(report.longest[0].length_ns, 3100 * MS);
        assert_eq!(report.longest[0].offset_ns, 8 * S);

        let said = to_text(&report);
        assert!(
            said.contains("Longer than 1.000 s (10 times the median): 1"),
            "{said}"
        );
        assert!(said.contains("3.100 s at +0:08.000"), "{said}");
        assert!(said.contains("p99 -, p99.9 -"), "{said}");
        assert!(to_markdown(&report).contains("| +0:06.000 | 0 | - | - | - |"));
    }

    #[test]
    fn the_percentiles_of_the_tail_are_quoted_only_from_their_counts() {
        let hundred = whole_of(&(1..=100).collect::<Vec<u64>>()).unwrap();
        assert_eq!(hundred.p99_ns, Some(99));
        assert_eq!(hundred.p99_9_ns, None);
        let thousand = whole_of(&(1..=1000).collect::<Vec<u64>>()).unwrap();
        assert_eq!(thousand.p99_ns, Some(990));
        assert_eq!(thousand.p99_9_ns, Some(999));
        assert_eq!(whole_of(&[]), None);
    }

    #[test]
    fn thresholds_given_on_the_line_replace_the_multiple_of_the_median() {
        let taken = capture(frames(0, 0, 4, 100), 4 * S);
        let report = series(
            "soak",
            &taken,
            the("wlr_screencopy.ready_interval"),
            S,
            &[50 * MS, 150 * MS],
            None,
        );
        let over: Vec<(u64, usize)> = report
            .over
            .iter()
            .map(|over| (over.threshold_ns, over.count))
            .collect();
        assert_eq!(over, [(50 * MS, 39), (150 * MS, 0)]);
        assert_eq!(report.over[0].basis, "given with --over");
    }

    #[test]
    fn a_request_is_paired_with_the_ready_event_of_its_frame() {
        let taken = capture(frames(0, 1, 2, 100), 2 * S);
        let report = series(
            "soak",
            &taken,
            the("wlr_screencopy.request_to_ready"),
            S,
            &[],
            None,
        );
        let whole = report.whole.unwrap();
        assert_eq!(
            (whole.count, whole.min_ns, whole.max_ns),
            (10, 4 * MS, 4 * MS)
        );
        // Records of another mechanism are not this figure's.
        let other = series(
            "soak",
            &taken,
            the("ext_image_copy.ready_interval"),
            S,
            &[],
            None,
        );
        assert!(other.whole.is_none());
        assert!(to_text(&other).contains("holds no length of this figure"));
        assert_eq!(
            figures_held(&taken.records),
            [
                "wlr_screencopy.ready_interval",
                "wlr_screencopy.request_to_ready"
            ]
        );
    }

    #[test]
    fn a_rate_that_fell_is_said_by_the_stated_rule_and_a_short_run_is_not_compared() {
        // Ten a second for a minute, then five a second for a minute.
        let mut records = frames(0, 0, 60, 100);
        records.extend(frames(10_000, 60, 120, 200));
        let fell = series(
            "soak",
            &capture(records, 120 * S),
            the("wlr_screencopy.ready_interval"),
            10 * S,
            &[],
            None,
        );
        let rate = fell.rate.unwrap();
        assert!(rate.fell);
        assert!((rate.first_per_bucket - 100.0).abs() < 0.01);
        assert!((rate.last_per_bucket - 50.0).abs() < 0.01);

        let steady = series(
            "soak",
            &capture(frames(0, 0, 120, 100), 120 * S),
            the("wlr_screencopy.ready_interval"),
            10 * S,
            &[],
            None,
        );
        assert!(!steady.rate.unwrap().fell);

        let short = series(
            "soak",
            &capture(frames(0, 0, 5, 100), 5 * S),
            the("wlr_screencopy.ready_interval"),
            S,
            &[],
            None,
        );
        assert!(short.rate.is_none());
        assert!(to_text(&short).contains("Not compared"));
    }

    #[test]
    fn a_figure_followed_one_record_at_a_time_is_the_figure_of_the_timing_report() {
        let taken = capture(frames(0, 0, 3, 50), 3 * S);
        let timing =
            crate::lens::timing_report::report(&[("soak".to_owned(), taken.clone())]).unwrap();
        for name in [
            "wlr_screencopy.ready_interval",
            "wlr_screencopy.request_to_ready",
        ] {
            let line = timing
                .durations
                .iter()
                .find(|line| line.name == name)
                .unwrap();
            let whole = series("soak", &taken, the(name), S, &[], None)
                .whole
                .unwrap();
            assert_eq!(
                (whole.count, whole.median_ns, whole.max_ns, whole.p95_ns),
                (line.count, line.median_ns, line.max_ns, line.p95_ns),
                "{name}"
            );
        }
    }

    /// A presented time later than its record's arrival is left out of the
    /// followed figure as it is out of the timing report's line, and the two
    /// still agree: The interval it would have closed and the one it would
    /// have opened both go.
    #[test]
    fn a_presented_time_the_timing_report_leaves_out_is_left_out_here_too() {
        let mut animate = crate::capture::parse(
            include_str!("../../tests/fixtures/captures/sway-screen-animate.json"),
            "fixture",
        )
        .unwrap();
        for record in animate
            .records
            .iter_mut()
            .filter(|r| r.member == "presented")
            .skip(3)
            .step_by(4)
        {
            let at = record.instrument_arrival_ns;
            let presented = record
                .stamps
                .iter_mut()
                .find(|stamp| stamp.role == "presented")
                .unwrap();
            presented.value_ns = at + 1_000;
        }
        let name = "animation.presented_interval";
        let timing =
            crate::lens::timing_report::report(&[("soak".to_owned(), animate.clone())]).unwrap();
        let line = timing
            .durations
            .iter()
            .find(|line| line.name == name)
            .unwrap();
        let followed = series("soak", &animate, the(name), S, &[], None);
        let whole = followed.whole.as_ref().unwrap();
        assert_eq!(
            (whole.count, whole.median_ns, whole.max_ns),
            (line.count, line.median_ns, line.max_ns)
        );
        let left = followed.left_out.as_ref().unwrap();
        assert_eq!(Some(left), line.left_out.as_ref());
        assert_eq!(left.count, 3);
        assert!(to_text(&followed).contains("Left out: 3 time(s) left out"));
        // A figure of the instrument's own stamps leaves nothing out.
        let commits = series(
            "soak",
            &animate,
            the("animation.commit_interval"),
            S,
            &[],
            None,
        );
        assert!(commits.left_out.is_none());
    }

    /// A figure of DMA-BUF frames follows those frames and no others, as the
    /// timing report names them apart, and a figure of shared memory follows
    /// none of them.
    #[test]
    fn frames_of_dmabufs_are_followed_under_their_own_names_alone() {
        let parse = |text: &str| crate::capture::parse(text, "fixture").unwrap();
        let dmabuf = parse(include_str!(
            "../../tests/fixtures/captures/cosmic-capture-dmabuf.json"
        ));
        let shm = parse(include_str!(
            "../../tests/fixtures/captures/cosmic-window-capture.json"
        ));
        let timing =
            crate::lens::timing_report::report(&[("soak".to_owned(), dmabuf.clone())]).unwrap();
        let counted = |taken: &Capture, name: &str| {
            series("soak", taken, the(name), S, &[], None)
                .whole
                .map_or(0, |whole| whole.count)
        };
        for name in [
            "ext_image_copy.dmabuf.ready_interval",
            "ext_image_copy.dmabuf.request_to_ready",
        ] {
            let line = timing
                .durations
                .iter()
                .find(|line| line.name == name)
                .unwrap_or_else(|| panic!("no line {name}"));
            let whole = series("soak", &dmabuf, the(name), S, &[], None)
                .whole
                .unwrap();
            assert_eq!(
                (whole.count, whole.median_ns, whole.max_ns),
                (line.count, line.median_ns, line.max_ns),
                "{name}"
            );
            assert_eq!(counted(&shm, name), 0, "{name}");
        }
        for name in [
            "ext_image_copy.ready_interval",
            "ext_image_copy.request_to_ready",
        ] {
            assert_eq!(counted(&dmabuf, name), 0, "{name}");
            assert!(counted(&shm, name) > 0, "{name}");
            assert!(
                timing.durations.iter().all(|line| line.name != name),
                "{name}"
            );
        }
    }

    #[test]
    fn two_streams_are_never_one_series() {
        let buffer = |node: u64, at_ns: u64| {
            let mut record = Record::observed_at(
                ("portal-screencast", "capture.portal_screencast"),
                "buffer",
                Kind::Event,
                Native::Map(vec![]),
                at_ns,
            );
            record.resource = Some(Resource {
                kind: "stream".to_owned(),
                id: node,
                phase: Phase::Updated,
            });
            record
        };
        let records = vec![
            buffer(87, 10 * MS),
            buffer(91, 15 * MS),
            buffer(87, 30 * MS),
            buffer(91, 35 * MS),
            buffer(87, 50 * MS),
        ];
        let report = series(
            "cast",
            &capture(records, S),
            the("portal_screencast.buffer_interval"),
            S,
            &[],
            None,
        );
        let whole = report.whole.unwrap();
        assert_eq!(
            (whole.count, whole.min_ns, whole.max_ns),
            (2, 20 * MS, 20 * MS)
        );
    }

    fn commit(number: u64, at_ns: u64) -> Record {
        let mut record = Record::observed_at(
            ("animate-screen", "screen.animate"),
            "commit",
            Kind::Event,
            Native::Map(vec![("commit".to_owned(), Native::U64(number))]),
            at_ns,
        );
        record.stamps = vec![stamp("requested", at_ns)];
        record
    }

    /// A capture that outlasts the animation beside it: Ten frames a second
    /// for a minute, and then a frame a second of a screen that is still.
    fn outlasting() -> Capture {
        let mut records = frames(0, 0, 60, 100);
        records.extend(frames(10_000, 61, 65, 1000));
        capture(records, 65 * S)
    }

    fn presenting_until_a_minute() -> Span {
        let commits: Vec<Record> = (0..120).map(|n| commit(n, 500 * MS * (n + 1))).collect();
        let presenting = Presenting::of(&commits);
        assert_eq!(presenting.commits, 120);
        presenting.span("animate.jsonl").unwrap()
    }

    #[test]
    fn the_time_an_animation_presented_is_from_its_first_commit_to_its_last() {
        let span = presenting_until_a_minute();
        assert_eq!(
            (span.from_ns, span.until_ns),
            (Some(500 * MS), Some(60 * S))
        );
        assert!(span.basis.contains("animate.jsonl"), "{}", span.basis);
        assert!(span.basis.contains("120 commits"), "{}", span.basis);
        // Records with no commit of an animation give no span.
        assert_eq!(Presenting::of(&frames(0, 0, 1, 100)).span("x"), None);
    }

    #[test]
    fn lengths_outside_the_span_an_animation_presented_in_are_left_out_and_counted_as_that() {
        let taken = outlasting();
        let figure = the("wlr_screencopy.ready_interval");
        // Alone, the capture's tail is in its figures: Four lengths of a
        // second, the longest of them a stall.
        let alone = series("soak", &taken, figure, 10 * S, &[], None);
        assert_eq!(alone.whole.as_ref().unwrap().max_ns, 1100 * MS);
        assert_eq!(alone.over[0].count, 1);
        assert_eq!(alone.span, None);

        let span = presenting_until_a_minute();
        let paired = series("soak", &taken, figure, 10 * S, &[], Some(&span));
        let whole = paired.whole.as_ref().unwrap();
        assert_eq!((whole.max_ns, whole.median_ns), (100 * MS, 100 * MS));
        assert_eq!(paired.over[0].count, 0);
        let applied = paired.span.as_ref().unwrap();
        assert_eq!(
            (applied.from_offset_ns, applied.until_offset_ns),
            (Some(500 * MS), Some(60 * S))
        );
        // The five that began before the first commit, and the four of the
        // still screen.
        assert_eq!((applied.left_out_before, applied.left_out_after), (5, 4));
        assert_eq!(whole.count + 9, alone.whole.unwrap().count);
        // No bucket past the span is listed, and none of the longest is of
        // the tail.
        assert_eq!(paired.buckets.len(), 6);
        assert!(paired.longest.iter().all(|stall| stall.offset_ns <= 60 * S));
        // The first bucket is cut by the span's start, and the last is whole.
        assert_eq!(paired.first_bucket_covers_ns, Some(9500 * MS));
        assert_eq!(paired.last_bucket_covers_ns, None);

        let said = to_text(&paired);
        assert!(
            said.contains("between +0:00.500 and +1:00.000 of the capture"),
            "{said}"
        );
        assert!(
            said.contains("Left out: 5 that began before it and 4 that ended after it"),
            "{said}"
        );
        assert!(said.contains("The first bucket is partial"), "{said}");
        assert!(
            to_markdown(&paired).contains("Left out: 5"),
            "{}",
            to_markdown(&paired)
        );
    }

    #[test]
    fn a_last_bucket_the_run_or_the_span_ended_in_is_said_to_be_partial() {
        // The window ends four seconds into the last bucket.
        let taken = capture(frames(0, 0, 24, 100), 24 * S);
        let figure = the("wlr_screencopy.ready_interval");
        let whole_run = series("soak", &taken, figure, 10 * S, &[], None);
        assert_eq!(whole_run.first_bucket_covers_ns, None);
        assert_eq!(whole_run.last_bucket_covers_ns, Some(4 * S));
        let said = to_text(&whole_run);
        assert!(
            said.contains("The last bucket is partial: It covers 4.000 s of 10.000 s"),
            "{said}"
        );
        assert!(to_markdown(&whole_run).contains("The last bucket is partial"));

        // Offsets given on the line: A span from 5 s to 15 s.
        let offsets = Span {
            from_ns: Some(5 * S),
            until_ns: Some(15 * S),
            basis: "given with --from and --until".to_owned(),
        };
        let cut = series("soak", &taken, figure, 10 * S, &[], Some(&offsets));
        assert_eq!(cut.whole.as_ref().unwrap().count, 100);
        assert_eq!(cut.buckets.len(), 2);
        assert_eq!(
            (cut.first_bucket_covers_ns, cut.last_bucket_covers_ns),
            (Some(5 * S), Some(5 * S))
        );
        // A span no length lies in says so, and not that the capture holds
        // none.
        let past = Span {
            from_ns: Some(30 * S),
            until_ns: None,
            basis: "given with --from".to_owned(),
        };
        let none = series("soak", &taken, figure, 10 * S, &[], Some(&past));
        assert!(none.whole.is_none());
        assert!(to_text(&none).contains("No length of this figure lies inside the span"));

        // A stream with no closing line does not say when it ended.
        let mut unclosed = capture(frames(0, 0, 24, 100), 24 * S);
        unclosed.window = MeasuredDuration::between(
            stamp("capture_start", 0),
            Stamp {
                clock: ClockSource::KernelMonotonic,
                value_ns: 0,
                role: "capture_end".to_owned(),
            },
        );
        assert_eq!(unclosed.window.elapsed_ns(), None);
        let unknown = series("soak", &unclosed, figure, 10 * S, &[], None);
        assert_eq!(unknown.last_bucket_covers_ns, None);
        assert!(to_text(&unknown).contains("Whether the last bucket is whole is not known"));
    }

    #[test]
    fn the_rate_over_a_run_is_compared_over_the_buckets_the_span_covers_whole() {
        // Ten a second for two minutes, then a still screen for 25 seconds:
        // Alone the rate fell, and inside the animation's span it did not.
        let mut records = frames(0, 0, 120, 100);
        records.extend(frames(50_000, 121, 146, 1000));
        let taken = capture(records, 146 * S);
        let figure = the("wlr_screencopy.ready_interval");
        let alone = series("soak", &taken, figure, 10 * S, &[], None);
        assert!(alone.rate.as_ref().unwrap().fell);
        let span = Span {
            from_ns: Some(S),
            until_ns: Some(120 * S),
            basis: "the animation".to_owned(),
        };
        let paired = series("soak", &taken, figure, 10 * S, &[], Some(&span));
        let rate = paired.rate.unwrap();
        assert!(!rate.fell);
        assert!((rate.last_per_bucket - 100.0).abs() < 0.01);
    }

    #[test]
    fn two_spans_narrow_to_what_both_allow() {
        let animation = Span {
            from_ns: Some(10),
            until_ns: Some(100),
            basis: "the animation".to_owned(),
        };
        let offsets = Span {
            from_ns: Some(40),
            until_ns: None,
            basis: "given with --from".to_owned(),
        };
        let both = animation.narrowed_by(&offsets);
        assert_eq!((both.from_ns, both.until_ns), (Some(40), Some(100)));
        assert_eq!(both.basis, "the animation, and given with --from");
    }

    fn machine(when: &str, load: f64, loads: Option<Vec<Native>>) -> Record {
        Record::observed_at(
            ("machine-state", "machine.state"),
            MACHINE_MEMBER,
            Kind::Snapshot,
            Native::Map(vec![
                ("when".to_owned(), Native::Str(when.to_owned())),
                ("processors".to_owned(), Native::U64(8)),
                (
                    "load_average".to_owned(),
                    Native::Map(vec![("one_minute".to_owned(), Native::F64(load))]),
                ),
                (
                    "loads_running".to_owned(),
                    loads.map_or_else(|| Native::not_read("no runtime directory"), Native::List),
                ),
            ]),
            1,
        )
    }

    #[test]
    fn a_capture_states_the_load_it_was_taken_under_or_that_it_does_not_know() {
        assert!(taken_under(&[]).contains("was not recorded"));

        let idle = [
            machine("start", 0.25, Some(vec![])),
            machine("end", 0.31, Some(vec![])),
        ];
        let said = taken_under(&machine_states(&idle));
        assert!(
            said.contains("no load of this toolkit was running"),
            "{said}"
        );
        assert!(
            said.contains("0.25 at the start, 0.31 at the end"),
            "{said}"
        );
        assert!(said.contains("processors 8"), "{said}");

        let cpu = Native::Map(vec![
            ("kind".to_owned(), Native::Str("cpu".to_owned())),
            ("workers".to_owned(), Native::U64(4)),
        ]);
        let loaded = [
            machine("start", 3.9, Some(vec![cpu.clone()])),
            machine("end", 4.1, Some(vec![cpu])),
        ];
        let said = taken_under(&machine_states(&loaded));
        assert!(
            said.contains("running meanwhile was a cpu load of 4 worker(s)"),
            "{said}"
        );

        let unread = [machine("start", 1.0, None)];
        assert!(taken_under(&machine_states(&unread)).contains("could not be read"));
    }
}
