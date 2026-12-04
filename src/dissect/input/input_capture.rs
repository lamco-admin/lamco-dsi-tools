//! Input toward a program: The `InputCapture` portal, which is how a program
//! such as a software KVM takes the pointer and keyboard when the pointer
//! leaves the screen.
//!
//! The dissector opens a session as a first-time caller would and records
//! what the portal reports: The interface version, the capabilities it
//! supports and those it granted, the zones (the rectangles of the desktop a
//! barrier may be put on), and its answer to a barrier on each edge of each
//! zone. Each step is an operation with a start and an end, and the step a
//! person answers is marked, as in the other portal sessions.
//!
//! That much captures nothing, and is all `dsisee` does. A barrier only acts
//! once the session is enabled, and enabling changes how the machine
//! behaves: The pointer is taken from the desktop when it crosses a barrier.
//! So the dissector enables the session only when its caller says it may,
//! which `dsido` does and `dsisee` cannot. Enabled, it records each
//! activation the portal reports, with the barrier that was crossed and
//! where, and gives the input back at once with `Release`, so that nobody is
//! left without a pointer while the session is being looked at.

use std::fmt::Write;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use futures::StreamExt;

use crate::capture::{CaptureSink, Gates};
use crate::cli::DialogArgs;
use crate::cli::{Bounds, RequestedWindow};
use crate::dissect::protocols::portal;
use crate::dissector::{self, Descriptor, Dissector, FellShort};
use crate::record::{Initiative, Kind, Native, Phase, Record, ResKind, Resource};
use crate::timing::{self, MeasuredDuration, Stamp};
use crate::transport::Fault;
use crate::transport::input_capture::{self, BarriersSet, CaptureSession, Zone};
use crate::transport::portal_session::{self, DialogWait};

pub(crate) const MECHANISM_ID: &str = "input-capture";
const FINDING_PREFIX: &str = "input.input_capture";
const MECHANISM: (&str, &str) = (MECHANISM_ID, FINDING_PREFIX);

/// The portal's capability bits.
const CAPABILITIES: &[(u32, &str)] = &[(1, "keyboard"), (2, "pointer"), (4, "touchscreen")];

/// A kind of input to ask the portal for.
#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CapabilityChoice {
    Keyboard,
    Pointer,
    Touchscreen,
}

impl CapabilityChoice {
    fn bit(self) -> u32 {
        match self {
            Self::Keyboard => 1,
            Self::Pointer => 2,
            Self::Touchscreen => 4,
        }
    }
}

#[derive(clap::Parser, Debug, Clone)]
pub(crate) struct InputCaptureArgs {
    /// How long to keep the session and record its signals, in seconds
    #[arg(short, long)]
    pub duration: Option<u64>,

    /// The kinds of input to ask for, separated by commas
    #[arg(
        long,
        value_enum,
        value_delimiter = ',',
        default_value = "keyboard,pointer"
    )]
    pub capabilities: Vec<CapabilityChoice>,

    #[command(flatten)]
    pub dialog: DialogArgs,
}

impl InputCaptureArgs {
    fn bits(&self) -> u32 {
        self.capabilities
            .iter()
            .fold(0, |bits, kind| bits | kind.bit())
    }
}

/// What a caller asks of the dissector.
#[derive(Debug, Clone)]
struct Plan {
    capabilities: u32,
    /// Enable the session, which lets a barrier take the pointer. Only a
    /// caller that may change the machine sets this.
    enable: bool,
    watch: Duration,
}

fn phase_record(phase: &portal_session::Phase) -> Record {
    portal::step_record(MECHANISM, phase)
}

fn snapshot(member: &str, fields: Vec<(String, Native)>, arrival_ns: u64) -> Record {
    Record::observed_at(
        MECHANISM,
        member,
        Kind::Snapshot,
        Native::Map(fields),
        arrival_ns,
    )
}

fn signal(member: &str, fields: Vec<(String, Native)>, arrival_ns: u64) -> Record {
    Record::observed_at(
        MECHANISM,
        member,
        Kind::Event,
        Native::Map(fields),
        arrival_ns,
    )
}

