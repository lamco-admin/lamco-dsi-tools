//! What the injection routes share: The record of an action, the record of
//! each step as it was sent, and the command around a route.
//!
//! Every step is an operation of the instrument with two times on the
//! instrument's clock, `requested` (read before the request was written) and
//! `sent` (read after the write or the flush returned), and beside them the
//! time the route's own protocol carries for the step, when it carries one.
//! The steps of one command are numbered from zero, and that number is what a
//! reader pairs a step with the event a watcher saw (`dsitell loop`).

use anyhow::Result;

use super::layout_tables::LayoutTable;
use super::vocabulary::{self, Action, Extent, Plan, Step};
use crate::capture::{CaptureSink, Gates};
use crate::cli::Bounds;
use crate::dissector::{self, Descriptor, Dissector};
use crate::lens::injection as summary;
use crate::record::{Correlation, Initiative, Kind, Native, Record};
use crate::timing::{ClockSource, Stamp};

/// One way input reaches the desktop, as `dsido` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Route {
    pub mechanism_id: &'static str,
    pub finding_prefix: &'static str,
    pub transport: &'static str,
    pub gates: Gates,
}

impl Route {
    pub(crate) fn mechanism(&self) -> (&'static str, &'static str) {
        (self.mechanism_id, self.finding_prefix)
    }

    /// The descriptor of the route's injector. It is listed in the capture
    /// like a dissector, with the gates that keep it out of `dsisee`.
    pub(crate) fn descriptor(&self) -> Descriptor {
        Descriptor {
            mechanism_id: self.mechanism_id,
            function: "input",
            transport: self.transport,
            observability: "first-party",
            finding_prefix: self.finding_prefix,
            gates: self.gates,
        }
    }
}

#[cfg(feature = "eis")]
pub(crate) const EIS: Route = Route {
    mechanism_id: "inject-eis",
    finding_prefix: "input.inject_eis",
    transport: "libei",
    gates: Gates {
        permission_dialog: true,
        needs_privilege: false,
        side_effects: true,
    },
};

#[cfg(feature = "input")]
pub(crate) const WLR: Route = Route {
    mechanism_id: "inject-wlr",
    finding_prefix: "input.inject_wlr",
    transport: "wayland",
    gates: Gates {
        permission_dialog: false,
        needs_privilege: false,
        side_effects: true,
    },
};

#[cfg(feature = "kernel")]
pub(crate) const KERNEL: Route = Route {
    mechanism_id: "inject-kernel",
    finding_prefix: "input.inject_kernel",
    transport: "kernel",
    gates: Gates {
        permission_dialog: false,
        needs_privilege: true,
        side_effects: true,
    },
};

/// What one command injects: The action, the area its positions are in, and
/// the steps it is sent as.
#[derive(Debug, Clone)]
pub(crate) struct Injection {
    pub action: Action,
    pub extent: Extent,
    pub plan: Plan,
    /// The capture this action was read from, when it is being sent again.
    pub replay_of: Option<ReplaySource>,
    /// The layout a text is typed on, when one was named. With none it is
    /// the US layout, by the table the vocabulary has always had.
    pub layout: Option<&'static LayoutTable>,
}

/// Where a replayed action came from: The route of the capture that recorded
/// it, the build that wrote that capture and when it was closed. The file's
/// name is not kept, since a path can name a person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReplaySource {
    /// The mechanism identifier of the injector that recorded the action.
    pub route: String,
    pub tool_version: String,
    pub closed: Option<String>,
}

impl Injection {
    #[cfg(test)]
    pub(crate) fn of(action: Action, extent: Extent) -> Self {
        Self::on_layout(action, extent, None)
    }

    /// The same, with a text typed on the layout named.
    pub(crate) fn on_layout(
        action: Action,
        extent: Extent,
        layout: Option<&'static LayoutTable>,
    ) -> Self {
        let plan = vocabulary::plan_on(&action, layout);
        Self {
            action,
            extent,
            plan,
            replay_of: None,
            layout,
        }
    }

    /// The table a text's keys were read from, in words for a record.
    fn key_table(&self) -> String {
        match self.layout {
            None => "US layout, kernel key codes".to_owned(),
            Some(table) => format!(
                "{} layout, kernel key codes, from the table generated from xkeyboard-config's \
                 symbols {}",
                table.name, table.symbols
            ),
        }
    }

    /// The same injection, marked as the replay of a recorded one.
    pub(crate) fn replaying(mut self, source: ReplaySource) -> Self {
        self.replay_of = Some(source);
        self
    }
}

/// One step as a route sent it.
#[derive(Debug, Clone)]
pub(crate) struct Sent {
    pub step: Step,
    /// The step's number among the steps the command sent, from zero.
    pub seq: u64,
    pub requested_ns: u64,
    pub written_ns: u64,
    /// The time the route's protocol carries for the step, as it was sent.
    pub protocol: Option<Stamp>,
    /// What the route adds in its own terms.
    pub native: Vec<(String, Native)>,
}

fn instrument(role: &str, value_ns: u64) -> Stamp {
    Stamp {
        clock: ClockSource::InstrumentArrival,
        value_ns,
        role: role.to_owned(),
    }
}

fn named(raw: u32, name: Option<String>) -> Native {
    let mut fields = vec![("raw".to_owned(), Native::U32(raw))];
    if let Some(name) = name {
        fields.push(("name".to_owned(), Native::Str(name)));
    }
    Native::Map(fields)
}

fn pressed_or_released(pressed: bool) -> Native {
    Native::Str(if pressed { "pressed" } else { "released" }.to_owned())
}

