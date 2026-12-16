//! The health summary: what a capture shows about each function of the
//! desktop, built only from its records.
//!
//! This is an interpretation, and it follows three rules. A state is never
//! given without something in the capture under it: every statement carries
//! the indexes of the records it rests on, or names the dissector whose
//! outcome it reports. What was not looked at is said to be not examined, with
//! the reason, and is never counted as a fault. A value from the built-in
//! table is called assumed wherever it appears.
//!
//! Absent is a claim about the desktop, so it needs evidence that the thing
//! is not there. A service that is not running and that D-Bus can start on
//! demand was not looked at: It, and every route that depends on it, is not
//! examined, with the reason. Only a bus name that is neither owned nor
//! activatable, or one still unowned after the instrument asked for a start,
//! is absent.
//!
//! Capture and input each have more than one route, and which a desktop has is
//! its design: GNOME and KDE capture through the portal and `PipeWire` and
//! advertise no capture protocol. A route that is absent is therefore not a
//! fault while another is there. A route that was exercised and failed is.

use std::fmt::Write;

use serde::Serialize;

use super::eis_assumption::{self, AssumedLevel};
use super::findings::{self, Severity};
use super::frame_timing::{self, FrameProtocol};
use super::{audio_loop, cast_timing, desktop, eis_lifecycle, glass, injection, protocol_classes};
use crate::capture::{Capture, OutcomeStatus};
use crate::record::{Native, Record};
use crate::timing::OneClock;

/// What a capture shows about one function or one route.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum State {
    /// An observation shows it working.
    Working,
    /// The pieces are there, and nothing exercised them.
    Present,
    /// It was looked for and is not there.
    Absent,
    /// An observation shows a failure.
    Broken,
    /// No dissector looked. The statements say why.
    NotExamined,
    /// The route was tried and the instrument could not carry the attempt
    /// through: A buffer it had to make for the route was not made. It says
    /// nothing against the desktop, and no finding rests on it.
    TriedFailed,
    /// The only basis is the built-in table.
    Assumed,
}

impl State {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Present => "present",
            Self::Absent => "absent",
            Self::Broken => "broken",
            Self::NotExamined => "not examined",
            Self::TriedFailed => "tried and failed",
            Self::Assumed => "assumed",
        }
    }

    /// Whether the state came from looking at the machine.
    pub(crate) fn is_examined(self) -> bool {
        !matches!(self, Self::NotExamined | Self::Assumed)
    }

    /// How bad an examined state is, for the overall line.
    pub(crate) fn badness(self) -> u8 {
        match self {
            Self::Broken => 3,
            Self::Absent | Self::TriedFailed => 2,
            Self::Present => 1,
            Self::Working | Self::NotExamined | Self::Assumed => 0,
        }
    }
}

/// The functions, in the order the summary reports them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Function {
    Session,
    CompositorAndProtocols,
    Portal,
    Capture,
    Input,
    Clipboard,
    Audio,
    Outputs,
}

impl Function {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Session => "Session",
            Self::CompositorAndProtocols => "Compositor and protocols",
            Self::Portal => "Portal",
            Self::Capture => "Capture",
            Self::Input => "Input",
            Self::Clipboard => "Clipboard",
            Self::Audio => "Audio",
            Self::Outputs => "Outputs",
        }
    }

    /// The name in JSON and in a `JUnit` test case.
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::CompositorAndProtocols => "compositor_and_protocols",
            Self::Portal => "portal",
            Self::Capture => "capture",
            Self::Input => "input",
            Self::Clipboard => "clipboard",
            Self::Audio => "audio",
            Self::Outputs => "outputs",
        }
    }
}

/// One thing the summary says, with what in the capture it rests on.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Statement {
    pub text: String,
    /// Indexes into the capture's `records`, counted from zero.
    pub records: Vec<usize>,
    /// Dissectors whose listed outcome the statement reports.
    pub dissectors: Vec<String>,
}

impl Statement {
    fn on_records(text: impl Into<String>, records: Vec<usize>) -> Self {
        Self {
            text: text.into(),
            records,
            dissectors: Vec::new(),
        }
    }

    fn on_dissector(text: impl Into<String>, mechanism: &str) -> Self {
        Self {
            text: text.into(),
            records: Vec::new(),
            dissectors: vec![mechanism.to_owned()],
        }
    }

    /// A statement about the toolkit and not about the machine.
    fn of_the_tool(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            records: Vec::new(),
            dissectors: Vec::new(),
        }
    }
}

/// One way a function can be served on a desktop.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Route {
    #[serde(rename = "route")]
    pub id: &'static str,
    pub name: &'static str,
    pub state: State,
    /// False for a route no dissector reads yet. It is listed so that it is
    /// not forgotten, and it does not enter the function's state.
    pub has_dissector: bool,
    pub statements: Vec<Statement>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct FunctionHealth {
    pub function: Function,
    pub name: &'static str,
    pub state: State,
    pub statements: Vec<Statement>,
    pub routes: Vec<Route>,
}

/// One thing worth telling someone, from the catalog, as raised by a capture.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Finding {
    pub id: &'static str,
    pub severity: Severity,
    pub title: &'static str,
    /// What this capture shows, in one line.
    pub statement: String,
    pub records: Vec<usize>,
    pub dissectors: Vec<String>,
    /// Members of the capture header the finding rests on.
    pub header: Vec<&'static str>,
    pub explanation: &'static str,
    pub action: Option<&'static str>,
}

/// The worst state among the functions that were examined, and what was not.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Overall {
    /// Absent when no function was examined.
    pub state: Option<State>,
    pub examined: usize,
    pub not_examined: usize,
    pub assumed: usize,
}

/// Something that was looked for and that no function's state rests on.
///
/// It is listed so that a reader can see it, and it is neither a function nor
/// a route: It enters no state of a function, no overall state and no
/// finding.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct AlsoLookedFor {
    pub id: &'static str,
    pub name: &'static str,
    /// `present`, `absent` or `not_examined`, and never another state.
    pub state: State,
    pub statements: Vec<Statement>,
}

/// The name such lines go under where a function's key would stand.
pub(crate) const ALSO_LOOKED_FOR: &str = "also_looked_for";

#[derive(Debug, Clone, Serialize)]
pub(crate) struct HealthSummary {
    pub overall: Overall,
    pub functions: Vec<FunctionHealth>,
    /// Absent from a summary an older build wrote.
    pub also_looked_for: Vec<AlsoLookedFor>,
    pub findings: Vec<Finding>,
    /// The span the findings of the run (SOAK-001, SOAK-002) counted lengths
    /// in, when the summary was made with an animation capture beside it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_counted_within: Option<super::soak::Span>,
    /// What the capture's watch of its own session says of the run: The
    /// spans in which the session was locked or idle, and the idle
    /// inhibitors that were held. Absent for a capture with no such watch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_during_run: Option<super::session_state::SessionSeen>,
}

impl HealthSummary {
    /// Whether an examined function is broken, or absent when the caller
    /// counts that as failing too.
    pub(crate) fn fails(&self, absent_fails: bool) -> bool {
        self.functions
            .iter()
            .any(|f| f.state == State::Broken || (absent_fails && f.state == State::Absent))
    }
}

/// The findings raised while a capture is read.
#[derive(Default)]
struct Raised(Vec<Finding>);

impl Raised {
    fn raise(&mut self, id: &'static str, basis: Statement) {
        let Some(kind) = findings::kind(id) else {
            // An identifier that is not in the catalog is a mistake in this
            // file, and the tests hold every identifier used here to it.
            return;
        };
        self.0.push(Finding {
            id: kind.id,
            severity: kind.severity,
            title: kind.title,
            statement: basis.text,
            records: basis.records,
            dissectors: basis.dissectors,
            header: Vec::new(),
            explanation: kind.explanation,
            action: kind.action,
        });
    }
}

/// How a dissector fared, as far as a reader of the capture can tell.
enum Looked<'a> {
    Ran,
    /// It is listed and did not return records.
    FellShort {
        status: OutcomeStatus,
        detail: Option<&'a str>,
    },
    /// The capture does not list it: a command that runs one dissector, or a
    /// build without it.
    NotListed,
    /// The command's own time limit ended it, or ran out before its turn. It
    /// says nothing about the desktop, so it is never read as a failure: What
    /// the dissector would have looked at was not examined.
    CutShort,
}

/// A capture, with the ways the interpretation reads it.
struct View<'a> {
    capture: &'a Capture,
    /// The span outside which the findings of the run count no length: The
    /// time an animation that ran beside the capture was presenting.
    presenting: Option<&'a super::soak::Span>,
}

impl<'a> View<'a> {
    /// What the capture's watch says of its own session over the run.
    fn session(&self) -> super::session_state::SessionSeen {
        super::session_state::SessionSeen::of(
            &self.capture.records,
            self.capture.window.start.value_ns,
        )
    }

    fn of(&self, mechanism: &str) -> Vec<(usize, &'a Record)> {
        self.capture
            .records
            .iter()
            .enumerate()
            .filter(|(_, r)| r.mechanism_id == mechanism)
            .collect()
    }

    fn members(&self, mechanism: &str, member: &str) -> Vec<(usize, &'a Record)> {
        self.of(mechanism)
            .into_iter()
            .filter(|(_, r)| r.member == member)
            .collect()
    }

    fn indexes(&self, mechanism: &str) -> Vec<usize> {
        self.of(mechanism).into_iter().map(|(i, _)| i).collect()
    }

    fn indexes_of_member(&self, mechanism: &str, member: &str) -> Vec<usize> {
        self.members(mechanism, member)
            .into_iter()
            .map(|(i, _)| i)
            .collect()
    }

    fn looked(&self, mechanism: &str) -> Looked<'a> {
        match self.capture.dissector(mechanism) {
            Some(outcome) if outcome.status == OutcomeStatus::Ran => Looked::Ran,
            Some(outcome) if outcome.cut_short_by.is_some() => Looked::CutShort,
            Some(outcome) => Looked::FellShort {
                status: outcome.status,
                detail: outcome.detail.as_deref(),
            },
            // A capture written before every command listed its dissector
            // still holds that dissector's records.
            None if !self.of(mechanism).is_empty() => Looked::Ran,
            None => Looked::NotListed,
        }
    }

    fn ran(&self, mechanism: &str) -> bool {
        matches!(self.looked(mechanism), Looked::Ran)
    }

    /// Why a dissector's records are not there, as a statement.
    fn why_not(&self, mechanism: &str) -> Statement {
        let what = kind_of(mechanism);
        match self.looked(mechanism) {
            Looked::Ran => Statement::on_dissector(
                format!("the `{mechanism}` {what} ran and recorded nothing about this"),
                mechanism,
            ),
            Looked::NotListed => Statement::of_the_tool(format!(
                "the capture lists no `{mechanism}` {what}, so this was not looked at"
            )),
            Looked::CutShort => {
                let detail = self
                    .capture
                    .dissector(mechanism)
                    .and_then(|outcome| outcome.detail.as_deref())
                    .unwrap_or("the command's time limit ran out");
                Statement::on_dissector(
                    format!(
                        "the `{mechanism}` {what} did not finish, so this was not looked at: \
                         {detail}"
                    ),
                    mechanism,
                )
            }
            Looked::FellShort { status, detail } => {
                let how = match status {
                    OutcomeStatus::Skipped => "was skipped",
                    OutcomeStatus::NotAvailable => "was not available",
                    OutcomeStatus::Refused => "was refused",
                    OutcomeStatus::Failed => "failed",
                    OutcomeStatus::TimedOut => "timed out",
                    OutcomeStatus::Ran => "ran",
                };
                let detail = detail.map_or_else(String::new, |d| format!(": {d}"));
                Statement::on_dissector(
                    format!("the `{mechanism}` {what} {how}{detail}"),
                    mechanism,
                )
            }
        }
    }

    /// A session variable as the compositor identity dissector recorded it:
    /// its record, and its value when it was set.
    fn variable(&self, name: &str) -> Option<(usize, Option<&'a str>)> {
        self.members("compositor-identity", "environment_variable")
            .into_iter()
            .find(|(_, r)| text(r, "name") == Some(name))
            .map(|(index, r)| (index, text(r, "value")))
    }

    /// The compositor the version records name: the name the version method
    /// was selected under.
    fn compositor_named(&self) -> Option<(usize, &'a str)> {
        self.members("compositor-identity", "compositor_version")
            .into_iter()
            .find_map(|(index, r)| Some((index, text(r, "compositor")?)))
    }

    fn globals(&self) -> Vec<(usize, &'a str)> {
        self.members("wayland-registry", protocol_classes::GLOBAL_MEMBER)
            .into_iter()
            .filter_map(|(index, r)| Some((index, text(r, "interface")?)))
            .collect()
    }

    fn global(&self, interface: &str) -> Option<usize> {
        self.globals()
            .into_iter()
            .find(|(_, name)| *name == interface)
            .map(|(index, _)| index)
    }
}

/// The flag a record of a start names as the one that allowed it: The word
/// of `requested_by` that starts with two dashes. A record that names none,
/// which is what a build before `--wake-services` wrote for the portal, was
/// allowed by `--wake-portal`.
pub(crate) fn wake_flag(activation: &Record) -> &str {
    text(activation, "requested_by")
        .and_then(|by| by.split_whitespace().find(|word| word.starts_with("--")))
        .map_or("--wake-portal", |flag| {
            flag.trim_end_matches(|c: char| !c.is_ascii_alphanumeric())
        })
}

/// What the capture lists under a mechanism identifier: An injector or a
/// driver, which `dsido` runs and which change the machine, or a dissector,
/// which reads. The stream that plays the audio marker and the window that
/// animates the screen are drivers by their own names.
fn kind_of(mechanism: &str) -> &'static str {
    if mechanism.starts_with(injection::MECHANISM_PREFIX) {
        "injector"
    } else if mechanism.starts_with(DRIVER_PREFIX)
        || mechanism.starts_with(LOAD_PREFIX)
        || mechanism == INHIBIT_IDLE
        || mechanism == audio_loop::PLAY
        || mechanism == glass::ANIMATION
    {
        "driver"
    } else {
        "dissector"
    }
}