/// A call the instrument made, with when it asked and when it was answered,
/// and what the answer was.
fn call_record(
    member: &str,
    mut fields: Vec<(String, Native)>,
    answered: &Result<(), Fault>,
    took: &MeasuredDuration,
) -> Record {
    fields.push((
        "answer".to_owned(),
        match answered {
            Ok(()) => Native::Str("ok".to_owned()),
            Err(fault) => Native::not_read(fault.to_string()),
        },
    ));
    let mut record = Record::observed_at(
        MECHANISM,
        member,
        Kind::Op {
            initiative: Initiative::ProtocolPush,
        },
        Native::Map(fields),
        took.end.value_ns,
    );
    record.stamps = vec![took.start.clone(), took.end.clone()];
    record
}

fn capabilities_record(session: &CaptureSession, arrival_ns: u64) -> Record {
    snapshot(
        "capabilities",
        vec![
            (
                "supported".to_owned(),
                match &session.supported {
                    Ok(bits) => Native::bitmask(*bits, CAPABILITIES),
                    Err(fault) => Native::not_read(fault.to_string()),
                },
            ),
            (
                "requested".to_owned(),
                Native::bitmask(session.requested, CAPABILITIES),
            ),
            (
                "granted".to_owned(),
                Native::bitmask(session.granted, CAPABILITIES),
            ),
        ],
        arrival_ns,
    )
}

fn zone_record(index: usize, zone: Zone, zone_set: u32, arrival_ns: u64) -> Record {
    let mut record = snapshot(
        "zone",
        vec![
            ("zone_set".to_owned(), Native::U32(zone_set)),
            ("index".to_owned(), Native::U64(index as u64)),
            ("width".to_owned(), Native::U32(zone.width)),
            ("height".to_owned(), Native::U32(zone.height)),
            ("x_offset".to_owned(), Native::I32(zone.x_offset)),
            ("y_offset".to_owned(), Native::I32(zone.y_offset)),
        ],
        arrival_ns,
    );
    record.resource = Some(Resource {
        kind: "zone".to_owned(),
        id: index as u64,
        phase: Phase::Created,
    });
    record
}

/// One barrier the instrument asked for, and whether the portal took it.
fn barrier_records(set: &BarriersSet, arrival_ns: u64) -> Vec<Record> {
    set.asked
        .iter()
        .map(|barrier| {
            let (x1, y1, x2, y2) = barrier.line;
            let mut record = Record::observed_at(
                MECHANISM,
                "barrier",
                Kind::Op {
                    initiative: Initiative::ProtocolPush,
                },
                Native::Map(vec![
                    ("id".to_owned(), Native::U32(barrier.id)),
                    ("zone_set".to_owned(), Native::U32(set.zone_set)),
                    ("zone".to_owned(), Native::U64(barrier.zone as u64)),
                    ("edge".to_owned(), Native::Str(barrier.edge.to_owned())),
                    ("x1".to_owned(), Native::I32(x1)),
                    ("y1".to_owned(), Native::I32(y1)),
                    ("x2".to_owned(), Native::I32(x2)),
                    ("y2".to_owned(), Native::I32(y2)),
                    (
                        "accepted".to_owned(),
                        Native::Bool(!set.failed.contains(&barrier.id)),
                    ),
                ]),
                arrival_ns,
            );
            record.resource = Some(Resource {
                kind: "barrier".to_owned(),
                id: u64::from(barrier.id),
                phase: Phase::Created,
            });
            record
        })
        .collect()
}

/// The records of a session up to its barriers, in the order things
/// happened.
fn session_records(session: &CaptureSession) -> Vec<Record> {
    let mut records = vec![portal::found_before_record(MECHANISM, &session.frontend)];
    for phase in &session.phases {
        records.push(phase_record(phase));
        let ended_ns = phase.span.end.value_ns;
        match phase.name {
            "connect_portal" => records.push(snapshot(
                "input_capture_version",
                vec![("version".to_owned(), Native::U32(session.version))],
                ended_ns,
            )),
            // The grant is the answer to the step a person decides, which
            // version 1 makes `CreateSession` and later versions `Start`.
            _ if phase.awaits_person => records.push(capabilities_record(session, ended_ns)),
            "get_zones" => {
                records.push(snapshot(
                    "zones",
                    vec![
                        ("zone_set".to_owned(), Native::U32(session.zone_set)),
                        ("count".to_owned(), Native::U64(session.zones.len() as u64)),
                    ],
                    ended_ns,
                ));
                records.extend(
                    session
                        .zones
                        .iter()
                        .enumerate()
                        .map(|(index, zone)| zone_record(index, *zone, session.zone_set, ended_ns)),
                );
            }
            "set_pointer_barriers" => {
                if let Some(set) = &session.barriers {
                    records.extend(barrier_records(set, ended_ns));
                }
            }
            _ => {}
        }
    }
    records
}

