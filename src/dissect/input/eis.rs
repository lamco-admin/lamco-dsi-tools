//! Faithful EIS (libei) dissector: the first-class input observer.
//!
//! EIS is the production-critical, opaque input path: the compositor's emulated
//! input server, reached as a client over a Portal-brokered socket. This
//! dissector taps the libei event stream and emits native [`Record`]s verbatim.
//!
//! Every event is recorded, including ones the dissector has no model for.
//! `eis probe` is a summary of these records (`crate::lens::eis_lifecycle`),
//! not a second reader of the stream. The serial on a
//! `DeviceResumed` is preserved as a [`Correlation`] (not interpreted); seat and
//! device add/remove become [`Resource`] lifecycle phases; the instrument's own
//! capability bind is recorded as a [`Kind::Op`] (active discovery), not hidden.
//! So is the `ready` the instrument answers a device's `done` with where the
//! device's `ei_device` version has that request (`device_ready_sent`):
//! Without it a compositor on libeis keeps such a device waiting and never
//! resumes it (`remote_desktop::READY_SINCE_VERSION` says what was read).
//!
//! EIS carries no per-event wall or monotonic clock here (the serial is a
//! sequence key, not a time), so the only stamp an event has is
//! `InstrumentArrival`.

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::Result;
use futures::StreamExt;
use reis::ei;
use reis::event::{DeviceCapability, EiEvent};

use crate::capture::{CaptureSink, Gates};
use crate::cli::{Bounds, RequestedWindow};
use crate::cli::{DialogArgs, PersistArgs};
use crate::dissect::protocols::portal;
use crate::dissector::{self, Descriptor, Dissector, FellShort};
use crate::lens::{eis_lifecycle, restore_token};
use crate::record::{Correlation, Initiative, Kind, Native, Phase, Record, Resource};
use crate::timing::{self, ClockSource, Stamp};
use crate::transport::Fault;
use crate::transport::portal_session::{self, DialogWait};
use crate::transport::remote_desktop::{self, EisSession, ReadySent};
use crate::transport::restore_token::Persistence;

const MECHANISM_ID: &str = "eis";

/// What the watching session selects: The keyboard and the pointer, as it
/// always did. It sends nothing, so it never selects the touchscreen.
const DEVICES: remote_desktop::Devices = remote_desktop::Devices::KeyboardAndPointer;
const FINDING_PREFIX: &str = "input.eis";

/// The member that says the portal session's `Closed` signal could not be
/// subscribed to. Its name does not start with `portal_`, which is what the
/// steps of opening the connection are found by.
const CLOSED_WATCH_MEMBER: &str = "closed_signal_watch";
/// The member that says the portal session's `Close` went wrong.
const SESSION_CLOSE_MEMBER: &str = "session_close";

/// The six libei capabilities the instrument binds to elicit devices.
const CAP_NAMES: [&str; 6] = [
    "pointer",
    "pointer_absolute",
    "keyboard",
    "button",
    "scroll",
    "touch",
];

/// A faithfully extracted EIS member. It is owned, so the mapping to a record is pure
/// and unit-testable without a live connection.
#[derive(Debug, Clone)]
enum EisMember {
    SeatAdded {
        id: u64,
        name: Option<String>,
    },
    /// The instrument binding seat capabilities to elicit devices: an
    /// instrument-initiated op (active discovery), recorded, not hidden.
    SeatBound {
        id: u64,
        capabilities: Vec<String>,
    },
    SeatRemoved,
    DeviceAdded {
        id: u64,
        name: Option<String>,
        device_type: String,
        /// The version of the device's `ei_device` object.
        ei_device_version: u32,
        interfaces: Vec<(String, bool)>,
    },
    DeviceRemoved {
        id: u64,
        name: Option<String>,
    },
    DevicePaused {
        id: u64,
        name: Option<String>,
    },
    DeviceResumed {
        serial: u64,
    },
    Disconnected {
        reason: String,
        explanation: Option<String>,
    },
    KeyboardModifiers,
    /// The connection ended without the compositor sending a disconnect
    /// event: the socket reached end of stream, the stream gave an error, or
    /// the portal session closed. This is what the instrument saw happen to
    /// the transport, recorded as that and not as a libei event.
    StreamClosed {
        how: &'static str,
        detail: Option<String>,
    },
    /// Any event the dissector does not specifically model, recorded verbatim
    /// and not dropped.
    Other {
        raw: String,
    },
}

/// Arguments for the EIS observe subcommand.
#[derive(clap::Parser, Debug, Clone)]
pub(crate) struct EisObserveArgs {
    /// Duration to observe the EIS stream (seconds)
    #[arg(short, long, default_value = "5")]
    pub duration: u64,

    #[command(flatten)]
    pub dialog: DialogArgs,

    #[command(flatten)]
    pub persist: PersistArgs,
}

/// Arguments for the libei probe subcommand.
#[derive(clap::Parser, Debug, Clone)]
pub(crate) struct EisProbeArgs {
    /// Duration to keep the connection open after the handshake (seconds)
    #[arg(short, long, default_value = "15")]
    pub duration: u64,

    /// Output format
    #[arg(short, long, default_value = "text")]
    pub format: String,

    #[command(flatten)]
    pub dialog: DialogArgs,

    #[command(flatten)]
    pub persist: PersistArgs,
}

/// How long the dissector records when `observe` runs it, in seconds.
const UNATTENDED_DURATION_SECS: u64 = 5;

/// One step of opening the connection, as a record.
///
/// The steps are things the instrument did, so each is an operation with two
/// stamps, its start and its end, both on the instrument's clock. The step
/// that waits for a person says so, which is what lets a reader take the
/// dialog out of any latency figure.
fn phase_record(phase: &portal_session::Phase) -> Record {
    portal::step_record((MECHANISM_ID, FINDING_PREFIX), phase)
}