/// What the mechanism identifiers of `dsido`'s clipboard and output commands
/// start with.
const DRIVER_PREFIX: &str = "set-";

/// What the mechanism identifiers of `dsido`'s two loads start with.
const LOAD_PREFIX: &str = "load-";

/// The mechanism of `dsido session inhibit`.
const INHIBIT_IDLE: &str = "inhibit-idle";

fn text<'a>(record: &'a Record, key: &str) -> Option<&'a str> {
    record.field(key).and_then(Native::as_str)
}

fn flag(record: &Record, key: &str) -> bool {
    matches!(record.field(key), Some(Native::Bool(true)))
}

// ── Session ─────────────────────────────────────────────────────────────────

/// The session types logind gives a session that has a display.
const GRAPHICAL_TYPES: [&str; 3] = ["wayland", "x11", "mir"];

struct LoginSession<'a> {
    index: usize,
    id: &'a str,
    kind: &'a str,
    /// Nothing when the property was not read.
    state: Option<&'a str>,
    active: Option<bool>,
    locked: Option<bool>,
}

/// A boolean property as recorded: nothing when it was not read.
fn tristate(record: &Record, key: &str) -> Option<bool> {
    match record.field(key) {
        Some(Native::Bool(value)) => Some(*value),
        _ => None,
    }
}

/// The properties of a logind session that this summary reads.
const SESSION_PROPERTIES: [&str; 5] = ["class", "type", "active", "state", "locked_hint"];

/// What logind's records hold about graphical sessions.
struct LoginSessions<'a> {
    graphical: Vec<LoginSession<'a>>,
    /// Sessions whose class or type was not read, so that nothing says whether
    /// they are graphical.
    unclassified: Vec<usize>,
    /// Every property that was recorded as not read: the record, the session
    /// and the property.
    unread: Vec<(usize, &'a str, &'static str)>,
}

impl LoginSessions<'_> {
    /// Whether every session's being in the foreground is known.
    fn foreground_is_known(&self) -> bool {
        self.unclassified.is_empty() && self.graphical.iter().all(|s| s.active.is_some())
    }
}

fn login_sessions<'a>(view: &View<'a>) -> LoginSessions<'a> {
    let mut found = LoginSessions {
        graphical: Vec::new(),
        unclassified: Vec::new(),
        unread: Vec::new(),
    };
    for (index, record) in view.members("logind", "session_state") {
        let id = text(record, "session_id").unwrap_or("?");
        let not_read = |key: &str| {
            record
                .field(key)
                .is_some_and(|value| value.why_not_read().is_some())
        };
        found.unread.extend(
            SESSION_PROPERTIES
                .into_iter()
                .filter(|key| not_read(key))
                .map(|key| (index, id, key)),
        );
        if not_read("class") || not_read("type") {
            found.unclassified.push(index);
            continue;
        }
        if text(record, "class") != Some("user") {
            continue;
        }
        let Some(kind) = text(record, "type").filter(|kind| GRAPHICAL_TYPES.contains(kind)) else {
            continue;
        };
        found.graphical.push(LoginSession {
            index,
            id,
            kind,
            state: text(record, "state"),
            active: tristate(record, "active"),
            locked: tristate(record, "locked_hint"),
        });
    }
    found
}

fn session_statement(session: &LoginSession<'_>) -> Statement {
    let foreground = match session.active {
        Some(true) => "in the foreground",
        Some(false) => "not in the foreground",
        None => "whether it is in the foreground was not read",
    };
    let locked = match session.locked {
        Some(true) => ", locked",
        Some(false) => "",
        None => ", whether it is locked was not read",
    };
    Statement::on_records(
        format!(
            "logind: session {} is type {}, state {}, {foreground}{locked}",
            session.id,
            session.kind,
            session
                .state
                .map_or_else(|| "not read".to_owned(), |state| format!("`{state}`")),
        ),
        vec![session.index],
    )
}

fn logind_statements(
    view: &View<'_>,
    sessions: &LoginSessions<'_>,
    raised: &mut Raised,
) -> Vec<Statement> {
    if !view.ran("logind") {
        return vec![view.why_not("logind")];
    }
    let mut statements: Vec<Statement> = sessions.graphical.iter().map(session_statement).collect();
    if sessions.graphical.is_empty() && sessions.unclassified.is_empty() {
        statements.push(Statement {
            text: "logind lists no graphical session of a user".to_owned(),
            records: view.indexes("logind"),
            dissectors: vec!["logind".to_owned()],
        });
    }
    if !sessions.unread.is_empty() {
        let which: Vec<String> = sessions
            .unread
            .iter()
            .map(|(_, id, property)| format!("{property} of session {id}"))
            .collect();
        let mut records: Vec<usize> = sessions.unread.iter().map(|(index, ..)| *index).collect();
        records.dedup();
        let unread = Statement::on_records(
            format!("logind did not let these be read: {}", which.join(", ")),
            records,
        );
        raised.raise("SES-004", unread.clone());
        statements.push(unread);
    }

    let locked: Vec<&LoginSession<'_>> = sessions
        .graphical
        .iter()
        .filter(|s| s.locked == Some(true))
        .collect();
    if !locked.is_empty() {
        let ids: Vec<&str> = locked.iter().map(|s| s.id).collect();
        raised.raise(
            "SES-002",
            Statement::on_records(
                format!("logind reports session {} as locked", ids.join(", ")),
                locked.iter().map(|s| s.index).collect(),
            ),
        );
    }
    // "None is active" is only said when every session's state was read.
    if sessions.foreground_is_known() && !sessions.graphical.iter().any(|s| s.active == Some(true))
    {
        raised.raise(
            "SES-003",
            Statement {
                text: format!(
                    "logind lists {} graphical session(s) and none is active",
                    sessions.graphical.len()
                ),
                records: view.indexes("logind"),
                dissectors: vec!["logind".to_owned()],
            },
        );
    }
    statements
}

fn assess_session(view: &View<'_>, raised: &mut Raised) -> FunctionHealth {
    let session_type = view.variable("XDG_SESSION_TYPE");
    let sessions = login_sessions(view);
    let mut statements = Vec::new();

    match session_type {
        Some((index, value)) => {
            let said = value.map_or_else(
                || "XDG_SESSION_TYPE is not set".to_owned(),
                |v| format!("XDG_SESSION_TYPE is `{v}`"),
            );
            if value != Some("wayland") {
                raised.raise("SES-001", Statement::on_records(said.clone(), vec![index]));
            }
            statements.push(Statement::on_records(said, vec![index]));
        }
        None => statements.push(view.why_not("compositor-identity")),
    }
    statements.extend(logind_statements(view, &sessions, raised));

    let wayland_active = sessions
        .graphical
        .iter()
        .any(|s| s.kind == "wayland" && s.active == Some(true));
    let wayland_listed = sessions.graphical.iter().any(|s| s.kind == "wayland");
    // The variable is the type of the session the instrument's own process
    // is in. Started from a console or a remote shell it says `tty`, which is
    // a fact about where the instrument ran and none about the desktop: What
    // sessions the machine has is logind's to say.
    let state = match session_type {
        Some((_, Some("wayland"))) if wayland_active => State::Working,
        Some((_, Some("wayland"))) => State::Present,
        _ if !view.ran("logind") => State::NotExamined,
        _ if wayland_active => State::Working,
        _ if wayland_listed => State::Present,
        // A session whose type was not read may be the Wayland one.
        _ if !sessions.unclassified.is_empty() => State::NotExamined,
        _ => State::Absent,
    };
    if let Some((index, Some(other))) = session_type
        && other != "wayland"
        && state != State::Absent
    {
        statements.push(Statement::on_records(
            format!(
                "the instrument's own process was in a `{other}` session, so the state here is \
                 what logind lists and not what the instrument was part of"
            ),
            vec![index],
        ));
    }

    FunctionHealth {
        function: Function::Session,
        name: Function::Session.label(),
        state,
        statements,
        routes: Vec::new(),
    }
}

// ── Compositor and protocols ────────────────────────────────────────────────

/// What the identity records say about the compositor, and the version
/// commands that gave no answer.
fn identity_statements(view: &View<'_>, raised: &mut Raised) -> Vec<Statement> {
    let mut statements = Vec::new();
    for (index, record) in view.members("compositor-identity", "compositor_process") {
        if let Some(name) = text(record, "name") {
            statements.push(Statement::on_records(
                format!("the process on the Wayland socket is `{name}`"),
                vec![index],
            ));
        }
    }
    for (index, record) in view.members("compositor-identity", "compositor_version") {
        let Some(command) = text(record, "command") else {
            let reason = record
                .field("raw_output")
                .and_then(Native::why_not_read)
                .unwrap_or("no reason was recorded");
            statements.push(Statement::on_records(
                format!("no compositor version was read: {reason}"),
                vec![index],
            ));
            continue;
        };
        match record.field("raw_output") {
            Some(output) if output.why_not_read().is_none() => {
                let said = desktop::stated_version(&output.to_text()).unwrap_or_else(|| {
                    "an answer that states no version in a form this build reads; the record \
                     holds it whole"
                        .to_owned()
                });
                statements.push(Statement::on_records(
                    format!("`{command}` answered: {said}"),
                    vec![index],
                ));
            }
            unread => {
                let reason = unread
                    .and_then(Native::why_not_read)
                    .unwrap_or("no output was recorded");
                raised.raise(
                    "ENV-001",
                    Statement::on_records(
                        format!("`{command}` gave no answer: {reason}"),
                        vec![index],
                    ),
                );
            }
        }
    }
    statements
}

fn assess_compositor(view: &View<'_>, raised: &mut Raised) -> FunctionHealth {
    let display = view.variable("WAYLAND_DISPLAY");
    let mut statements = Vec::new();
    if let Some((index, value)) = display {
        statements.push(Statement::on_records(
            value.map_or_else(
                || "WAYLAND_DISPLAY is not set".to_owned(),
                |v| format!("WAYLAND_DISPLAY is `{v}`"),
            ),
            vec![index],
        ));
    }

    let registry = "wayland-registry";
    let state = match view.looked(registry) {
        Looked::Ran => {
            let globals = view.globals();
            statements.push(Statement {
                text: format!(
                    "the compositor answered the registry with {} globals",
                    globals.len()
                ),
                records: globals.iter().map(|(index, _)| *index).collect(),
                dissectors: vec![registry.to_owned()],
            });
            State::Working
        }
        Looked::FellShort {
            status: OutcomeStatus::NotAvailable,
            ..
        } => {
            let reason = view.why_not(registry);
            match display {
                Some((index, Some(value))) => raised.raise(
                    "WL-003",
                    Statement {
                        text: format!(
                            "WAYLAND_DISPLAY is `{value}`, and no display socket was found"
                        ),
                        records: vec![index],
                        dissectors: vec![registry.to_owned()],
                    },
                ),
                Some((index, None)) => raised.raise(
                    "WL-001",
                    Statement {
                        text: "WAYLAND_DISPLAY is not set, and no registry was read".to_owned(),
                        records: vec![index],
                        dissectors: vec![registry.to_owned()],
                    },
                ),
                None => {}
            }
            statements.push(reason);
            // A variable that was not set left the instrument with no
            // display to ask, which says nothing about the desktop. One that
            // names a socket nobody listens on is a display that is not
            // there.
            match display {
                Some((index, None)) => {
                    statements.push(display_not_named(index));
                    State::NotExamined
                }
                _ => State::Absent,
            }
        }
        Looked::FellShort { .. } => {
            let reason = view.why_not(registry);
            raised.raise("WL-002", reason.clone());
            statements.push(reason);
            State::Broken
        }
        Looked::NotListed | Looked::CutShort => {
            statements.push(view.why_not(registry));
            match display {
                Some((index, None)) => {
                    raised.raise(
                        "WL-001",
                        Statement::on_records(
                            "WAYLAND_DISPLAY is not set, and no registry was read",
                            vec![index],
                        ),
                    );
                    statements.push(display_not_named(index));
                    State::NotExamined
                }
                Some((_, Some(_))) => State::Present,
                None => State::NotExamined,
            }
        }
    };
    statements.extend(identity_statements(view, raised));

    FunctionHealth {
        function: Function::CompositorAndProtocols,
        name: Function::CompositorAndProtocols.label(),
        state,
        statements,
        routes: Vec::new(),
    }
}

/// Why nothing that goes through the Wayland display was looked at, when
/// the variable that names the display was not set where the capture was
/// taken. It is the instrument that had no display to ask: A compositor may
/// well be running, as it is when the capture is taken over a remote shell.
const DISPLAY_NOT_NAMED: &str =
    "not examined: WAYLAND_DISPLAY was not set in the instrument's environment";

fn display_not_named(variable_record: usize) -> Statement {
    Statement::on_records(
        format!("{DISPLAY_NOT_NAMED}, so no compositor was asked anything"),
        vec![variable_record],
    )
}

/// What the capture shows of a session with no Wayland display to ask.
enum NoDisplay {
    /// `WAYLAND_DISPLAY` was not set where the capture was taken, so the
    /// instrument did not look. The record is the variable's.
    NotNamed(usize),
    /// The variable named a display and no socket was found for it.
    NoSocket(usize),
}

/// Whether the capture shows that no Wayland display could be asked, and
/// which of the two ways.
fn no_wayland_display(view: &View<'_>) -> Option<NoDisplay> {
    let not_available = matches!(
        view.looked("wayland-registry"),
        Looked::FellShort {
            status: OutcomeStatus::NotAvailable,
            ..
        }
    );
    match view.variable("WAYLAND_DISPLAY") {
        Some((index, None)) if not_available || !view.ran("wayland-registry") => {
            Some(NoDisplay::NotNamed(index))
        }
        Some((index, Some(_))) if not_available => Some(NoDisplay::NoSocket(index)),
        _ => None,
    }
}

// ── Portal ──────────────────────────────────────────────────────────────────