async fn timed_call<F>(call: F) -> (Result<(), Fault>, MeasuredDuration)
where
    F: Future<Output = Result<(), Fault>>,
{
    let begun = Stamp::instrument_now("requested");
    let answered = call.await;
    (
        answered,
        MeasuredDuration::between(begun, Stamp::instrument_now("answered")),
    )
}

/// Take the libei socket and enable the session. The socket is held and not
/// read: What matters here is what the portal reports, and the session
/// cannot deliver anything to a caller that never took its socket.
async fn enable_session(
    session: &CaptureSession,
    records: &mut Vec<Record>,
) -> Result<std::os::fd::OwnedFd, Fault> {
    let socket = input_capture::connect_to_eis(&session.proxy, &session.portal_session).await;
    let arrival_ns = timing::monotonic_now_ns();
    let socket = match socket {
        Ok(socket) => {
            records.push(snapshot(
                "eis_socket",
                vec![(
                    "fd".to_owned(),
                    Native::OpaqueRes {
                        kind: ResKind::LiveHandle,
                        meta: vec![("from".to_owned(), Native::Str("ConnectToEIS".to_owned()))],
                    },
                )],
                arrival_ns,
            ));
            socket
        }
        Err(fault) => {
            records.push(snapshot(
                "eis_socket",
                vec![("fd".to_owned(), Native::not_read(fault.to_string()))],
                arrival_ns,
            ));
            return Err(fault);
        }
    };
    let (enabled, took) = timed_call(input_capture::enable(
        &session.proxy,
        &session.portal_session,
    ))
    .await;
    records.push(call_record("enable", Vec::new(), &enabled, &took));
    enabled.map(|()| socket)
}

/// The next item of a signal's stream. With no subscription, or with one
/// that has ended, nothing can arrive and this never completes, so it can sit
/// in a `select!` beside the things that can still happen.
async fn next_of<S: futures::Stream + Unpin>(stream: &mut Option<S>) -> S::Item {
    if let Some(stream) = stream
        && let Some(item) = stream.next().await
    {
        return item;
    }
    *stream = None;
    std::future::pending().await
}

/// Record the session's signals until the window ends or the portal ends the
/// session. An activation is answered with `Release` at once. The answer is
/// whether the portal ended the session.
async fn watch_signals(
    session: &CaptureSession,
    (watch, requested): (Duration, &RequestedWindow),
    records: &mut Vec<Record>,
) -> bool {
    let proxy = &session.proxy;
    let unwatched = |what: &str, error: &ashpd::Error| {
        signal(
            "signal_watch",
            vec![
                ("signal".to_owned(), Native::Str(what.to_owned())),
                (
                    "watching".to_owned(),
                    Native::not_read(
                        portal_session::fault_of_portal(error, &format!("subscribing to {what}"))
                            .to_string(),
                    ),
                ),
            ],
            timing::monotonic_now_ns(),
        )
    };
    macro_rules! subscribed {
        ($what:literal, $receive:expr) => {
            match $receive.await {
                Ok(stream) => Some(Box::pin(stream)),
                Err(error) => {
                    records.push(unwatched($what, &error));
                    None
                }
            }
        };
    }
    let mut activated = subscribed!("Activated", proxy.receive_activated());
    let mut deactivated = subscribed!("Deactivated", proxy.receive_deactivated());
    let mut disabled = subscribed!("Disabled", proxy.receive_disabled());
    let mut zones_changed = subscribed!("ZonesChanged", proxy.receive_zones_changed());
    let mut session_closed = portal_session::closed_signal(&session.portal_session)
        .await
        .ok()
        .map(Box::pin);

    let window_end = requested.elapse(watch);
    tokio::pin!(window_end);
    loop {
        tokio::select! {
            biased;
            () = &mut window_end => return false,
            details = portal_session::next_closed(&mut session_closed) => {
                records.push(signal(
                    "session_closed",
                    vec![("details".to_owned(), Native::Str(details))],
                    timing::monotonic_now_ns(),
                ));
                return true;
            }
            taken = next_of(&mut activated) => {
                let arrival_ns = timing::monotonic_now_ns();
                let activation_id = taken.activation_id();
                records.push(activated_record(&taken, arrival_ns));
                // The input is the desktop's again before anything else is
                // looked at.
                let (released, took) = timed_call(input_capture::release(
                    proxy,
                    &session.portal_session,
                    activation_id,
                ))
                .await;
                records.push(call_record(
                    "release",
                    vec![(
                        "activation_id".to_owned(),
                        activation_id.map_or(Native::Null, Native::U32),
                    )],
                    &released,
                    &took,
                ));
            }
            ended = next_of(&mut deactivated) => records.push(signal(
                "deactivated",
                vec![(
                    "activation_id".to_owned(),
                    ended.activation_id().map_or(Native::Null, Native::U32),
                )],
                timing::monotonic_now_ns(),
            )),
            _off = next_of(&mut disabled) => records.push(signal(
                "disabled",
                Vec::new(),
                timing::monotonic_now_ns(),
            )),
            changed = next_of(&mut zones_changed) => records.push(signal(
                "zones_changed",
                vec![(
                    "zone_set".to_owned(),
                    changed.zone_set().map_or(Native::Null, Native::U32),
                )],
                timing::monotonic_now_ns(),
            )),
        }
    }
}