/// The fields of a step, the same on every route.
fn step_fields(step: Step, extent: Extent) -> Vec<(String, Native)> {
    match step {
        Step::Key { code, pressed } => vec![
            ("key".to_owned(), named(code, vocabulary::key_name(code))),
            ("state".to_owned(), pressed_or_released(pressed)),
        ],
        Step::Modifiers { depressed } => vec![
            ("depressed".to_owned(), Native::U32(depressed)),
            ("latched".to_owned(), Native::U32(0)),
            ("locked".to_owned(), Native::U32(0)),
            ("group".to_owned(), Native::U32(0)),
        ],
        Step::Button { code, pressed } => vec![
            (
                "button".to_owned(),
                named(code, vocabulary::button_name(code).map(str::to_owned)),
            ),
            ("state".to_owned(), pressed_or_released(pressed)),
        ],
        Step::MotionAbsolute { x, y } => vec![
            ("x".to_owned(), Native::U32(x)),
            ("y".to_owned(), Native::U32(y)),
            ("x_extent".to_owned(), Native::U32(extent.width)),
            ("y_extent".to_owned(), Native::U32(extent.height)),
        ],
        Step::Motion { dx, dy } => vec![
            ("dx".to_owned(), Native::I32(dx)),
            ("dy".to_owned(), Native::I32(dy)),
        ],
        Step::Scroll {
            horizontal,
            notches,
        } => vec![
            (
                "axis".to_owned(),
                Native::Str(if horizontal { "horizontal" } else { "vertical" }.to_owned()),
            ),
            ("notches".to_owned(), Native::I32(notches)),
        ],
        Step::TouchDown { id, x, y } | Step::TouchMotion { id, x, y } => vec![
            ("touch_id".to_owned(), Native::U32(id)),
            ("x".to_owned(), Native::U32(x)),
            ("y".to_owned(), Native::U32(y)),
            ("x_extent".to_owned(), Native::U32(extent.width)),
            ("y_extent".to_owned(), Native::U32(extent.height)),
        ],
        Step::TouchUp { id } => vec![("touch_id".to_owned(), Native::U32(id))],
        Step::Pause { .. } => Vec::new(),
    }
}

/// Whether a plan touches a touchscreen, which is when the libei route
/// selects one, the wlroots route says it has none, and the kernel route
/// waits for a witness's seat to have touch. The kernel route's helper
/// needs no such look to make its device: It makes what the steps need.
#[cfg(any(test, feature = "eis", feature = "input", feature = "kernel"))]
pub(crate) fn touches(plan: &Plan) -> bool {
    plan.steps.iter().any(|step| {
        matches!(
            step,
            Step::TouchDown { .. } | Step::TouchMotion { .. } | Step::TouchUp { .. }
        )
    })
}

/// The record of one step. A pause sends nothing and has no record.
pub(crate) fn step_record(route: &Route, sent: &Sent, extent: Extent) -> Option<Record> {
    let member = sent.step.member()?;
    let mut fields = vec![("seq".to_owned(), Native::U64(sent.seq))];
    fields.extend(step_fields(sent.step, extent));
    fields.extend(sent.native.iter().cloned());
    let mut stamps = vec![instrument("requested", sent.requested_ns)];
    stamps.extend(sent.protocol.clone());
    stamps.push(instrument("sent", sent.written_ns));
    Some(Record {
        mechanism_id: route.mechanism_id.into(),
        finding_prefix: route.finding_prefix.into(),
        member: member.to_owned(),
        kind: Kind::Op {
            initiative: Initiative::ProtocolPush,
        },
        stamps,
        instrument_arrival_ns: sent.written_ns,
        batch_ref: None,
        correlation: Some(Correlation::Positional(sent.seq)),
        resource: None,
        payload: Native::Map(fields),
    })
}

/// What the record of a text says: The text, what of it was typed and what
/// was not, the table its keys were read from, and each character that was
/// refused with why.
fn text_fields(injection: &Injection, text: &str) -> Vec<(String, Native)> {
    let mut fields = vec![
        ("text".to_owned(), Native::Str(text.to_owned())),
        (
            "typed".to_owned(),
            Native::Str(injection.plan.typed.clone()),
        ),
        (
            "skipped".to_owned(),
            Native::Str(injection.plan.skipped.clone()),
        ),
        ("key_table".to_owned(), Native::Str(injection.key_table())),
    ];
    if let Some(table) = injection.layout {
        fields.push(("layout".to_owned(), Native::Str(table.name.to_owned())));
    }
    if !injection.plan.refused.is_empty() {
        let refused = injection
            .plan
            .refused
            .iter()
            .map(|(character, why)| {
                Native::Map(vec![
                    ("character".to_owned(), Native::Str(character.to_string())),
                    (
                        "code_point".to_owned(),
                        Native::Str(format!("U+{:04X}", u32::from(*character))),
                    ),
                    ("reason".to_owned(), Native::Str(why.clone())),
                ])
            })
            .collect();
        fields.push(("refused".to_owned(), Native::List(refused)));
    }
    fields
}