const REMOTE_DESKTOP: &str = "org.freedesktop.portal.RemoteDesktop";
const SCREEN_CAST: &str = "org.freedesktop.portal.ScreenCast";
const INPUT_CAPTURE: &str = "org.freedesktop.portal.InputCapture";

/// `ConnectToEIS` was added in this version of the `RemoteDesktop` interface.
const CONNECT_TO_EIS_SINCE: u64 = 2;

struct PortalInterface<'a> {
    index: usize,
    name: &'a str,
    version: Option<u64>,
}

/// What the portal records hold, read once for the three functions that use
/// them.
struct PortalFacts<'a> {
    ran: bool,
    /// The frontend record, and whether its name has an owner. When the
    /// instrument started the portal there are two, and this is the later
    /// one: the state the other portal records describe.
    frontend: Option<(usize, bool)>,
    /// The instrument's own start of the portal, when it made one: the record
    /// of how the frontend was found, and the record of the request.
    woken: Option<(usize, usize, &'a Record)>,
    /// The record that says the introspection could not be read.
    unread: Option<(usize, &'a Record)>,
    interfaces: Vec<PortalInterface<'a>>,
    /// The frontend record as the capture first found it.
    first_frontend: Option<usize>,
    /// How a frontend whose name has no owner stands. Read only when
    /// `frontend` says there is none.
    unowned: Unowned,
}

/// Why a route through a portal that is not running was not examined. The
/// same words on every route, so that a reader finds them alike.
const PORTAL_IDLE: &str =
    "not running; D-Bus can start it on demand; `--wake-portal` has dsisee do so";

/// How a portal frontend whose name has no owner stands, from the record of
/// whether the bus lists the name as activatable and from the instrument's
/// own start, when it asked for one.
enum Unowned {
    /// The bus lists the name as activatable and nothing had called it.
    Idle,
    /// The bus does not list the name: Nothing would start the portal.
    NotStartable,
    /// The instrument asked D-Bus to start it and the name still has no
    /// owner.
    StartFailed,
    /// The capture does not hold whether the bus could start it, with the
    /// reason.
    NotKnown(String),
}

impl<'a> PortalFacts<'a> {
    fn read(view: &View<'a>) -> Self {
        let frontends = view.members("portal", "frontend");
        let frontend = frontends
            .last()
            .map(|(index, r)| (*index, flag(r, "has_owner")));
        let woken = view
            .members("portal", "frontend_activation")
            .first()
            .zip(frontends.first())
            .map(|((request, record), (found, _))| (*found, *request, *record));
        let interfaces = view
            .members("portal", "interface")
            .into_iter()
            .filter_map(|(index, r)| {
                Some(PortalInterface {
                    index,
                    name: text(r, "interface")?,
                    version: r.field("version").and_then(Native::as_u64),
                })
            })
            .collect();
        let unowned = if woken.is_some() {
            Unowned::StartFailed
        } else {
            match frontends.first().and_then(|(_, r)| r.field("activatable")) {
                Some(Native::Bool(true)) => Unowned::Idle,
                Some(Native::Bool(false)) => Unowned::NotStartable,
                Some(unread) => Unowned::NotKnown(
                    unread
                        .why_not_read()
                        .unwrap_or("the record holds no answer")
                        .to_owned(),
                ),
                // A capture of a build that recorded only that the name had
                // no owner.
                None => Unowned::NotKnown("the capture does not hold it".to_owned()),
            }
        };
        Self {
            ran: view.ran("portal"),
            frontend,
            woken,
            unread: view.members("portal", "interfaces").first().copied(),
            interfaces,
            first_frontend: frontends.first().map(|(index, _)| *index),
            unowned,
        }
    }

    fn running(&self) -> bool {
        matches!(self.frontend, Some((_, true)))
    }

    /// Whether the portal dissector ran and found the name without an owner.
    fn found_not_running(&self) -> bool {
        self.ran && matches!(self.frontend, Some((_, false)))
    }

    /// What a route through the portal is when the frontend's name has no
    /// owner, with the statement that says why. `absent` is a claim about
    /// the desktop, so it is given only where the records show that nothing
    /// would start the portal: The bus does not list the name as
    /// activatable, or the instrument asked for a start and the name still
    /// has no owner. A portal the bus can start is one nobody has called
    /// yet, and what it would export was not looked at.
    fn not_running(&self) -> (State, Statement) {
        let mut records: Vec<usize> = self
            .first_frontend
            .into_iter()
            .chain(self.woken.map(|(_, request, _)| request))
            .chain(self.frontend.map(|(index, _)| index))
            .collect();
        records.dedup();
        let (state, text) = match &self.unowned {
            Unowned::StartFailed => (
                State::Absent,
                "the portal frontend is not running, and the start the instrument asked D-Bus \
                 for left its name without an owner"
                    .to_owned(),
            ),
            Unowned::NotStartable => (
                State::Absent,
                "the portal frontend is not running, and D-Bus does not list its name among \
                 those it can start a program for"
                    .to_owned(),
            ),
            Unowned::Idle => (
                State::NotExamined,
                format!("the portal frontend is {PORTAL_IDLE}"),
            ),
            Unowned::NotKnown(why) => (
                State::NotExamined,
                format!(
                    "the portal frontend is not running, and whether D-Bus can start it is not \
                     known ({why}), so what it would export was not looked at"
                ),
            ),
        };
        (state, Statement::on_records(text, records))
    }

    /// That the instrument started the portal, and how long the bus took to
    /// answer. A capture in which the portal is up because the instrument
    /// woke it says so wherever the portal's state is given.
    fn woken_statement(&self) -> Option<Statement> {
        let (found, request, record) = self.woken?;
        let took = record
            .stamp("answered")
            .zip(record.stamp("requested"))
            .and_then(|(end, start)| end.value_ns.checked_sub(start.value_ns))
            .map_or_else(String::new, |ns| {
                format!(" after {:.1} ms", ns as f64 / 1e6)
            });
        let text = match record.field("result") {
            Some(result) if result.why_not_read().is_none() => format!(
                "the portal was not running when the capture began; the instrument woke it by \
                 asking D-Bus to start it (`{}`), and D-Bus answered `{}`{took}",
                wake_flag(record),
                result.to_text()
            ),
            unread => format!(
                "the portal was not running when the capture began; the instrument asked D-Bus \
                 to start it (`{}`), and that failed{took}: {}",
                wake_flag(record),
                unread
                    .and_then(Native::why_not_read)
                    .unwrap_or("no reason was recorded")
            ),
        };
        Some(Statement::on_records(text, vec![found, request]))
    }

    fn interface(&self, name: &str) -> Option<&PortalInterface<'a>> {
        self.interfaces.iter().find(|i| i.name == name)
    }

    /// The records an absence rests on: every interface that was read.
    fn interface_indexes(&self) -> Vec<usize> {
        self.frontend
            .iter()
            .map(|(index, _)| *index)
            .chain(self.interfaces.iter().map(|i| i.index))
            .collect()
    }
}

/// The dissectors that open a portal session, and so have to call the portal:
/// Each writes how it found the portal before its first call.
const SESSION_DISSECTORS: [&str; 4] = [
    "eis",
    cast_timing::MECHANISM_ID,
    INJECT_EIS,
    INPUT_CAPTURE_MECHANISM,
];

/// A portal that a session dissector found not running and had D-Bus start.
/// It is said wherever the portal's state is given, so that a portal the
/// instrument started is never read as one that was found running.
fn started_for_a_session(view: &View<'_>, raised: &mut Raised) -> Vec<Statement> {
    let mut statements = Vec::new();
    for mechanism in SESSION_DISSECTORS {
        for (index, record) in view.members(mechanism, "frontend_before") {
            if !flag(record, "start_requested") {
                continue;
            }
            let took = record
                .stamp("answered")
                .zip(record.stamp("requested"))
                .and_then(|(end, start)| end.value_ns.checked_sub(start.value_ns))
                .map_or_else(String::new, |ns| {
                    format!(" after {:.1} ms", ns as f64 / 1e6)
                });
            let answer = match record.field("result") {
                Some(result) if result.why_not_read().is_none() => {
                    format!("D-Bus answered `{}`{took}", result.to_text())
                }
                unread => format!(
                    "that failed{took}: {}",
                    unread
                        .and_then(Native::why_not_read)
                        .unwrap_or("no reason was recorded")
                ),
            };
            let started = Statement::on_records(
                format!(
                    "the portal was not running before the `{mechanism}` {what}'s first call; \
                     the {what} has to call it, so it asked D-Bus to start it, and {answer}",
                    what = kind_of(mechanism)
                ),
                vec![index],
            );
            raised.raise("PORTAL-007", started.clone());
            statements.push(started);
        }
    }
    statements
}

/// Descriptor files whose `UseIn` names none of the desktops this session
/// names.
fn descriptors_for_other_desktops(view: &View<'_>, raised: &mut Raised) {
    let Some((variable_index, Some(recorded))) = view.variable("XDG_CURRENT_DESKTOP") else {
        return;
    };
    let current: Vec<String> = recorded.split(':').map(str::to_ascii_lowercase).collect();
    let mut records = vec![variable_index];
    let mut names = Vec::new();
    for (index, record) in view.members("portal", "backend") {
        let Some(use_in) = record.field("UseIn").and_then(Native::as_list) else {
            continue;
        };
        let meant_for: Vec<String> = use_in
            .iter()
            .filter_map(Native::as_str)
            .map(str::to_ascii_lowercase)
            .collect();
        if meant_for.is_empty() || meant_for.iter().any(|d| current.contains(d)) {
            continue;
        }
        records.push(index);
        let file = text(record, "path")
            .and_then(|path| path.rsplit('/').next())
            .unwrap_or("a descriptor");
        names.push(format!("{file} (UseIn {})", meant_for.join(", ")));
    }
    if !names.is_empty() {
        raised.raise(
            "PORTAL-005",
            Statement::on_records(
                format!(
                    "XDG_CURRENT_DESKTOP is `{recorded}`, and these descriptors are for other \
                     desktops: {}",
                    names.join("; ")
                ),
                records,
            ),
        );
    }
}

