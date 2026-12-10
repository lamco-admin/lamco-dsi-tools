//! What a capture that read its buffers' pixels shows of the markers in
//! them: How many buffers were searched and what was read, as statements of
//! the capture function, and four findings.
//!
//! One capture holds the counters it read and not the frames that were
//! committed, so what it can say alone is narrower than what `dsitell glass`
//! says with the capture of the window that drew the markers. A counter that
//! was never seen between two that were is a frame this capture did not
//! show. Whether the capture route dropped it, or the compositor never
//! presented it, is the other capture's to say.

use super::{Raised, Statement, View};
use crate::lens::glass;
use crate::record::{Native, Record};

/// A step between two counters read one after the other that is a step
/// forward and not the counter having come round: Less than half its span.
const FORWARD: u64 = 32_768;
const SPAN: u64 = 65_536;

fn outcome(record: &Record) -> Option<&str> {
    record.field("outcome").and_then(Native::as_str)
}

/// The counters one emitter's markers were decoded with through a route, in
/// the order their buffers arrived, each with its record's index.
fn decoded(reads: &[(usize, &Record)], emitter: &str) -> Vec<(usize, u64)> {
    reads
        .iter()
        .filter(|(_, r)| outcome(r) == Some("decoded"))
        .filter(|(_, r)| r.field("emitter").and_then(Native::as_str) == Some(emitter))
        .filter_map(|(index, r)| Some((*index, r.field("counter")?.as_u64()?)))
        .collect()
}

/// How many counters were stepped over between successive readings, with
/// the records on either side of each step, and how many buffers that were
/// searched and not decoded arrived inside those steps.
fn skipped(counters: &[(usize, u64)], reads: &[(usize, &Record)]) -> (u64, Vec<usize>, usize) {
    let mut missing = 0;
    let mut beside = Vec::new();
    let mut undecoded = 0;
    for pair in counters.windows(2) {
        let step = (pair[1].1 + SPAN - pair[0].1) % SPAN;
        if step > 1 && step < FORWARD {
            missing += step - 1;
            beside.extend([pair[0].0, pair[1].0]);
            undecoded += reads
                .iter()
                .filter(|(index, r)| {
                    *index > pair[0].0 && *index < pair[1].0 && outcome(r) != Some("decoded")
                })
                .count();
        }
    }
    (missing, beside, undecoded)
}

/// The paths a screen cast's buffers were read through, where the records
/// name one, as statements, and the finding of a path that refused.
fn read_paths(
    route: &str,
    reads: &[(usize, &Record)],
    account: &glass::ReadAccount,
    raised: &mut Raised,
) -> Vec<Statement> {
    let mut statements = Vec::new();
    for (path, count) in &account.read_paths {
        let through: Vec<usize> = reads
            .iter()
            .filter(|(_, r)| r.field("read_path").and_then(Native::as_str) == Some(path))
            .map(|(index, _)| *index)
            .collect();
        statements.push(Statement::on_records(
            format!("{count} buffer(s) of `{route}` went through the read path \"{path}\""),
            through,
        ));
    }
    // A buffer that names a path and was not read is one the path refused:
    // The helper's mapping or its sync.
    let refused: Vec<(usize, &Record)> = reads
        .iter()
        .filter(|(_, r)| outcome(r) == Some("not_read") && r.field("read_path").is_some())
        .copied()
        .collect();
    if refused.is_empty() {
        return statements;
    }
    let mut reasons: Vec<&str> = refused
        .iter()
        .filter_map(|(_, r)| r.field("reason").and_then(Native::as_str))
        .collect();
    reasons.sort_unstable();
    reasons.dedup();
    raised.raise(
        "CAP-012",
        Statement::on_records(
            format!(
                "{} buffer(s) of `{route}` were to be read through a mapping of the \
                 instrument's own, and it was refused ({})",
                refused.len(),
                reasons.join("; ")
            ),
            refused.iter().map(|(index, _)| *index).collect(),
        ),
    );
    statements
}

/// What the rows of a route's buffers with no marker held, as `dsitell
/// glass` says it, on those buffers' records. Nothing when no such buffer
/// says.
fn rows_held(
    route: &str,
    reads: &[(usize, &Record)],
    account: &glass::ReadAccount,
) -> Option<Statement> {
    let line = account
        .rows_held
        .as_ref()
        .and_then(glass::HeldAccount::line)?;
    let unmarked: Vec<usize> = reads
        .iter()
        .filter(|(_, r)| matches!(outcome(r), Some("not_found" | "not_decodable")))
        .map(|(index, _)| *index)
        .collect();
    Some(Statement::on_records(
        line.replacen(
            "What the rows held, as read,",
            &format!("What the rows held of `{route}`, as read,"),
            1,
        ),
        unmarked,
    ))
}