/// The interface version the portal reported, which decides whether
/// `ConnectToEIS` exists at all.
fn portal_version_record(version: u32, arrival_ns: u64) -> Record {
    base_record(
        "remote_desktop_version",
        Kind::Snapshot,
        None,
        None,
        Native::Map(vec![("version".to_owned(), Native::U32(version))]),
        arrival_ns,
    )
}

fn push_opt_str(map: &mut Vec<(String, Native)>, key: &str, val: Option<&str>) {
    if let Some(v) = val {
        map.push((key.to_owned(), Native::Str(v.to_owned())));
    }
}

fn seat_resource(id: u64, phase: Phase) -> Resource {
    Resource {
        kind: "seat".to_owned(),
        id,
        phase,
    }
}

fn device_resource(id: u64, phase: Phase) -> Resource {
    Resource {
        kind: "device".to_owned(),
        id,
        phase,
    }
}

fn base_record(
    member: &str,
    kind: Kind,
    correlation: Option<Correlation>,
    resource: Option<Resource>,
    payload: Native,
    arrival_ns: u64,
) -> Record {
    Record {
        mechanism_id: MECHANISM_ID.into(),
        finding_prefix: FINDING_PREFIX.into(),
        member: member.to_owned(),
        kind,
        // EIS carries no native clock here (the serial is a sequence key, not a
        // time), so the only stamp there is to give is when the instrument
        // observed it.
        stamps: vec![Stamp {
            clock: ClockSource::InstrumentArrival,
            value_ns: arrival_ns,
            role: "observed".to_owned(),
        }],
        instrument_arrival_ns: arrival_ns,
        batch_ref: None,
        correlation,
        resource,
        payload,
    }
}

/// Map one extracted member to its faithful record. Pure: no protocol access.
#[expect(
    clippy::too_many_lines,
    reason = "one protocol exchange, read top to bottom; it is split when the shared transport replaces it"
)]
fn member_to_record(member: &EisMember, arrival_ns: u64) -> Record {
    match member {
        EisMember::SeatAdded { id, name } => {
            let mut p = Vec::new();
            push_opt_str(&mut p, "name", name.as_deref());
            base_record(
                "seat_added",
                Kind::Event,
                None,
                Some(seat_resource(*id, Phase::Created)),
                Native::Map(p),
                arrival_ns,
            )
        }
        EisMember::SeatBound { id, capabilities } => {
            let caps = capabilities
                .iter()
                .map(|c| Native::Str(c.clone()))
                .collect();
            base_record(
                "seat_bound",
                // Instrument-initiated: we push the bind to elicit devices.
                Kind::Op {
                    initiative: Initiative::ProtocolPush,
                },
                None,
                Some(seat_resource(*id, Phase::Updated)),
                Native::Map(vec![("bound_capabilities".to_owned(), Native::List(caps))]),
                arrival_ns,
            )
        }
        EisMember::SeatRemoved => base_record(
            "seat_removed",
            Kind::Event,
            None,
            None,
            Native::Map(vec![]),
            arrival_ns,
        ),
        EisMember::DeviceAdded {
            id,
            name,
            device_type,
            ei_device_version,
            interfaces,
        } => {
            let ifaces = interfaces
                .iter()
                .map(|(k, v)| (k.clone(), Native::Bool(*v)))
                .collect();
            let mut p = Vec::new();
            push_opt_str(&mut p, "name", name.as_deref());
            p.push(("device_type".to_owned(), Native::Str(device_type.clone())));
            p.push((
                "ei_device_version".to_owned(),
                Native::U32(*ei_device_version),
            ));
            p.push(("interfaces".to_owned(), Native::Map(ifaces)));
            base_record(
                "device_added",
                Kind::Event,
                None,
                Some(device_resource(*id, Phase::Created)),
                Native::Map(p),
                arrival_ns,
            )
        }
        EisMember::DeviceRemoved { id, name } => {
            let mut p = Vec::new();
            push_opt_str(&mut p, "name", name.as_deref());
            base_record(
                "device_removed",
                Kind::Event,
                None,
                Some(device_resource(*id, Phase::Removed)),
                Native::Map(p),
                arrival_ns,
            )
        }
        EisMember::DevicePaused { id, name } => {
            let mut p = Vec::new();
            push_opt_str(&mut p, "name", name.as_deref());
            p.push(("paused".to_owned(), Native::Bool(true)));
            base_record(
                "device_paused",
                Kind::Event,
                None,
                Some(device_resource(*id, Phase::Updated)),
                Native::Map(p),
                arrival_ns,
            )
        }
        EisMember::DeviceResumed { serial } => base_record(
            "device_resumed",
            Kind::Event,
            Some(Correlation::Id(*serial)),
            None,
            Native::Map(vec![("serial".to_owned(), Native::U64(*serial))]),
            arrival_ns,
        ),
        EisMember::Disconnected {
            reason,
            explanation,
        } => {
            let mut p = vec![("reason".to_owned(), Native::Str(reason.clone()))];
            push_opt_str(&mut p, "explanation", explanation.as_deref());
            base_record(
                "disconnected",
                Kind::Event,
                None,
                None,
                Native::Map(p),
                arrival_ns,
            )
        }
        EisMember::KeyboardModifiers => base_record(
            "keyboard_modifiers",
            Kind::Event,
            None,
            None,
            Native::Map(vec![]),
            arrival_ns,
        ),
        EisMember::StreamClosed { how, detail } => {
            let mut p = vec![("how".to_owned(), Native::Str((*how).to_owned()))];
            push_opt_str(&mut p, "detail", detail.as_deref());
            base_record(
                "stream_closed",
                Kind::Event,
                None,
                None,
                Native::Map(p),
                arrival_ns,
            )
        }
        EisMember::Other { raw } => base_record(
            "unknown_event",
            Kind::Event,
            None,
            None,
            Native::Str(raw.clone()),
            arrival_ns,
        ),
    }
}