fn portal_interface_statements(
    view: &View<'_>,
    portal: &PortalFacts<'_>,
    raised: &mut Raised,
) -> Vec<Statement> {
    let mut statements = Vec::new();
    for (wanted, missing) in [
        (REMOTE_DESKTOP, Some("PORTAL-002")),
        (SCREEN_CAST, Some("PORTAL-004")),
        (INPUT_CAPTURE, None),
    ] {
        let short = wanted.rsplit('.').next().unwrap_or(wanted);
        if let Some(found) = portal.interface(wanted) {
            statements.push(Statement::on_records(
                found.version.map_or_else(
                    || format!("{short} is exported; its version was not read"),
                    |v| format!("{short} is exported, version {v}"),
                ),
                vec![found.index],
            ));
        } else {
            let absence = Statement::on_records(
                format!(
                    "{short} is not among the {} interfaces the portal exports",
                    portal.interfaces.len()
                ),
                portal.interface_indexes(),
            );
            if let Some(id) = missing {
                raised.raise(id, absence.clone());
            }
            statements.push(absence);
        }
    }
    if let Some(found) = portal.interface(REMOTE_DESKTOP)
        && let Some(version) = found.version.filter(|v| *v < CONNECT_TO_EIS_SINCE)
    {
        raised.raise(
            "PORTAL-003",
            Statement::on_records(
                format!(
                    "RemoteDesktop is version {version}, and ConnectToEIS needs version \
                     {CONNECT_TO_EIS_SINCE}"
                ),
                vec![found.index],
            ),
        );
    }

    let bus_backends: Vec<(usize, &str)> = view
        .members("portal", "backend")
        .into_iter()
        .filter(|(_, r)| text(r, "source") == Some("bus_name"))
        .filter_map(|(index, r)| Some((index, text(r, "bus_name")?)))
        .collect();
    if !bus_backends.is_empty() {
        statements.push(Statement::on_records(
            format!(
                "backends running, by bus name: {}",
                bus_backends
                    .iter()
                    .map(|(_, name)| *name)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            bus_backends.iter().map(|(index, _)| *index).collect(),
        ));
    }
    statements
}

/// The portal function when the frontend's name has no owner: Absent, and a
/// problem, only where the records show that nothing would start it.
fn unowned_frontend(
    portal: &PortalFacts<'_>,
    index: usize,
    raised: &mut Raised,
    statements: &mut Vec<Statement>,
) -> State {
    let (state, finding, text) = match &portal.unowned {
        Unowned::StartFailed => (
            State::Absent,
            Some("PORTAL-001"),
            "org.freedesktop.portal.Desktop still has no owner on the session bus".to_owned(),
        ),
        Unowned::NotStartable => (
            State::Absent,
            Some("PORTAL-001"),
            "org.freedesktop.portal.Desktop has no owner on the session bus, and D-Bus does \
             not list it among the names it can start a program for: Nothing here would \
             start a portal"
                .to_owned(),
        ),
        Unowned::Idle => (
            State::NotExamined,
            Some("PORTAL-008"),
            format!(
                "org.freedesktop.portal.Desktop has no owner on the session bus, and D-Bus \
                 lists it as activatable: The portal is normally started on demand, and \
                 nothing had started it. It is {PORTAL_IDLE} (`--wake-services` does too)"
            ),
        ),
        Unowned::NotKnown(why) => (
            State::NotExamined,
            None,
            format!(
                "org.freedesktop.portal.Desktop has no owner on the session bus, and \
                 whether D-Bus can start it is not known ({why}): The portal may be one \
                 nobody has called yet, or may not be there (`--wake-portal` has dsisee \
                 ask D-Bus to start it)"
            ),
        ),
    };
    let unowned = Statement::on_records(text, vec![index]);
    if let Some(id) = finding {
        raised.raise(id, unowned.clone());
    }
    statements.push(unowned);
    state
}

/// The portal calls a session dissector made, as the portal function's
/// statements, for a capture that lists no `portal` dissector. Each is the
/// session's own record of what it asked the portal and how long the portal
/// took; none says which interfaces the frontend exports beyond the version
/// the session read. `None` when no session dissector made a call, which
/// leaves the portal not examined.
fn portal_from_sessions(view: &View<'_>, statements: &mut Vec<Statement>) -> Option<State> {
    let mut made_calls = false;
    let mut answered = false;
    for (mechanism, session) in [
        ("eis", "RemoteDesktop"),
        (cast_timing::MECHANISM_ID, "ScreenCast"),
        (INJECT_EIS, "RemoteDesktop"),
        (INPUT_CAPTURE_MECHANISM, "InputCapture"),
    ] {
        let steps: Vec<(usize, &Record)> = view
            .of(mechanism)
            .into_iter()
            .filter(|(_, r)| r.member.starts_with("portal_"))
            .collect();
        if steps.is_empty() {
            continue;
        }
        made_calls = true;
        // A session that ended in a fault shows the calls it made, and the
        // last of them may be the one the portal refused.
        let faulted = !view.members(mechanism, "session_fault").is_empty();
        answered |= !faulted;
        let timed: Vec<String> = steps
            .iter()
            .map(|(_, r)| {
                let name = r.member.strip_prefix("portal_").unwrap_or(&r.member);
                match r
                    .stamp("phase_end")
                    .zip(r.stamp("phase_start"))
                    .and_then(|(end, start)| end.value_ns.checked_sub(start.value_ns))
                {
                    Some(ns) => format!("{name} {:.1} ms", ns as f64 / 1e6),
                    None => name.to_owned(),
                }
            })
            .collect();
        statements.push(Statement::on_records(
            format!(
                "the portal frontend {} {} call(s) of the `{mechanism}` {}'s {session} session \
                 ({}); the capture lists no `portal` dissector, so the interfaces it exports \
                 were not read",
                if faulted {
                    "was called for"
                } else {
                    "answered"
                },
                steps.len(),
                kind_of(mechanism),
                timed.join(", ")
            ),
            steps.iter().map(|(index, _)| *index).collect(),
        ));
        for (index, record) in view.of(mechanism) {
            if record.member.ends_with("_version")
                && let Some(version) = record.field("version").and_then(Native::as_u64)
            {
                statements.push(Statement::on_records(
                    format!("{session} is exported, version {version}"),
                    vec![index],
                ));
            }
            if record.member == "session_fault" {
                let kind = text(record, "kind").unwrap_or("failed").replace('_', " ");
                statements.push(Statement::on_records(
                    format!(
                        "the {session} session ended in a fault ({kind}): {}",
                        text(record, "message").unwrap_or("no message was recorded")
                    ),
                    vec![index],
                ));
            }
        }
    }
    made_calls.then_some(if answered {
        State::Working
    } else {
        State::NotExamined
    })
}

fn assess_portal(view: &View<'_>, portal: &PortalFacts<'_>, raised: &mut Raised) -> FunctionHealth {
    let mut statements = Vec::new();
    if portal.ran
        && let Some(woken) = portal.woken_statement()
    {
        statements.push(woken);
    }
    statements.extend(started_for_a_session(view, raised));
    let state = if !portal.ran {
        // A capture of one command that opens a portal session (`capture
        // observe`, `eis probe`) lists no `portal` dissector, and still
        // holds every call it made to the portal and the portal's answers.
        if let Some(state) = portal_from_sessions(view, &mut statements) {
            state
        } else {
            statements.push(view.why_not("portal"));
            State::NotExamined
        }
    } else if let Some((index, false)) = portal.frontend {
        unowned_frontend(portal, index, raised, &mut statements)
    } else if let Some((index, record)) = portal.unread {
        let reason = record
            .payload
            .why_not_read()
            .unwrap_or("no reason was recorded");
        let failure = Statement::on_records(
            format!("the frontend owns its name and its interfaces could not be read: {reason}"),
            portal
                .frontend
                .iter()
                .map(|(i, _)| *i)
                .chain([index])
                .collect(),
        );
        raised.raise("PORTAL-006", failure.clone());
        statements.push(failure);
        State::Broken
    } else if let Some((index, true)) = portal.frontend {
        statements.push(Statement::on_records(
            format!(
                "the frontend is running and exports {} interfaces",
                portal.interfaces.len()
            ),
            vec![index],
        ));
        statements.extend(portal_interface_statements(view, portal, raised));
        descriptors_for_other_desktops(view, raised);

        // The libei and screen cast dissectors each go through a portal
        // session, so their steps are the portal being exercised.
        let mut exercised = false;
        for (mechanism, session) in [
            ("eis", "RemoteDesktop"),
            (cast_timing::MECHANISM_ID, "ScreenCast"),
            (INJECT_EIS, "RemoteDesktop"),
            (INPUT_CAPTURE_MECHANISM, "InputCapture"),
        ] {
            let steps: Vec<usize> = view
                .of(mechanism)
                .into_iter()
                .filter(|(_, r)| r.member.starts_with("portal_"))
                .map(|(index, _)| index)
                .collect();
            if !steps.is_empty() {
                statements.push(Statement::on_records(
                    format!("a {session} session was created and started through it"),
                    steps,
                ));
                exercised = true;
            }
        }
        if exercised {
            State::Working
        } else {
            State::Present
        }
    } else {
        statements.push(Statement::on_dissector(
            "the `portal` dissector ran and recorded no frontend",
            "portal",
        ));
        State::NotExamined
    };

    FunctionHealth {
        function: Function::Portal,
        name: Function::Portal.label(),
        state,
        statements,
        routes: Vec::new(),
    }
}

// ── Routes ──────────────────────────────────────────────────────────────────

/// A function's state from its routes. A route that was exercised and failed
/// makes the function broken. Otherwise the best route decides, so that a
/// route a desktop does not have is no fault while another is there. A route
/// that was not looked at keeps the function from being called absent.
fn state_of_routes(routes: &[Route]) -> State {
    let counted: Vec<State> = routes
        .iter()
        .filter(|r| r.has_dissector)
        .map(|r| r.state)
        .collect();
    let any = |state: State| counted.contains(&state);
    if any(State::Broken) {
        State::Broken
    } else if any(State::Working) {
        State::Working
    } else if any(State::Present) {
        State::Present
    } else if any(State::TriedFailed) {
        State::TriedFailed
    } else if !counted.is_empty() && counted.iter().all(|s| *s == State::Absent) {
        State::Absent
    } else if any(State::Assumed) {
        State::Assumed
    } else {
        State::NotExamined
    }
}

fn all_counted_routes_absent(routes: &[Route]) -> bool {
    let mut counted = routes.iter().filter(|r| r.has_dissector).peekable();
    counted.peek().is_some() && counted.all(|r| r.state == State::Absent)
}

/// The evidence that a set of routes is absent: everything their statements
/// rest on.
fn basis_of_routes(text: String, routes: &[Route]) -> Statement {
    let mut records: Vec<usize> = Vec::new();
    let mut dissectors: Vec<String> = Vec::new();
    for statement in routes
        .iter()
        .filter(|r| r.has_dissector)
        .flat_map(|r| &r.statements)
    {
        records.extend(&statement.records);
        dissectors.extend(statement.dissectors.iter().cloned());
    }
    records.sort_unstable();
    records.dedup();
    dissectors.sort_unstable();
    dissectors.dedup();
    Statement {
        text,
        records,
        dissectors,
    }
}

/// A route that needs Wayland globals: present when every one of `needs` is
/// advertised, absent when the registry was read and one is not.
fn registry_route(view: &View<'_>, needs: &[&str]) -> (State, Vec<Statement>) {
    if !view.ran("wayland-registry") {
        return match no_wayland_display(view) {
            Some(NoDisplay::NoSocket(index)) => (
                State::Absent,
                vec![Statement::on_records(
                    "this session has no Wayland display, so no Wayland protocol is offered",
                    vec![index],
                )],
            ),
            Some(NoDisplay::NotNamed(index)) => (
                State::NotExamined,
                vec![Statement::on_records(
                    format!("{DISPLAY_NOT_NAMED}, so no Wayland protocol was looked for"),
                    vec![index],
                )],
            ),
            None => (State::NotExamined, vec![view.why_not("wayland-registry")]),
        };
    }
    let found: Vec<(&str, Option<usize>)> = needs
        .iter()
        .map(|interface| (*interface, view.global(interface)))
        .collect();
    let advertised: Vec<&(&str, Option<usize>)> =
        found.iter().filter(|(_, index)| index.is_some()).collect();
    let missing: Vec<&str> = found
        .iter()
        .filter(|(_, index)| index.is_none())
        .map(|(interface, _)| *interface)
        .collect();

    let mut statements = Vec::new();
    if !advertised.is_empty() {
        statements.push(Statement::on_records(
            format!(
                "advertised: {}",
                advertised
                    .iter()
                    .map(|(interface, _)| *interface)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            advertised.iter().filter_map(|(_, index)| *index).collect(),
        ));
    }
    if missing.is_empty() {
        return (State::Present, statements);
    }
    statements.push(Statement {
        text: format!(
            "not among the {} globals the compositor advertises: {}",
            view.globals().len(),
            missing.join(", ")
        ),
        records: view.globals().into_iter().map(|(index, _)| index).collect(),
        dissectors: vec!["wayland-registry".to_owned()],
    });
    (State::Absent, statements)
}

// ── Capture ─────────────────────────────────────────────────────────────────

/// A capture route that is a Wayland protocol with a dissector: the globals
/// that make it present, the protocol whose frames show it working, and the
/// finding for frames that were asked for and never came.
struct ProtocolRoute {
    id: &'static str,
    name: &'static str,
    needs: &'static [&'static str],
    protocol: &'static FrameProtocol,
    no_frame_finding: &'static str,
}

const EXT_IMAGE_COPY_ROUTE: ProtocolRoute = ProtocolRoute {
    id: "ext_image_copy_capture",
    name: "ext-image-copy-capture-v1 (Wayland protocol)",
    needs: &[
        "ext_image_copy_capture_manager_v1",
        "ext_output_image_capture_source_manager_v1",
    ],
    protocol: &frame_timing::EXT_IMAGE_COPY,
    no_frame_finding: "CAP-002",
};

const WLR_SCREENCOPY_ROUTE: ProtocolRoute = ProtocolRoute {
    id: "wlr_screencopy",
    name: "wlr-screencopy (Wayland protocol)",
    needs: &["zwlr_screencopy_manager_v1"],
    protocol: &frame_timing::WLR_SCREENCOPY,
    no_frame_finding: "CAP-003",
};

/// What a capture protocol's frames were of, where that is more than an
/// output: The window the source was made from, and the cursor's own session
/// over it. Neither decides the route's state, which its frames decide.
fn source_statements(
    view: &View<'_>,
    mechanism: &str,
    frames: &frame_timing::FrameTiming,
    statements: &mut Vec<Statement>,
) {
    // Each output's own count, where frames of several were taken: One
    // that delivered none beside one that did is then in plain sight.
    for output in &frames.outputs {
        statements.push(Statement::on_records(
            format!(
                "output {}: {} of {} requested frames became ready{}",
                output.label(),
                output.frames_ready,
                output.frames_requested,
                if output.frames_failed > 0 {
                    format!(" ({} failed)", output.frames_failed)
                } else {
                    String::new()
                }
            ),
            if output.ready.is_empty() {
                output.requested.clone()
            } else {
                output.ready.clone()
            },
        ));
    }
    let or_none = |value: &Option<String>| value.clone().unwrap_or_else(|| "-".to_owned());
    let indexes = |wanted: &dyn Fn(&str) -> bool| -> Vec<usize> {
        view.of(mechanism)
            .into_iter()
            .filter(|(_, r)| wanted(&r.member))
            .map(|(index, _)| index)
            .collect()
    };
    if let Some(window) = &frames.window {
        statements.push(Statement::on_records(
            format!(
                "the frames are of a window, the one of {} the compositor listed with the app id \
                 `{}`, the title `{}` and the identifier `{}`",
                window.toplevels_listed,
                or_none(&window.app_id),
                or_none(&window.title),
                or_none(&window.identifier)
            ),
            indexes(&|member| member == "create_source"),
        ));
    }
    let Some(cursor) = &frames.cursor else {
        return;
    };
    if let Some(why) = &cursor.not_opened_because {
        statements.push(Statement::on_records(
            format!("the cursor's own session was asked for and not opened ({why})"),
            indexes(&|member| member == "cursor_session_not_opened"),
        ));
        return;
    }
    // What the images' hashes say is stated as counts. Which behavior of
    // a compositor they fit is the lens's reading, and is worded as that.
    let images = &cursor.images;
    let compared = if images.hashed >= 2 {
        format!(
            "; of {} whose bytes were hashed, {} held the same bytes as the frame before and {} \
             did not. {}",
            images.hashed,
            images.same_as_before,
            images.differing_from_before,
            cursor.frames_fit.request_to_ready_is()
        )
    } else {
        String::new()
    };
    statements.push(Statement::on_records(
        format!(
            "the cursor's own session over the source gave {} position, {} hotspot, {} enter \
             and {} leave event(s), and {} of {} frames of the cursor's image became ready\
             {compared}",
            cursor.positions,
            cursor.hotspots,
            cursor.enters,
            cursor.leaves,
            cursor.frames.frames_ready,
            cursor.frames.frames_requested
        ),
        indexes(&|member| {
            member == "create_cursor_session"
                || member
                    .strip_prefix(frame_timing::CURSOR_PREFIX)
                    .is_some_and(|rest| {
                        matches!(
                            rest,
                            "position" | "hotspot" | "enter" | "leave" | "ready" | "image"
                        )
                    })
        }),
    ));
}

/// Which kind of buffer the instrument made for a route's frames, where the
/// capture's records of its buffers say it. A capture whose records do not
/// gives no statement, and the kind is the capture's own word. It decides
/// nothing of the route's state.
fn buffers_statement(buffers: &[frame_timing::BufferMade]) -> Option<Statement> {
    let first = buffers.first()?;
    let indexes = buffers.iter().map(|buffer| buffer.index).collect();
    let text = if let [only] = buffers {
        let described = only.described();
        format!(
            "the instrument made the buffer the frames are copied into, of the kind `{}`{}",
            only.kind,
            if described.is_empty() {
                String::new()
            } else {
                format!(": {described}")
            }
        )
    } else {
        let mut kinds: Vec<&str> = Vec::new();
        for buffer in buffers {
            if !kinds.contains(&buffer.kind.as_str()) {
                kinds.push(&buffer.kind);
            }
        }
        let described = first.described();
        format!(
            "the instrument made {} buffers one after the other for the frames to be copied \
             into, of the kind `{}`{}",
            buffers.len(),
            kinds.join("`, `"),
            if described.is_empty() {
                String::new()
            } else {
                format!("; the first: {described}")
            }
        )
    };
    Some(Statement::on_records(text, indexes))
}

/// A buffer the instrument could not make for a route's frames, as each of
/// its `buffer_not_made` records says it: The kind, the step it ended at and
/// the fault's words. Whether the compositor refused the buffer comes back
/// too: That is a statement about the route, and any other step is about the
/// instrument or what the session offered it.
fn buffers_not_made(view: &View<'_>, mechanism: &str) -> (Vec<Statement>, Option<Statement>) {
    let mut statements = Vec::new();
    let mut refused = None;
    for member in ["buffer_not_made", "cursor.buffer_not_made"] {
        for (index, record) in view.members(mechanism, member) {
            let text = |key: &str| record.field(key).and_then(Native::as_str).unwrap_or("");
            let of = if member.starts_with("cursor.") {
                " for the cursor's session"
            } else {
                ""
            };
            let statement = Statement::on_records(
                format!(
                    "the instrument made no buffer of the kind `{}`{of}; it ended at the step `{}` \
                     ({}): {}",
                    text("buffer_kind"),
                    text("step"),
                    text("fault_kind").replace('_', " "),
                    text("reason")
                ),
                vec![index],
            );
            if text("step") == "compositor" && refused.is_none() {
                refused = Some(statement.clone());
            }
            statements.push(statement);
        }
    }
    (statements, refused)
}

/// One capture protocol's route: present when its globals are advertised,
/// working when its dissector's frames became ready, broken when frames were
/// asked for and none did, and broken when the compositor refused a buffer
/// the instrument made to its own constraints. A buffer the instrument could
/// not make on its side says so and decides nothing of the route.
fn protocol_route(view: &View<'_>, raised: &mut Raised, spec: &ProtocolRoute) -> Route {
    let (mut state, mut statements) = registry_route(view, spec.needs);
    let mechanism = spec.protocol.mechanism_id;
    // The operation a frame is asked for with is what a failure rests on.
    let request_member = spec.protocol.request_member;
    match view.looked(mechanism) {
        Looked::Ran => {
            let indexes_of = |member: &str| -> Vec<usize> {
                view.members(mechanism, member)
                    .into_iter()
                    .map(|(index, _)| index)
                    .collect()
            };
            // The frames are counted by the lens that times them, so that the
            // two never disagree about what a frame is.
            let frames = frame_timing::summarize(&view.capture.records, spec.protocol);
            let buffers = frame_timing::buffers_made(&view.capture.records, spec.protocol);
            statements.extend(buffers_statement(&buffers));
            statements.extend(buffers_not_made(view, mechanism).0);
            if frames.frames_ready > 0 {
                statements.push(Statement::on_records(
                    format!(
                        "{} of {} requested frames became ready",
                        frames.frames_ready, frames.frames_requested
                    ),
                    indexes_of("ready"),
                ));
                state = State::Working;
                source_statements(view, mechanism, &frames, &mut statements);
            } else if frames.frames_requested > 0 {
                let failure = Statement::on_records(
                    format!(
                        "{} frames were requested and none became ready ({} failed)",
                        frames.frames_requested, frames.frames_failed
                    ),
                    indexes_of(request_member)
                        .into_iter()
                        .chain(indexes_of("failed"))
                        .collect(),
                );
                raised.raise(spec.no_frame_finding, failure.clone());
                statements.push(failure);
                state = State::Broken;
            }
        }
        Looked::FellShort { .. } if !buffers_not_made(view, mechanism).0.is_empty() => {
            let (not_made, refused) = buffers_not_made(view, mechanism);
            let buffers = frame_timing::buffers_made(&view.capture.records, spec.protocol);
            statements.extend(buffers_statement(&buffers));
            statements.extend(not_made);
            if let Some(refused) = refused {
                raised.raise("CAP-014", refused);
                state = State::Broken;
            } else if matches!(state, State::NotExamined | State::Present) {
                // The instrument had no buffer to copy into, so nothing was
                // asked of the compositor: The route was tried, and the
                // reason is in the statements above. It is the instrument's
                // side that fell short, so the route is not called broken.
                state = State::TriedFailed;
            }
        }
        Looked::FellShort {
            status: OutcomeStatus::Failed | OutcomeStatus::TimedOut | OutcomeStatus::Refused,
            ..
        } => {
            let failure = view.why_not(mechanism);
            raised.raise(spec.no_frame_finding, failure.clone());
            statements.push(failure);
            state = State::Broken;
        }
        // The registry may show the route as there. Nothing exercised it.
        Looked::CutShort => statements.push(view.why_not(mechanism)),
        // Not available here is the dissector agreeing with the registry, and
        // an unlisted dissector exercised nothing either way.
        Looked::FellShort { .. } | Looked::NotListed => {}
    }
    Route {
        id: spec.id,
        name: spec.name,
        state,
        has_dissector: true,
        statements,
    }
}

/// What the portal's own records say about the screen cast route, when no
/// session was opened: Whether the frontend runs and exports `ScreenCast`,
/// and what is known of `PipeWire`.
fn screen_cast_from_portal(
    view: &View<'_>,
    portal: &PortalFacts<'_>,
    statements: &mut Vec<Statement>,
) -> State {
    if !portal.ran {
        statements.push(view.why_not("portal"));
        State::NotExamined
    } else if !portal.running() {
        let (state, why) = portal.not_running();
        statements.push(why);
        state
    } else if let Some(screen_cast) = portal.interface(SCREEN_CAST) {
        statements.push(Statement::on_records(
            "the portal exports ScreenCast",
            vec![screen_cast.index],
        ));
        pipewire_half(view, statements)
    } else if portal.unread.is_some() {
        statements.push(Statement::on_records(
            "the portal's interfaces could not be read",
            portal.unread.iter().map(|(i, _)| *i).collect(),
        ));
        State::NotExamined
    } else {
        statements.push(Statement::on_records(
            "the portal exports no ScreenCast interface",
            portal.interface_indexes(),
        ));
        State::Absent
    }
}

/// What the stream was negotiated to, and how: The format and the buffers it
/// settled on, each `Format` it was handed, and its states.
fn negotiation_statements(
    view: &View<'_>,
    cast: &cast_timing::CastTiming,
    statements: &mut Vec<Statement>,
) {
    let mechanism = cast_timing::MECHANISM_ID;
    let indexes_of = |member: &str| view.indexes_of_member(mechanism, member);
    let format_records: Vec<usize> = view
        .members(mechanism, "param_changed")
        .into_iter()
        .filter(|(_, r)| r.payload.at(&["id", "name"]).and_then(Native::as_str) == Some("Format"))
        .map(|(index, _)| index)
        .collect();
    if let Some(negotiation) = &cast.negotiation {
        for line in cast_timing::negotiation_text(negotiation) {
            statements.push(Statement::on_records(
                line,
                format_records
                    .iter()
                    .copied()
                    .chain(indexes_of("buffer"))
                    .collect(),
            ));
        }
    }
    for line in cast_timing::held_text(&cast.held) {
        statements.push(Statement::on_records(line, indexes_of("buffers_released")));
    }
    for line in cast_timing::history_text(cast) {
        let rests_on = if line.starts_with("Stream states") {
            indexes_of("state_changed")
        } else {
            format_records.clone()
        };
        statements.push(Statement::on_records(line, rests_on));
    }
}

/// What the screen cast dissector's own records show, when it ran: A session
/// that was started, the streams it was answered with, and whether buffers
/// came.
fn screen_cast_observed(
    view: &View<'_>,
    raised: &mut Raised,
    statements: &mut Vec<Statement>,
) -> State {
    let mechanism = cast_timing::MECHANISM_ID;
    let indexes_of = |members: &[&str]| -> Vec<usize> {
        view.of(mechanism)
            .into_iter()
            .filter(|(_, r)| members.contains(&r.member.as_str()))
            .map(|(index, _)| index)
            .collect()
    };
    // The buffers are counted by the lens that times them, so that the two
    // never disagree about what a buffer is.
    let cast = cast_timing::summarize(&view.capture.records);

    if cast.streams_returned == 0 {
        let failure = Statement {
            text: "a ScreenCast session was started through the portal, and its answer listed no \
                   stream"
                .to_owned(),
            records: indexes_of(&["portal_start"]),
            dissectors: vec![mechanism.to_owned()],
        };
        raised.raise("CAP-005", failure.clone());
        statements.push(failure);
        return State::Broken;
    }
    statements.push(Statement::on_records(
        format!(
            "a ScreenCast session was started through the portal, which answered with {} \
             stream(s)",
            cast.streams_returned
        ),
        indexes_of(&["portal_start", "stream"]),
    ));

    // `all` is every modifier the node lists: One that lists none is a
    // result, since a run that asked for DMA-BUFs then offered none.
    if cast.modifiers.asked.as_deref() == Some("all") && cast.modifiers.offered.is_empty() {
        statements.push(Statement::on_records(
            format!(
                "--modifiers all found no modifier on the node, so no DMA-BUF format was \
                 offered{}",
                cast.modifiers
                    .note
                    .as_ref()
                    .map_or_else(String::new, |note| format!(": {note}"))
            ),
            indexes_of(&["stream_connect", "node_param"]),
        ));
    }

    negotiation_statements(view, &cast, statements);

    if cast.buffers > 0 {
        let share = |part: Option<f64>| part.map_or(0.0, |p| p * 100.0);
        statements.push(Statement::on_records(
            format!(
                "{} buffers arrived from node {} ({:.0} % DMA-BUF, {:.0} % memory)",
                cast.buffers,
                cast.node_id
                    .map_or_else(|| "?".to_owned(), |node| node.to_string()),
                share(cast.dmabuf_share),
                share(cast.memory_share)
            ),
            indexes_of(&["buffer"]),
        ));
        statements.extend(cursor_metadata(
            &cast,
            &indexes_of(&["sources_requested"]),
            raised,
        ));
        return State::Working;
    }
    if let Some(reason) = &cast.stream_not_read {
        let unread = Statement::on_records(
            format!(
                "the stream was not read, so the PipeWire half of this route was not exercised: \
                 {reason}"
            ),
            indexes_of(&["pipewire_stream"]),
        );
        raised.raise("CAP-006", unread.clone());
        statements.push(unread);
        return State::Present;
    }

    let error = view
        .members(mechanism, "state_changed")
        .into_iter()
        .find_map(|(_, r)| text(r, "error"));
    let failure = Statement {
        text: format!(
            "no buffer arrived from the stream ({}{})",
            if cast.states.is_empty() {
                "it entered no state".to_owned()
            } else {
                format!("its states: {}", cast.states.join(", "))
            },
            error.map_or_else(String::new, |e| format!("; its error: {e}"))
        ),
        records: indexes_of(&["stream_connect", "state_changed", "stream_closed"]),
        dissectors: vec![mechanism.to_owned()],
    };
    raised.raise("CAP-004", failure.clone());
    statements.push(failure);
    State::Broken
}

/// What a screen cast's buffers said of the cursor, as a statement, and the
/// finding of a cursor that was asked for as metadata and never came. It
/// decides no state: The buffers arrived, which is what makes the route work.
fn cursor_metadata(
    cast: &cast_timing::CastTiming,
    asked_in: &[usize],
    raised: &mut Raised,
) -> Option<Statement> {
    let cursor = cast.cursor.as_ref()?;
    if cursor.with_metadata == 0 {
        if cursor.asked_as_metadata() {
            let never = Statement::on_records(
                format!(
                    "the cursor was asked for as metadata, and none of the {} buffer(s) that \
                     arrived carried a cursor metadata block",
                    cursor.buffers
                ),
                asked_in.to_vec(),
            );
            raised.raise("CAP-013", never.clone());
            return Some(never);
        }
        return None;
    }
    Some(Statement::on_records(
        format!(
            "{} of {} buffer(s) carried cursor metadata, {} of them naming a cursor: The \
             position changed in {} buffer(s) and the image {} time(s), among {} bitmap(s)",
            cursor.with_metadata,
            cursor.buffers,
            cursor.with_a_cursor,
            cursor.position_changes,
            cursor.image_changes,
            cursor.bitmaps
        ),
        cursor.records.clone(),
    ))
}

/// The portal route: Working when its dissector's buffers arrived, broken
/// when a session was opened and none did, and otherwise whatever the portal
/// and `PipeWire` records show without a session.
fn screen_cast_route(view: &View<'_>, portal: &PortalFacts<'_>, raised: &mut Raised) -> Route {
    let mechanism = cast_timing::MECHANISM_ID;
    let mut statements = Vec::new();
    let state = match view.looked(mechanism) {
        Looked::Ran => screen_cast_observed(view, raised, &mut statements),
        Looked::FellShort {
            status: OutcomeStatus::Failed,
            ..
        } => {
            // A session that started with nothing to read ends as failed
            // and says so in a record of its own, which the statement then
            // rests on beside the step that was answered.
            let no_stream = view.members(mechanism, cast_timing::NO_STREAM_MEMBER);
            let failure = if no_stream.is_empty() {
                view.why_not(mechanism)
            } else {
                Statement {
                    text: "a ScreenCast session was started through the portal, and its answer \
                           listed no stream, so no PipeWire remote was asked for"
                        .to_owned(),
                    records: view
                        .members(mechanism, "portal_start")
                        .into_iter()
                        .chain(no_stream)
                        .map(|(index, _)| index)
                        .collect(),
                    dissectors: vec![mechanism.to_owned()],
                }
            };
            raised.raise("CAP-005", failure.clone());
            statements.push(failure);
            State::Broken
        }
        // A declined or unanswered dialog, a closed gate, a time limit: Nobody
        // let the route be exercised, and the portal still shows whether it
        // is there.
        Looked::FellShort { .. } | Looked::CutShort => {
            let state = screen_cast_from_portal(view, portal, &mut statements);
            statements.push(view.why_not(mechanism));
            state
        }
        Looked::NotListed => screen_cast_from_portal(view, portal, &mut statements),
    };
    // What the session's own records say beside that, when it has any: A
    // restore token, and a virtual monitor that was asked for.
    sessions::token_statements(view, raised, mechanism, &mut statements);
    sessions::virtual_monitor_statements(view, raised, &mut statements);
    Route {
        id: "screen_cast_portal",
        name: "ScreenCast portal and PipeWire",
        state,
        has_dissector: true,
        statements,
    }
}

/// The `PipeWire` side of the portal route, once the portal side is there.
fn pipewire_half(view: &View<'_>, statements: &mut Vec<Statement>) -> State {
    let mechanism = "pipewire-graph";
    match view.looked(mechanism) {
        Looked::Ran => {
            let version = view.members(mechanism, "core_version");
            let read = version
                .first()
                .and_then(|(_, r)| text(r, "version"))
                .map_or_else(String::new, |v| format!(", version {v}"));
            statements.push(Statement {
                text: format!(
                    "PipeWire answered pw-dump{read}; no stream was opened, so nothing was \
                     exercised"
                ),
                records: version.iter().map(|(index, _)| *index).collect(),
                dissectors: vec![mechanism.to_owned()],
            });
            State::Present
        }
        Looked::FellShort {
            status: OutcomeStatus::Failed | OutcomeStatus::TimedOut | OutcomeStatus::Refused,
            ..
        } => {
            statements.push(view.why_not(mechanism));
            State::Broken
        }
        Looked::FellShort { .. } | Looked::NotListed | Looked::CutShort => {
            let mut unknown = view.why_not(mechanism);
            unknown.text = format!(
                "only the portal half of this route is known: {}",
                unknown.text
            );
            statements.push(unknown);
            State::Present
        }
    }
}

/// What the `PipeWire` dissectors show whichever route capture takes: a graph
/// that could not be read, and xruns the profiler has counted.
fn pipewire_findings(view: &View<'_>, raised: &mut Raised) {
    if matches!(
        view.looked("pipewire-graph"),
        Looked::FellShort {
            status: OutcomeStatus::Failed | OutcomeStatus::TimedOut | OutcomeStatus::Refused,
            ..
        }
    ) {
        raised.raise("PW-001", view.why_not("pipewire-graph"));
    }
    if let Some((index, record)) = view
        .members("pipewire-graph", "dump_malformed")
        .first()
        .copied()
    {
        let skipped = record
            .field("skipped")
            .and_then(Native::as_list)
            .map_or(0, <[Native]>::len);
        raised.raise(
            "PW-003",
            Statement::on_records(
                format!(
                    "pw-dump's output was not valid JSON, and {skipped} value(s) with no key were \
                     left out to read it"
                ),
                vec![index],
            ),
        );
    }
    xruns(view, raised);
}

fn xruns(view: &View<'_>, raised: &mut Raised) {
    let counted: Vec<(usize, u64)> = view
        .members("pipewire-profiler", "profiler.driver")
        .into_iter()
        .filter_map(|(index, r)| Some((index, r.field("xrun_count")?.as_u64()?)))
        .filter(|(_, count)| *count > 0)
        .collect();
    if let Some(highest) = counted.iter().map(|(_, count)| *count).max() {
        raised.raise(
            "PW-002",
            Statement::on_records(
                format!("a driver's xrun count reads {highest}"),
                counted.iter().map(|(index, _)| *index).collect(),
            ),
        );
    }
}

fn assess_capture(
    view: &View<'_>,
    portal: &PortalFacts<'_>,
    raised: &mut Raised,
) -> FunctionHealth {
    let routes = vec![
        protocol_route(view, raised, &EXT_IMAGE_COPY_ROUTE),
        screen_cast_route(view, portal, raised),
        protocol_route(view, raised, &WLR_SCREENCOPY_ROUTE),
    ];
    pipewire_findings(view, raised);
    if all_counted_routes_absent(&routes) {
        raised.raise(
            "CAP-001",
            basis_of_routes(
                "no capture protocol is advertised and the portal has no ScreenCast".to_owned(),
                &routes,
            ),
        );
    }
    FunctionHealth {
        function: Function::Capture,
        name: Function::Capture.label(),
        state: state_of_routes(&routes),
        // What a capture that was asked to read its buffers' pixels read of
        // them. It says nothing of whether capture works, which the routes
        // say, and changes no state.
        statements: markers::statements(view, raised),
        routes,
    }
}

// ── Input ───────────────────────────────────────────────────────────────────

/// What the libei dissector's own records show, when it ran.
fn libei_observed(view: &View<'_>, raised: &mut Raised, statements: &mut Vec<Statement>) -> State {
    let mechanism = "eis";
    let records: Vec<Record> = view
        .of(mechanism)
        .into_iter()
        .map(|(_, r)| r.clone())
        .collect();
    let life = eis_lifecycle::summarize(&records);
    let indexes_of = |members: &[&str]| -> Vec<usize> {
        view.of(mechanism)
            .into_iter()
            .filter(|(_, r)| members.contains(&r.member.as_str()))
            .map(|(index, _)| index)
            .collect()
    };

    // How long the connection was watched once it was open: From the end of
    // the handshake to the dissector returning. Without it a statement says
    // "the time it was watched" and gives no figure.
    let watched_ns = view
        .capture
        .dissector(mechanism)
        .and_then(|outcome| outcome.took.as_ref())
        .zip(eis_lifecycle::handshake_end_ns(&records))
        .and_then(|(took, handshake_end)| took.end.value_ns.checked_sub(handshake_end));
    let arrivals = [
        eis_lifecycle::HANDSHAKE_STEP,
        eis_lifecycle::SEAT_ADDED,
        eis_lifecycle::DEVICE_ADDED,
        eis_lifecycle::DEVICE_RESUMED,
    ];
    let text = life.reached_text(watched_ns);
    match life.reached {
        eis_lifecycle::Reached::Closed => {
            let failure = Statement::on_records(
                text,
                indexes_of(&["disconnected", "stream_closed", "portal_handshake"]),
            );
            raised.raise("INPUT-002", failure.clone());
            statements.push(failure);
            State::Broken
        }
        eis_lifecycle::Reached::DeviceResumed => {
            statements.push(Statement::on_records(text, indexes_of(&arrivals)));
            State::Working
        }
        // Two states of a connection that stayed open, each said as what it
        // is: No seat at all, and a seat with no device resumed on it.
        eis_lifecycle::Reached::NoSeat | eis_lifecycle::Reached::SeatAndNoResume => {
            let idle = Statement {
                text,
                records: indexes_of(&arrivals),
                dissectors: vec![mechanism.to_owned()],
            };
            raised.raise("INPUT-003", idle.clone());
            statements.push(idle);
            State::Present
        }
    }
}

/// What the portal records say about the libei route, when no connection was
/// opened.
fn libei_from_portal(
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
    let Some(remote_desktop) = portal.interface(REMOTE_DESKTOP) else {
        if portal.unread.is_some() {
            statements.push(Statement::on_records(
                "the portal's interfaces could not be read",
                portal.unread.iter().map(|(i, _)| *i).collect(),
            ));
            return State::NotExamined;
        }
        statements.push(Statement::on_records(
            "the portal exports no RemoteDesktop interface",
            portal.interface_indexes(),
        ));
        return State::Absent;
    };
    match remote_desktop.version {
        Some(version) if version < CONNECT_TO_EIS_SINCE => {
            statements.push(Statement::on_records(
                format!(
                    "RemoteDesktop is version {version}, which has no ConnectToEIS (it needs \
                     version {CONNECT_TO_EIS_SINCE})"
                ),
                vec![remote_desktop.index],
            ));
            State::Absent
        }
        Some(version) => {
            statements.push(Statement::on_records(
                format!(
                    "the portal exports RemoteDesktop version {version}, which has ConnectToEIS; \
                     the method was not called"
                ),
                vec![remote_desktop.index],
            ));
            State::Present
        }
        None => {
            statements.push(Statement::on_records(
                "the portal exports RemoteDesktop; its version was not read, so whether it has \
                 ConnectToEIS is not known",
                vec![remote_desktop.index],
            ));
            State::Present
        }
    }
}

/// What the built-in table assumes for the compositor the capture names. The
/// text carries the table's label and its basis, as every use of it has to.
fn table_assumption(view: &View<'_>) -> Option<Statement> {
    let (index, compositor) = view.compositor_named()?;
    let assumed = eis_assumption::assumed_for(compositor);
    let level = match assumed.level {
        AssumedLevel::Full => "full",
        // A withdrawn entry assumes nothing, so there is nothing to state.
        AssumedLevel::Withdrawn | AssumedLevel::NoEntry => return None,
    };
    Some(Statement::on_records(
        format!(
            "what happens once a libei connection is open was not observed. {}: for \
             {compositor}, {level} ({}). Basis: {}",
            eis_assumption::LABEL,
            assumed.claim,
            assumed.basis
        ),
        vec![index],
    ))
}

fn libei_route(view: &View<'_>, portal: &PortalFacts<'_>, raised: &mut Raised) -> Route {
    let mechanism = "eis";
    let mut statements = Vec::new();
    let mut state = match view.looked(mechanism) {
        Looked::Ran => libei_observed(view, raised, &mut statements),
        Looked::FellShort {
            status: OutcomeStatus::Failed,
            ..
        } => {
            let failure = view.why_not(mechanism);
            raised.raise("INPUT-004", failure.clone());
            statements.push(failure);
            State::Broken
        }
        Looked::FellShort { .. } | Looked::NotListed | Looked::CutShort => {
            let state = libei_from_portal(view, portal, &mut statements);
            statements.push(view.why_not(mechanism));
            state
        }
    };
    sessions::token_statements(view, raised, mechanism, &mut statements);
    // A declined dialog is a person's answer and not the route's, so a
    // refusal of this injector is no finding.
    apply_injection(view, raised, INJECT_EIS, false, &mut state, &mut statements);
    sessions::token_statements(view, raised, INJECT_EIS, &mut statements);
    statements.extend(libei_touch(view));
    // The table is about a connection that is open. Where the capture shows
    // a portal that was not running, nothing says there is one to open it
    // through, so nothing is assumed of it.
    if !view.ran(mechanism)
        && !view.ran(INJECT_EIS)
        && state != State::Broken
        && !portal.found_not_running()
        && let Some(assumption) = table_assumption(view)
    {
        statements.push(assumption);
        if state == State::NotExamined {
            state = State::Assumed;
        }
    }
    Route {
        id: "libei_portal",
        name: "libei through the RemoteDesktop portal",
        state,
        has_dissector: true,
        statements,
    }
}

/// The injectors of `dsido`, by their mechanism identifiers.
const INJECT_EIS: &str = "inject-eis";
const INJECT_WLR: &str = "inject-wlr";
const INJECT_KERNEL: &str = "inject-kernel";
const INPUT_CAPTURE_MECHANISM: &str = "input-capture";

/// What an injector's outcome and records show about its route, added to
/// what is already known of the route. Steps that were sent make it working.
/// An injector that failed makes it broken. One that was refused leaves the
/// route as it is, since the route is there and said no, and is a finding
/// when `refusal_is_finding` says the refusal is the route's and not a
/// person's.
fn apply_injection(
    view: &View<'_>,
    raised: &mut Raised,
    mechanism: &str,
    refusal_is_finding: bool,
    state: &mut State,
    statements: &mut Vec<Statement>,
) {
    // An injector that waited for a witness window and sent nothing says
    // where the keyboard focus was, and nothing of its route.
    if let Some((index, wait)) = view
        .members(mechanism, "witness_wait")
        .into_iter()
        .find(|(_, wait)| matches!(wait.field("focused"), Some(Native::Bool(false))))
    {
        let waited = Statement::on_records(
            format!(
                "`{mechanism}` sent nothing through it: It waited {} ms for a witness window to \
                 have the keyboard focus, and none had it. That says nothing of the route",
                wait.field("limit_ms").and_then(Native::as_u64).unwrap_or(0)
            ),
            vec![index],
        );
        raised.raise("INPUT-011", waited.clone());
        statements.push(waited);
        return;
    }
    // A touch the route, or its session, had no touchscreen for says what
    // is missing for touch, and nothing of the route as a way for keys and
    // the pointer.
    if let Some(no_touch) = touch_not_available(view, mechanism) {
        raised.raise("INPUT-012", no_touch.clone());
        statements.push(no_touch);
        return;
    }
    match view.looked(mechanism) {
        Looked::Ran => {
            let steps: Vec<usize> = view
                .of(mechanism)
                .into_iter()
                .filter(|(_, r)| injection::STEP_MEMBERS.contains(&r.member.as_str()))
                .map(|(index, _)| index)
                .collect();
            if steps.is_empty() {
                statements.push(view.why_not(mechanism));
                return;
            }
            let action = view
                .members(mechanism, "action")
                .first()
                .and_then(|(_, r)| text(r, "action"))
                .unwrap_or("an");
            statements.push(Statement::on_records(
                format!(
                    "{} steps of a `{action}` action were sent through it by `{mechanism}`; \
                     whether the desktop acted on them is not in this capture",
                    steps.len()
                ),
                steps,
            ));
            *state = State::Working;
            skipped_characters(view, raised, mechanism);
            touch_in_no_region(view, raised, mechanism);
        }
        Looked::FellShort {
            status: OutcomeStatus::Failed | OutcomeStatus::TimedOut,
            ..
        } => {
            let failure = view.why_not(mechanism);
            raised.raise("INPUT-005", failure.clone());
            statements.push(failure);
            *state = State::Broken;
        }
        Looked::FellShort {
            status: OutcomeStatus::Refused,
            ..
        } => {
            let refusal = view.why_not(mechanism);
            if refusal_is_finding {
                raised.raise("INPUT-006", refusal.clone());
                // A route that answers no is there.
                if *state == State::NotExamined {
                    *state = State::Present;
                }
            }
            statements.push(refusal);
        }
        Looked::FellShort {
            status: OutcomeStatus::NotAvailable,
            ..
        } => {
            statements.push(view.why_not(mechanism));
            if *state == State::NotExamined {
                *state = State::Absent;
            }
        }
        Looked::CutShort => statements.push(view.why_not(mechanism)),
        Looked::FellShort { .. } | Looked::NotListed => {}
    }
}

/// The touch steps an injector sent to a position in no region of the device
/// they went through, which libei's protocol has discarded. It is said of
/// the steps and decides nothing about the route.
fn touch_in_no_region(view: &View<'_>, raised: &mut Raised, mechanism: &str) {
    let placed: Vec<(usize, &Record)> = view
        .of(mechanism)
        .into_iter()
        .filter(|(_, step)| step.field("in_region").is_some())
        .collect();
    let outside: Vec<usize> = placed
        .iter()
        .filter(|(_, step)| matches!(step.field("in_region"), Some(Native::Bool(false))))
        .map(|(index, _)| *index)
        .collect();
    if outside.is_empty() {
        return;
    }
    raised.raise(
        "INPUT-013",
        Statement::on_records(
            format!(
                "`{mechanism}` sent {} of {} touch positions to a place in no region of the \
                 device, where the protocol has a touch discarded; whether the compositor \
                 discarded them is not in this capture",
                outside.len(),
                placed.len()
            ),
            outside,
        ),
    );
}

/// An injector that was asked for a touch and ended as not available: The
/// statement of it, resting on the action that was asked for.
fn touch_not_available(view: &View<'_>, mechanism: &str) -> Option<Statement> {
    let Looked::FellShort {
        status: OutcomeStatus::NotAvailable,
        detail,
    } = view.looked(mechanism)
    else {
        return None;
    };
    let (index, _) = view
        .members(mechanism, "action")
        .into_iter()
        .find(|(_, action)| text(action, "action") == Some("touch"))?;
    Some(Statement::on_records(
        format!(
            "`{mechanism}` was asked for a touch and sent none: {}. That says what this route \
             has for touch, and nothing of it as a way for keys and the pointer",
            detail.unwrap_or("no reason was recorded")
        ),
        vec![index],
    ))
}

/// What the libei route has for touch, as far as the portal's own
/// description says: Whether the `RemoteDesktop` interface lists the
/// touchscreen among the device types a session may select. Nothing for a
/// capture in which that was not read.
fn libei_touch(view: &View<'_>) -> Option<Statement> {
    let (index, types) = view
        .members("portal", "properties")
        .into_iter()
        .filter(|(_, read)| text(read, "interface") == Some(REMOTE_DESKTOP))
        .find_map(|(index, read)| {
            let types = read
                .payload
                .at(&["properties", "AvailableDeviceTypes"])
                .and_then(Native::as_u64)?;
            Some((index, types))
        })?;
    let said = if types & 4 == 0 {
        format!(
            "touch: The portal does not list the touchscreen among the device types a session \
             may select (AvailableDeviceTypes {types}), so no touch goes through this route here"
        )
    } else {
        format!(
            "touch: The portal lists the touchscreen among the device types a session may \
             select (AvailableDeviceTypes {types}). Whether a libei device then announces \
             ei_touchscreen is seen only in a session: `dsido eis inject touch` selects it, and \
             ends as not available where none does"
        )
    };
    Some(Statement::on_records(said, vec![index]))
}

/// Characters of an injected text that have no key in the shared table.
fn skipped_characters(view: &View<'_>, raised: &mut Raised, mechanism: &str) {
    for (index, action) in view.members(mechanism, "action") {
        if let Some(skipped) = text(action, "skipped").filter(|skipped| !skipped.is_empty()) {
            raised.raise(
                "INPUT-007",
                Statement::on_records(
                    format!(
                        "{} character(s) of the text had no key on the {} layout and were not \
                         sent: \"{skipped}\"{}",
                        skipped.chars().count(),
                        text(action, "layout").unwrap_or("US"),
                        injection::refused_characters(action)
                            .iter()
                            .map(|refused| format!(
                                "{} ({}): {}",
                                refused.character, refused.code_point, refused.reason
                            ))
                            .fold(String::new(), |said, one| said + "; " + &one)
                    ),
                    vec![index],
                ),
            );
        }
    }
}

const VIRTUAL_KEYBOARD: &str = "zwp_virtual_keyboard_manager_v1";
const VIRTUAL_POINTER: &str = "zwlr_virtual_pointer_manager_v1";

/// The wlroots route: Present when the compositor advertises either of the
/// two managers, since each serves its own actions, and working when
/// `dsido wlr inject` sent steps through one.
fn virtual_input_route(view: &View<'_>, raised: &mut Raised) -> Route {
    let (mut state, mut statements) = registry_route(view, &[VIRTUAL_KEYBOARD, VIRTUAL_POINTER]);
    // One of the two is enough for the actions it covers.
    if state == State::Absent
        && [VIRTUAL_KEYBOARD, VIRTUAL_POINTER]
            .iter()
            .any(|interface| view.global(interface).is_some())
    {
        state = State::Present;
    }
    apply_injection(view, raised, INJECT_WLR, true, &mut state, &mut statements);
    // What the route has for touch is said on what shows the route: The
    // globals that were advertised, or the injector that went through it.
    let shown_by: Vec<usize> = [VIRTUAL_KEYBOARD, VIRTUAL_POINTER]
        .iter()
        .filter_map(|interface| view.global(interface))
        .collect();
    let no_touch = "touch: None through this route. Its two protocols create a virtual keyboard \
                    and a virtual pointer, and neither has a request that sends a touch";
    if !shown_by.is_empty() {
        statements.push(Statement::on_records(no_touch, shown_by));
    } else if state == State::Working {
        statements.push(Statement::on_dissector(no_touch, INJECT_WLR));
    }
    if state == State::Present {
        statements.push(Statement::of_the_tool(
            "the capture lists no `inject-wlr` injector, so nothing was sent through these \
             protocols; `dsido wlr inject` sends",
        ));
    }
    Route {
        id: "wlr_virtual_input",
        name: "wlroots virtual keyboard and pointer (Wayland protocols)",
        state,
        has_dissector: true,
        statements,
    }
}

/// Whether a file's mode bits let a user open it for writing. Access control
/// lists and capabilities are not in the records, and the statement that
/// uses this says so.
fn may_write_by_mode(
    mode: u32,
    owner: (&str, &str),
    user: (&str, &str),
    groups: &[String],
) -> bool {
    let (uid, gid) = owner;
    let (acting_user, primary_group) = user;
    if acting_user == SUPERUSER_ID {
        return true;
    }
    if acting_user == uid {
        return mode & 0o200 != 0;
    }
    if primary_group == gid || groups.iter().any(|group| group == gid) {
        return mode & 0o020 != 0;
    }
    mode & 0o002 != 0
}

/// The user identifier of the superuser, as an identifier is read here.
const SUPERUSER_ID: &str = "0";

/// A user or group identifier as the record has it: A number, or the
/// placeholder a redacted copy has in its place. The same identifier reads
/// the same in every field of its kind in one capture, redacted or not, so
/// two are compared as they are written. A redacted copy keeps the
/// superuser's number, which is the one identifier whose value matters.
fn identifier(value: &Native) -> Option<String> {
    match value {
        Native::Str(text) if !text.is_empty() => Some(text.clone()),
        other => other.as_u64().map(|number| number.to_string()),
    }
}

/// What the kernel input dissector recorded about the uinput node.
fn uinput_node(view: &View<'_>, raised: &mut Raised, statements: &mut Vec<Statement>) -> State {
    let mechanism = "kernel-input";
    if !view.ran(mechanism) {
        // An injection capture is about the injector, and says what it found.
        if !matches!(view.looked(INJECT_KERNEL), Looked::NotListed) {
            return State::NotExamined;
        }
        statements.push(view.why_not(mechanism));
        return State::NotExamined;
    }
    let Some((node_index, node)) = view.members(mechanism, "uinput_node").first().copied() else {
        statements.push(view.why_not(mechanism));
        return State::NotExamined;
    };
    match node.field("present") {
        Some(Native::Bool(true)) => {}
        Some(Native::Bool(false)) => {
            statements.push(Statement::on_records(
                "/dev/uinput does not exist, so the kernel offers no uinput here",
                vec![node_index],
            ));
            return State::Absent;
        }
        unread => {
            statements.push(Statement::on_records(
                format!(
                    "whether /dev/uinput exists was not read: {}",
                    unread
                        .and_then(Native::why_not_read)
                        .unwrap_or("no reason was recorded")
                ),
                vec![node_index],
            ));
            return State::NotExamined;
        }
    }

    let read = |record: &Record, key: &str| record.field(key).and_then(identifier);
    let mode = text(node, "mode").and_then(|mode| u32::from_str_radix(mode, 8).ok());
    let owner = read(node, "uid").zip(read(node, "gid"));
    let user = view.members(mechanism, "instrument_user").first().copied();
    let ids = user.and_then(|(_, r)| read(r, "effective_uid").zip(read(r, "effective_gid")));
    let groups: Vec<String> = user
        .and_then(|(_, r)| r.field("groups"))
        .and_then(Native::as_list)
        .unwrap_or_default()
        .iter()
        .filter_map(identifier)
        .collect();
    let mut records = vec![node_index];
    records.extend(user.map(|(index, _)| index));
    let (Some(mode), Some(owner), Some(ids)) = (mode, owner, ids) else {
        statements.push(Statement::on_records(
            "/dev/uinput exists; its owner and mode, or who the capture was taken as, were not \
             read, so whether that user may open it is not known",
            records,
        ));
        return State::Present;
    };
    let may = may_write_by_mode(mode, (&owner.0, &owner.1), (&ids.0, &ids.1), &groups);
    let said = Statement::on_records(
        format!(
            "/dev/uinput exists with mode {mode:04o}, user {} and group {}; by those bits user \
             {} {} open it for writing (access control lists were not read)",
            owner.0,
            owner.1,
            ids.0,
            if may { "may" } else { "may not" }
        ),
        records,
    );
    if !may {
        raised.raise("INPUT-008", said.clone());
    }
    statements.push(said);
    State::Present
}

/// The kernel route: Present when the uinput node is there, and working when
/// `dsido kernel inject` wrote steps to a device it created.
fn kernel_route(view: &View<'_>, raised: &mut Raised) -> Route {
    let mut statements = Vec::new();
    let mut state = uinput_node(view, raised, &mut statements);
    for (index, device) in view.members(INJECT_KERNEL, "device_created") {
        statements.push(Statement::on_records(
            format!(
                "the helper created the uinput device `{}`",
                text(device, "name").unwrap_or("(no name recorded)")
            ),
            vec![index],
        ));
    }
    apply_injection(
        view,
        raised,
        INJECT_KERNEL,
        true,
        &mut state,
        &mut statements,
    );
    // What the route has for touch is said on the node it goes through,
    // where the capture holds a node that is there.
    let node: Vec<usize> = view
        .members("kernel-input", "uinput_node")
        .into_iter()
        .filter(|(_, node)| matches!(node.field("present"), Some(Native::Bool(true))))
        .map(|(index, _)| index)
        .collect();
    if !node.is_empty() {
        statements.push(Statement::on_records(
            "touch: Through a uinput device of its own kind, a touchscreen with multitouch slots \
             that `dsido kernel inject touch` has the helper create. It needs the same right to \
             open the node, and whether the desktop takes the device for a touchscreen is seen \
             only by sending",
            node,
        ));
    }
    Route {
        id: "kernel_uinput",
        name: "kernel-level injection (uinput)",
        state,
        has_dissector: true,
        statements,
    }
}

/// What the input capture dissector's records show, when it ran: A session,
/// its zones and barriers, and whether a barrier was ever crossed.
fn input_capture_observed(
    view: &View<'_>,
    raised: &mut Raised,
    statements: &mut Vec<Statement>,
) -> State {
    let mechanism = INPUT_CAPTURE_MECHANISM;
    let indexes_of = |member: &str| -> Vec<usize> {
        view.members(mechanism, member)
            .into_iter()
            .map(|(index, _)| index)
            .collect()
    };
    let zones = indexes_of("zone");
    let barriers = view.members(mechanism, "barrier");
    let accepted = barriers.iter().filter(|(_, r)| flag(r, "accepted")).count();
    statements.push(Statement::on_records(
        format!(
            "an InputCapture session was opened; the portal reported {} zone(s) and took {} of \
             {} barrier(s)",
            zones.len(),
            accepted,
            barriers.len()
        ),
        zones
            .iter()
            .copied()
            .chain(barriers.iter().map(|(index, _)| *index))
            .chain(indexes_of("zones"))
            .collect(),
    ));
    if accepted == 0 {
        raised.raise(
            "INPUT-009",
            Statement::on_records(
                format!(
                    "the portal reported {} zone(s) and took none of the {} barrier(s) asked for",
                    zones.len(),
                    barriers.len()
                ),
                barriers
                    .iter()
                    .map(|(index, _)| *index)
                    .chain(indexes_of("zones"))
                    .collect(),
            ),
        );
    }

    let Some((enable_index, enable)) = view.members(mechanism, "enable").first().copied() else {
        statements.push(Statement::on_dissector(
            "the session was not enabled, so no barrier captured anything; `dsido input-capture \
             enable` enables one",
            mechanism,
        ));
        return State::Present;
    };
    if let Some(why) = enable.field("answer").and_then(Native::why_not_read) {
        let failure = Statement::on_records(
            format!("the portal did not enable the session: {why}"),
            vec![enable_index],
        );
        raised.raise("INPUT-010", failure.clone());
        statements.push(failure);
        return State::Broken;
    }
    let activated = indexes_of("activated");
    if activated.is_empty() {
        statements.push(Statement::on_records(
            "the session was enabled and the portal reported no activation: Nothing crossed a \
             barrier while it was watched",
            vec![enable_index],
        ));
        return State::Present;
    }
    statements.push(Statement::on_records(
        format!(
            "the session was enabled and the portal reported {} activation(s), each given back \
             with Release",
            activated.len()
        ),
        activated
            .into_iter()
            .chain([enable_index])
            .chain(indexes_of("release"))
            .collect(),
    ));
    State::Working
}

/// What the portal's own records say about input capture, when no session
/// was opened.
fn input_capture_from_portal(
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
    if let Some(found) = portal.interface(INPUT_CAPTURE) {
        statements.push(Statement::on_records(
            found.version.map_or_else(
                || "the portal exports InputCapture; no session was opened".to_owned(),
                |v| format!("the portal exports InputCapture version {v}; no session was opened"),
            ),
            vec![found.index],
        ));
        return State::Present;
    }
    if portal.unread.is_some() {
        statements.push(Statement::on_records(
            "the portal's interfaces could not be read",
            portal.unread.iter().map(|(i, _)| *i).collect(),
        ));
        return State::NotExamined;
    }
    statements.push(Statement::on_records(
        "the portal exports no InputCapture interface",
        portal.interface_indexes(),
    ));
    State::Absent
}

/// Input toward a program, through the `InputCapture` portal.
fn input_capture_route(view: &View<'_>, portal: &PortalFacts<'_>, raised: &mut Raised) -> Route {
    let mechanism = INPUT_CAPTURE_MECHANISM;
    let mut statements = Vec::new();
    let state = match view.looked(mechanism) {
        Looked::Ran => input_capture_observed(view, raised, &mut statements),
        Looked::FellShort {
            status: OutcomeStatus::Failed,
            ..
        } => {
            let failure = view.why_not(mechanism);
            raised.raise("INPUT-010", failure.clone());
            statements.push(failure);
            State::Broken
        }
        Looked::FellShort {
            status: OutcomeStatus::NotAvailable,
            ..
        } => {
            statements.push(view.why_not(mechanism));
            State::Absent
        }
        // A declined or unanswered dialog, or a time limit: Nobody let the
        // route be exercised, and the portal still shows whether it is there.
        Looked::FellShort { .. } | Looked::CutShort => {
            let state = input_capture_from_portal(view, portal, &mut statements);
            statements.push(view.why_not(mechanism));
            state
        }
        Looked::NotListed => input_capture_from_portal(view, portal, &mut statements),
    };
    Route {
        id: "input_capture_portal",
        name: "InputCapture portal (input toward a program)",
        state,
        has_dissector: true,
        statements,
    }
}

fn assess_input(view: &View<'_>, portal: &PortalFacts<'_>, raised: &mut Raised) -> FunctionHealth {
    let routes = vec![
        libei_route(view, portal, raised),
        virtual_input_route(view, raised),
        kernel_route(view, raised),
        input_capture_route(view, portal, raised),
    ];
    // The finding is about the two routes a program of the session's user
    // injects through. The kernel route and the capture direction do not
    // stand in for them.
    let session_routes = &routes[..2];
    if all_counted_routes_absent(session_routes) {
        raised.raise(
            "INPUT-001",
            basis_of_routes(
                "no libei route through the portal and no virtual input protocol".to_owned(),
                session_routes,
            ),
        );
    }
    // The same two routes decide the function's state. The kernel's uinput
    // node is on nearly every machine and needs rights the session's user
    // lacks, and input capture is the other direction, so neither being there
    // says that a program can drive this desktop. One of them that was
    // exercised is an observation, and counts.
    let deciding: Vec<Route> = routes
        .iter()
        .enumerate()
        .filter(|(index, route)| {
            *index < 2 || matches!(route.state, State::Working | State::Broken)
        })
        .map(|(_, route)| route.clone())
        .collect();
    FunctionHealth {
        function: Function::Input,
        name: Function::Input.label(),
        state: state_of_routes(&deciding),
        statements: Vec::new(),
        routes,
    }
}

// ── The whole summary ───────────────────────────────────────────────────────

/// Presentation times the compositor sent that cannot be on the clock it
/// named for them (`timing::OneClock::NOT_AFTER_ARRIVAL`), for each
/// mechanism that holds any: The frames of ext-image-copy-capture-v1, whose
/// protocol names the monotonic clock, and the `presented` records of the
/// witness and the animation where the compositor named that clock by id.
/// The lenses leave such a time out of every figure; this says that they
/// did, and changes no function's or route's state.
fn presentation_clock(view: &View<'_>, raised: &mut Raised) {
    let mechanisms = [
        frame_timing::EXT_IMAGE_COPY.mechanism_id,
        super::closed_loop::WITNESS,
        glass::ANIMATION,
    ];
    for mechanism in mechanisms {
        let carried: Vec<(usize, &Record)> = view
            .of(mechanism)
            .into_iter()
            .filter(|(_, r)| r.stamp("presentation").is_some() || r.stamp("presented").is_some())
            .collect();
        let after: Vec<(usize, &Record)> = carried
            .iter()
            .filter(|(_, r)| {
                frame_timing::presentation_after_arrival(r, &frame_timing::EXT_IMAGE_COPY)
                    || (r.member == "presented" && glass::presented_after_arrival(r))
            })
            .copied()
            .collect();
        let Some((_, first)) = after.first() else {
            continue;
        };
        let time_s = first
            .stamp("presentation")
            .or_else(|| first.stamp("presented"))
            .map_or(0.0, |stamp| stamp.value_ns as f64 / 1e9);
        raised.raise(
            "CAP-015",
            Statement::on_records(
                format!(
                    "{} of {} presentation time(s) of `{mechanism}` are later than the arrival \
                     of the record that carried them, the first {time_s:.3} s against an arrival \
                     at {:.3} s; every figure built on that clock left them out, since {}",
                    after.len(),
                    carried.len(),
                    first.instrument_arrival_ns as f64 / 1e9,
                    OneClock::NOT_AFTER_ARRIVAL
                ),
                after.iter().map(|(index, _)| *index).collect(),
            ),
        );
    }
}

fn clock_identity(capture: &Capture, raised: &mut Raised) {
    let missing: Vec<&'static str> = [
        ("clock.machine_id", capture.clock.machine_id.is_none()),
        ("clock.boot_id", capture.clock.boot_id.is_none()),
    ]
    .into_iter()
    .filter(|(_, absent)| *absent)
    .map(|(member, _)| member)
    .collect();
    if missing.is_empty() {
        return;
    }
    raised.raise(
        "ENV-002",
        Statement::of_the_tool(format!(
            "the capture header has no {}",
            missing.join(" and no ")
        )),
    );
    if let Some(finding) = raised.0.last_mut() {
        finding.header = missing;
    }
}