/// What is said of buffers with no marker that were read while the session
/// was locked or idle. Nothing when there were none.
fn unmarked_while_away_note(count: usize) -> String {
    if count == 0 {
        return String::new();
    }
    format!(
        ". {count} of the buffer(s) with no marker were read while the session was locked or \
         idle, when a lock screen or a blank display is what a capture shows"
    )
}

/// The statement of what a route's pixel reading came to, buffer by buffer.
fn searched(
    route: &str,
    account: &glass::ReadAccount,
    all: Vec<usize>,
    lock_screen: &str,
) -> Statement {
    Statement::on_records(
        format!(
            "the pixels of {} buffer(s) of `{route}` were searched for a screen marker: Decoded \
             {}, found and not decodable {}, no marker found {}, not read {}{lock_screen}",
            account.buffers,
            account.decoded,
            account.not_decodable,
            account.not_found,
            account.not_read
        ),
        all,
    )
}

/// What is said of steps over missing counters that lie in a span of the
/// session's. Nothing when none does.
fn steps_while_away_note(steps: usize, while_away: usize) -> String {
    if while_away == 0 {
        return String::new();
    }
    format!(
        "; {while_away} of the {steps} step(s) over missing counters lie where the session was \
         locked or idle, and are the session's and not the route's"
    )
}

/// The statements of a capture's marker reading, one for each route that
/// read, and the findings they raise. Nothing for a capture that read no
/// pixel.
pub(super) fn statements(view: &View<'_>, raised: &mut Raised) -> Vec<Statement> {
    let records = &view.capture.records;
    let mut statements = Vec::new();
    let session = view.session();
    // A buffer is set against the session by when its reading was recorded.
    let while_away = |index: usize| {
        session
            .away_at(records[index].instrument_arrival_ns)
            .is_some()
    };
    for route in glass::routes_read(records) {
        let reads = view.members(&route, glass::MARKER_READ);
        let account = glass::read_account(records, &route);
        let all: Vec<usize> = reads.iter().map(|(index, _)| *index).collect();
        let lock_screen = unmarked_while_away_note(
            reads
                .iter()
                .filter(|(index, r)| outcome(r) == Some("not_found") && while_away(*index))
                .count(),
        );
        statements.push(searched(&route, &account, all, &lock_screen));
        statements.extend(rows_held(&route, &reads, &account));

        for emitter in ["animation", "witness"] {
            let counters = decoded(&reads, emitter);
            let (missing, beside, undecoded) = skipped(&counters, &reads);
            if missing == 0 {
                continue;
            }
            let (first, last) = (counters[0].1, counters[counters.len() - 1].1);
            let in_doubt = if undecoded == 0 {
                String::new()
            } else {
                format!(
                    "; {undecoded} buffer(s) that arrived in those gaps were searched and not \
                     decoded, and may have shown some of them"
                )
            };
            // A step's two buffers are in `beside` one after the other, and
            // the step lies in a span when either was read in one.
            let in_a_span = steps_while_away_note(
                beside.len() / 2,
                beside
                    .chunks(2)
                    .filter(|pair| pair.iter().any(|index| while_away(*index)))
                    .count(),
            );
            let gap = Statement::on_records(
                format!(
                    "through `{route}`, {} buffer(s) showed the {emitter}'s marker with counters \
                     from {first} to {last}, and {missing} counter(s) between two that were \
                     decoded were never decoded{in_doubt}{in_a_span}",
                    counters.len()
                ),
                beside,
            );
            raised.raise("CAP-007", gap.clone());
            statements.push(gap);
        }

        let of = |wanted: &str| -> Vec<usize> {
            reads
                .iter()
                .filter(|(_, r)| outcome(r) == Some(wanted))
                .map(|(index, _)| *index)
                .collect()
        };
        let undecodable = of("not_decodable");
        if !undecodable.is_empty() {
            raised.raise(
                "CAP-008",
                Statement::on_records(
                    format!(
                        "in {} buffer(s) of `{route}` a marker's finder rows and rails were \
                         found, and its cells carried no valid check value",
                        undecodable.len()
                    ),
                    undecodable,
                ),
            );
        }
        statements.extend(read_paths(&route, &reads, &account, raised));
        let unread = of("not_read");
        if !unread.is_empty() {
            let reasons: Vec<String> = account
                .not_read_reasons
                .iter()
                .map(|(reason, count)| format!("{count}: {reason}"))
                .collect();
            raised.raise(
                "CAP-009",
                Statement::on_records(
                    format!(
                        "the pixels of {} of {} buffer(s) of `{route}` were not read ({})",
                        unread.len(),
                        account.buffers,
                        reasons.join("; ")
                    ),
                    unread,
                ),
            );
        }
    }
    statements
}