/// The portal saying that a barrier was crossed and input is being captured.
fn activated_record(taken: &ashpd::desktop::input_capture::Activated, arrival_ns: u64) -> Record {
    use ashpd::desktop::input_capture::ActivatedBarrier;
    let barrier = match taken.barrier_id() {
        Some(ActivatedBarrier::Barrier(id)) => Native::U32(id.get()),
        Some(ActivatedBarrier::UnknownBarrier) => Native::Str("unknown".to_owned()),
        None => Native::Null,
    };
    let mut fields = vec![
        (
            "activation_id".to_owned(),
            taken.activation_id().map_or(Native::Null, Native::U32),
        ),
        ("barrier_id".to_owned(), barrier),
    ];
    if let Some((x, y)) = taken.cursor_position() {
        fields.push((
            "cursor_position".to_owned(),
            Native::Map(vec![
                ("x".to_owned(), Native::F64(f64::from(x))),
                ("y".to_owned(), Native::F64(f64::from(y))),
            ]),
        ));
    }
    signal("activated", fields, arrival_ns)
}

async fn observe_capture(
    plan: &Plan,
    dialog: &DialogWait,
    requested: &RequestedWindow,
) -> Result<Vec<Record>, FellShort> {
    let session = input_capture::open(plan.capabilities, dialog)
        .await
        .map_err(|unopened| {
            portal::fell_short_opening(MECHANISM, "input_capture_version", unopened)
        })?;
    let mut records = session_records(&session);

    // The socket has to outlive the watch: Dropping it ends the delivery.
    let socket = if plan.enable {
        enable_session(&session, &mut records).await.ok()
    } else {
        None
    };
    let enabled = socket.is_some();
    let ended_by_portal = if plan.watch.is_zero() {
        false
    } else {
        watch_signals(&session, (plan.watch, requested), &mut records).await
    };

    if enabled && !ended_by_portal {
        let (disabled, took) = timed_call(input_capture::disable(
            &session.proxy,
            &session.portal_session,
        ))
        .await;
        records.push(call_record("disable", Vec::new(), &disabled, &took));
    }
    drop(socket);
    // Dropping the session object closes nothing, so it is ended here. A
    // session the portal ended is gone, with nothing left to close.
    if !ended_by_portal && let Err(fault) = input_capture::close(&session.portal_session).await {
        records.push(snapshot(
            "session_close",
            vec![("closed".to_owned(), Native::not_read(fault.to_string()))],
            timing::monotonic_now_ns(),
        ));
    }
    Ok(records)
}

struct InputCaptureDissector {
    descriptor: Descriptor,
    plan: Plan,
    dialog: DialogWait,
    requested: Arc<RequestedWindow>,
}

#[async_trait::async_trait(?Send)]
impl Dissector for InputCaptureDissector {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        observe_capture(&self.plan, &self.dialog, &self.requested).await
    }
}

