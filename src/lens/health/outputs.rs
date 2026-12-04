//! The outputs function: Each interface that describes or changes a desktop's
//! screens is a route, read from its own records.
//!
//! `wl_output` with `xdg-output` is the read layer every Wayland desktop has,
//! and `kde_output_device_v2` is the fuller description `KWin` gives of each
//! output beside it, as one global for each output or as objects its
//! `kde_output_device_registry_v2` hands out.
//! Changing an output goes through one of three interfaces that no desktop
//! shares, and `dsido output set` has a driver for each:
//! `wlr-output-management` on wlroots compositors, Mutter's `DisplayConfig`
//! on GNOME and `kde_output_management_v2` on `KWin`. `KScreen`'s D-Bus
//! backend is only read. A route that is absent is therefore no fault while
//! another is there.

use super::{
    Function, FunctionHealth, Looked, Raised, Route, State, Statement, View, registry_route,
    state_of_routes, text as text_of,
};
use crate::capture::OutcomeStatus;
use crate::lens::outputs::{self, OutputSeen};
use crate::record::{Native, Record};

const WLR_MANAGER: &str = "zwlr_output_manager_v1";
/// KDE's own output management protocol, which changes outputs. No
/// dissector binds it; `dsido output set` does.
const KDE_MANAGEMENT: &str = "kde_output_management_v2";
/// The interface `KWin` describes each output through. `KWin` 6.5 advertises
/// one global of it for each output.
const KDE_DEVICE: &str = "kde_output_device_v2";
/// The interface that hands those devices out, which `KWin` 6.8 advertises
/// in the place of them.
const KDE_REGISTRY: &str = "kde_output_device_registry_v2";

/// What is said of the `KScreen` route on a `KWin` session, where the D-Bus
/// service is not what describes the outputs. Its being missing there is how
/// the desktop is built and no fault of it.
const KWIN_USES_THE_PROTOCOL: &str = "KWin describes outputs through kde_output_device_v2; the \
                                      D-Bus service is not present here";