/// Read a capture into a health summary.
pub(crate) fn interpret(capture: &Capture) -> HealthSummary {
    interpret_within(capture, None)
}

/// Read a capture into a health summary. With a span, the findings of the
/// run count only the lengths inside it; nothing else reads it.
pub(crate) fn interpret_within(
    capture: &Capture,
    presenting: Option<&super::soak::Span>,
) -> HealthSummary {
    let view = View {
        capture,
        presenting,
    };
    let portal = PortalFacts::read(&view);
    let mut raised = Raised::default();
    clock_identity(capture, &mut raised);
    presentation_clock(&view, &mut raised);

    let functions = vec![
        assess_session(&view, &mut raised),
        assess_compositor(&view, &mut raised),
        assess_portal(&view, &portal, &mut raised),
        assess_capture(&view, &portal, &mut raised),
        assess_input(&view, &portal, &mut raised),
        clipboard::assess(&view, &portal, &mut raised),
        audio::assess(&view, &mut raised),
        outputs::assess(&view, &mut raised),
    ];

    run::raise(&view, &mut raised);

    let examined: Vec<State> = functions
        .iter()
        .map(|f| f.state)
        .filter(|s| s.is_examined())
        .collect();
    let overall = Overall {
        state: examined.iter().copied().max_by_key(|s| s.badness()),
        examined: examined.len(),
        not_examined: functions
            .iter()
            .filter(|f| f.state == State::NotExamined)
            .count(),
        assumed: functions
            .iter()
            .filter(|f| f.state == State::Assumed)
            .count(),
    };

    let mut findings = raised.0;
    // The catalog's order, so that two summaries of like captures read alike.
    findings.sort_by_key(|f| {
        findings::CATALOG
            .iter()
            .position(|k| k.id == f.id)
            .unwrap_or(usize::MAX)
    });
    HealthSummary {
        overall,
        functions,
        also_looked_for: vec![remote_desktop::line(&view)],
        findings,
        run_counted_within: presenting.cloned(),
        session_during_run: Some(view.session())
            .filter(super::session_state::SessionSeen::in_capture),
    }
}