/// The member under which the instrument's `ready` for a device is
/// recorded, by the dissector and by the injector alike.
pub(crate) const DEVICE_READY_SENT: &str = "device_ready_sent";

/// The `ready` the instrument sent for a device, as a record: An operation
/// of the instrument's own, with the stamp from just before the request was
/// written and the one from when the write returned. A write that failed is
/// said in `write_error`, and the record is written all the same.
pub(crate) fn ready_sent_record(
    mechanism: (&'static str, &'static str),
    sent: &ReadySent,
    name: Option<&str>,
    resource: Option<Resource>,
) -> Record {
    let stamp = |role: &str, value_ns: u64| Stamp {
        clock: ClockSource::InstrumentArrival,
        value_ns,
        role: role.to_owned(),
    };
    let mut fields = Vec::new();
    push_opt_str(&mut fields, "name", name);
    fields.push((
        "request".to_owned(),
        Native::Str("ei_device.ready".to_owned()),
    ));
    fields.push((
        "ei_device_version".to_owned(),
        Native::U32(sent.ei_device_version),
    ));
    push_opt_str(&mut fields, "write_error", sent.write_error.as_deref());
    Record {
        mechanism_id: mechanism.0.into(),
        finding_prefix: mechanism.1.into(),
        member: DEVICE_READY_SENT.to_owned(),
        kind: Kind::Op {
            initiative: Initiative::ProtocolPush,
        },
        stamps: vec![
            stamp("requested", sent.requested_ns),
            stamp("sent", sent.sent_ns),
        ],
        instrument_arrival_ns: sent.sent_ns,
        batch_ref: None,
        correlation: None,
        resource,
        payload: Native::Map(fields),
    }
}

/// Assign a stable id per named resource; unnamed resources get a fresh id.
fn id_for(ids: &mut HashMap<String, u64>, next_id: &mut u64, name: Option<&str>) -> u64 {
    let fresh = |next_id: &mut u64| {
        let id = *next_id;
        *next_id += 1;
        id
    };
    match name {
        Some(n) => *ids.entry(n.to_owned()).or_insert_with(|| fresh(next_id)),
        None => fresh(next_id),
    }
}

/// Extract faithful records from one EIS event. `SeatAdded` also binds
/// capabilities (active discovery), which is itself recorded.
#[expect(
    clippy::too_many_lines,
    reason = "one protocol exchange, read top to bottom; it is split when the shared transport replaces it"
)]
fn extract_records(
    event: &EiEvent,
    connection: &reis::event::Connection,
    ids: &mut HashMap<String, u64>,
    next_id: &mut u64,
    out: &mut Vec<Record>,
) {
    let arrival = timing::monotonic_now_ns();
    match event {
        EiEvent::SeatAdded(seat_ev) => {
            let seat = &seat_ev.seat;
            let name = seat.name().map(String::from);
            let id = id_for(ids, next_id, name.as_deref());
            out.push(member_to_record(
                &EisMember::SeatAdded {
                    id,
                    name: name.clone(),
                },
                arrival,
            ));

            // Bind every capability so the server advertises its devices.
            let all_caps = DeviceCapability::Pointer
                | DeviceCapability::PointerAbsolute
                | DeviceCapability::Keyboard
                | DeviceCapability::Button
                | DeviceCapability::Scroll
                | DeviceCapability::Touch;
            seat.bind_capabilities(all_caps);
            let _ = connection.flush();
            out.push(member_to_record(
                &EisMember::SeatBound {
                    id,
                    capabilities: CAP_NAMES.iter().map(|s| (*s).to_owned()).collect(),
                },
                timing::monotonic_now_ns(),
            ));
        }
        EiEvent::SeatRemoved(_) => {
            out.push(member_to_record(&EisMember::SeatRemoved, arrival));
        }
        EiEvent::DeviceAdded(dev_ev) => {
            let device = &dev_ev.device;
            let name = device.name().map(String::from);
            let id = id_for(ids, next_id, name.as_deref());
            let device_type = format!("{:?}", device.device_type());
            let interfaces = vec![
                (
                    "pointer".to_owned(),
                    device.interface::<ei::Pointer>().is_some(),
                ),
                (
                    "pointer_absolute".to_owned(),
                    device.interface::<ei::PointerAbsolute>().is_some(),
                ),
                (
                    "keyboard".to_owned(),
                    device.interface::<ei::Keyboard>().is_some(),
                ),
                (
                    "button".to_owned(),
                    device.interface::<ei::Button>().is_some(),
                ),
                (
                    "scroll".to_owned(),
                    device.interface::<ei::Scroll>().is_some(),
                ),
                (
                    "touch".to_owned(),
                    device.interface::<ei::Touchscreen>().is_some(),
                ),
            ];
            out.push(member_to_record(
                &EisMember::DeviceAdded {
                    id,
                    name: name.clone(),
                    device_type,
                    ei_device_version: device.device().version(),
                    interfaces,
                },
                arrival,
            ));
            // The announcement is handed out after the device's `done`,
            // which a device of version 3 has the client answer.
            if let Some(sent) = remote_desktop::answer_done(device, connection) {
                out.push(ready_sent_record(
                    (MECHANISM_ID, FINDING_PREFIX),
                    &sent,
                    name.as_deref(),
                    Some(device_resource(id, Phase::Updated)),
                ));
            }
        }
        EiEvent::DeviceRemoved(dev_ev) => {
            let name = dev_ev.device.name().map(String::from);
            let id = id_for(ids, next_id, name.as_deref());
            out.push(member_to_record(
                &EisMember::DeviceRemoved { id, name },
                arrival,
            ));
        }
        EiEvent::DevicePaused(dev_ev) => {
            let name = dev_ev.device.name().map(String::from);
            let id = id_for(ids, next_id, name.as_deref());
            out.push(member_to_record(
                &EisMember::DevicePaused { id, name },
                arrival,
            ));
        }
        EiEvent::DeviceResumed(resumed) => {
            out.push(member_to_record(
                &EisMember::DeviceResumed {
                    serial: u64::from(resumed.serial),
                },
                arrival,
            ));
        }
        EiEvent::Disconnected(disc) => {
            out.push(member_to_record(
                &EisMember::Disconnected {
                    reason: format!("{:?}", disc.reason),
                    explanation: Some(format!("{:?}", disc.explanation)),
                },
                arrival,
            ));
        }
        EiEvent::KeyboardModifiers(_) => {
            out.push(member_to_record(&EisMember::KeyboardModifiers, arrival));
        }
        other => {
            out.push(member_to_record(
                &EisMember::Other {
                    raw: format!("{other:?}"),
                },
                arrival,
            ));
        }
    }
}