/// What was asked for, before any of it is sent.
pub(crate) fn action_record(route: &Route, injection: &Injection, requested_ns: u64) -> Record {
    let mut fields = vec![(
        "action".to_owned(),
        Native::Str(injection.action.word().to_owned()),
    )];
    match &injection.action {
        Action::Key(key) => {
            fields.push(("key".to_owned(), named(key.code, Some(key.name.clone()))));
            fields.push(("shift".to_owned(), Native::Bool(key.shift)));
        }
        Action::Text(text) => fields.extend(text_fields(injection, text)),
        Action::Click { button, at } => {
            fields.push((
                "button".to_owned(),
                named(
                    button.code(),
                    vocabulary::button_name(button.code()).map(str::to_owned),
                ),
            ));
            if let Some(at) = at {
                fields.push(("x".to_owned(), Native::U32(at.x)));
                fields.push(("y".to_owned(), Native::U32(at.y)));
            }
        }
        Action::MoveTo(to) => {
            fields.push(("x".to_owned(), Native::U32(to.x)));
            fields.push(("y".to_owned(), Native::U32(to.y)));
        }
        Action::MoveBy { dx, dy } | Action::Scroll { dx, dy } => {
            fields.push(("dx".to_owned(), Native::I32(*dx)));
            fields.push(("dy".to_owned(), Native::I32(*dy)));
        }
        Action::Touch(touch) => {
            fields.push((
                "gesture".to_owned(),
                Native::Str(touch.gesture().to_owned()),
            ));
            fields.push(("touch_id".to_owned(), Native::U32(vocabulary::TOUCH_ID)));
            let (from, way) = match touch {
                vocabulary::Touch::Tap { at } => (at, None),
                vocabulary::Touch::Drag {
                    from,
                    to,
                    motions,
                    step_ms,
                } => (from, Some((to, motions, step_ms))),
            };
            fields.push(("x".to_owned(), Native::U32(from.x)));
            fields.push(("y".to_owned(), Native::U32(from.y)));
            if let Some((to, motions, step_ms)) = way {
                fields.push(("to_x".to_owned(), Native::U32(to.x)));
                fields.push(("to_y".to_owned(), Native::U32(to.y)));
                fields.push(("motions".to_owned(), Native::U32(*motions)));
                fields.push(("step_ms".to_owned(), Native::U64(*step_ms)));
            }
        }
    }
    fields.push((
        "extent".to_owned(),
        Native::Map(vec![
            ("width".to_owned(), Native::U32(injection.extent.width)),
            ("height".to_owned(), Native::U32(injection.extent.height)),
        ]),
    ));
    let to_send = injection
        .plan
        .steps
        .iter()
        .filter(|step| step.member().is_some())
        .count();
    fields.push(("steps_planned".to_owned(), Native::U64(to_send as u64)));
    if let Some(source) = &injection.replay_of {
        fields.push((
            "replay_of".to_owned(),
            Native::Map(vec![
                ("route".to_owned(), Native::Str(source.route.clone())),
                (
                    "tool_version".to_owned(),
                    Native::Str(source.tool_version.clone()),
                ),
                (
                    "closed".to_owned(),
                    source.closed.clone().map_or(Native::Null, Native::Str),
                ),
            ]),
        ));
    }
    let mut record = Record::observed_at(
        route.mechanism(),
        "action",
        Kind::Op {
            initiative: Initiative::ProtocolPush,
        },
        Native::Map(fields),
        requested_ns,
    );
    "requested".clone_into(&mut record.stamps[0].role);
    record
}

/// Whose keymap decides what the route's keys produce, as a record.
pub(crate) fn keymap_record(
    route: &Route,
    fields: Vec<(String, Native)>,
    arrival_ns: u64,
) -> Record {
    Record::observed_at(
        route.mechanism(),
        "keymap",
        Kind::Snapshot,
        Native::Map(fields),
        arrival_ns,
    )
}

/// Whether a plan presses any key, which is when a route says whose keymap
/// applies.
#[cfg(any(test, feature = "input", feature = "kernel"))]
pub(crate) fn presses_keys(plan: &Plan) -> bool {
    plan.steps
        .iter()
        .any(|step| matches!(step, Step::Key { .. }))
}

/// How often the notes of the witness windows are read while an injector
/// waits for one to have the focus.
const WITNESS_RECHECK: std::time::Duration = std::time::Duration::from_millis(50);

/// The member an injector writes its wait for a witness under.
pub(crate) const WITNESS_WAIT: &str = "witness_wait";

/// Whether a witness's note says its window has the keyboard focus. Nothing
/// for a text that is no such note.
pub(crate) fn note_says_focused(note: &str) -> Option<bool> {
    serde_json::from_str::<serde_json::Value>(note)
        .ok()?
        .get("focused")?
        .as_bool()
}

/// Whether a witness's note says a touch sent now has somewhere to arrive:
/// Its seat has the touch capability and the witness holds a `wl_touch`.
/// Nothing for a text that is no such note, and for the note of a witness
/// from before the note held its seat.
#[cfg(any(test, feature = "eis", feature = "kernel"))]
pub(crate) fn note_says_touch(note: &str) -> Option<bool> {
    let note = serde_json::from_str::<serde_json::Value>(note).ok()?;
    let capabilities = note.get("seat_capabilities")?;
    let seat_has_touch = capabilities
        .as_array()
        .is_some_and(|names| names.iter().any(|name| name == "touch"));
    Some(seat_has_touch && note.get("touch_held")?.as_bool()?)
}

/// What a wait on the notes of the witness windows came to: When it began
/// and ended, the witnesses found at the last look or why the notes could
/// not be looked for, and whether one said what was waited for.
struct NotesWaited {
    began_ns: u64,
    ended_ns: u64,
    witnesses: Result<usize, String>,
    said: bool,
}

/// Look at the notes every [`WITNESS_RECHECK`] until one says what `says`
/// asks, for `limit` at most, and sooner when the command is ended. The wait
/// is a window the command was asked to keep open, so it does not count
/// against its limit.
async fn wait_on_notes(
    limit: std::time::Duration,
    window: &crate::cli::RequestedWindow,
    mut look: impl FnMut() -> Result<Vec<String>, crate::fault::Fault>,
    says: fn(&str) -> Option<bool>,
) -> NotesWaited {
    let began_ns = crate::timing::monotonic_now_ns();
    let _open = window.open(limit);
    let end = std::time::Instant::now() + limit;
    loop {
        let notes = look();
        let said = notes
            .as_ref()
            .is_ok_and(|notes| notes.iter().any(|note| says(note) == Some(true)));
        if said || notes.is_err() || std::time::Instant::now() >= end || window.is_cut() {
            return NotesWaited {
                began_ns,
                ended_ns: crate::timing::monotonic_now_ns(),
                witnesses: notes
                    .map(|notes| notes.len())
                    .map_err(|fault| fault.message),
                said,
            };
        }
        tokio::time::sleep(WITNESS_RECHECK).await;
    }
}

/// The member an injector writes its wait for the witness's touch under.
#[cfg(any(test, feature = "eis", feature = "kernel"))]
pub(crate) const TOUCH_WAIT: &str = "touch_wait";