// ── Text ────────────────────────────────────────────────────────────────────

/// Record indexes as text, with runs folded: `3, 7-12`.
/// The most ranges of record indexes a statement's text lists. A statement
/// can rest on thousands of records that are not consecutive (a compositor
/// that sent a wrong time with every frame), which no reader can use as a
/// list. The text then names the first ones and how many more there are, and
/// the JSON report, which a program reads, keeps every index.
pub(crate) const MOST_RANGES_SHOWN: usize = 12;

fn index_ranges(indexes: &[usize]) -> String {
    let mut sorted = indexes.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut parts: Vec<String> = Vec::new();
    let mut run: Option<(usize, usize)> = None;
    for index in sorted {
        run = match run {
            Some((first, last)) if index == last + 1 => Some((first, index)),
            Some(done) => {
                parts.push(range_text(done));
                Some((index, index))
            }
            None => Some((index, index)),
        };
    }
    parts.extend(run.map(range_text));
    if parts.len() > MOST_RANGES_SHOWN {
        let shown_through = parts[MOST_RANGES_SHOWN - 1]
            .rsplit('-')
            .next()
            .and_then(|last| last.parse::<usize>().ok())
            .unwrap_or(0);
        let more = indexes
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .filter(|index| **index > shown_through)
            .count();
        parts.truncate(MOST_RANGES_SHOWN);
        parts.push(format!("and {more} more, every one in the JSON report"));
    }
    parts.join(", ")
}