/// How the watch over an open connection ended.
#[derive(Debug, PartialEq, Eq)]
enum WatchEnd {
    WindowElapsed,
    /// The portal session's `Closed` signal arrived, with these details.
    PortalSessionClosed(String),
    StreamError(String),
    EndOfStream,
}

/// Watch an open connection until the window ends or the connection does.
///
/// `session_closed` is the subscription to the portal session's `Closed`
/// signal, already made. What is selected on is its next item: The
/// subscription existing says nothing about the session.
async fn watch_connection<Event, Failure, Closed>(
    events: &mut (impl futures::Stream<Item = Result<Event, Failure>> + Unpin),
    session_closed: &mut Option<Closed>,
    (window, requested): (std::time::Duration, &RequestedWindow),
    mut on_event: impl FnMut(Event),
) -> WatchEnd
where
    Failure: std::fmt::Display,
    Closed: futures::Stream<Item = String> + Unpin,
{
    let window_end = requested.elapse(window);
    tokio::pin!(window_end);
    loop {
        tokio::select! {
            biased;
            () = &mut window_end => return WatchEnd::WindowElapsed,
            details = portal_session::next_closed(session_closed) => {
                return WatchEnd::PortalSessionClosed(details);
            }
            event = events.next() => match event {
                Some(Ok(event)) => on_event(event),
                Some(Err(e)) => return WatchEnd::StreamError(e.to_string()),
                None => return WatchEnd::EndOfStream,
            }
        }
    }
}

/// The record for a `Closed` subscription that could not be made. The watch
/// goes on without it: The socket ending is still seen, and a reader of the
/// capture can tell that the portal session's own signal was not listened for.
fn closed_watch_record(fault: &Fault, arrival_ns: u64) -> Record {
    base_record(
        CLOSED_WATCH_MEMBER,
        Kind::Snapshot,
        None,
        None,
        Native::Map(vec![(
            "watching".to_owned(),
            Native::not_read(fault.to_string()),
        )]),
        arrival_ns,
    )
}

/// The session's `Close` going wrong. The session then ends when the
/// instrument leaves the bus, and a reader can tell it was left open until
/// then. A session that closed as asked gets no record.
fn close_failed_record(fault: &Fault, arrival_ns: u64) -> Record {
    base_record(
        SESSION_CLOSE_MEMBER,
        Kind::Snapshot,
        None,
        None,
        Native::Map(vec![(
            "closed".to_owned(),
            Native::not_read(fault.to_string()),
        )]),
        arrival_ns,
    )
}

async fn run_observe(
    duration_secs: u64,
    dialog: &DialogWait,
    persistence: &Persistence,
    requested: &RequestedWindow,
) -> Result<Vec<Record>, FellShort> {
    let mechanism = (MECHANISM_ID, FINDING_PREFIX);
    let EisSession {
        connection,
        events: mut event_stream,
        portal_session: session,
        remote_desktop_version,
        issued,
        frontend,
        phases,
        ..
    } = remote_desktop::open("dsisee", dialog, persistence, DEVICES)
        .await
        .map_err(|unopened| {
            // A session that fell short after `Start` may have been issued
            // a token, which is then on record with the steps taken.
            let issued = unopened.issued.clone();
            let mut short =
                portal::fell_short_opening(mechanism, "remote_desktop_version", unopened);
            portal::add_persistence_records(
                mechanism,
                &mut short.records,
                (DEVICES, persistence),
                issued.as_ref(),
            );
            short
        })?;

    // How the portal was found comes first: It is what was true before any
    // step of this session.
    let mut records = vec![portal::found_before_record(
        (MECHANISM_ID, FINDING_PREFIX),
        &frontend,
    )];
    records.extend(phases.iter().map(phase_record));
    portal::add_persistence_records(
        mechanism,
        &mut records,
        (DEVICES, persistence),
        Some(&issued),
    );
    records.push(portal_version_record(
        remote_desktop_version,
        timing::monotonic_now_ns(),
    ));
    let mut ids: HashMap<String, u64> = HashMap::new();
    let mut next_id: u64 = 0;

    let mut session_closed = match portal_session::closed_signal(&session).await {
        Ok(signals) => Some(Box::pin(signals)),
        Err(fault) => {
            records.push(closed_watch_record(&fault, timing::monotonic_now_ns()));
            None
        }
    };

    let end = watch_connection(
        &mut event_stream,
        &mut session_closed,
        (std::time::Duration::from_secs(duration_secs), requested),
        |event| extract_records(&event, &connection, &mut ids, &mut next_id, &mut records),
    )
    .await;
    // A session the portal ended is gone, and there is nothing left to close.
    let ended_by_portal = matches!(end, WatchEnd::PortalSessionClosed(_));
    match end {
        WatchEnd::WindowElapsed => {}
        WatchEnd::PortalSessionClosed(details) => {
            records.push(stream_closed("portal_session_closed", Some(details)));
        }
        WatchEnd::StreamError(error) => records.push(stream_closed("stream_error", Some(error))),
        WatchEnd::EndOfStream => records.push(stream_closed("end_of_stream", None)),
    }

    // Dropping the session object closes nothing. It is ended here and not
    // left to the process leaving the bus, so that the compositor takes the
    // devices away at once, also when `observe` has more to run.
    drop(session_closed);
    if !ended_by_portal && let Err(fault) = remote_desktop::close(&session).await {
        records.push(close_failed_record(&fault, timing::monotonic_now_ns()));
    }

    Ok(records)
}

