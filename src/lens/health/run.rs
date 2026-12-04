//! What a capture says of the run it was taken in, beyond what its routes
//! came to: Stalls in a figure that was sampled often enough to show them, a
//! capture rate that fell from the start of the run to its end, and a long
//! run whose stream was capped or never closed.
//!
//! Beside them stands what the capture's watch of its own session says: A
//! session that was locked or idle during the run, and one that went so
//! while an idle inhibitor was held. A stall or a fall whose evidence lies
//! in such a span says so.
//!
//! None of this decides a function's state. A capture route that delivered
//! frames works, however evenly it delivered them, and what is said here is
//! said as findings beside it.

use super::{Raised, Statement, View};
use crate::capture_stream::Ended;
use crate::lens::session_state::{Away, SessionSeen};
use crate::lens::soak::{self, FIGURES, P99_FROM, STALL_FACTOR};
use crate::lens::timing_report::readable;

/// The bucket a capture's rate is compared in.
const RATE_BUCKET_NS: u64 = 10_000_000_000;

fn offset_seconds(ns: u64) -> String {
    format!("{:.1} s", ns as f64 / 1e9)
}

/// Raise the findings of the run. A statement about the stream rests on the
/// capture's header, and one about a figure on the records of its longest
/// lengths.
pub(super) fn raise(view: &View<'_>, raised: &mut Raised) {
    raise_of_the_stream(view, raised);
    let session = view.session();
    raise_of_the_session(&session, raised);
    raise_of_the_figures(view, &session, raised);
}

/// The findings of a stream that was capped or never closed.
fn raise_of_the_stream(view: &View<'_>, raised: &mut Raised) {
    let capture = view.capture;
    if let Some(note) = &capture.stream {
        let asked = soak_asked(note.asked.duration_ms);
        if note.ended == Some(Ended::SizeCap) {
            raised.raise(
                "SOAK-003",
                Statement::of_the_tool(format!(
                    "the run was asked to last {asked} and ended after {} because its file \
                     reached the size cap of {} bytes",
                    capture
                        .window
                        .elapsed_ns()
                        .map_or_else(|| "a time not recorded".to_owned(), offset_seconds),
                    note.asked.size_cap_bytes
                )),
            );
            mark_header(raised);
        }
        if !note.closed {
            raised.raise(
                "SOAK-004",
                Statement::of_the_tool(format!(
                    "the capture stream has no closing line after {} records{}; the run was \
                     asked to last {asked}",
                    note.records_read,
                    if note.torn_last_line {
                        ", and its last line was torn and left out"
                    } else {
                        ""
                    }
                )),
            );
            mark_header(raised);
        }
    }
}

/// The findings of the session: That it was locked or idle during the run,
/// and that it went so while an idle inhibitor was held.
fn raise_of_the_session(session: &SessionSeen, raised: &mut Raised) {
    if !session.away.is_empty() {
        let spans: Vec<String> = session.away.iter().map(Away::text).collect();
        raised.raise(
            "SOAK-005",
            Statement::on_records(
                format!(
                    "{}, was locked, idle, not active or had an output switched off in {} \
                     span(s) of the run: {}",
                    session.followed_text(),
                    session.away.len(),
                    spans.join("; ")
                ),
                session
                    .away
                    .iter()
                    .flat_map(|span| span.records.iter().copied())
                    .collect(),
            ),
        );
    }
    for (inhibitor, span) in session.held_when_it_went_away() {
        raised.raise(
            "SOAK-006",
            Statement::on_records(
                format!(
                    "the idle inhibitor through {} was held ({}), and the session went {} all \
                     the same",
                    inhibitor.interface,
                    inhibitor.answered,
                    span.text()
                ),
                vec![inhibitor.record, span.records[0]],
            ),
        );
    }
}

/// The findings of each figure: Stalls, and a capture rate that fell, each
/// with what the session's spans say of it.
fn raise_of_the_figures(view: &View<'_>, session: &SessionSeen, raised: &mut Raised) {
    let capture = view.capture;
    // What a finding of a figure says of the spans its evidence lies in.
    let where_away = || -> String {
        session
            .away
            .iter()
            .map(Away::text)
            .collect::<Vec<_>>()
            .join("; ")
    };

    for figure in &FIGURES {
        let report = soak::series(
            "",
            capture,
            figure,
            RATE_BUCKET_NS,
            &[],
            soak::Counted {
                span: view.presenting,
                exclude_session_away: false,
            },
        );
        // What the span left out is said with the finding, so that a count
        // is never read as the whole capture's.
        let left_out = report.span.as_ref().map_or_else(String::new, |span| {
            format!(
                ". Counted inside the span of the animation only: {} length(s) before it and {} \
                 after it were left out",
                span.left_out_before, span.left_out_after
            )
        });
        let Some(whole) = &report.whole else {
            continue;
        };
        let stalls = report.over.first().map_or(0, |over| over.count);
        let stalls_while_away = report
            .over
            .first()
            .and_then(|over| over.count_while_session_away)
            .filter(|count| *count > 0)
            .map_or_else(String::new, |count| {
                format!(
                    ". {count} of the {stalls} reached into a span in which the session was \
                     locked or idle ({}), and are the session's and not the route's",
                    where_away()
                )
            });
        if whole.count >= P99_FROM && stalls > 0 {
            let threshold_ns = whole.median_ns.saturating_mul(STALL_FACTOR);
            let longest = report.longest.first();
            raised.raise(
                "SOAK-001",
                Statement::on_records(
                    format!(
                        "{}: {stalls} of {} lengths were longer than {}, which is \
                         {STALL_FACTOR} times the median of {}; the longest was {} and ended {} \
                         into the capture{left_out}{stalls_while_away}",
                        figure.name,
                        whole.count,
                        readable(threshold_ns as f64),
                        readable(whole.median_ns as f64),
                        longest.map_or_else(String::new, |stall| readable(stall.length_ns as f64)),
                        longest.map_or_else(String::new, |stall| offset_seconds(stall.offset_ns)),
                    ),
                    report
                        .longest
                        .iter()
                        .filter(|stall| stall.length_ns > threshold_ns)
                        .map(|stall| stall.record)
                        .collect(),
                ),
            );
        }
        let fell_while_away = report
            .session
            .as_ref()
            .and_then(|session| session.rate_fell_while_away)
            .filter(|away| *away)
            .map_or_else(String::new, |_| {
                format!(
                    ". The session was locked or idle in the part of the run the rate fell in \
                     ({}), which a capture route delivers little from",
                    where_away()
                )
            });
        if let (true, Some(rate)) = (figure.is_capture_rate, &report.rate)
            && rate.fell
        {
            raised.raise(
                "SOAK-002",
                Statement::on_dissector(
                    format!(
                        "{}: {:.1} lengths ended in a bucket of 10 s at the start of the run and \
                         {:.1} at its end (the median of {} whole buckets each){left_out}\
                         {fell_while_away}",
                        figure.name, rate.first_per_bucket, rate.last_per_bucket, rate.buckets_each
                    ),
                    figure.mechanism,
                ),
            );
        }
    }
}

fn soak_asked(duration_ms: u64) -> String {
    offset_seconds(duration_ms.saturating_mul(1_000_000))
}

/// The finding just raised rests on the capture's `stream` member.
fn mark_header(raised: &mut Raised) {
    if let Some(finding) = raised.0.last_mut() {
        finding.header = vec!["stream"];
    }
}
