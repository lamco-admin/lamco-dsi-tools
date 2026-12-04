//! What a portal session's records say beyond whether its route works: What
//! became of a restore token, and of a virtual monitor that was asked for.
//!
//! Neither decides a route's state. A session that was restored and one that
//! was opened through its dialog are both a session that started, and a
//! stream delivers buffers whatever kind of source it is. What is said here
//! is said beside the route's state, and raises the findings that go with it.

use super::{Raised, Statement, View};
use crate::lens::restore_token::{self, TokenUse};
use crate::lens::virtual_monitor::{self, Given, OutputWatch};

/// What the session of `mechanism` did with a restore token, as statements
/// of its route. A session that asked the portal nothing about persistence
/// adds nothing.
pub(super) fn token_statements(
    view: &View<'_>,
    raised: &mut Raised,
    mechanism: &str,
    statements: &mut Vec<Statement>,
) {
    let Some(token) =
        restore_token::token_use(&view.capture.records, mechanism).filter(TokenUse::asked_anything)
    else {
        return;
    };
    let judged = Statement::on_records(token.dialog_text(), token.records.clone());
    if token.dialog.token_refused() {
        raised.raise("PORTAL-009", judged.clone());
    } else if token.dialog.token_accepted() {
        raised.raise("PORTAL-010", judged.clone());
    }
    statements.push(judged);

    let mode = token.persist_mode.as_deref().unwrap_or("not recorded");
    let issued = match (token.issued, token.stored, &token.not_stored_because) {
        (Some(true), Some(true), _) => format!(
            "persist mode `{mode}` was asked for, and Start answered with a restore token, which \
             is in the file named with --restore-token"
        ),
        (Some(true), _, Some(why)) => format!(
            "persist mode `{mode}` was asked for, and Start answered with a restore token, which \
             was NOT kept: {why}"
        ),
        (Some(true), _, None) => {
            format!("persist mode `{mode}` was asked for, and Start answered with a restore token")
        }
        (Some(false), _, _) => {
            format!("persist mode `{mode}` was asked for, and Start answered with no restore token")
        }
        (None, _, _) => return,
    };
    statements.push(Statement::on_records(issued, token.records));
}

/// What became of a virtual monitor the screen cast session asked for, as
/// statements of the portal route. A session that asked for none adds
/// nothing.
pub(super) fn virtual_monitor_statements(
    view: &View<'_>,
    raised: &mut Raised,
    statements: &mut Vec<Statement>,
) {
    let Some(seen) = virtual_monitor::read(&view.capture.records) else {
        return;
    };
    let streams: Vec<usize> = seen.streams.iter().map(|stream| stream.record).collect();
    let rests_on = |more: &[usize]| {
        let mut records = vec![seen.request_record];
        records.extend(&streams);
        records.extend(more);
        records.sort_unstable();
        records.dedup();
        records
    };

    if let Some(why) = seen.none_given() {
        let none = Statement::on_records(
            format!("a virtual monitor was asked for, and {why}"),
            rests_on(&seen.watch_records),
        );
        raised.raise("CAP-010", none.clone());
        statements.push(none);
    } else {
        let text = match seen.given {
            Given::Virtual => {
                "a virtual monitor was asked for, and the portal answered with a stream of the \
                 source type `virtual`"
            }
            Given::NotSaid => {
                "a virtual monitor was asked for, and the portal did not say of what source type \
                 its stream is"
            }
            Given::NoStream => {
                "a virtual monitor was asked for, and the portal answered with no stream"
            }
            // Said above, as the finding.
            Given::AnotherType => "",
        };
        if !text.is_empty() {
            statements.push(Statement::on_records(text, rests_on(&[])));
        }
    }

    match &seen.watched {
        OutputWatch::Absent => {}
        OutputWatch::NotRead(why) => statements.push(Statement::on_records(
            format!(
                "the outputs could not be watched while the session lived, so whether a monitor \
                 appeared for it is not known: {why}"
            ),
            seen.watch_records.clone(),
        )),
        OutputWatch::Ran { outputs_before } => {
            let named: Vec<&str> = seen
                .appeared
                .iter()
                .map(|output| output.name.as_deref().unwrap_or("(sent no name)"))
                .collect();
            statements.push(Statement::on_records(
                if named.is_empty() {
                    format!(
                        "{outputs_before} wl_output global(s) were there before the session, and \
                         none appeared while it lived"
                    )
                } else {
                    format!(
                        "{outputs_before} wl_output global(s) were there before the session, and \
                         {} appeared while it lived: {}",
                        named.len(),
                        named.join(", ")
                    )
                },
                seen.watch_records.clone(),
            ));
        }
    }

    if seen.left_behind_after_close() {
        let left = Statement::on_records(
            format!(
                "the session was closed, and {} ms later an output that appeared during it was \
                 still there: {}",
                seen.waited_after_close_ms.unwrap_or(0),
                seen.left_behind.join(", ")
            ),
            seen.watch_records.clone(),
        );
        raised.raise("CAP-011", left.clone());
        statements.push(left);
    } else if seen.session_closed == Some(true) && !seen.appeared.is_empty() {
        statements.push(Statement::on_records(
            "every output that appeared during the session was gone once the session was closed",
            seen.watch_records,
        ));
    }
}