fn range_text((first, last): (usize, usize)) -> String {
    if first == last {
        first.to_string()
    } else {
        format!("{first}-{last}")
    }
}

/// What a statement rests on, in brackets after it.
fn basis_text(records: &[usize], dissectors: &[String], header: &[&str]) -> String {
    let mut parts = Vec::new();
    if !records.is_empty() {
        parts.push(format!(
            "record{} {}",
            if records.len() == 1 { "" } else { "s" },
            index_ranges(records)
        ));
    }
    for what in ["dissector", "injector", "driver"] {
        let named: Vec<&str> = dissectors
            .iter()
            .map(String::as_str)
            .filter(|mechanism| kind_of(mechanism) == what)
            .collect();
        if !named.is_empty() {
            parts.push(format!("{what} outcome: {}", named.join(", ")));
        }
    }
    if !header.is_empty() {
        parts.push(format!("header: {}", header.join(", ")));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("  [{}]", parts.join("; "))
    }
}

fn write_statements(out: &mut String, indent: &str, statements: &[Statement]) {
    for statement in statements {
        let _ = writeln!(
            out,
            "{indent}{}{}",
            statement.text,
            basis_text(&statement.records, &statement.dissectors, &[])
        );
    }
}

/// One function as text: Its state, its statements, and each route with
/// what its state rests on.
pub(crate) fn function_text(function: &FunctionHealth) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "{:<26} {}", function.name, function.state.label());
    write_statements(&mut out, "    ", &function.statements);
    for route in &function.routes {
        let _ = writeln!(out, "  route: {:<50} {}", route.name, route.state.label());
        write_statements(&mut out, "      ", &route.statements);
    }
    out
}