fn stream_closed(how: &'static str, detail: Option<String>) -> Record {
    member_to_record(
        &EisMember::StreamClosed { how, detail },
        timing::monotonic_now_ns(),
    )
}

/// Construct the libei dissector.
///
/// Reaching libei goes through a portal session, and starting that session
/// asks a person for permission. The dissector declares that gate, so the
/// registry runs it only when the user has allowed dialogs.
pub(crate) fn dissector(dialog: DialogWait, requested: Arc<RequestedWindow>) -> Box<dyn Dissector> {
    dissector_for(
        UNATTENDED_DURATION_SECS,
        dialog,
        Persistence::none(),
        requested,
    )
}

fn dissector_for(
    duration_secs: u64,
    dialog: DialogWait,
    persistence: Persistence,
    requested: Arc<RequestedWindow>,
) -> Box<dyn Dissector> {
    Box::new(EisDissector {
        descriptor: Descriptor {
            mechanism_id: MECHANISM_ID,
            function: "input",
            transport: "libei",
            observability: "first-party",
            finding_prefix: FINDING_PREFIX,
            gates: Gates {
                permission_dialog: true,
                ..Gates::NONE
            },
        },
        duration_secs,
        dialog,
        persistence,
        requested,
    })
}

struct EisDissector {
    descriptor: Descriptor,
    duration_secs: u64,
    dialog: DialogWait,
    persistence: Persistence,
    requested: Arc<RequestedWindow>,
}

#[async_trait::async_trait(?Send)]
impl Dissector for EisDissector {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        run_observe(
            self.duration_secs,
            &self.dialog,
            &self.persistence,
            &self.requested,
        )
        .await
    }
}

/// Run the faithful EIS observer and emit records (JSON or a text summary).
pub(crate) async fn run(
    tool: &'static str,
    args: &EisObserveArgs,
    sink: &CaptureSink,
    bounds: &Bounds,
) -> Result<()> {
    let persistence = args.persist.persistence_or_exit();
    if !sink.json {
        println!("=== Faithful EIS Dissector (libei) ===");
        println!("Connecting through the portal, which asks for permission in a dialog.\n");
    }

    let mut dissector = dissector_for(
        args.duration,
        args.dialog.wait(&bounds.person, sink.json),
        persistence,
        Arc::clone(&bounds.window),
    );
    let budget = bounds.working_time();
    let taken = dissector::capture_within(tool, dissector.as_mut(), &budget)
        .await
        .or_fault()?;
    if !sink.emit(&taken.capture)? {
        print_summary(&taken.capture.records);
        print!("{}", restore_token::sessions_text(&taken.capture.records));
    }
    if let Some(note) = taken.cut_short_note().filter(|_| !sink.json) {
        eprintln!("{note}");
    }
    taken.verdict()
}

/// `eis probe`: open the connection, keep it for the duration, and report its
/// life from the records.
pub(crate) async fn run_probe(
    tool: &'static str,
    args: &EisProbeArgs,
    sink: &CaptureSink,
    bounds: &Bounds,
) -> Result<()> {
    let persistence = args.persist.persistence_or_exit();
    let sink = CaptureSink {
        json: sink.json || args.format == "json",
        out: sink.out.clone(),
        shareable: sink.shareable,
    };
    if !sink.json {
        println!("=== libei connection ===");
        println!(
            "The portal asks for permission in a dialog. Once it is answered, the connection is \
             kept open for {} seconds.\n",
            args.duration
        );
    }

    let mut dissector = dissector_for(
        args.duration,
        args.dialog.wait(&bounds.person, sink.json),
        persistence,
        Arc::clone(&bounds.window),
    );
    let budget = bounds.working_time();
    let taken = dissector::capture_within(tool, dissector.as_mut(), &budget)
        .await
        .or_fault()?;
    let capture = &taken.capture;
    let lifecycle = eis_lifecycle::summarize(&capture.records);

    if !sink.emit(&capture.with_summary(&lifecycle))? {
        if let Some(found) = portal::found_before_text(&capture.records, MECHANISM_ID) {
            println!("{found}\n");
        }
        eis_lifecycle::print(&lifecycle, &capture.records, args.duration);
        print!("{}", restore_token::sessions_text(&capture.records));
    }
    if let Some(note) = taken.cut_short_note().filter(|_| !sink.json) {
        eprintln!("{note}");
    }
    taken.verdict()
}