/// The member an injector writes a settle before its first touch step
/// under, and the kernel route its device's settle before the first step.
#[cfg(any(test, feature = "eis", feature = "kernel"))]
pub(crate) const SETTLE: &str = "settle";

/// How an injector told to wait for a witness waits for its touch: For how
/// long at most, and the command's window, which the wait is kept out of.
#[cfg(any(test, feature = "eis", feature = "kernel"))]
#[derive(Clone)]
pub(crate) struct WitnessTouch {
    pub limit: std::time::Duration,
    pub window: std::sync::Arc<crate::cli::RequestedWindow>,
}

/// What waiting for a witness's seat to have touch came to.
#[cfg(any(test, feature = "eis", feature = "kernel"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TouchWaited {
    pub began_ns: u64,
    pub ended_ns: u64,
    pub limit: std::time::Duration,
    pub witnesses: Result<usize, String>,
    /// Whether a witness's note said its seat had touch and it held a
    /// `wl_touch` when the wait ended. The steps are sent either way: A
    /// touch with nowhere to arrive reaches nothing, and `dsitell loop`
    /// says what the seat had.
    pub touch: bool,
}

/// Wait until a witness's note says a touch has somewhere to arrive, for
/// `limit` at most.
#[cfg(any(test, feature = "eis", feature = "kernel"))]
pub(crate) async fn wait_for_touch(
    wait: &WitnessTouch,
    look: impl FnMut() -> Result<Vec<String>, crate::fault::Fault>,
) -> TouchWaited {
    let waited = wait_on_notes(wait.limit, &wait.window, look, note_says_touch).await;
    TouchWaited {
        began_ns: waited.began_ns,
        ended_ns: waited.ended_ns,
        limit: wait.limit,
        witnesses: waited.witnesses,
        touch: waited.said,
    }
}

/// The wait for the witness's touch as a record. Its two stamps are its own,
/// and the first touch step is requested after it, so that no figure of a
/// step holds it.
#[cfg(any(test, feature = "eis", feature = "kernel"))]
pub(crate) fn touch_wait_record(route: &Route, waited: &TouchWaited) -> Record {
    let mut record = Record::observed_at(
        route.mechanism(),
        TOUCH_WAIT,
        Kind::Snapshot,
        Native::Map(vec![
            ("touch".to_owned(), Native::Bool(waited.touch)),
            (
                "limit_ms".to_owned(),
                Native::U64(u64::try_from(waited.limit.as_millis()).unwrap_or(u64::MAX)),
            ),
            (
                "witnesses".to_owned(),
                match &waited.witnesses {
                    Ok(count) => Native::U64(*count as u64),
                    Err(why) => Native::not_read(why.clone()),
                },
            ),
        ]),
        waited.ended_ns,
    );
    record
        .stamps
        .insert(0, instrument("wait_started", waited.began_ns));
    record
}

/// A settle as a record: How long was asked for, and when it began and
/// ended. The step after it is requested only then, so that no figure of a
/// step holds it.
#[cfg(any(test, feature = "eis", feature = "kernel"))]
pub(crate) fn settle_record(
    route: &Route,
    settle_ms: u64,
    (began_ns, ended_ns): (u64, u64),
) -> Record {
    Record {
        mechanism_id: route.mechanism_id.into(),
        finding_prefix: route.finding_prefix.into(),
        member: SETTLE.to_owned(),
        kind: Kind::Snapshot,
        stamps: vec![
            instrument("settle_started", began_ns),
            instrument("settle_ended", ended_ns),
        ],
        instrument_arrival_ns: ended_ns,
        batch_ref: None,
        correlation: None,
        resource: None,
        payload: Native::Map(vec![("settle_ms".to_owned(), Native::U64(settle_ms))]),
    }
}

/// What waiting for a witness came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WitnessWaited {
    pub began_ns: u64,
    pub ended_ns: u64,
    pub limit: std::time::Duration,
    /// The witnesses whose notes were found at the last look, or why the
    /// notes could not be looked for.
    pub witnesses: Result<usize, String>,
    pub focused: bool,
}

/// The wait as a record. Its two stamps are its own, before any step is
/// requested, so that no figure of a step holds it.
pub(crate) fn witness_wait_record(route: &Route, waited: &WitnessWaited) -> Record {
    let mut record = Record::observed_at(
        route.mechanism(),
        WITNESS_WAIT,
        Kind::Snapshot,
        Native::Map(vec![
            ("focused".to_owned(), Native::Bool(waited.focused)),
            (
                "limit_ms".to_owned(),
                Native::U64(u64::try_from(waited.limit.as_millis()).unwrap_or(u64::MAX)),
            ),
            (
                "witnesses".to_owned(),
                match &waited.witnesses {
                    Ok(count) => Native::U64(*count as u64),
                    Err(why) => Native::not_read(why.clone()),
                },
            ),
        ]),
        waited.ended_ns,
    );
    record
        .stamps
        .insert(0, instrument("wait_started", waited.began_ns));
    record
}

/// Wait until a witness window says it has the keyboard focus, for `limit`
/// at most, and sooner when the command is ended. The wait is a window the
/// command was asked to keep open, so it does not count against its limit.
async fn wait_for_witness(
    limit: std::time::Duration,
    window: &crate::cli::RequestedWindow,
    look: impl FnMut() -> Result<Vec<String>, crate::fault::Fault>,
) -> WitnessWaited {
    let waited = wait_on_notes(limit, window, look, note_says_focused).await;
    WitnessWaited {
        began_ns: waited.began_ns,
        ended_ns: waited.ended_ns,
        limit,
        witnesses: waited.witnesses,
        focused: waited.said,
    }
}

