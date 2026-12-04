//! The clipboard function: Three routes, each read from its own records.
//!
//! A program with no window in focus reaches a selection through
//! `ext-data-control-v1`, through `wlr-data-control`, or through the portal's
//! Clipboard interface on a `RemoteDesktop` session. Which of them a desktop
//! has is its design: GNOME offers neither data-control protocol, and that is
//! an observation and a finding of its own, not a fault. A route is present
//! when it is advertised, working when its dissector or driver used it, and
//! broken when one of them was reached and failed.

use super::{
    Function, FunctionHealth, Looked, PortalFacts, REMOTE_DESKTOP, Raised, Route, State, Statement,
    View, all_counted_routes_absent, basis_of_routes, registry_route, state_of_routes,
};
use crate::capture::OutcomeStatus;
use crate::lens::clipboard::{self, ContentRead, SelectionSeen};
use crate::record::{Native, Record};

const CLIPBOARD_PORTAL: &str = "org.freedesktop.portal.Clipboard";
const EXT_MANAGER: &str = "ext_data_control_manager_v1";
const WLR_MANAGER: &str = "zwlr_data_control_manager_v1";

/// One route's two mechanisms: The watcher and the driver.
struct Mechanisms {
    watch: &'static str,
    set: &'static str,
}

/// What a watcher's records show of the selections and of content read.
fn watched_statements(
    view: &View<'_>,
    mechanism: &str,
    raised: &mut Raised,
    statements: &mut Vec<Statement>,
) {
    let seen = clipboard::watched(&view.capture.records);
    let selections: Vec<&SelectionSeen> = seen
        .selections
        .iter()
        .filter(|selection| selection.route == mechanism)
        .collect();
    if selections.is_empty() {
        statements.push(Statement::on_dissector(
            "the route was read, and no selection was announced on it",
            mechanism,
        ));
    } else {
        // A selection whose mime types were not read is neither cleared nor
        // known to offer anything.
        let offering = selections
            .iter()
            .filter(|s| !s.cleared && s.mime_types_unread.is_none())
            .count();
        statements.push(Statement::on_records(
            format!(
                "{} selection event(s) were recorded, {} of them offering content",
                selections.len(),
                offering
            ),
            selections.iter().map(|s| s.record).collect(),
        ));
    }
    let reads: Vec<&ContentRead> = seen
        .reads
        .iter()
        .filter(|read| read.route == mechanism)
        .collect();
    let whole: Vec<usize> = reads
        .iter()
        .filter(|r| r.complete)
        .map(|r| r.record)
        .collect();
    if !whole.is_empty() {
        statements.push(Statement::on_records(
            format!("the content of {} selection(s) was read whole", whole.len()),
            whole,
        ));
    }
    let partial: Vec<&&ContentRead> = reads.iter().filter(|r| !r.complete).collect();
    if let Some(first) = partial.first() {
        let cut = Statement::on_records(
            format!(
                "{} read(s) of a selection's content did not end with the end of the data \
                 (the first: {})",
                partial.len(),
                first.ended
            ),
            partial.iter().map(|r| r.record).collect(),
        );
        raised.raise("CLIP-004", cut.clone());
        statements.push(cut);
    }
}

/// What a driver's records show: Whether the content was made the selection,
/// and whether it could be written each time it was asked for.
fn set_statements(
    view: &View<'_>,
    mechanism: &str,
    raised: &mut Raised,
    statements: &mut Vec<Statement>,
) -> State {
    let of_driver: Vec<Record> = view
        .of(mechanism)
        .into_iter()
        .map(|(_, r)| r.clone())
        .collect();
    let set = clipboard::set_summary(&of_driver);
    let indexes_of = |members: &[&str]| -> Vec<usize> {
        view.of(mechanism)
            .into_iter()
            .filter(|(_, r)| members.contains(&r.member.as_str()))
            .map(|(index, _)| index)
            .collect()
    };
    if set.sends_failed > 0 {
        let failure = Statement::on_records(
            format!(
                "the content was asked for {} time(s), and {} of them could not be written",
                set.sends, set.sends_failed
            ),
            indexes_of(&["send", "selection_write_done"]),
        );
        raised.raise("CLIP-006", failure.clone());
        statements.push(failure);
        return State::Broken;
    }
    if set.set {
        statements.push(Statement::on_records(
            format!(
                "content was made the selection, and was asked for and written {} time(s)",
                set.sends
            ),
            indexes_of(&[
                "set_selection",
                "set_primary_selection",
                "send",
                "selection_write_done",
            ]),
        ));
        return State::Working;
    }
    State::Present
}