/// The summary as text for a person.
pub(crate) fn to_text(summary: &HealthSummary) -> String {
    let mut out = String::with_capacity(4096);
    let overall = &summary.overall;
    match overall.state {
        Some(state) => {
            let _ = writeln!(
                out,
                "Overall: {} (the worst state among the functions examined; {} examined)",
                state.label(),
                overall.examined
            );
        }
        None => out.push_str("Overall: nothing was examined\n"),
    }
    let _ = writeln!(
        out,
        "Not examined: {}. Assumed from the built-in table: {}. Neither counts toward the \
         overall state.",
        overall.not_examined, overall.assumed
    );

    for function in &summary.functions {
        out.push('\n');
        out.push_str(&function_text(function));
    }

    if !summary.also_looked_for.is_empty() {
        out.push_str("\nAlso looked for (no function's state, and no finding, rests on these):\n");
    }
    for line in &summary.also_looked_for {
        let _ = writeln!(out, "  {}  {}", line.name, line.state.label());
        write_statements(&mut out, "      ", &line.statements);
    }

    if let Some(session) = &summary.session_during_run {
        let _ = write!(out, "\n{}", session.to_text());
    }
    if let Some(span) = &summary.run_counted_within {
        let _ = writeln!(
            out,
            "\nThe findings of the run (SOAK-001, SOAK-002) count only the lengths that began \
             and ended inside {}.",
            span.basis
        );
    }
    let _ = writeln!(out, "\nFindings: {}", summary.findings.len());
    for finding in &summary.findings {
        let _ = writeln!(
            out,
            "\n  {}  {}  {}",
            finding.id,
            finding.severity.label(),
            finding.title
        );
        let _ = writeln!(
            out,
            "      {}{}",
            finding.statement,
            basis_text(&finding.records, &finding.dissectors, &finding.header)
        );
        let _ = writeln!(out, "      {}", finding.explanation);
        if let Some(action) = finding.action {
            let _ = writeln!(out, "      What to do: {action}");
        }
    }
    out
}

mod audio;
mod clipboard;
mod markers;
mod outputs;
mod remote_desktop;
mod run;
mod sessions;

#[cfg(test)]
mod tests;