/// Why nothing was sent after a wait in which no witness had the focus.
fn no_witness_focused(waited: &WitnessWaited) -> crate::fault::Fault {
    let found = match &waited.witnesses {
        Ok(0) => "no witness window left a note: Start `dsisee input witness` first".to_owned(),
        Ok(count) => format!(
            "{count} witness window(s) left a note, and none of them has the keyboard focus"
        ),
        Err(why) => format!("the notes of the witness windows could not be looked for ({why})"),
    };
    crate::fault::Fault::not_available(format!(
        "nothing was sent: --wait-witness waited {} ms for a witness window to have the keyboard \
         focus, and {found}. Keys sent now would go to whatever has it",
        waited.limit.as_millis()
    ))
}

/// An injector that first waits for a witness window to have the keyboard
/// focus, and sends nothing when none has it by the end of the wait. It is
/// listed in the capture as the injector it wraps, with the record of the
/// wait in front of that injector's own.
struct AfterWitness<'a> {
    injector: &'a mut dyn Dissector,
    route: Route,
    limit: std::time::Duration,
    window: std::sync::Arc<crate::cli::RequestedWindow>,
}

#[async_trait::async_trait(?Send)]
impl Dissector for AfterWitness<'_> {
    fn descriptor(&self) -> &Descriptor {
        self.injector.descriptor()
    }

    async fn observe(&mut self) -> Result<Vec<Record>, dissector::FellShort> {
        let waited = wait_for_witness(
            self.limit,
            &self.window,
            crate::transport::machine::witnesses_announced,
        )
        .await;
        let wait = witness_wait_record(&self.route, &waited);
        if !waited.focused {
            return Err(dissector::FellShort::after(
                vec![wait],
                no_witness_focused(&waited),
            ));
        }
        match self.injector.observe().await {
            Ok(mut records) => {
                records.insert(0, wait);
                Ok(records)
            }
            Err(mut short) => {
                short.records.insert(0, wait);
                Err(short)
            }
        }
    }
}