/// How long the step that waits for a person took, from its record.
fn dialog_wait_ns(records: &[Record]) -> Option<u64> {
    let start = records.iter().find(|r| r.member == "portal_start")?;
    let (begin, end) = (start.stamps.first()?, start.stamps.get(1)?);
    end.value_ns.checked_sub(begin.value_ns)
}

pub(crate) fn print_summary(records: &[Record]) {
    use std::collections::BTreeMap;
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for r in records {
        *counts.entry(r.member.as_str()).or_default() += 1;
    }
    if let Some(found) = portal::found_before_text(records, MECHANISM_ID) {
        println!("{found}");
    }
    if let Some(waited_ns) = dialog_wait_ns(records) {
        println!(
            "Permission dialog: answered after {:.1} s (not part of the command's working time)",
            waited_ns as f64 / 1e9
        );
    }
    println!("EIS records: {}", records.len());
    for (member, n) in counts {
        println!("  {member:<22} {n}");
    }
}

/// A libei server for the tests, made of the client library's own
/// server half. It does what libeis 1.6.0 does for a client at version 3
/// of `ei_device`: A device is announced on the seat's bind and resumed
/// only when the client's `ready` for it has arrived.
#[cfg(test)]
pub(crate) mod served {
    use std::os::unix::net::UnixStream;

    use reis::PendingRequestResult;
    use reis::eis;
    use reis::handshake::EisHandshaker;
    use reis::request::{DeviceCapability, EisRequest, EisRequestConverter};

    /// Serve one client until it leaves, and say which of its requests
    /// came, in their order.
    pub(crate) fn until_the_client_leaves(socket: UnixStream) -> Vec<&'static str> {
        let context = eis::Context::new(socket).unwrap();
        let mut handshaker = EisHandshaker::new(&context, 1);
        let mut converter: Option<EisRequestConverter> = None;
        // Kept so that the seat and the device outlive their requests.
        let mut held = (None, None);
        let mut seen = Vec::new();
        loop {
            // The library makes the socket non-blocking, so a read with
            // nothing to take is tried again shortly; end of stream and
            // any other error end the serving.
            match context.read() {
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                    continue;
                }
                Err(_) => return seen,
            }
            while let Some(result) = context.pending_request() {
                let PendingRequestResult::Request(request) = result else {
                    panic!("the client sent what the server could not read");
                };
                let Some(converter) = &mut converter else {
                    if let Some(answered) = handshaker.handle_request(request).unwrap() {
                        let made = EisRequestConverter::new(&context, answered, 1);
                        held.0 = Some(made.handle().add_seat(
                            Some("default"),
                            DeviceCapability::Pointer
                                | DeviceCapability::PointerAbsolute
                                | DeviceCapability::Keyboard
                                | DeviceCapability::Button
                                | DeviceCapability::Scroll
                                | DeviceCapability::Touch,
                        ));
                        converter = Some(made);
                    }
                    continue;
                };
                converter.handle_request(request).unwrap();
                while let Some(request) = converter.next_request() {
                    match request {
                        EisRequest::Bind(bind) => {
                            seen.push("bind");
                            held.1 = Some(bind.seat.add_device(
                                Some("virtual keyboard"),
                                eis::device::DeviceType::Virtual,
                                bind.capabilities,
                                |_| {},
                            ));
                        }
                        EisRequest::Ready(ready) => {
                            seen.push("ready");
                            ready.device.resumed();
                        }
                        _ => {}
                    }
                }
            }
            let _ = context.flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_event_is_recorded_not_dropped() {
        let r = member_to_record(
            &EisMember::Other {
                raw: "SomeFutureEvent { x: 1 }".to_owned(),
            },
            0,
        );
        assert_eq!(r.member, "unknown_event");
        match &r.payload {
            Native::Str(s) => assert!(s.contains("SomeFutureEvent")),
            other => panic!("expected verbatim string payload, got {other:?}"),
        }
    }

    #[test]
    fn device_resumed_keeps_serial_as_correlation() {
        let r = member_to_record(&EisMember::DeviceResumed { serial: 42 }, 0);
        match r.correlation {
            Some(Correlation::Id(42)) => {}
            other => panic!("expected Correlation::Id(42), got {other:?}"),
        }
    }

    #[test]
    fn device_lifecycle_maps_to_resource_phases() {
        let added = member_to_record(
            &EisMember::DeviceAdded {
                id: 1,
                name: Some("kbd".to_owned()),
                device_type: "Keyboard".to_owned(),
                ei_device_version: 2,
                interfaces: vec![("keyboard".to_owned(), true)],
            },
            0,
        );
        let paused = member_to_record(&EisMember::DevicePaused { id: 1, name: None }, 0);
        let removed = member_to_record(
            &EisMember::DeviceRemoved {
                id: 1,
                name: Some("kbd".to_owned()),
            },
            0,
        );
        assert!(matches!(
            added.resource,
            Some(Resource {
                phase: Phase::Created,
                ..
            })
        ));
        assert!(matches!(
            paused.resource,
            Some(Resource {
                phase: Phase::Updated,
                ..
            })
        ));
        assert!(matches!(
            removed.resource,
            Some(Resource {
                phase: Phase::Removed,
                ..
            })
        ));
    }