/// A mechanism that was reached and went wrong breaks its route.
fn failure_of(view: &View<'_>, mechanism: &str, raised: &mut Raised) -> Option<Statement> {
    let failed = matches!(
        view.looked(mechanism),
        Looked::FellShort {
            status: OutcomeStatus::Failed | OutcomeStatus::TimedOut,
            ..
        }
    );
    failed.then(|| {
        let failure = view.why_not(mechanism);
        raised.raise("CLIP-003", failure.clone());
        failure
    })
}

/// One data-control protocol's route.
fn data_control_route(
    view: &View<'_>,
    raised: &mut Raised,
    (id, name, manager): (&'static str, &'static str, &'static str),
    mechanisms: &Mechanisms,
) -> Route {
    let (mut state, mut statements) = registry_route(view, &[manager]);
    if view.ran(mechanisms.watch) {
        watched_statements(view, mechanisms.watch, raised, &mut statements);
        // The manager was bound and the seat's selections were read.
        state = State::Working;
    }
    if view.ran(mechanisms.set) {
        match set_statements(view, mechanisms.set, raised, &mut statements) {
            State::Broken => state = State::Broken,
            State::Working => state = State::Working,
            _ => {}
        }
    }
    for mechanism in [mechanisms.watch, mechanisms.set] {
        if let Some(failure) = failure_of(view, mechanism, raised) {
            statements.push(failure);
            state = State::Broken;
        } else if matches!(view.looked(mechanism), Looked::CutShort) {
            statements.push(view.why_not(mechanism));
        }
    }
    Route {
        id,
        name,
        state,
        has_dissector: true,
        statements,
    }
}

/// What the portal's own records say about its clipboard route, when no
/// session was opened: Whether it exports Clipboard and the `RemoteDesktop`
/// interface a clipboard session belongs to.
fn portal_route_from_portal(
    view: &View<'_>,
    portal: &PortalFacts<'_>,
    statements: &mut Vec<Statement>,
) -> State {
    if !portal.ran {
        statements.push(view.why_not("portal"));
        return State::NotExamined;
    }
    if !portal.running() {
        let (state, why) = portal.not_running();
        statements.push(why);
        return state;
    }
    match (
        portal.interface(CLIPBOARD_PORTAL),
        portal.interface(REMOTE_DESKTOP),
    ) {
        (Some(clipboard), Some(session)) => {
            statements.push(Statement::on_records(
                format!(
                    "the portal exports Clipboard{} and the RemoteDesktop interface its session \
                     belongs to; using it shows a permission dialog",
                    clipboard
                        .version
                        .map_or_else(String::new, |v| format!(" (version {v})"))
                ),
                vec![clipboard.index, session.index],
            ));
            State::Present
        }
        (Some(clipboard), None) => {
            statements.push(Statement::on_records(
                "the portal exports Clipboard and no RemoteDesktop interface, and a clipboard \
                 session is a RemoteDesktop session",
                vec![clipboard.index],
            ));
            State::Absent
        }
        (None, _) if portal.unread.is_some() => {
            statements.push(Statement::on_records(
                "the portal's interfaces could not be read",
                portal.unread.iter().map(|(i, _)| *i).collect(),
            ));
            State::NotExamined
        }
        (None, _) => {
            statements.push(Statement::on_records(
                "the portal exports no Clipboard interface",
                portal.interface_indexes(),
            ));
            State::Absent
        }
    }
}

/// What a portal clipboard session's own records show, for the watcher or
/// the driver that opened it.
fn portal_session_observed(
    view: &View<'_>,
    mechanism: &str,
    raised: &mut Raised,
    statements: &mut Vec<Statement>,
) -> State {
    let Some((index, record)) = view
        .members(mechanism, "clipboard_enabled")
        .first()
        .copied()
    else {
        statements.push(Statement::on_dissector(
            "a session was opened, and whether the clipboard was enabled is not in its records",
            mechanism,
        ));
        return State::Present;
    };
    if !matches!(record.field("enabled"), Some(Native::Bool(true))) {
        let failure = Statement::on_records(
            "the portal started a RemoteDesktop session on which the clipboard had been asked \
             for, and its answer says the clipboard is not enabled",
            vec![index],
        );
        raised.raise("CLIP-005", failure.clone());
        statements.push(failure);
        return State::Broken;
    }
    statements.push(Statement::on_records(
        "the portal started a RemoteDesktop session with the clipboard enabled",
        vec![index],
    ));
    State::Working
}

/// The portal's Clipboard interface, on a `RemoteDesktop` session.
fn portal_route(view: &View<'_>, portal: &PortalFacts<'_>, raised: &mut Raised) -> Route {
    let mut statements = Vec::new();
    let mut state = None;
    for (mechanism, is_driver) in [
        (clipboard::PORTAL_WATCH, false),
        (clipboard::PORTAL_SET, true),
    ] {
        match view.looked(mechanism) {
            Looked::Ran => {
                let mut seen = portal_session_observed(view, mechanism, raised, &mut statements);
                if seen == State::Working && is_driver {
                    if set_statements(view, mechanism, raised, &mut statements) == State::Broken {
                        seen = State::Broken;
                    }
                } else if seen == State::Working {
                    watched_statements(view, mechanism, raised, &mut statements);
                }
                // A failure of either breaks the route; otherwise the better
                // of the two stands.
                state = match (state, seen) {
                    (Some(State::Broken), _) | (_, State::Broken) => Some(State::Broken),
                    (Some(State::Working), _) => Some(State::Working),
                    _ => Some(seen),
                };
            }
            Looked::FellShort {
                status: OutcomeStatus::Failed,
                ..
            } => {
                let failure = view.why_not(mechanism);
                raised.raise("CLIP-003", failure.clone());
                statements.push(failure);
                state = Some(State::Broken);
            }
            // A declined or unanswered dialog, a session the portal started
            // without the clipboard, or a time limit: The dissector's own
            // records, when it handed some back, say which.
            Looked::FellShort { .. } | Looked::CutShort => {
                if !view.members(mechanism, "clipboard_enabled").is_empty() {
                    let seen = portal_session_observed(view, mechanism, raised, &mut statements);
                    if seen == State::Broken {
                        state = Some(State::Broken);
                    }
                }
                statements.push(view.why_not(mechanism));
            }
            Looked::NotListed => {}
        }
    }
    let state = match state {
        Some(state) => state,
        None => portal_route_from_portal(view, portal, &mut statements),
    };
    Route {
        id: "portal_clipboard",
        name: "Clipboard portal (on a RemoteDesktop session)",
        state,
        has_dissector: true,
        statements,
    }
}

/// What the registry says about the selections themselves: The core data
/// device, which a client reads only while it has the focus, and the primary
/// selection, which is a second clipboard.
fn selection_statements(view: &View<'_>) -> Vec<Statement> {
    let mut statements = Vec::new();
    if !view.ran("wayland-registry") {
        return statements;
    }
    if let Some(index) = view.global("wl_data_device_manager") {
        statements.push(Statement::on_records(
            "the compositor advertises wl_data_device_manager, the core clipboard, which a \
             client reads only while one of its windows has the focus",
            vec![index],
        ));
    }
    let primary = [
        "zwp_primary_selection_device_manager_v1",
        "gtk_primary_selection_device_manager",
    ]
    .into_iter()
    .find_map(|interface| Some((interface, view.global(interface)?)));
    match primary {
        Some((interface, index)) => statements.push(Statement::on_records(
            format!(
                "the compositor advertises {interface}: The primary selection, which a middle \
                 click pastes, is a second selection beside the clipboard"
            ),
            vec![index],
        )),
        None => statements.push(Statement::on_dissector(
            "the compositor advertises no primary selection manager",
            "wayland-registry",
        )),
    }
    statements
}

pub(super) fn assess(
    view: &View<'_>,
    portal: &PortalFacts<'_>,
    raised: &mut Raised,
) -> FunctionHealth {
    let routes = vec![
        data_control_route(
            view,
            raised,
            (
                "ext_data_control",
                "ext-data-control-v1 (Wayland protocol)",
                EXT_MANAGER,
            ),
            &Mechanisms {
                watch: clipboard::EXT_WATCH,
                set: clipboard::EXT_SET,
            },
        ),
        data_control_route(
            view,
            raised,
            (
                "wlr_data_control",
                "wlr-data-control (Wayland protocol)",
                WLR_MANAGER,
            ),
            &Mechanisms {
                watch: clipboard::WLR_WATCH,
                set: clipboard::WLR_SET,
            },
        ),
        portal_route(view, portal, raised),
    ];
    // That a desktop offers neither data-control protocol is its design,
    // and worth saying: The portal is then the one route, and it asks a
    // person each time.
    if view.ran("wayland-registry")
        && view.global(EXT_MANAGER).is_none()
        && view.global(WLR_MANAGER).is_none()
    {
        raised.raise(
            "CLIP-002",
            basis_of_routes(
                format!("the compositor advertises neither {EXT_MANAGER} nor {WLR_MANAGER}"),
                &routes[..2],
            ),
        );
    }
    if all_counted_routes_absent(&routes) {
        raised.raise(
            "CLIP-001",
            basis_of_routes(
                "no data-control protocol is advertised and the portal has no usable Clipboard \
                 interface"
                    .to_owned(),
                &routes,
            ),
        );
    }
    FunctionHealth {
        function: Function::Clipboard,
        name: Function::Clipboard.label(),
        state: state_of_routes(&routes),
        statements: selection_statements(view),
        routes,
    }
}