/// Run a route's injector, write the capture, and say what was sent.
///
/// The capture is written whether or not the route worked: An injector that
/// fell short is listed in it with how, beside the records of what it had
/// done until then, which is what lets a reader of the file tell a route that
/// failed from one that was refused or is not there, and see how far it came.
/// The same goes for a command the time limit or a signal ended. The command
/// then still ends as a failure. A command whose every character has no key
/// has nothing to send, and says so before anything is opened.
///
/// With `wait_witness`, the injector is started only once a witness window
/// has said it has the keyboard focus, and not at all when none has by then.
pub(crate) async fn run(
    injector: &mut dyn Dissector,
    injection: &Injection,
    wait_witness: Option<(Route, std::time::Duration)>,
    sink: &CaptureSink,
    bounds: &Bounds,
) -> Result<()> {
    if !injection
        .plan
        .steps
        .iter()
        .any(|step| step.member().is_some())
    {
        anyhow::bail!(
            "nothing to send: No character of the text has a key in the table of the {} layout \
             (not typed: \"{}\")",
            injection.layout.map_or("US", |table| table.name),
            injection.plan.skipped
        );
    }
    let budget = bounds.working_time();
    let taken = match wait_witness {
        Some((route, limit)) => {
            let mut waiting = AfterWitness {
                injector,
                route,
                limit,
                window: std::sync::Arc::clone(&bounds.window),
            };
            dissector::capture_within("dsido", &mut waiting, &budget).await
        }
        None => dissector::capture_within("dsido", injector, &budget).await,
    };
    let said = summary::summarize(&taken.capture.records);
    if !sink.emit(&taken.capture.with_summary(&said))? && taken.complete() {
        print!("{}", summary::to_text(&said));
        // Only the libei route opens a session that takes a token.
        #[cfg(feature = "eis")]
        print!(
            "{}",
            crate::lens::restore_token::sessions_text(&taken.capture.records)
        );
    }
    if let Some(note) = taken.cut_short_note() {
        eprintln!("{note}");
    }
    taken.verdict()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drive::vocabulary::{BTN_LEFT, ButtonChoice, NamedKey, Point};

    const TEST_ROUTE: Route = Route {
        mechanism_id: "inject-wlr",
        finding_prefix: "input.inject_wlr",
        transport: "wayland",
        gates: Gates {
            permission_dialog: false,
            needs_privilege: false,
            side_effects: true,
        },
    };

    const EXTENT: Extent = Extent {
        width: 1920,
        height: 1080,
    };

    fn sent(step: Step, seq: u64) -> Sent {
        Sent {
            step,
            seq,
            requested_ns: 1_000 + seq * 10,
            written_ns: 1_005 + seq * 10,
            protocol: Some(Stamp {
                clock: ClockSource::ClientMonotonic,
                value_ns: 1_000_000,
                role: "time".to_owned(),
            }),
            native: vec![("time_ms".to_owned(), Native::U32(1))],
        }
    }

    #[test]
    fn a_step_has_both_of_the_instruments_times_and_the_protocols_own() {
        let record = step_record(
            &TEST_ROUTE,
            &sent(
                Step::Key {
                    code: 30,
                    pressed: true,
                },
                4,
            ),
            EXTENT,
        )
        .unwrap();
        assert_eq!(record.member, "key");
        assert_eq!(record.mechanism_id, "inject-wlr");
        assert!(matches!(record.kind, Kind::Op { .. }));
        assert!(matches!(
            record.correlation,
            Some(Correlation::Positional(4))
        ));
        let roles: Vec<&str> = record.stamps.iter().map(|s| s.role.as_str()).collect();
        assert_eq!(roles, ["requested", "time", "sent"]);
        assert_eq!(record.stamp("requested").unwrap().value_ns, 1_040);
        assert_eq!(record.stamp("sent").unwrap().value_ns, 1_045);
        assert_eq!(
            record.stamp("time").unwrap().clock,
            ClockSource::ClientMonotonic
        );
        assert_eq!(record.instrument_arrival_ns, 1_045);
        assert_eq!(record.field("seq").and_then(Native::as_u64), Some(4));
        assert_eq!(
            record.payload.at(&["key", "raw"]).and_then(Native::as_u64),
            Some(30)
        );
        assert_eq!(
            record.payload.at(&["key", "name"]).and_then(Native::as_str),
            Some("a")
        );
        assert_eq!(
            record.field("state").and_then(Native::as_str),
            Some("pressed")
        );
        assert_eq!(record.field("time_ms").and_then(Native::as_u64), Some(1));
    }

    #[test]
    fn each_kind_of_step_is_recorded_under_the_same_name_on_every_route() {
        let steps = [
            (
                Step::Button {
                    code: BTN_LEFT,
                    pressed: false,
                },
                "button",
            ),
            (Step::MotionAbsolute { x: 5, y: 6 }, "motion_absolute"),
            (Step::Motion { dx: -3, dy: 4 }, "motion"),
            (
                Step::Scroll {
                    horizontal: true,
                    notches: -2,
                },
                "scroll",
            ),
            (Step::Modifiers { depressed: 1 }, "modifiers"),
        ];
        for (step, member) in steps {
            let record = step_record(&TEST_ROUTE, &sent(step, 0), EXTENT).unwrap();
            assert_eq!(record.member, member);
        }
        let absolute = step_record(
            &TEST_ROUTE,
            &sent(Step::MotionAbsolute { x: 5, y: 6 }, 0),
            EXTENT,
        )
        .unwrap();
        assert_eq!(
            absolute.field("x_extent").and_then(Native::as_u64),
            Some(1920)
        );
        let scroll = step_record(
            &TEST_ROUTE,
            &sent(
                Step::Scroll {
                    horizontal: true,
                    notches: -2,
                },
                0,
            ),
            EXTENT,
        )
        .unwrap();
        assert_eq!(
            scroll.field("axis").and_then(Native::as_str),
            Some("horizontal")
        );
        assert!(matches!(scroll.field("notches"), Some(Native::I32(-2))));
        // A pause is time, and nothing was sent for it.
        assert!(step_record(&TEST_ROUTE, &sent(Step::Pause { ms: 30 }, 0), EXTENT).is_none());
    }

    #[test]
    fn the_action_says_what_was_asked_for_and_what_of_a_text_has_no_key() {
        let text = Injection::of(Action::Text("aé".to_owned()), EXTENT);
        let record = action_record(&TEST_ROUTE, &text, 900);
        assert_eq!(record.member, "action");
        assert_eq!(record.stamp("requested").unwrap().value_ns, 900);
        assert_eq!(
            record.field("action").and_then(Native::as_str),
            Some("text")
        );
        assert_eq!(record.field("typed").and_then(Native::as_str), Some("a"));
        assert_eq!(record.field("skipped").and_then(Native::as_str), Some("é"));
        assert_eq!(
            record.field("steps_planned").and_then(Native::as_u64),
            Some(2)
        );

        let click = Injection::of(
            Action::Click {
                button: ButtonChoice::Left,
                at: Some(Point { x: 640, y: 400 }),
            },
            EXTENT,
        );
        let record = action_record(&TEST_ROUTE, &click, 1);
        assert_eq!(record.field("x").and_then(Native::as_u64), Some(640));
        assert_eq!(
            record
                .payload
                .at(&["button", "name"])
                .and_then(Native::as_str),
            Some("left")
        );
        assert_eq!(
            record
                .payload
                .at(&["extent", "height"])
                .and_then(Native::as_u64),
            Some(1080)
        );

        let key = Injection::of(
            Action::Key(NamedKey {
                name: "enter".to_owned(),
                code: 28,
                shift: false,
            }),
            EXTENT,
        );
        assert!(presses_keys(&key.plan));
        assert!(!presses_keys(&click.plan));
    }
    fn note(focused: bool) -> String {
        format!(r#"{{"pid":4242,"app_id":"dsisee-input-witness","focused":{focused},"at_ns":7}}"#)
    }

    #[test]
    fn a_text_on_a_named_layout_records_the_layout_and_each_refused_character_with_why() {
        use crate::drive::layout_tables::DE;

        let text = Injection::on_layout(Action::Text("z^".to_owned()), EXTENT, Some(&DE));
        let record = action_record(&TEST_ROUTE, &text, 5);
        assert_eq!(record.field("layout").and_then(Native::as_str), Some("de"));
        assert_eq!(record.field("typed").and_then(Native::as_str), Some("z"));
        assert_eq!(record.field("skipped").and_then(Native::as_str), Some("^"));
        let table = record.field("key_table").and_then(Native::as_str).unwrap();
        assert!(table.starts_with("de layout, kernel key codes"), "{table}");
        assert!(table.contains("pc+de+inet(evdev)"), "{table}");
        let refused = summary::refused_characters(&record);
        assert_eq!(refused.len(), 1);
        assert_eq!(
            (
                refused[0].character.as_str(),
                refused[0].code_point.as_str()
            ),
            ("^", "U+005E")
        );
        assert!(refused[0].reason.contains("dead key (dead_circumflex)"));
        let said = summary::summarize(std::slice::from_ref(&record));
        assert_eq!(said.layout.as_deref(), Some("de"));
        assert!(
            summary::facts_text(&said)
                .contains("Not typed (refused by the table of the de layout)")
        );

        // Without a layout the record is what it always was, with the reason added.
        let us = action_record(
            &TEST_ROUTE,
            &Injection::of(Action::Text("a\u{e9}".to_owned()), EXTENT),
            5,
        );
        assert!(us.field("layout").is_none());
        assert_eq!(
            us.field("key_table").and_then(Native::as_str),
            Some("US layout, kernel key codes")
        );
        assert_eq!(summary::refused_characters(&us)[0].code_point, "U+00E9");
    }

    #[test]
    fn a_witness_note_says_whether_its_window_has_the_focus_and_other_text_says_nothing() {
        assert_eq!(note_says_focused(&note(true)), Some(true));
        assert_eq!(note_says_focused(&note(false)), Some(false));
        assert_eq!(note_says_focused("{}"), None);
        assert_eq!(note_says_focused("not a note"), None);
        assert_eq!(note_says_focused(r#"{"focused":"yes"}"#), None);
    }

    #[tokio::test]
    async fn the_wait_ends_when_a_witness_has_the_focus_or_the_limit_or_the_command_does() {
        let window = crate::cli::RequestedWindow::default();
        let limit = std::time::Duration::from_secs(20);
        // The third look finds a witness with the focus.
        let mut looks = 0;
        let waited = wait_for_witness(limit, &window, || {
            looks += 1;
            Ok(vec![note(false), note(looks >= 3)])
        })
        .await;
        assert!(waited.focused);
        assert_eq!(waited.witnesses, Ok(2));
        assert_eq!(looks, 3);
        assert!(waited.ended_ns >= waited.began_ns + 2 * 50_000_000);

        // No witness gets it: The wait lasts its limit and no longer.
        let short = std::time::Duration::from_millis(120);
        let began = std::time::Instant::now();
        let waited = wait_for_witness(short, &window, || Ok(vec![note(false)])).await;
        assert!(!waited.focused);
        assert!(began.elapsed() >= short && began.elapsed() < limit);
        let refused = no_witness_focused(&waited);
        assert_eq!(refused.kind, crate::fault::FaultKind::NotAvailable);
        assert!(
            refused
                .message
                .contains("1 witness window(s) left a note, and none of them has"),
            "{refused}"
        );
        assert!(refused.message.starts_with("nothing was sent"), "{refused}");

        // No witness at all, and notes that cannot be looked for.
        let none = wait_for_witness(short, &window, || Ok(Vec::new())).await;
        assert!(
            no_witness_focused(&none)
                .message
                .contains("Start `dsisee input witness`")
        );
        let nowhere = wait_for_witness(limit, &window, || {
            Err(crate::fault::Fault::not_available(
                "XDG_RUNTIME_DIR is not set",
            ))
        })
        .await;
        assert_eq!(
            nowhere.witnesses,
            Err("XDG_RUNTIME_DIR is not set".to_owned())
        );
        assert!(!nowhere.focused);

        // A command that is ended does not wait out the limit.
        window.cut_short(crate::capture::CutShortBy::Interrupted);
        let began = std::time::Instant::now();
        let cut = wait_for_witness(limit, &window, || Ok(vec![note(false)])).await;
        assert!(!cut.focused);
        assert!(began.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn the_wait_is_a_record_with_two_stamps_of_its_own_and_no_step() {
        let waited = WitnessWaited {
            began_ns: 1_000,
            ended_ns: 9_000,
            limit: std::time::Duration::from_secs(20),
            witnesses: Ok(1),
            focused: true,
        };
        let record = witness_wait_record(&TEST_ROUTE, &waited);
        assert_eq!(record.member, WITNESS_WAIT);
        assert_eq!(record.mechanism_id, "inject-wlr");
        assert_eq!(record.stamp("wait_started").unwrap().value_ns, 1_000);
        assert_eq!(record.stamp("observed").unwrap().value_ns, 9_000);
        assert_eq!(
            record.field("limit_ms").and_then(Native::as_u64),
            Some(20_000)
        );
        // No lens takes it for a step, so no figure of a step holds the wait.
        assert_eq!(summary::steps(std::slice::from_ref(&record)).count(), 0);
        let said = summary::summarize(std::slice::from_ref(&record));
        let wait = said.witness_wait.clone().unwrap();
        assert_eq!(
            (wait.focused, wait.waited_ns, wait.limit_ms),
            (true, Some(8_000), Some(20_000))
        );
        assert!(summary::facts_text(&said).contains("is in no figure of a step"));

        let unlooked = WitnessWaited {
            witnesses: Err("no runtime directory".to_owned()),
            focused: false,
            ..waited
        };
        let record = witness_wait_record(&TEST_ROUTE, &unlooked);
        assert_eq!(
            record.field("witnesses").and_then(Native::why_not_read),
            Some("no runtime directory")
        );
    }

    fn seat_note(capabilities: &serde_json::Value, touch_held: bool) -> String {
        serde_json::json!({
            "focused": true,
            "seat_capabilities": capabilities,
            "touch_held": touch_held,
        })
        .to_string()
    }

    #[test]
    fn a_note_says_touch_only_where_the_seat_has_it_and_the_witness_holds_wl_touch() {
        let all = serde_json::json!(["pointer", "keyboard", "touch"]);
        assert_eq!(note_says_touch(&seat_note(&all, true)), Some(true));
        assert_eq!(note_says_touch(&seat_note(&all, false)), Some(false));
        assert_eq!(
            note_says_touch(&seat_note(&serde_json::json!(["pointer"]), false)),
            Some(false)
        );
        // Before the seat has said anything.
        assert_eq!(
            note_says_touch(&seat_note(&serde_json::Value::Null, false)),
            Some(false)
        );
        // A witness of the build whose note held the focus alone.
        assert_eq!(note_says_touch(&note(true)), None);
        assert_eq!(note_says_touch("not a note"), None);
    }

    #[tokio::test]
    async fn the_touch_wait_ends_when_a_note_says_touch_or_at_its_limit() {
        let wait = WitnessTouch {
            limit: std::time::Duration::from_secs(20),
            window: std::sync::Arc::new(crate::cli::RequestedWindow::default()),
        };
        // The seat gains touch at the second look, and the witness asks for
        // wl_touch at the third.
        let mut looks = 0;
        let waited = wait_for_touch(&wait, || {
            looks += 1;
            let seat = if looks >= 2 {
                serde_json::json!(["pointer", "keyboard", "touch"])
            } else {
                serde_json::json!(["pointer", "keyboard"])
            };
            Ok(vec![seat_note(&seat, looks >= 3)])
        })
        .await;
        assert!(waited.touch);
        assert_eq!(looks, 3);
        assert_eq!(waited.witnesses, Ok(1));
        assert!(waited.ended_ns >= waited.began_ns + 2 * 50_000_000);

        let short = WitnessTouch {
            limit: std::time::Duration::from_millis(120),
            ..wait
        };
        let began = std::time::Instant::now();
        let waited = wait_for_touch(&short, || Ok(vec![note(true)])).await;
        assert!(!waited.touch);
        assert!(began.elapsed() >= short.limit);
        assert!(began.elapsed() < std::time::Duration::from_secs(20));
    }

    #[test]
    fn the_touch_wait_and_a_settle_are_records_of_their_own_and_no_step() {
        let waited = TouchWaited {
            began_ns: 2_000,
            ended_ns: 7_000,
            limit: std::time::Duration::from_secs(40),
            witnesses: Ok(1),
            touch: true,
        };
        let wait = touch_wait_record(&TEST_ROUTE, &waited);
        assert_eq!(wait.member, TOUCH_WAIT);
        assert_eq!(wait.stamp("wait_started").unwrap().value_ns, 2_000);
        assert_eq!(wait.stamp("observed").unwrap().value_ns, 7_000);
        assert!(matches!(wait.field("touch"), Some(Native::Bool(true))));
        assert_eq!(
            wait.field("limit_ms").and_then(Native::as_u64),
            Some(40_000)
        );

        let settle = settle_record(&TEST_ROUTE, 200, (10_000, 210_000));
        assert_eq!(settle.member, SETTLE);
        assert_eq!(settle.stamp("settle_started").unwrap().value_ns, 10_000);
        assert_eq!(settle.stamp("settle_ended").unwrap().value_ns, 210_000);
        assert_eq!(
            settle.field("settle_ms").and_then(Native::as_u64),
            Some(200)
        );

        let records = [wait, settle];
        assert_eq!(summary::steps(&records).count(), 0);
        let said = summary::summarize(&records);
        let before = said.before_first_step.unwrap();
        assert_eq!(before.touch_waited_ns, Some(5_000));
        assert_eq!(before.touch, Some(true));
        assert_eq!(before.settled_ns, Some(200_000));
        assert!(summary::facts_text(&said).contains("in no figure of a step"));
    }

    /// An injector that says whether it was started.
    struct Counting {
        descriptor: Descriptor,
        started: bool,
    }

    #[async_trait::async_trait(?Send)]
    impl Dissector for Counting {
        fn descriptor(&self) -> &Descriptor {
            &self.descriptor
        }

        async fn observe(&mut self) -> Result<Vec<Record>, dissector::FellShort> {
            self.started = true;
            Ok(Vec::new())
        }
    }

    #[tokio::test]
    async fn an_injector_told_to_wait_is_not_started_while_no_witness_has_the_focus() {
        // No witness window runs beside a test, so the wait ends unfocused.
        let mut injector = Counting {
            descriptor: TEST_ROUTE.descriptor(),
            started: false,
        };
        let mut waiting = AfterWitness {
            injector: &mut injector,
            route: TEST_ROUTE,
            limit: std::time::Duration::from_millis(60),
            window: std::sync::Arc::default(),
        };
        assert_eq!(waiting.descriptor().mechanism_id, "inject-wlr");
        let short = waiting.observe().await.unwrap_err();
        assert_eq!(short.fault.kind, crate::fault::FaultKind::NotAvailable);
        assert_eq!(short.records.len(), 1);
        assert_eq!(short.records[0].member, WITNESS_WAIT);
        assert!(!injector.started);
    }

    #[test]
    fn a_touch_step_has_the_same_fields_on_every_route_and_names_its_point() {
        let down = step_record(
            &TEST_ROUTE,
            &sent(
                Step::TouchDown {
                    id: 0,
                    x: 640,
                    y: 400,
                },
                0,
            ),
            EXTENT,
        )
        .unwrap();
        assert_eq!(down.member, "touch_down");
        assert_eq!(down.field("touch_id").and_then(Native::as_u64), Some(0));
        assert_eq!(down.field("x").and_then(Native::as_u64), Some(640));
        assert_eq!(down.field("y_extent").and_then(Native::as_u64), Some(1080));
        assert!(down.stamp("requested").is_some() && down.stamp("sent").is_some());
        let up = step_record(&TEST_ROUTE, &sent(Step::TouchUp { id: 0 }, 1), EXTENT).unwrap();
        assert_eq!(up.member, "touch_up");
        assert!(up.field("x").is_none());

        let drag = Injection::of(
            Action::Touch(vocabulary::Touch::Drag {
                from: Point { x: 100, y: 200 },
                to: Point { x: 500, y: 100 },
                motions: 4,
                step_ms: 25,
            }),
            EXTENT,
        );
        assert!(touches(&drag.plan));
        let action = action_record(&TEST_ROUTE, &drag, 7);
        assert_eq!(
            action.field("action").and_then(Native::as_str),
            Some("touch")
        );
        assert_eq!(
            action.field("gesture").and_then(Native::as_str),
            Some("drag")
        );
        assert_eq!(action.field("to_x").and_then(Native::as_u64), Some(500));
        assert_eq!(action.field("motions").and_then(Native::as_u64), Some(4));
        assert_eq!(action.field("step_ms").and_then(Native::as_u64), Some(25));
        // Each motion has its time after it, so the drag is no burst.
        let pauses: Vec<u64> = drag
            .plan
            .steps
            .iter()
            .filter_map(|step| match step {
                Step::Pause { ms } => Some(*ms),
                _ => None,
            })
            .collect();
        assert_eq!(pauses, [30, 25, 25, 25, 25]);
        // A finger down, four motions and the lift.
        assert_eq!(
            action.field("steps_planned").and_then(Native::as_u64),
            Some(6)
        );
        let key = Injection::of(
            Action::Key(NamedKey {
                name: "a".to_owned(),
                code: 30,
                shift: false,
            }),
            EXTENT,
        );
        assert!(!touches(&key.plan));
    }
}