fn names_of(described: &[&OutputSeen]) -> String {
    described
        .iter()
        .map(|output| output.name.as_deref().unwrap_or("(sent no name)"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn records_of(described: &[&OutputSeen]) -> Vec<usize> {
    described
        .iter()
        .flat_map(|output| output.records.iter().copied())
        .collect()
}

/// What one interface's records describe: Working when at least one output
/// has a current mode, and a finding when the interface was read and none
/// has.
fn described_state(
    view: &View<'_>,
    all: &[OutputSeen],
    mechanism: &str,
    raised: &mut Raised,
    statements: &mut Vec<Statement>,
) -> State {
    let of_source: Vec<&OutputSeen> = all.iter().filter(|o| o.source == mechanism).collect();
    let with_mode: Vec<&OutputSeen> = of_source.iter().copied().filter(|o| o.has_mode()).collect();
    if with_mode.is_empty() {
        let none = Statement {
            text: format!(
                "the interface was read and described {} output(s), none with a current mode",
                of_source.len()
            ),
            records: view.indexes(mechanism),
            dissectors: vec![mechanism.to_owned()],
        };
        raised.raise("OUT-001", none.clone());
        statements.push(none);
        return State::Broken;
    }
    statements.push(Statement::on_records(
        format!(
            "{} output(s) described with a current mode: {}",
            with_mode.len(),
            names_of(&with_mode)
        ),
        records_of(&with_mode),
    ));
    State::Working
}

/// A dissector that was reached and went wrong breaks its route; one that
/// the command's limit cut short only says so.
fn fell_short(view: &View<'_>, mechanism: &str, statements: &mut Vec<Statement>) -> Option<State> {
    match view.looked(mechanism) {
        Looked::FellShort {
            status: OutcomeStatus::Failed | OutcomeStatus::TimedOut | OutcomeStatus::Refused,
            ..
        } => {
            statements.push(view.why_not(mechanism));
            Some(State::Broken)
        }
        Looked::CutShort => {
            statements.push(view.why_not(mechanism));
            None
        }
        _ => None,
    }
}

/// `wl_output` and `xdg-output`: What every client is told.
fn wayland_route(view: &View<'_>, all: &[OutputSeen], raised: &mut Raised) -> Route {
    let (mut state, mut statements) = registry_route(view, &["wl_output"]);
    if view.ran(outputs::WAYLAND) {
        state = described_state(view, all, outputs::WAYLAND, raised, &mut statements);
        if view.global("zxdg_output_manager_v1").is_none() && view.ran("wayland-registry") {
            statements.push(Statement::on_dissector(
                "the compositor advertises no zxdg_output_manager_v1, so no logical size or \
                 position was read",
                "wayland-registry",
            ));
        }
    } else if let Some(broken) = fell_short(view, outputs::WAYLAND, &mut statements) {
        state = broken;
    }
    Route {
        id: "wl_output",
        name: "wl_output and xdg-output (what every client is told)",
        state,
        has_dissector: true,
        statements,
    }
}

/// Which of the two interfaces the device dissector bound, as a statement on
/// its `global_bound` records and on the devices a registry announced.
fn kde_devices_came_through(view: &View<'_>) -> Vec<Statement> {
    let bound = view.members(outputs::KDE, "global_bound");
    let through = |interface: &str| -> Vec<usize> {
        bound
            .iter()
            .filter(|(_, record)| text_of(record, "interface") == Some(interface))
            .map(|(index, _)| *index)
            .collect()
    };
    let mut statements = Vec::new();
    let registries = through(KDE_REGISTRY);
    if !registries.is_empty() {
        let announced = view.indexes_of_member(outputs::KDE, "registry.output");
        statements.push(Statement::on_records(
            format!(
                "read through {KDE_REGISTRY}, which announced {} {KDE_DEVICE} object(s), one for \
                 each output",
                announced.len()
            ),
            [registries, announced].concat(),
        ));
    }
    let globals = through(KDE_DEVICE);
    if !globals.is_empty() {
        statements.push(Statement::on_records(
            format!(
                "read through {} {KDE_DEVICE} global(s), one for each output",
                globals.len()
            ),
            globals,
        ));
    }
    statements
}

/// The order `kde_output_order_v1` gave the outputs in: The names of its
/// first list, up to its `done`.
fn kde_output_order(view: &View<'_>) -> Option<Statement> {
    let mut names = Vec::new();
    let mut records = Vec::new();
    for (index, record) in view.of(outputs::KDE) {
        match record.member.as_str() {
            "order.output" => {
                names.push(text_of(record, "output_name").unwrap_or("(no name)"));
                records.push(index);
            }
            "order.done" => {
                records.push(index);
                break;
            }
            _ => {}
        }
    }
    (!names.is_empty()).then(|| {
        Statement::on_records(
            format!("kde_output_order_v1 gives the order: {}", names.join(", ")),
            records,
        )
    })
}

/// `KWin`'s own description of each output, which it gives through
/// `kde_output_device_v2`: One global for each output, or objects its
/// `kde_output_device_registry_v2` hands out. Either makes the route, and
/// the statements say which the capture's records came through. The
/// interfaces only describe, so this route reads and never changes.
fn kde_device_route(view: &View<'_>, all: &[OutputSeen], raised: &mut Raised) -> Route {
    let offered: Vec<(&str, usize)> = [KDE_DEVICE, KDE_REGISTRY]
        .into_iter()
        .filter_map(|interface| Some((interface, view.global(interface)?)))
        .collect();
    let (mut state, mut statements) = if view.ran("wayland-registry") && !offered.is_empty() {
        let names: Vec<&str> = offered.iter().map(|(interface, _)| *interface).collect();
        (
            State::Present,
            vec![Statement::on_records(
                format!("advertised: {}", names.join(", ")),
                offered.iter().map(|(_, index)| *index).collect(),
            )],
        )
    } else {
        // Neither is advertised, or the registry was not read: The route
        // needs one of the two, so both are named as what was looked for.
        registry_route(view, &[KDE_DEVICE, KDE_REGISTRY])
    };
    if view.ran(outputs::KDE) {
        statements.extend(kde_devices_came_through(view));
        state = described_state(view, all, outputs::KDE, raised, &mut statements);
        statements.extend(kde_output_order(view));
        let partly: Vec<usize> = view
            .members(outputs::KDE, "global_bound")
            .into_iter()
            .filter(|(_, record)| record.field("later_events").is_some())
            .map(|(index, _)| index)
            .collect();
        if !partly.is_empty() {
            statements.push(Statement::on_records(
                "the compositor advertises a later version of the interface than this build \
                 describes, so the events added since were not read; each `global_bound` record \
                 holds both versions",
                partly,
            ));
        }
    } else if let Some(broken) = fell_short(view, outputs::KDE, &mut statements) {
        state = broken;
    } else if state == State::Present
        && matches!(
            view.looked(outputs::KDE),
            Looked::FellShort {
                status: OutcomeStatus::NotAvailable,
                ..
            }
        )
    {
        // A capture of a build that bound only the device globals, taken
        // where the compositor hands its devices out through the registry.
        let mut unread = view.why_not(outputs::KDE);
        unread.text = format!(
            "{}; what the compositor does advertise was not bound by the build that took this \
             capture, so no device was read",
            unread.text
        );
        statements.push(unread);
    }
    Route {
        id: "kde_output_device",
        name: "kde_output_device_v2 (KWin's description of each output; read only)",
        state,
        has_dissector: true,
        statements,
    }
}

/// The record that shows this is a `KWin` session, when the capture holds
/// one: An output device global or the output device registry among the
/// globals, a device the dissector read, or the compositor's own version
/// records.
fn kwin_session(view: &View<'_>) -> Option<usize> {
    view.global(KDE_DEVICE)
        .or_else(|| view.global(KDE_REGISTRY))
        .or_else(|| view.indexes(outputs::KDE).first().copied())
        .or_else(|| {
            view.compositor_named()
                .filter(|(_, compositor)| *compositor == KSCREEN_SERVICE.compositor)
                .map(|(index, _)| index)
        })
}

/// The `KScreen` route on a `KWin` session where the name has no owner and
/// the bus cannot start it, or where the capture does not hold whether it
/// could: The service is not what describes the outputs there, which is how
/// the desktop is built. It is said as that, and nothing is raised on it.
///
/// A name the bus lists as activatable is an idle service and is read as
/// one, and so is a start the instrument asked for.
fn kscreen_on_kwin(
    view: &View<'_>,
    service: &DisplayService,
    statements: &mut Vec<Statement>,
) -> Option<State> {
    if service.mechanism != outputs::KSCREEN
        || !view
            .members(service.mechanism, "service_activation")
            .is_empty()
    {
        return None;
    }
    let kwin = kwin_session(view)?;
    let found = view.members(service.mechanism, "service").last().copied();
    let (state, rest) = match found.map(|(_, record)| record.field("activatable")) {
        Some(Some(Native::Bool(false))) => (
            State::Absent,
            format!(
                "{} has no owner on the session bus, and D-Bus does not list it as activatable",
                service.bus_name
            ),
        ),
        // A capture of a build that recorded only that the name had no owner.
        None => (
            State::NotExamined,
            format!(
                "{} had no owner on the session bus, and this capture does not hold whether \
                 D-Bus could start it",
                service.bus_name
            ),
        ),
        Some(_) => return None,
    };
    statements.push(Statement {
        text: format!("{KWIN_USES_THE_PROTOCOL}: {rest}"),
        records: found
            .map(|(index, _)| index)
            .into_iter()
            .chain([kwin])
            .collect(),
        dissectors: vec![service.mechanism.to_owned()],
    });
    Some(state)
}

/// What is said of an output that was not put back. A restoring
/// configuration with no answer is said as that: The request went out, and
/// nothing in the capture says what became of it.
fn stuck_text(restore_unanswered: bool) -> &'static str {
    if restore_unanswered {
        "the restoring configuration was sent and the capture holds no answer to it, so the \
         output may not be in the state it was in before"
    } else {
        "after the change, the output is not in the state it was in before"
    }
}

/// What a driver's records show of a change: The desktop's answers, and
/// whether the prior state was put back. `mechanism` is the driver, one of
/// [`outputs::SETS`]; each answers in its interface's own words, which
/// [`outputs::took`] reads.
fn change_state(
    view: &View<'_>,
    raised: &mut Raised,
    mechanism: &str,
    statements: &mut Vec<Statement>,
) -> Option<State> {
    let driver: Vec<Record> = view
        .of(mechanism)
        .into_iter()
        .map(|(_, r)| r.clone())
        .collect();
    if driver.is_empty() {
        return None;
    }
    let indexes_of = |wanted: &dyn Fn(&Record) -> bool| -> Vec<usize> {
        view.of(mechanism)
            .into_iter()
            .filter(|(_, r)| wanted(r))
            .map(|(index, _)| index)
            .collect()
    };
    let set = outputs::set_summary(&driver);
    let configuration_of = |purpose: &str| set.configurations.iter().find(|c| c.purpose == purpose);
    let answer_of = |purpose: &str| configuration_of(purpose).map(|c| c.answer.as_deref());
    // What the desktop said with a refusal, in brackets behind its answer.
    let said_of = |purpose: &str| {
        configuration_of(purpose)
            .and_then(|c| c.said.as_ref())
            .map_or_else(String::new, |said| format!(" ({said})"))
    };
    let took = |answer: Option<&str>| answer.is_some_and(outputs::took);
    let asked = indexes_of(&|r| matches!(r.member.as_str(), "test" | "apply"));
    let answered = indexes_of(&|r| r.member.starts_with("configuration."));
    let on_change =
        |text: String| Statement::on_records(text, [asked.clone(), answered.clone()].concat());
    let mut state = None;

    if set.restored == Some(false) {
        let stuck = Statement::on_records(
            stuck_text(answer_of("restore") == Some(None)),
            indexes_of(&|r| {
                matches!(r.member.as_str(), "state_before" | "state_after")
                    || text_of(r, "purpose") == Some("restore")
            }),
        );
        raised.raise("OUT-004", stuck.clone());
        statements.push(stuck);
        state = Some(State::Broken);
    }
    if let Some(answer) = answer_of("test").filter(|answer| !took(*answer)) {
        let refused = on_change(format!(
            "the desktop answered the test of a configuration with `{}`{}, and nothing was \
             applied",
            answer.unwrap_or("no answer"),
            said_of("test")
        ));
        raised.raise("OUT-005", refused.clone());
        statements.push(refused);
        // The protocol answered: It is there and said no.
        state = state.or(Some(State::Present));
    }
    // A route with no test says so, in the driver's own words.
    let untested = set.not_tested_because.is_some();
    match answer_of("apply") {
        Some(Some(answer)) if outputs::took(answer) => {
            statements.push(on_change(if untested {
                format!(
                    "a configuration was applied and answered with `{answer}`; this interface \
                     has no test, so none was made first"
                )
            } else {
                format!("a configuration was tested, applied and answered with `{answer}`")
            }));
            state = state.or(Some(State::Working));
        }
        // With no test, a refusal at the apply is the first the instrument
        // hears of a change the desktop will not take: It is there and said
        // no, as a refused test says.
        Some(Some(answer)) if untested => {
            let refused = on_change(format!(
                "a configuration was applied and answered with `{answer}`{}; this interface has \
                 no test, so the refusal came at the apply",
                said_of("apply")
            ));
            raised.raise("OUT-009", refused.clone());
            statements.push(refused);
            state = state.or(Some(State::Present));
        }
        Some(answer) => {
            let failure = on_change(format!(
                "a configuration whose test succeeded was applied and answered with `{}`{}",
                answer.unwrap_or("no answer"),
                said_of("apply")
            ));
            raised.raise("OUT-003", failure.clone());
            statements.push(failure);
            state = Some(State::Broken);
        }
        None if set.test_only && took(answer_of("test").flatten()) => {
            statements.push(on_change(format!(
                "a configuration was tested and answered with `{}`; it was not applied",
                answer_of("test").flatten().unwrap_or_default()
            )));
            state = state.or(Some(State::Working));
        }
        None => {}
    }
    state
}

/// What a driver did to its route: The state its change shows, set against
/// what the reading showed, and a driver that fell short said as that.
fn driven(
    view: &View<'_>,
    raised: &mut Raised,
    mechanism: &str,
    state: &mut State,
    statements: &mut Vec<Statement>,
) {
    if let Some(changed) = change_state(view, raised, mechanism, statements) {
        // A failed change breaks the route whatever was read. A refusal
        // leaves what the reading showed.
        if changed == State::Broken || *state != State::Working {
            *state = changed;
        }
    }
    match view.looked(mechanism) {
        Looked::FellShort {
            status: OutcomeStatus::Failed | OutcomeStatus::TimedOut,
            ..
        } => {
            let failure = view.why_not(mechanism);
            if !raised
                .0
                .iter()
                .any(|f| f.id == "OUT-003" || f.id == "OUT-004")
            {
                raised.raise("OUT-003", failure.clone());
            }
            statements.push(failure);
            *state = State::Broken;
        }
        // Refused at a test, or not there to be driven: The driver's own
        // words say which, beside what the records showed.
        Looked::FellShort { .. } | Looked::CutShort => statements.push(view.why_not(mechanism)),
        Looked::Ran | Looked::NotListed => {}
    }
}

/// A Mutter that declares its interface otherwise than the driver was
/// written to: Nothing was applied, and the record holds what it declares.
fn mutter_interface(view: &View<'_>, raised: &mut Raised, statements: &mut Vec<Statement>) {
    let Some((index, described)) = view
        .members(outputs::SET_MUTTER, "interface_described")
        .into_iter()
        .next()
    else {
        return;
    };
    if !matches!(described.field("as_expected"), Some(Native::Bool(false))) {
        return;
    }
    let declared = |key: &str| {
        described
            .payload
            .at(&[key, "declared"])
            .and_then(Native::as_str)
            .unwrap_or("not declared")
            .to_owned()
    };
    let differs = Statement::on_records(
        format!(
            "org.gnome.Mutter.DisplayConfig declares GetCurrentState as answering `{}` and \
             ApplyMonitorsConfig as taking `{}`, which is not what this build was written to, so \
             nothing was applied",
            declared("get_current_state_out"),
            declared("apply_monitors_config_in")
        ),
        vec![index],
    );
    raised.raise("OUT-008", differs.clone());
    statements.push(differs);
}

/// `wlr-output-management`: Reading the heads, and changing them.
fn wlr_route(view: &View<'_>, all: &[OutputSeen], raised: &mut Raised) -> Route {
    let (mut state, mut statements) = registry_route(view, &[WLR_MANAGER]);
    if view.ran(outputs::WLR) {
        state = described_state(view, all, outputs::WLR, raised, &mut statements);
    } else if let Some(broken) = fell_short(view, outputs::WLR, &mut statements) {
        state = broken;
    }
    driven(view, raised, outputs::SET, &mut state, &mut statements);
    Route {
        id: "wlr_output_management",
        name: "wlr-output-management (read and change)",
        state,
        has_dissector: true,
        statements,
    }
}

/// A desktop's display configuration interface on the session bus: Where
/// its route is listed, the dissector that reads it, and the compositor
/// whose desktop it belongs to, by the name the version records use.
struct DisplayService {
    id: &'static str,
    name: &'static str,
    mechanism: &'static str,
    bus_name: &'static str,
    compositor: &'static str,
    desktop: &'static str,
}

const MUTTER_SERVICE: DisplayService = DisplayService {
    id: "mutter_display_config",
    name: "Mutter DisplayConfig (D-Bus; read and change)",
    mechanism: outputs::MUTTER,
    bus_name: "org.gnome.Mutter.DisplayConfig",
    compositor: "Mutter",
    desktop: "GNOME",
};

const KSCREEN_SERVICE: DisplayService = DisplayService {
    id: "kscreen",
    name: "KScreen backend (D-Bus; read only here)",
    mechanism: outputs::KSCREEN,
    bus_name: "org.kde.KScreen",
    compositor: "KWin",
    desktop: "KDE",
};

/// That the instrument started the service, and how long the bus took to
/// answer: The state as found, and the request.
fn woken_statement(view: &View<'_>, service: &DisplayService) -> Option<(Statement, bool)> {
    let (request, record) = view
        .members(service.mechanism, "service_activation")
        .first()
        .copied()?;
    let found = view
        .members(service.mechanism, "service")
        .first()
        .map(|(index, _)| *index);
    let took = record
        .stamp("answered")
        .zip(record.stamp("requested"))
        .and_then(|(end, start)| end.value_ns.checked_sub(start.value_ns))
        .map_or_else(String::new, |ns| {
            format!(" after {:.1} ms", ns as f64 / 1e6)
        });
    let flag = super::wake_flag(record);
    let answered = record
        .field("result")
        .filter(|result| result.why_not_read().is_none());
    let text = match answered {
        Some(result) => format!(
            "{} was not running when the capture began; the instrument woke it by asking D-Bus \
             to start it (`{flag}`), and D-Bus answered `{}`{took}",
            service.bus_name,
            result.to_text()
        ),
        None => format!(
            "{} was not running when the capture began; the instrument asked D-Bus to start it \
             (`{flag}`), and that failed{took}: {}",
            service.bus_name,
            record
                .field("result")
                .and_then(Native::why_not_read)
                .unwrap_or("no reason was recorded")
        ),
    };
    Some((
        Statement::on_records(text, found.into_iter().chain([request]).collect()),
        answered.is_some(),
    ))
}

/// A service whose name had no owner, so that its answer was not read.
///
/// A display configuration service is started on demand, so a name with no
/// owner is how its own desktop looks before anything has called it. Whether
/// the bus could start it is what tells an idle service from one that is not
/// there, and nothing here says which desktop the session is.
fn unowned_state(
    view: &View<'_>,
    service: &DisplayService,
    raised: &mut Raised,
    statements: &mut Vec<Statement>,
) -> State {
    let found = view.members(service.mechanism, "service");
    let Some((index, record)) = found.last().copied() else {
        return unrecorded_service(view, service, statements);
    };
    let bus_name = service.bus_name;
    let activatable = record.field("activatable");
    if let Some((woken, _)) = woken_statement(view, service) {
        let still = Statement::on_records(
            format!("{bus_name} still has no owner on the session bus"),
            vec![index],
        );
        // The bus listed the service and could not start it: The route was
        // exercised and failed. A start of a name the bus does not list was
        // never going to succeed, and says only that the service is absent.
        let first_listed = matches!(
            found.first().and_then(|(_, r)| r.field("activatable")),
            Some(Native::Bool(true))
        );
        if first_listed {
            raised.raise(
                "OUT-007",
                Statement::on_records(
                    woken.text.clone(),
                    [woken.records.clone(), vec![index]].concat(),
                ),
            );
        }
        statements.push(woken);
        statements.push(still);
        return if first_listed {
            State::Broken
        } else {
            State::Absent
        };
    }
    match activatable {
        Some(Native::Bool(true)) => {
            statements.push(Statement::on_records(
                format!(
                    "{bus_name} has no owner on the session bus, and D-Bus lists it as \
                     activatable: The display configuration service of {} is normally started \
                     on demand, and nothing had started it, so its answer was not read \
                     (`--wake-services` has dsisee start it)",
                    service.desktop
                ),
                vec![index],
            ));
            State::NotExamined
        }
        Some(Native::Bool(false)) => {
            statements.push(Statement::on_records(
                format!(
                    "{bus_name} has no owner on the session bus, and D-Bus does not list it as \
                     activatable: The display configuration service of {} is not there to be \
                     started in this session",
                    service.desktop
                ),
                vec![index],
            ));
            State::Absent
        }
        unread => {
            statements.push(Statement::on_records(
                format!(
                    "{bus_name} has no owner on the session bus, and whether D-Bus can start it \
                     was not read ({}), so the service may be idle or may not be there",
                    unread
                        .and_then(Native::why_not_read)
                        .unwrap_or("the capture does not hold it")
                ),
                vec![index],
            ));
            State::NotExamined
        }
    }
}

/// A capture from a build that recorded only that the name had no owner.
/// When the capture's own compositor records name this service's desktop,
/// the session is that desktop and the service was idle, whatever the stored
/// reason supposes.
fn unrecorded_service(
    view: &View<'_>,
    service: &DisplayService,
    statements: &mut Vec<Statement>,
) -> State {
    match view.compositor_named() {
        Some((index, compositor)) if compositor == service.compositor => {
            statements.push(Statement {
                text: format!(
                    "{} had no owner on the session bus, and the compositor's records name \
                     {compositor}: This is a {} session whose display configuration service \
                     was not running. The service is normally started on demand; this capture \
                     does not hold whether D-Bus could start it, and its answer was not read",
                    service.bus_name, service.desktop
                ),
                records: vec![index],
                dissectors: vec![service.mechanism.to_owned()],
            });
            State::NotExamined
        }
        // Nothing in the capture says whether the bus could have started the
        // service, so its being missing is not shown either.
        _ => {
            let mut unknown = view.why_not(service.mechanism);
            unknown.text = format!(
                "{}; this capture does not hold whether D-Bus could start {}, so the service \
                 may be idle or may not be there",
                unknown.text, service.bus_name
            );
            statements.push(unknown);
            State::NotExamined
        }
    }
}

fn dbus_route(
    view: &View<'_>,
    all: &[OutputSeen],
    raised: &mut Raised,
    service: &DisplayService,
) -> Route {
    let mechanism = service.mechanism;
    let mut statements = Vec::new();
    let mut state = match view.looked(mechanism) {
        Looked::Ran => {
            if let Some((woken, _)) = woken_statement(view, service) {
                statements.push(woken);
            }
            described_state(view, all, mechanism, raised, &mut statements)
        }
        Looked::FellShort {
            status: OutcomeStatus::NotAvailable,
            ..
        } => match kscreen_on_kwin(view, service, &mut statements) {
            Some(state) => state,
            None => unowned_state(view, service, raised, &mut statements),
        },
        Looked::FellShort { .. } => {
            statements.push(view.why_not(mechanism));
            State::Broken
        }
        Looked::CutShort | Looked::NotListed => {
            statements.push(view.why_not(mechanism));
            State::NotExamined
        }
    };
    // Only Mutter's interface has a driver. KScreen's backend is read.
    if service.mechanism == outputs::MUTTER {
        mutter_interface(view, raised, &mut statements);
        driven(
            view,
            raised,
            outputs::SET_MUTTER,
            &mut state,
            &mut statements,
        );
    }
    Route {
        id: service.id,
        name: service.name,
        state,
        has_dissector: true,
        statements,
    }
}

/// KDE's Wayland protocol for output management: Whether the registry lists
/// it, and what `dsido output set` did through it. Nothing that only reads
/// binds it, since the interface exists to change outputs.
///
/// Its label begins with what it does and not with the interface's name,
/// which differs from `kde_output_device_v2` by one word: With both labels
/// led by the interface, the two routes read as one route listed twice.
fn kde_protocol_route(view: &View<'_>, raised: &mut Raised) -> Route {
    let (mut state, mut statements) = registry_route(view, &[KDE_MANAGEMENT]);
    driven(view, raised, outputs::SET_KDE, &mut state, &mut statements);
    Route {
        id: "kde_output_management",
        name: "KWin's output management (kde_output_management_v2; change only)",
        state,
        has_dissector: true,
        statements,
    }
}

/// An output whose scale the output management protocol gives as a fraction
/// and `wl_output` as a whole number.
fn fractional_scale(all: &[OutputSeen], raised: &mut Raised) {
    for head in all.iter().filter(|o| o.source == outputs::WLR) {
        let Some(scale) = head.scale.filter(|scale| scale.fract().abs() > 1e-6) else {
            continue;
        };
        let Some(told) = all
            .iter()
            .find(|o| o.source == outputs::WAYLAND && o.name.is_some() && o.name == head.name)
        else {
            continue;
        };
        let Some(whole) = told.scale else {
            continue;
        };
        raised.raise(
            "OUT-006",
            Statement::on_records(
                format!(
                    "{}: wlr-output-management gives the scale {scale}, and wl_output gives {whole}",
                    head.name.as_deref().unwrap_or("an output")
                ),
                [head.records.clone(), told.records.clone()].concat(),
            ),
        );
    }
}

pub(super) fn assess(view: &View<'_>, raised: &mut Raised) -> FunctionHealth {
    let all = outputs::described(&view.capture.records);
    let routes = vec![
        wayland_route(view, &all, raised),
        kde_device_route(view, &all, raised),
        wlr_route(view, &all, raised),
        dbus_route(view, &all, raised, &MUTTER_SERVICE),
        dbus_route(view, &all, raised, &KSCREEN_SERVICE),
        kde_protocol_route(view, raised),
    ];
    fractional_scale(&all, raised);

    // The three interfaces that change an output, and KDE's protocol: When
    // each was looked for and none is there, nothing here can resize. The
    // two routes before them only describe.
    let control = &routes[2..];
    if control.iter().all(|route| route.state == State::Absent) {
        let mut records = Vec::new();
        let mut dissectors = Vec::new();
        for statement in control.iter().flat_map(|route| &route.statements) {
            records.extend(&statement.records);
            dissectors.extend(statement.dissectors.iter().cloned());
        }
        records.sort_unstable();
        records.dedup();
        dissectors.sort_unstable();
        dissectors.dedup();
        raised.raise(
            "OUT-002",
            Statement {
                text: "no interface that changes an output was found: No \
                       zwlr_output_manager_v1, no kde_output_management_v2, and neither Mutter's \
                       nor KScreen's display configuration on the session bus"
                    .to_owned(),
                records,
                dissectors,
            },
        );
    }
    let statements = if view.ran("wayland-registry")
        && view.global("wp_fractional_scale_manager_v1").is_some()
    {
        vec![Statement::on_records(
            "the compositor advertises wp_fractional_scale_manager_v1: A surface is told its \
             scale as a fraction, which wl_output's whole number cannot carry",
            view.global("wp_fractional_scale_manager_v1")
                .into_iter()
                .collect(),
        )]
    } else {
        Vec::new()
    };
    FunctionHealth {
        function: Function::Outputs,
        name: Function::Outputs.label(),
        state: state_of_routes(&routes),
        statements,
        routes,
    }
}