fn dissector_for(
    plan: Plan,
    dialog: DialogWait,
    requested: Arc<RequestedWindow>,
) -> Box<dyn Dissector> {
    Box::new(InputCaptureDissector {
        descriptor: Descriptor {
            mechanism_id: MECHANISM_ID,
            function: "input",
            transport: "dbus",
            observability: "first-party",
            finding_prefix: FINDING_PREFIX,
            gates: Gates {
                permission_dialog: true,
                needs_privilege: false,
                side_effects: plan.enable,
            },
        },
        plan,
        dialog,
        requested,
    })
}

/// How long `dsido input-capture enable` keeps the session when it is not
/// told, which has to be long enough for a person to reach an edge.
const ENABLED_WATCH_SECS: u64 = 15;

/// The zones the portal reported and what it answered to each barrier.
fn zones_and_barriers_text(own: &[&Record]) -> String {
    let mut out = String::new();
    let zones: Vec<&&Record> = own.iter().filter(|r| r.member == "zone").collect();
    let _ = writeln!(out, "Zones: {}", zones.len());
    for zone in zones {
        let field = |key: &str| zone.field(key).map_or_else(String::new, Native::to_text);
        let _ = writeln!(
            out,
            "  zone {}: {}x{} at ({}, {})",
            field("index"),
            field("width"),
            field("height"),
            field("x_offset"),
            field("y_offset")
        );
    }
    let barriers: Vec<&&Record> = own.iter().filter(|r| r.member == "barrier").collect();
    let refused: Vec<String> = barriers
        .iter()
        .filter(|b| matches!(b.field("accepted"), Some(Native::Bool(false))))
        .map(|b| {
            format!(
                "{} of zone {}",
                b.field("edge").map_or_else(String::new, Native::to_text),
                b.field("zone").map_or_else(String::new, Native::to_text)
            )
        })
        .collect();
    let _ = writeln!(
        out,
        "Barriers asked for: {}; the portal took {}{}",
        barriers.len(),
        barriers.len() - refused.len(),
        if refused.is_empty() {
            String::new()
        } else {
            format!(" and answered these as failed: {}", refused.join(", "))
        }
    );
    out
}

/// The session as text: What the portal reported, step by step.
pub(crate) fn session_text(records: &[Record]) -> String {
    let own: Vec<&Record> = records
        .iter()
        .filter(|r| r.mechanism_id == MECHANISM_ID)
        .collect();
    let find = |member: &str| own.iter().find(|r| r.member == member);
    let mut out = String::new();
    if let Some(found) = portal::found_before_text(records, MECHANISM_ID) {
        let _ = writeln!(out, "{found}");
    }
    if let Some(version) = find("input_capture_version").and_then(|r| r.field("version")) {
        let _ = writeln!(out, "InputCapture portal: version {}", version.to_text());
    }
    if let Some(capabilities) = find("capabilities") {
        let names = |key: &str| {
            capabilities
                .payload
                .at(&[key, "names"])
                .map_or_else(|| "not read".to_owned(), Native::to_text)
        };
        let _ = writeln!(
            out,
            "Capabilities: Supported {}, requested {}, granted {}",
            names("supported"),
            names("requested"),
            names("granted")
        );
    }
    out.push_str("Steps:\n");
    for step in own.iter().filter(|r| r.member.starts_with("portal_")) {
        let length_ms = step
            .stamp("phase_end")
            .zip(step.stamp("phase_start"))
            .and_then(|(end, start)| end.value_ns.checked_sub(start.value_ns))
            .map_or_else(|| "?".to_owned(), |ns| format!("{:.1}", ns as f64 / 1e6));
        let person = if matches!(step.field("awaits_person"), Some(Native::Bool(true))) {
            format!(
                "  ({})",
                crate::lens::restore_token::person_step_note(records, step)
            )
        } else {
            String::new()
        };
        let name = step
            .field("phase")
            .and_then(Native::as_str)
            .unwrap_or(&step.member);
        let _ = writeln!(out, "  {name:<22} {length_ms:>10} ms{person}");
    }
    out.push_str(&zones_and_barriers_text(&own));
    match find("enable") {
        Some(enable) => {
            let _ = writeln!(
                out,
                "Enable: {}",
                enable
                    .field("answer")
                    .map_or_else(String::new, Native::to_text)
            );
            let count = |member: &str| own.iter().filter(|r| r.member == member).count();
            let _ = writeln!(
                out,
                "Signals: {} activated (each answered with Release), {} deactivated, {} \
                 disabled, {} zones changed",
                count("activated"),
                count("deactivated"),
                count("disabled"),
                count("zones_changed")
            );
        }
        None => out.push_str(
            "The session was not enabled, so no barrier captured anything. `dsido input-capture \
             enable` enables it.\n",
        ),
    }
    out
}

