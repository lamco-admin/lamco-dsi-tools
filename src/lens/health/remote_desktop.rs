//! The draft remote desktop server interface, as one line of the summary.
//!
//! The line says whether a capture shows `org.freedesktop.RemoteDesktop1`
//! exported, and nothing more: Present, absent, or not examined. It is not a
//! function and not a route. The interface is a draft, and the
//! implementations of it that were read are a merge request and prototypes,
//! so a desktop without it is not short of anything this summary judges: The
//! line decides no function's state, enters no overall state and raises no
//! finding. What a service exports, and how that
//! stands to the draft, is `dsisee session remote-desktop`'s to say.

use super::{AlsoLookedFor, Looked, State, Statement, View};
use crate::lens::remote_desktop_interface::{self, MECHANISM};

pub(super) const ID: &str = "remote_desktop_server_interface";
const NAME: &str = "Remote desktop server interface (org.freedesktop.RemoteDesktop1, a draft)";

pub(super) fn line(view: &View<'_>) -> AlsoLookedFor {
    let seen = match view.looked(MECHANISM) {
        Looked::Ran => remote_desktop_interface::presence(&view.capture.records),
        _ => None,
    };
    let (state, statements) = match seen {
        Some(seen) => (
            if seen.exported {
                State::Present
            } else if seen.idle_service {
                // A service the bus could start and nobody had: Absent
                // would be a claim about what it exports.
                State::NotExamined
            } else {
                State::Absent
            },
            vec![Statement::on_records(seen.statement, seen.records)],
        ),
        None => (State::NotExamined, vec![view.why_not(MECHANISM)]),
    };
    AlsoLookedFor {
        id: ID,
        name: NAME,
        state,
        statements,
    }
}