    #[test]
    fn device_interfaces_are_preserved_verbatim() {
        let r = member_to_record(
            &EisMember::DeviceAdded {
                id: 2,
                name: None,
                device_type: "Pointer".to_owned(),
                ei_device_version: 3,
                interfaces: vec![("pointer".to_owned(), true), ("keyboard".to_owned(), false)],
            },
            0,
        );
        let Native::Map(fields) = &r.payload else {
            panic!("expected map payload");
        };
        let ifaces = fields
            .iter()
            .find(|(k, _)| k == "interfaces")
            .map(|(_, v)| v)
            .expect("interfaces field present");
        let Native::Map(pairs) = ifaces else {
            panic!("expected interfaces map");
        };
        let iface = |key: &str| pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v);
        assert!(matches!(iface("pointer"), Some(Native::Bool(true))));
        assert!(matches!(iface("keyboard"), Some(Native::Bool(false))));
        assert_eq!(
            r.field("ei_device_version").and_then(Native::as_u64),
            Some(3)
        );
    }

    #[test]
    fn the_ready_that_was_sent_is_an_act_of_the_instrument_with_both_stamps() {
        let sent = ReadySent {
            ei_device_version: 3,
            requested_ns: 100,
            sent_ns: 140,
            write_error: None,
        };
        let record = ready_sent_record(
            (MECHANISM_ID, FINDING_PREFIX),
            &sent,
            Some("virtual keyboard"),
            Some(device_resource(1, Phase::Updated)),
        );
        assert_eq!(record.member, "device_ready_sent");
        assert!(matches!(
            record.kind,
            Kind::Op {
                initiative: Initiative::ProtocolPush
            }
        ));
        let stamps: Vec<(&str, u64)> = record
            .stamps
            .iter()
            .map(|stamp| (stamp.role.as_str(), stamp.value_ns))
            .collect();
        assert_eq!(stamps, [("requested", 100), ("sent", 140)]);
        assert_eq!(record.instrument_arrival_ns, 140);
        assert_eq!(
            record.payload.to_text(),
            "{name: virtual keyboard, request: ei_device.ready, ei_device_version: 3}"
        );
        // A write that failed is said, and the record is there all the same.
        let failed = ready_sent_record(
            ("inject-eis", "input.inject_eis"),
            &ReadySent {
                write_error: Some("Broken pipe".to_owned()),
                ..sent
            },
            None,
            None,
        );
        assert_eq!(failed.mechanism_id, "inject-eis");
        assert_eq!(
            failed.field("write_error").and_then(Native::as_str),
            Some("Broken pipe")
        );
        assert!(failed.field("name").is_none());
    }

    #[tokio::test]
    async fn a_device_of_version_three_is_told_ready_and_only_then_resumed() {
        let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        let server = std::thread::spawn(move || served::until_the_client_leaves(theirs));
        ours.set_nonblocking(true).unwrap();
        let context = ei::Context::new(ours).unwrap();
        let (connection, mut events) = context
            .handshake_tokio("dsisee-test", ei::handshake::ContextType::Sender)
            .await
            .unwrap();

        let mut ids = HashMap::new();
        let mut next_id = 0;
        let mut records = Vec::new();
        let resumed = async {
            while let Some(event) = events.next().await {
                extract_records(
                    &event.unwrap(),
                    &connection,
                    &mut ids,
                    &mut next_id,
                    &mut records,
                );
                if records.iter().any(|r| r.member == "device_resumed") {
                    return true;
                }
            }
            false
        };
        let resumed = tokio::time::timeout(std::time::Duration::from_secs(10), resumed)
            .await
            .expect("the server resumed no device within ten seconds");
        assert!(resumed, "the connection ended before a device was resumed");

        let members: Vec<&str> = records.iter().map(|r| r.member.as_str()).collect();
        assert_eq!(
            members,
            [
                "seat_added",
                "seat_bound",
                "device_added",
                "device_ready_sent",
                "device_resumed"
            ]
        );
        let (added, ready) = (&records[2], &records[3]);
        assert_eq!(
            added.field("ei_device_version").and_then(Native::as_u64),
            Some(u64::from(remote_desktop::READY_SINCE_VERSION))
        );
        assert_eq!(
            ready.field("ei_device_version").and_then(Native::as_u64),
            Some(3)
        );
        assert!(ready.field("write_error").is_none());
        let (requested, sent) = (
            ready.stamp("requested").unwrap().value_ns,
            ready.stamp("sent").unwrap().value_ns,
        );
        assert!(added.instrument_arrival_ns <= requested && requested <= sent);
        assert!(sent <= records[4].instrument_arrival_ns);
        // The device the request names is the one that was announced.
        assert!(matches!(
            (&ready.resource, &added.resource),
            (
                Some(Resource {
                    id: told,
                    phase: Phase::Updated,
                    ..
                }),
                Some(Resource { id: announced, .. })
            ) if told == announced
        ));

        drop(events);
        drop(connection);
        drop(context);
        assert_eq!(server.join().unwrap(), ["bind", "ready"]);
    }

    #[test]
    fn a_phase_record_carries_its_start_and_end_and_marks_the_dialog() {
        use crate::timing::MeasuredDuration;
        let stamp = |role: &str, value_ns: u64| Stamp {
            clock: ClockSource::InstrumentArrival,
            value_ns,
            role: role.to_owned(),
        };
        let start = portal_session::Phase {
            name: "start",
            awaits_person: true,
            span: MeasuredDuration::between(
                stamp("phase_start", 1_000_000_000),
                stamp("phase_end", 9_500_000_000),
            ),
        };
        let record = phase_record(&start);
        assert_eq!(record.member, "portal_start");
        assert!(matches!(record.kind, Kind::Op { .. }));
        assert_eq!(record.stamps.len(), 2);
        assert_eq!(record.stamps[0].role, "phase_start");
        assert_eq!(record.stamps[1].role, "phase_end");
        assert_eq!(record.instrument_arrival_ns, 9_500_000_000);
        let Native::Map(fields) = &record.payload else {
            panic!("expected a map payload");
        };
        assert!(matches!(fields[1], (ref k, Native::Bool(true)) if k == "awaits_person"));

        assert_eq!(dialog_wait_ns(&[record]), Some(8_500_000_000));
        assert_eq!(dialog_wait_ns(&[]), None);
    }

    #[test]
    fn the_socket_closing_is_recorded_as_what_was_seen_and_not_as_a_libei_event() {
        let closed = member_to_record(
            &EisMember::StreamClosed {
                how: "end_of_stream",
                detail: None,
            },
            77,
        );
        assert_eq!(closed.member, "stream_closed");
        assert_eq!(closed.instrument_arrival_ns, 77);
        assert_eq!(
            closed.field("how").and_then(Native::as_str),
            Some("end_of_stream")
        );
        assert!(closed.field("detail").is_none());

        let errored = member_to_record(
            &EisMember::StreamClosed {
                how: "stream_error",
                detail: Some("connection reset".to_owned()),
            },
            78,
        );
        assert_eq!(
            errored.field("detail").and_then(Native::as_str),
            Some("connection reset")
        );
        // The compositor's own disconnect event keeps its own member.
        let disconnected = member_to_record(
            &EisMember::Disconnected {
                reason: "Disconnected".to_owned(),
                explanation: None,
            },
            79,
        );
        assert_eq!(disconnected.member, "disconnected");
    }

    type Events = futures::stream::BoxStream<'static, Result<u32, std::io::Error>>;

    fn events_then_silence(events: Vec<u32>) -> Events {
        futures::stream::iter(events.into_iter().map(Ok))
            .chain(futures::stream::pending())
            .boxed()
    }

    #[tokio::test]
    async fn a_connection_nobody_closed_is_watched_for_the_whole_window() {
        // The subscription to the Closed signal exists and has delivered
        // nothing. The watch has to run to the end of its window and see
        // every event, where it used to end about a millisecond in.
        let mut events = events_then_silence(vec![1, 2, 3]);
        let mut quiet = Some(futures::stream::pending::<String>());
        let mut seen = Vec::new();
        let begun = std::time::Instant::now();
        let end = watch_connection(
            &mut events,
            &mut quiet,
            (
                std::time::Duration::from_millis(60),
                &RequestedWindow::default(),
            ),
            |event| seen.push(event),
        )
        .await;
        assert_eq!(end, WatchEnd::WindowElapsed);
        assert_eq!(seen, [1, 2, 3]);
        assert!(begun.elapsed() >= std::time::Duration::from_millis(60));
    }

    #[tokio::test]
    async fn the_closed_signal_ends_the_watch_and_its_details_are_kept() {
        let mut events = events_then_silence(Vec::new());
        let mut signaled = Some(futures::stream::iter(["{}".to_owned()]));
        let end = watch_connection(
            &mut events,
            &mut signaled,
            (
                std::time::Duration::from_secs(5),
                &RequestedWindow::default(),
            ),
            |_| {},
        )
        .await;
        assert_eq!(end, WatchEnd::PortalSessionClosed("{}".to_owned()));
    }

    #[tokio::test]
    async fn without_a_subscription_the_socket_ending_is_still_seen() {
        let mut ended: Events = futures::stream::iter([Ok(7)]).boxed();
        let mut absent = None::<futures::stream::Pending<String>>;
        let mut seen = Vec::new();
        let end = watch_connection(
            &mut ended,
            &mut absent,
            (
                std::time::Duration::from_secs(5),
                &RequestedWindow::default(),
            ),
            |event| seen.push(event),
        )
        .await;
        assert_eq!(end, WatchEnd::EndOfStream);
        assert_eq!(seen, [7]);

        let mut broken: Events =
            futures::stream::iter([Err(std::io::Error::other("connection reset"))]).boxed();
        let end = watch_connection(
            &mut broken,
            &mut absent,
            (
                std::time::Duration::from_secs(5),
                &RequestedWindow::default(),
            ),
            |_| {},
        )
        .await;
        assert_eq!(end, WatchEnd::StreamError("connection reset".to_owned()));
    }

    #[test]
    fn a_session_that_would_not_close_is_recorded_as_left_open() {
        let record =
            close_failed_record(&Fault::failed("closing the RemoteDesktop session: gone"), 7);
        assert_eq!(record.member, "session_close");
        assert!(!record.member.starts_with("portal_"), "it is not a step");
        assert!(matches!(record.kind, Kind::Snapshot));
        let why = record
            .field("closed")
            .and_then(Native::why_not_read)
            .unwrap();
        assert!(why.contains("closing the RemoteDesktop session: gone"));
    }

    #[test]
    fn a_subscription_that_failed_is_recorded_and_is_not_a_step_or_an_event() {
        let record = closed_watch_record(&Fault::failed("no reply"), 5);
        assert_eq!(record.member, "closed_signal_watch");
        assert!(!record.member.starts_with("portal_"));
        assert!(matches!(record.kind, Kind::Snapshot));
        assert!(
            record
                .field("watching")
                .and_then(Native::why_not_read)
                .is_some_and(|reason| reason.contains("no reply"))
        );
        let life = eis_lifecycle::summarize(&[record]);
        assert!(life.closure.is_none());
        assert_eq!(life.phases.len(), 0);
        assert_eq!(life.events_received, 0);
    }

    #[test]
    fn instrument_bind_is_an_op_not_an_event() {
        let r = member_to_record(
            &EisMember::SeatBound {
                id: 0,
                capabilities: vec!["pointer".to_owned()],
            },
            0,
        );
        assert!(matches!(r.kind, Kind::Op { .. }));
        assert!(matches!(
            r.resource,
            Some(Resource {
                phase: Phase::Updated,
                ..
            })
        ));
    }
}