/// Run the dissector as one command and print what the portal reported.
/// `enable` is whether the caller may change the machine, which `dsido` may
/// and `dsisee` may not.
pub(crate) async fn run(
    tool: &'static str,
    args: &InputCaptureArgs,
    enable: bool,
    sink: &CaptureSink,
    bounds: &Bounds,
) -> Result<()> {
    let watch_secs = args
        .duration
        .unwrap_or(if enable { ENABLED_WATCH_SECS } else { 0 });
    let plan = Plan {
        capabilities: args.bits(),
        enable,
        watch: Duration::from_secs(watch_secs),
    };
    if !sink.json {
        println!("=== InputCapture portal session ===");
        if enable {
            println!(
                "Once the dialog is answered the session is enabled for {watch_secs} seconds. \
                 Moving the pointer across an edge of the screen activates it, and the input is \
                 given back at once.\n"
            );
        } else {
            println!("The portal asks for permission in a dialog. Nothing is enabled.\n");
        }
    }
    let mut dissector = dissector_for(
        plan,
        args.dialog.wait(&bounds.person, sink.json),
        Arc::clone(&bounds.window),
    );
    let budget = bounds.working_time();
    let taken = dissector::capture_within(tool, dissector.as_mut(), &budget)
        .await
        .or_fault()?;
    if !sink.emit(&taken.capture)? {
        print!("{}", session_text(&taken.capture.records));
    }
    if let Some(note) = taken.cut_short_note().filter(|_| !sink.json) {
        eprintln!("{note}");
    }
    taken.verdict()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timing::ClockSource;
    use crate::transport::dbus::FoundService;
    use crate::transport::input_capture::BarrierAsked;

    fn stamp(role: &str, value_ns: u64) -> Stamp {
        Stamp {
            clock: ClockSource::InstrumentArrival,
            value_ns,
            role: role.to_owned(),
        }
    }

    fn phase(name: &'static str, awaits_person: bool, start: u64, end: u64) -> Record {
        phase_record(&portal_session::Phase {
            name,
            awaits_person,
            span: MeasuredDuration::between(stamp("phase_start", start), stamp("phase_end", end)),
        })
    }

    fn two_barriers(failed: Vec<u32>) -> BarriersSet {
        BarriersSet {
            zone_set: 3,
            asked: vec![
                BarrierAsked {
                    id: 1,
                    zone: 0,
                    edge: "left",
                    line: (0, 0, 0, 1080),
                },
                BarrierAsked {
                    id: 2,
                    zone: 0,
                    edge: "right",
                    line: (1920, 0, 1920, 1080),
                },
            ],
            failed,
        }
    }

    #[test]
    fn a_barrier_is_an_operation_that_keeps_the_portals_answer() {
        let records = barrier_records(&two_barriers(vec![2]), 500);
        assert_eq!(records.len(), 2);
        assert!(records.iter().all(|r| r.member == "barrier"));
        assert!(matches!(records[0].kind, Kind::Op { .. }));
        assert!(matches!(
            records[0].field("accepted"),
            Some(Native::Bool(true))
        ));
        assert!(matches!(
            records[1].field("accepted"),
            Some(Native::Bool(false))
        ));
        assert_eq!(
            records[1].field("edge").and_then(Native::as_str),
            Some("right")
        );
        assert!(matches!(records[1].field("x1"), Some(Native::I32(1920))));
        assert_eq!(
            records[1].field("zone_set").and_then(Native::as_u64),
            Some(3)
        );
        assert!(matches!(
            &records[1].resource,
            Some(Resource { kind, id: 2, .. }) if kind == "barrier"
        ));
    }

    #[test]
    fn a_zone_keeps_its_offsets_signed_and_is_a_resource() {
        let zone = zone_record(
            1,
            Zone {
                width: 2560,
                height: 1440,
                x_offset: -2560,
                y_offset: 0,
            },
            3,
            9,
        );
        assert_eq!(zone.member, "zone");
        assert!(matches!(zone.field("x_offset"), Some(Native::I32(-2560))));
        assert_eq!(zone.field("width").and_then(Native::as_u64), Some(2560));
        assert!(matches!(&zone.resource, Some(Resource { id: 1, .. })));
    }

    #[test]
    fn a_call_keeps_when_it_was_asked_and_answered_and_what_went_wrong() {
        let took = MeasuredDuration::between(stamp("requested", 10), stamp("answered", 90));
        let fine = call_record("enable", Vec::new(), &Ok(()), &took);
        assert!(matches!(fine.kind, Kind::Op { .. }));
        assert_eq!(fine.field("answer").and_then(Native::as_str), Some("ok"));
        assert_eq!(fine.stamp("requested").unwrap().value_ns, 10);
        assert_eq!(fine.stamp("answered").unwrap().value_ns, 90);

        let refused = call_record(
            "release",
            vec![("activation_id".to_owned(), Native::U32(4))],
            &Err(Fault::failed("calling Release: no such activation")),
            &took,
        );
        assert!(refused.field("answer").unwrap().why_not_read().is_some());
        assert_eq!(
            refused.field("activation_id").and_then(Native::as_u64),
            Some(4)
        );
    }

    #[test]
    fn the_text_says_what_the_portal_took_and_that_nothing_was_enabled() {
        let found = portal::found_before_record(
            MECHANISM,
            &FoundService {
                bus_name: portal::PORTAL_NAME,
                had_owner: Ok(true),
                looked: stamp("observed", 1),
                start: None,
            },
        );
        let mut records = vec![
            found,
            phase("connect_portal", false, 10, 20),
            snapshot(
                "input_capture_version",
                vec![("version".to_owned(), Native::U32(1))],
                20,
            ),
            phase("create_session", true, 30, 5_000_000_030),
            snapshot(
                "capabilities",
                vec![
                    ("supported".to_owned(), Native::bitmask(7, CAPABILITIES)),
                    ("requested".to_owned(), Native::bitmask(3, CAPABILITIES)),
                    ("granted".to_owned(), Native::bitmask(2, CAPABILITIES)),
                ],
                5_000_000_030,
            ),
            zone_record(
                0,
                Zone {
                    width: 1920,
                    height: 1080,
                    x_offset: 0,
                    y_offset: 0,
                },
                3,
                5_000_000_100,
            ),
        ];
        records.extend(barrier_records(&two_barriers(vec![2]), 5_000_000_200));
        let said = session_text(&records);
        assert!(said.contains("InputCapture portal: version 1"), "{said}");
        assert!(said.contains("granted [pointer]"), "{said}");
        assert!(said.contains("create_session"), "{said}");
        assert!(said.contains("waited for a person"), "{said}");
        assert!(said.contains("zone 0: 1920x1080 at (0, 0)"), "{said}");
        assert!(
            said.contains("Barriers asked for: 2; the portal took 1"),
            "{said}"
        );
        assert!(said.contains("right of zone 0"), "{said}");
        assert!(said.contains("was not enabled"), "{said}");

        let took = MeasuredDuration::between(stamp("requested", 1), stamp("answered", 2));
        records.push(call_record("enable", Vec::new(), &Ok(()), &took));
        records.push(signal("activated", Vec::new(), 3));
        let enabled = session_text(&records);
        assert!(enabled.contains("Enable: ok"), "{enabled}");
        assert!(enabled.contains("1 activated"), "{enabled}");
    }

    #[test]
    fn only_an_enabling_run_declares_side_effects() {
        let dialog = DialogWait {
            limit: None,
            person: Arc::default(),
            tell_person: false,
        };
        let plan = |enable| Plan {
            capabilities: 3,
            enable,
            watch: Duration::ZERO,
        };
        let watching = dissector_for(plan(false), dialog.clone(), Arc::default());
        assert!(watching.descriptor().gates.permission_dialog);
        assert!(!watching.descriptor().gates.side_effects);
        let enabling = dissector_for(plan(true), dialog, Arc::default());
        assert!(enabling.descriptor().gates.side_effects);
        assert_eq!(enabling.descriptor().mechanism_id, "input-capture");
    }

    #[test]
    fn the_capabilities_on_the_command_line_are_the_portals_bits() {
        use clap::Parser;
        let default = InputCaptureArgs::try_parse_from(["x"]).unwrap();
        assert_eq!(default.bits(), 3);
        assert_eq!(default.duration, None);
        let touch =
            InputCaptureArgs::try_parse_from(["x", "--capabilities", "touchscreen,keyboard"])
                .unwrap();
        assert_eq!(touch.bits(), 5);
    }
}
