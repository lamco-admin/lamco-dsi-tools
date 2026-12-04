//! The XDG desktop portal, as the session bus shows it.
//!
//! Recorded: whether the portal frontend's name has an owner and which
//! connection that is; every interface the portal object exports, with its
//! `version` property as read; the backend implementations found, each marked
//! with where it was found (an owned bus name, or a `.portal` descriptor file);
//! and every property of the `RemoteDesktop`, `ScreenCast` and `InputCapture`
//! interfaces, with the portal's names for the bits of the four that are
//! bitmasks beside the number as read. With a duration, the portal's and compositor's bus names are
//! then watched for changes of owner.
//!
//! The dissector is passive: A portal that is not running is recorded as that.
//! Only when the user gave `--wake-portal`, or `--wake-services`, which covers
//! every service started on demand, does it ask the bus to start the portal, and then the request, its two stamps and its result are a record of
//! their own, so that a capture never shows a running portal without also
//! showing that the instrument started it.
//!
//! No session is created, so no dialog appears. D-Bus carries no timestamp, so
//! every record's only time is when the instrument read it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use futures::StreamExt;
use serde::Serialize;

use crate::capture::{CaptureSink, Gates};
use crate::cli::{Bounds, RequestedWindow};
use crate::dissector::{self, Descriptor, Dissector, FellShort};
use crate::record::{Initiative, Kind, Native, Record};
use crate::timing::{self, MeasuredDuration, Stamp};
use crate::transport::dbus::{self, Bus, Interface};
use crate::transport::{Fault, host};

const MECHANISM: (&str, &str) = ("portal", "protocols.portal");

pub(crate) const PORTAL_NAME: &str = "org.freedesktop.portal.Desktop";
pub(crate) const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const PORTAL_INTERFACE_PREFIX: &str = "org.freedesktop.portal.";
const BACKEND_NAME_PREFIX: &str = "org.freedesktop.impl.portal.";

/// The interfaces a remote desktop session is built from. Their properties say
/// what the backend offers before any session exists.
const SESSION_INTERFACES: [&str; 3] = [
    "org.freedesktop.portal.RemoteDesktop",
    "org.freedesktop.portal.ScreenCast",
    "org.freedesktop.portal.InputCapture",
];

/// The source types of a screen cast, as bits: `AvailableSourceTypes`, the
/// `types` option of `SelectSources`, and a stream's `source_type`.
pub(crate) const SOURCE_TYPES: &[(u32, &str)] = &[(1, "monitor"), (2, "window"), (4, "virtual")];

/// The cursor modes of a screen cast, as bits: `AvailableCursorModes`, and
/// the `cursor_mode` option of `SelectSources`.
pub(crate) const CURSOR_MODES: &[(u32, &str)] = &[(1, "hidden"), (2, "embedded"), (4, "metadata")];

/// The device types of `RemoteDesktop`, as bits: `AvailableDeviceTypes`.
pub(crate) const DEVICE_TYPES: &[(u32, &str)] =
    &[(1, "keyboard"), (2, "pointer"), (4, "touchscreen")];

/// The capabilities of `InputCapture`, as bits: `SupportedCapabilities`.
const INPUT_CAPABILITIES: &[(u32, &str)] = &[(1, "keyboard"), (2, "pointer"), (4, "touchscreen")];

/// A portal property that is a bitmask, with the names the portal's interface
/// document gives its bits.
struct BitmaskProperty {
    interface: &'static str,
    name: &'static str,
    bits: &'static [(u32, &'static str)],
}

const BITMASK_PROPERTIES: [BitmaskProperty; 4] = [
    BitmaskProperty {
        interface: "org.freedesktop.portal.ScreenCast",
        name: "AvailableSourceTypes",
        bits: SOURCE_TYPES,
    },
    BitmaskProperty {
        interface: "org.freedesktop.portal.ScreenCast",
        name: "AvailableCursorModes",
        bits: CURSOR_MODES,
    },
    BitmaskProperty {
        interface: "org.freedesktop.portal.RemoteDesktop",
        name: "AvailableDeviceTypes",
        bits: DEVICE_TYPES,
    },
    BitmaskProperty {
        interface: "org.freedesktop.portal.InputCapture",
        name: "SupportedCapabilities",
        bits: INPUT_CAPABILITIES,
    },
];

/// The bitmask properties among those read from one interface, each as its
/// raw number with the names of the bits that are set. A bitmask property
/// that was not read, or that is not an unsigned 32-bit number, is left out:
/// The `properties` field still holds it as it was read.
fn decoded_bitmasks(interface: &str, properties: &[(String, Native)]) -> Vec<(String, Native)> {
    BITMASK_PROPERTIES
        .iter()
        .filter(|property| property.interface == interface)
        .filter_map(|property| {
            let (_, value) = properties.iter().find(|(key, _)| key == property.name)?;
            let Native::U32(raw) = value else {
                return None;
            };
            Some((
                property.name.to_owned(),
                Native::bitmask(*raw, property.bits),
            ))
        })
        .collect()
}

/// A change of owner is recorded when the name starts with one of these: the
/// portal, its backends, and the compositor services the GNOME and KDE
/// backends call.
const WATCHED_PREFIXES: [&str; 5] = [
    "org.freedesktop.portal.",
    "org.freedesktop.impl.portal.",
    "org.gnome.Mutter.",
    "org.gnome.Shell",
    "org.kde.KWin",
];

/// `ConnectToEIS` was added in this version of the `RemoteDesktop` interface.
const CONNECT_TO_EIS_SINCE: u64 = 2;

/// The flag that lets the instrument start a portal that is not running.
pub(crate) const WAKE_FLAG: &str = "--wake-portal";

/// The flag that lets the instrument start every service it reads that is
/// started on demand and is not running: The portal, and a desktop's display
/// configuration service.
pub(crate) const WAKE_SERVICES_FLAG: &str = "--wake-services";

#[derive(clap::Args, Debug, Clone, Copy, Default)]
pub(crate) struct WakeArgs {
    /// If the portal is not running, ask D-Bus to start it, and record that the instrument did
    #[arg(long)]
    pub wake_portal: bool,

    /// If a service this command reads is started on demand and is not running (the portal, a desktop's display configuration service), ask D-Bus to start it, and record that the instrument did
    #[arg(long)]
    pub wake_services: bool,
}

impl WakeArgs {
    /// The flag that lets this run start the portal, when one was given.
    /// `--wake-services` covers the portal, and is the one named when both
    /// were given, since it is the one that says everything that was allowed.
    pub(crate) fn portal(self) -> Option<&'static str> {
        if self.wake_services {
            Some(WAKE_SERVICES_FLAG)
        } else if self.wake_portal {
            Some(WAKE_FLAG)
        } else {
            None
        }
    }

    /// Whether this run may start a service other than the portal.
    /// `--wake-portal` names the portal and nothing else.
    pub(crate) fn services(self) -> bool {
        self.wake_services
    }
}

#[derive(clap::Parser, Debug, Clone)]
pub(crate) struct PortalDiagnoseArgs {
    #[command(flatten)]
    pub wake: WakeArgs,
}

#[derive(clap::Parser, Debug, Clone)]
pub(crate) struct PortalProbeArgs {
    /// How long to watch bus names change owner (seconds)
    #[arg(short, long, default_value = "15")]
    pub duration: u64,

    #[command(flatten)]
    pub wake: WakeArgs,

    #[command(flatten)]
    pub soak: crate::soak::SoakArgs,
}

// ── Pure: what was read, as records ─────────────────────────────────────────

/// A value that was read, or the reason it was not.
fn read_or_reason(read: Result<Native, Fault>) -> Native {
    read.unwrap_or_else(|fault| Native::not_read(fault.to_string()))
}

/// The portal frontend: its well-known name and the connection that owns it.
/// `owner` is absent when the name has no owner, which is itself the finding.
///
/// `activatable` is read only when there is no owner: whether the bus lists
/// the name among those it can start a program for. The portal is normally
/// started that way, by its first caller, so a name with no owner that is
/// activatable is a portal nobody has called yet.
fn frontend_record(
    owner: Option<&str>,
    activatable: Option<Result<bool, Fault>>,
    arrival_ns: u64,
) -> Record {
    let mut fields = vec![
        ("bus_name".to_owned(), Native::Str(PORTAL_NAME.to_owned())),
        ("has_owner".to_owned(), Native::Bool(owner.is_some())),
        (
            "owner".to_owned(),
            owner.map_or(Native::Null, |o| Native::Str(o.to_owned())),
        ),
    ];
    if let Some(activatable) = activatable {
        fields.push((
            "activatable".to_owned(),
            read_or_reason(activatable.map(Native::Bool)),
        ));
    }
    Record::observed_at(
        MECHANISM,
        "frontend",
        Kind::Snapshot,
        Native::Map(fields),
        arrival_ns,
    )
}

/// The member under which the instrument's own start of the portal is
/// recorded.
const ACTIVATION_MEMBER: &str = "frontend_activation";

/// The instrument asking the bus to start the portal. It is an operation of
/// the instrument, with when it asked and when the bus answered, so that
/// nobody reads the portal's being up as how the session was found.
fn activation_record(
    result: &Result<dbus::Started, Fault>,
    took: &MeasuredDuration,
    flag: &str,
) -> Record {
    let mut record = Record::observed_at(
        MECHANISM,
        ACTIVATION_MEMBER,
        Kind::Op {
            initiative: Initiative::ProtocolPush,
        },
        Native::Map(vec![
            ("bus_name".to_owned(), Native::Str(PORTAL_NAME.to_owned())),
            (
                "method".to_owned(),
                Native::Str("org.freedesktop.DBus.StartServiceByName".to_owned()),
            ),
            (
                "requested_by".to_owned(),
                Native::Str(format!("the instrument, because {flag} was given")),
            ),
            (
                "result".to_owned(),
                match result {
                    Ok(started) => Native::Str(started.label().to_owned()),
                    Err(fault) => Native::not_read(fault.to_string()),
                },
            ),
        ]),
        took.end.value_ns,
    );
    record.stamps = vec![took.start.clone(), took.end.clone()];
    record
}

/// The member under which a dissector that has to call the portal records how
/// it found the portal before its first call. Its name does not start with
/// `portal_`, which is what the steps of a session are found by.
#[cfg(any(feature = "eis", feature = "capture"))]
pub(crate) const FOUND_BEFORE_MEMBER: &str = "frontend_before";

/// How the portal was found before a session's first call, as a record of
/// the dissector that opened the session.
///
/// A portal is started by its first caller, so a command whose job is to call
/// it starts one that was not running. This says so: `had_owner` is the state
/// as found, and when it is false the start the instrument then asked D-Bus
/// for is here with its answer and both its times. The step is among the
/// session's steps too, as `portal_activate_portal`.
#[cfg(any(feature = "eis", feature = "capture"))]
pub(crate) fn found_before_record(
    mechanism: (&'static str, &'static str),
    found: &dbus::FoundService,
) -> Record {
    let mut fields = vec![
        (
            "bus_name".to_owned(),
            Native::Str(found.bus_name.to_owned()),
        ),
        (
            "had_owner".to_owned(),
            read_or_reason(found.had_owner.clone().map(Native::Bool)),
        ),
        (
            "start_requested".to_owned(),
            Native::Bool(found.start.is_some()),
        ),
    ];
    let mut stamps = vec![found.looked.clone()];
    if let Some(start) = &found.start {
        fields.push((
            "method".to_owned(),
            Native::Str("org.freedesktop.DBus.StartServiceByName".to_owned()),
        ));
        fields.push((
            "requested_by".to_owned(),
            Native::Str(
                "the instrument, because this command has to call the portal and its first \
                 call would have started it unseen"
                    .to_owned(),
            ),
        ));
        fields.push((
            "result".to_owned(),
            match &start.result {
                Ok(started) => Native::Str(started.label().to_owned()),
                Err(fault) => Native::not_read(fault.to_string()),
            },
        ));
        stamps.push(Stamp {
            role: "requested".to_owned(),
            ..start.took.start.clone()
        });
        stamps.push(Stamp {
            role: "answered".to_owned(),
            ..start.took.end.clone()
        });
    }
    let mut record = Record::observed_at(
        mechanism,
        FOUND_BEFORE_MEMBER,
        if found.start.is_some() {
            Kind::Op {
                initiative: Initiative::ProtocolPush,
            }
        } else {
            Kind::Snapshot
        },
        Native::Map(fields),
        found.looked.value_ns,
    );
    record.stamps = stamps;
    record
}

/// One step of a portal session, as a record of the dissector that opened
/// the session: An operation of the instrument, from the call to its answer.
/// Every session's steps have this one shape, so that one reading serves
/// them all.
#[cfg(any(feature = "eis", feature = "capture"))]
pub(crate) fn step_record(
    mechanism: (&'static str, &'static str),
    phase: &crate::transport::portal_session::Phase,
) -> Record {
    let mut record = Record::observed_at(
        mechanism,
        &format!("portal_{}", phase.name),
        Kind::Op {
            initiative: Initiative::ProtocolPush,
        },
        Native::Map(vec![
            ("phase".to_owned(), Native::Str(phase.name.to_owned())),
            (
                "awaits_person".to_owned(),
                Native::Bool(phase.awaits_person),
            ),
        ]),
        phase.span.end.value_ns,
    );
    record.stamps = vec![phase.span.start.clone(), phase.span.end.clone()];
    record
}

/// The names of the portal's persist modes.
#[cfg(any(feature = "eis", feature = "capture"))]
pub(crate) const PERSIST_MODES: &[(u32, &str)] = &[
    (0, "do_not_persist"),
    (1, "while_running"),
    (2, "until_revoked"),
];

/// The member that says what `SelectDevices` was sent.
#[cfg(any(feature = "eis", feature = "capture"))]
pub(crate) const DEVICES_REQUESTED_MEMBER: &str = "devices_requested";

/// The member that says what became of the restore token `Start` answered
/// with.
#[cfg(any(feature = "eis", feature = "capture"))]
pub(crate) const TOKEN_ISSUED_MEMBER: &str = "restore_token_issued";

/// What a request record says of a token: Its length and its SHA-256, and
/// never its text.
#[cfg(any(feature = "eis", feature = "capture"))]
fn fingerprint_value(print: &crate::transport::restore_token::Fingerprint) -> Native {
    Native::Map(vec![
        ("length".to_owned(), Native::U64(print.length)),
        ("sha256".to_owned(), Native::Str(print.sha256.clone())),
    ])
}

/// What a session's request says about persistence: The `persist_mode` that
/// was sent, whether a restore token went with it, and that token's length
/// and hash when one did.
#[cfg(any(feature = "eis", feature = "capture"))]
pub(crate) fn persistence_fields(
    persistence: &crate::transport::restore_token::Persistence,
) -> Vec<(String, Native)> {
    let mut fields = vec![
        (
            "persist_mode".to_owned(),
            Native::enumerated(persistence.mode, PERSIST_MODES),
        ),
        (
            "restore_token_sent".to_owned(),
            Native::Bool(persistence.token.is_some()),
        ),
    ];
    if let Some(print) = persistence.sent() {
        fields.push(("restore_token".to_owned(), fingerprint_value(&print)));
    }
    fields
}

/// What `SelectDevices` was sent, as a record: An operation of the
/// instrument, stamped with when the request went out.
#[cfg(any(feature = "eis", feature = "capture"))]
pub(crate) fn devices_requested_record(
    mechanism: (&'static str, &'static str),
    types: u32,
    persistence: &crate::transport::restore_token::Persistence,
    requested_ns: u64,
) -> Record {
    let mut fields = vec![("types".to_owned(), Native::bitmask(types, DEVICE_TYPES))];
    fields.extend(persistence_fields(persistence));
    let mut record = Record::observed_at(
        mechanism,
        DEVICES_REQUESTED_MEMBER,
        Kind::Op {
            initiative: Initiative::ProtocolPush,
        },
        Native::Map(fields),
        requested_ns,
    );
    "requested".clone_into(&mut record.stamps[0].role);
    record
}

/// What became of the restore token `Start` answered with, as a record:
/// Whether one was issued, its length and hash, whether it is the one that
/// was sent, and whether it is in the file the user named. A token that was
/// not kept is lost with the process, and the record says why.
#[cfg(any(feature = "eis", feature = "capture"))]
pub(crate) fn token_issued_record(
    mechanism: (&'static str, &'static str),
    issued: &crate::transport::restore_token::Issued,
    arrival_ns: u64,
) -> Record {
    use crate::transport::restore_token::Kept;

    let mut fields = vec![("issued".to_owned(), Native::Bool(issued.token.is_some()))];
    if let Some(print) = &issued.token {
        fields.push(("restore_token".to_owned(), fingerprint_value(print)));
    }
    if let Some(same) = issued.same_as_sent {
        fields.push(("same_as_sent".to_owned(), Native::Bool(same)));
    }
    match &issued.kept {
        Kept::NothingToKeep => {}
        Kept::Written => fields.push(("stored".to_owned(), Native::Bool(true))),
        Kept::NotWritten(fault) => {
            fields.push(("stored".to_owned(), Native::not_read(fault.to_string())));
        }
        Kept::NoFile => fields.push((
            "stored".to_owned(),
            Native::not_read(
                "no file was named with --restore-token, so the token went nowhere and is lost \
                 with this process",
            ),
        )),
    }
    Record::observed_at(
        mechanism,
        TOKEN_ISSUED_MEMBER,
        Kind::Snapshot,
        Native::Map(fields),
        arrival_ns,
    )
}

/// Put `record` in front of the step named `phase`, which is where a record
/// of what a step was sent belongs: Before the step's own record, which is
/// stamped when the step ended. With no such step the record is not added,
/// since nothing was sent.
#[cfg(feature = "eis")]
pub(crate) fn place_before_step(records: &mut Vec<Record>, phase: &str, record: Record) {
    let member = format!("portal_{phase}");
    if let Some(at) = records.iter().position(|known| known.member == member) {
        records.insert(at, record);
    }
}

/// The time a step began, from the records of a session: The first stamp of
/// its record.
#[cfg(feature = "eis")]
pub(crate) fn step_began_ns(records: &[Record], phase: &str) -> Option<u64> {
    let member = format!("portal_{phase}");
    records
        .iter()
        .find(|known| known.member == member)
        .and_then(|step| step.stamps.first())
        .map(|stamp| stamp.value_ns)
}

/// Add to the records of a `RemoteDesktop` session what its `SelectDevices`
/// was sent, in front of that step, and what became of the token `Start`
/// answered with, behind that one. A session that asked nothing about
/// persistence has neither record more than it had before the flags
/// existed, beyond the request itself.
#[cfg(feature = "eis")]
pub(crate) fn add_persistence_records(
    mechanism: (&'static str, &'static str),
    records: &mut Vec<Record>,
    (devices, persistence): (
        crate::transport::remote_desktop::Devices,
        &crate::transport::restore_token::Persistence,
    ),
    issued: Option<&crate::transport::restore_token::Issued>,
) {
    if let Some(requested_ns) = step_began_ns(records, "select_devices") {
        let asked = devices_requested_record(mechanism, devices.bits(), persistence, requested_ns);
        place_before_step(records, "select_devices", asked);
    }
    let Some(issued) = issued.filter(|_| persistence.asks_anything()) else {
        return;
    };
    let start = records
        .iter()
        .position(|known| known.member == "portal_start");
    if let Some(at) = start {
        let answered_ns = records[at].instrument_arrival_ns;
        records.insert(at + 1, token_issued_record(mechanism, issued, answered_ns));
    }
}

/// The member that holds the fault a portal session ended in before it was
/// open. Like [`FOUND_BEFORE_MEMBER`], its name does not start with
/// `portal_`.
#[cfg(any(feature = "eis", feature = "capture"))]
pub(crate) const SESSION_FAULT_MEMBER: &str = "session_fault";

/// The fault that ended a portal session, as a record: Its kind, its text,
/// and the D-Bus error by name and message when a bus peer raised one. The
/// dissector's outcome carries the same text; this is the form a reader can
/// take the error's name from without parsing a sentence.
#[cfg(any(feature = "eis", feature = "capture"))]
pub(crate) fn session_fault_record(
    mechanism: (&'static str, &'static str),
    fault: &Fault,
    arrival_ns: u64,
) -> Record {
    Record::observed_at(
        mechanism,
        SESSION_FAULT_MEMBER,
        Kind::Snapshot,
        fault_value(fault),
        arrival_ns,
    )
}

/// A fault as a value: Its kind, its text, and the D-Bus error under it when
/// a bus peer raised one, by the peer's own name and message.
#[cfg(any(feature = "eis", feature = "capture"))]
fn fault_value(fault: &Fault) -> Native {
    let mut fields = vec![
        (
            "kind".to_owned(),
            // The spelling a dissector's status has in a capture.
            Native::Str(fault.kind.label().replace(' ', "_")),
        ),
        ("message".to_owned(), Native::Str(fault.message.clone())),
    ];
    if let Some(answered) = &fault.bus_error {
        let mut named = vec![("name".to_owned(), Native::Str(answered.name.clone()))];
        if let Some(message) = &answered.message {
            named.push(("message".to_owned(), Native::Str(message.clone())));
        }
        fields.push(("bus_error".to_owned(), Native::Map(named)));
    }
    Native::Map(fields)
}

/// A session that was not opened, as what its dissector hands back: How the
/// portal was found, each step taken, the interface's version under
/// `version_member` when it was read, and the fault, under that fault. The
/// capture then holds the session as far as it got.
///
/// The screen cast builds its own, since its steps have more between them.
#[cfg(feature = "eis")]
pub(crate) fn fell_short_opening(
    mechanism: (&'static str, &'static str),
    version_member: &str,
    unopened: Box<crate::transport::portal_session::Unopened>,
) -> FellShort {
    let mut records = vec![found_before_record(mechanism, &unopened.frontend)];
    for phase in &unopened.phases {
        records.push(step_record(mechanism, phase));
        if let Some(version) = unopened.version
            && phase.name == "connect_portal"
        {
            records.push(Record::observed_at(
                mechanism,
                version_member,
                Kind::Snapshot,
                Native::Map(vec![("version".to_owned(), Native::U32(version))]),
                phase.span.end.value_ns,
            ));
        }
    }
    records.push(session_fault_record(
        mechanism,
        &unopened.fault,
        timing::monotonic_now_ns(),
    ));
    FellShort::after(records, unopened.fault)
}

/// What a person is told about how the portal was found, from the records of
/// a dissector that opened a session. Nothing when the portal was running.
#[cfg(any(feature = "eis", feature = "capture"))]
pub(crate) fn found_before_text(records: &[Record], mechanism_id: &str) -> Option<String> {
    let found = records
        .iter()
        .find(|r| r.mechanism_id == mechanism_id && r.member == FOUND_BEFORE_MEMBER)?;
    if let Some(why) = found.field("had_owner").and_then(Native::why_not_read) {
        return Some(format!(
            "Portal: Whether it was running before this command was not read ({why})"
        ));
    }
    if !matches!(found.field("start_requested"), Some(Native::Bool(true))) {
        return None;
    }
    let took = found
        .stamp("answered")
        .zip(found.stamp("requested"))
        .and_then(|(end, start)| end.value_ns.checked_sub(start.value_ns))
        .map_or_else(String::new, |ns| {
            format!(" after {:.1} ms", ns as f64 / 1e6)
        });
    let answer = match found.field("result") {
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
    Some(format!(
        "Portal: It was not running before this command. The command has to call it, so it \
         asked D-Bus to start it, and {answer}. That time is the step {} and is not part of \
         connect_portal.",
        crate::transport::portal_session::ACTIVATION_PHASE
    ))
}

/// The interface names the portal object lists, in document order.
pub(crate) fn exported_interfaces(xml: &str) -> Vec<String> {
    dbus::introspected_interfaces(xml)
}

/// One exported interface. `version` is what the `version` property held, the
/// reason it could not be read, or absent for an interface of D-Bus itself,
/// which has no such property and was not asked.
fn interface_record(interface: &str, version: Option<Native>, arrival_ns: u64) -> Record {
    let mut fields = vec![("interface".to_owned(), Native::Str(interface.to_owned()))];
    if let Some(version) = version {
        fields.push(("version".to_owned(), version));
    }
    Record::observed_at(
        MECHANISM,
        "interface",
        Kind::Snapshot,
        Native::Map(fields),
        arrival_ns,
    )
}

/// A backend found as an owned bus name.
fn bus_backend_record(bus_name: &str, owner: Native, arrival_ns: u64) -> Record {
    Record::observed_at(
        MECHANISM,
        "backend",
        Kind::Snapshot,
        Native::Map(vec![
            ("source".to_owned(), Native::Str("bus_name".to_owned())),
            ("bus_name".to_owned(), Native::Str(bus_name.to_owned())),
            ("owner".to_owned(), owner),
        ]),
        arrival_ns,
    )
}

/// The keys of the `[portal]` group of a descriptor file, in file order and
/// with the file's own key names. Lists keep their items; a trailing
/// separator, which the files commonly have, adds no empty item.
pub(crate) fn parse_descriptor(text: &str) -> Vec<(String, Native)> {
    let mut in_portal_group = false;
    let mut keys = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            in_portal_group = line == "[portal]";
            continue;
        }
        if !in_portal_group {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        let native = if matches!(key, "Interfaces" | "UseIn") {
            Native::List(
                value
                    .split(';')
                    .filter(|item| !item.is_empty())
                    .map(|item| Native::Str(item.to_owned()))
                    .collect(),
            )
        } else {
            Native::Str(value.to_owned())
        };
        keys.push((key.to_owned(), native));
    }
    keys
}

/// A backend found as a descriptor file. A file that is there and could not be
/// read is recorded with the reason.
fn descriptor_record(path: &Path, text: Result<String, Fault>, arrival_ns: u64) -> Record {
    let mut fields = vec![
        ("source".to_owned(), Native::Str("portal_file".to_owned())),
        (
            "path".to_owned(),
            Native::Str(path.to_string_lossy().into_owned()),
        ),
    ];
    match text {
        Ok(text) => fields.extend(parse_descriptor(&text)),
        Err(fault) => fields.push(("contents".to_owned(), Native::not_read(fault.to_string()))),
    }
    Record::observed_at(
        MECHANISM,
        "backend",
        Kind::Snapshot,
        Native::Map(fields),
        arrival_ns,
    )
}

/// Every property of one interface, or the reason they could not be read.
/// The bitmask properties are named a second time under `bitmasks`, with the
/// names of their bits; `properties` holds each as it was read.
fn properties_record(
    interface: &str,
    properties: Result<Vec<(String, Native)>, Fault>,
    arrival_ns: u64,
) -> Record {
    let bitmasks = properties
        .as_ref()
        .map(|read| decoded_bitmasks(interface, read))
        .unwrap_or_default();
    let mut payload = vec![
        ("interface".to_owned(), Native::Str(interface.to_owned())),
        (
            "properties".to_owned(),
            read_or_reason(properties.map(Native::Map)),
        ),
    ];
    if !bitmasks.is_empty() {
        payload.push(("bitmasks".to_owned(), Native::Map(bitmasks)));
    }
    Record::observed_at(
        MECHANISM,
        "properties",
        Kind::Snapshot,
        Native::Map(payload),
        arrival_ns,
    )
}

/// One `NameOwnerChanged` signal, with its three arguments as sent. An empty
/// owner is how the bus says "none".
fn owner_change_record(name: &str, old_owner: &str, new_owner: &str, arrival_ns: u64) -> Record {
    Record::observed_at(
        MECHANISM,
        "NameOwnerChanged",
        Kind::Event,
        Native::Map(vec![
            ("name".to_owned(), Native::Str(name.to_owned())),
            ("old_owner".to_owned(), Native::Str(old_owner.to_owned())),
            ("new_owner".to_owned(), Native::Str(new_owner.to_owned())),
        ]),
        arrival_ns,
    )
}

fn is_watched(name: &str) -> bool {
    WATCHED_PREFIXES
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

/// The directories xdg-desktop-portal reads descriptors from: the one
/// `XDG_DESKTOP_PORTAL_DIR` names when it is set, otherwise
/// `xdg-desktop-portal/portals` under the user's data directory and each
/// system data directory.
fn descriptor_directories(
    override_dir: Option<&str>,
    data_home: Option<&str>,
    home: Option<&str>,
    data_dirs: Option<&str>,
) -> Vec<PathBuf> {
    if let Some(dir) = override_dir.filter(|dir| !dir.is_empty()) {
        return vec![PathBuf::from(dir)];
    }
    let user = data_home
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| home.map(|home| Path::new(home).join(".local/share")));
    let system = data_dirs
        .filter(|dirs| !dirs.is_empty())
        .unwrap_or("/usr/local/share:/usr/share");

    let mut directories: Vec<PathBuf> = Vec::new();
    for base in user.into_iter().chain(
        system
            .split(':')
            .filter(|d| !d.is_empty())
            .map(PathBuf::from),
    ) {
        let dir = base.join("xdg-desktop-portal/portals");
        if !directories.contains(&dir) {
            directories.push(dir);
        }
    }
    directories
}

// ── Reading the system ──────────────────────────────────────────────────────

/// The records of the portal object: its interfaces and the properties of the
/// session interfaces. Only read when the frontend has an owner.
async fn portal_object_records(conn: &zbus::Connection) -> Vec<Record> {
    let mut records = Vec::new();
    let xml = match dbus::introspection_xml(conn, PORTAL_NAME, PORTAL_PATH).await {
        Ok(xml) => xml,
        Err(fault) => {
            records.push(Record::observed_now(
                MECHANISM,
                "interfaces",
                Kind::Snapshot,
                Native::not_read(fault.to_string()),
            ));
            return records;
        }
    };

    let interfaces = exported_interfaces(&xml);
    for interface in &interfaces {
        let version = if interface.starts_with(PORTAL_INTERFACE_PREFIX) {
            let at = Interface {
                destination: PORTAL_NAME,
                path: PORTAL_PATH,
                name: interface,
            };
            Some(read_or_reason(dbus::property(conn, at, "version").await))
        } else {
            None
        };
        records.push(interface_record(
            interface,
            version,
            timing::monotonic_now_ns(),
        ));
    }

    for interface in SESSION_INTERFACES {
        if !interfaces.iter().any(|exported| exported == interface) {
            continue;
        }
        let at = Interface {
            destination: PORTAL_NAME,
            path: PORTAL_PATH,
            name: interface,
        };
        let properties = dbus::properties(conn, at).await;
        records.push(properties_record(
            interface,
            properties,
            timing::monotonic_now_ns(),
        ));
    }
    records
}

/// The backends: owned bus names first, then descriptor files.
async fn backend_records(conn: &zbus::Connection) -> Result<Vec<Record>, Fault> {
    let mut records = Vec::new();
    for name in dbus::owned_names(conn)
        .await?
        .iter()
        .filter(|name| name.starts_with(BACKEND_NAME_PREFIX))
    {
        let owner = dbus::name_owner(conn, name)
            .await
            .map(|owner| owner.map_or(Native::Null, Native::Str));
        records.push(bus_backend_record(
            name,
            read_or_reason(owner),
            timing::monotonic_now_ns(),
        ));
    }

    let directories = descriptor_directories(
        host::env_var("XDG_DESKTOP_PORTAL_DIR").as_deref(),
        host::env_var("XDG_DATA_HOME").as_deref(),
        host::env_var("HOME").as_deref(),
        host::env_var("XDG_DATA_DIRS").as_deref(),
    );
    for path in directories
        .iter()
        .flat_map(|dir| host::files_named(dir, "", ".portal"))
    {
        let text = host::read_text(&path);
        records.push(descriptor_record(&path, text, timing::monotonic_now_ns()));
    }
    Ok(records)
}

/// The frontend as it is now: one record, and whether its name has an owner.
async fn read_frontend(conn: &zbus::Connection) -> Result<(Record, bool), Fault> {
    let owner = dbus::name_owner(conn, PORTAL_NAME).await?;
    let activatable = match owner {
        Some(_) => None,
        None => Some(dbus::is_activatable(conn, PORTAL_NAME).await),
    };
    let record = frontend_record(owner.as_deref(), activatable, timing::monotonic_now_ns());
    Ok((record, owner.is_some()))
}

/// Ask the bus to start the portal, timed from the request to the answer.
async fn wake_frontend(conn: &zbus::Connection, flag: &str) -> Record {
    let begun = Stamp::instrument_now("requested");
    let result = dbus::start_service(conn, PORTAL_NAME).await;
    let took = MeasuredDuration::between(begun, Stamp::instrument_now("answered"));
    activation_record(&result, &took, flag)
}

async fn observe_portal(
    watch: Duration,
    wake: Option<&'static str>,
    requested: &RequestedWindow,
) -> Result<Vec<Record>, Fault> {
    let conn = dbus::connect(Bus::Session).await?;
    // Subscribed before the first read, so that a change during the snapshot
    // is in the stream and not lost between the two.
    let mut changes = if watch.is_zero() {
        None
    } else {
        Some(dbus::owner_changes(&conn).await?)
    };

    // The state as found is recorded before anything is done about it.
    let (found, mut running) = read_frontend(&conn).await?;
    let mut records = vec![found];
    if let Some(flag) = wake.filter(|_| !running) {
        records.push(wake_frontend(&conn, flag).await);
        let (after, now_running) = read_frontend(&conn).await?;
        records.push(after);
        running = now_running;
    }
    if running {
        records.extend(portal_object_records(&conn).await);
    }
    records.extend(backend_records(&conn).await?);

    let Some(changes) = changes.as_mut() else {
        return Ok(records);
    };
    // A long run writes out the state as found here, and each change as it
    // comes, so that it holds one record at a time.
    requested.spill(&mut records);
    let window_end = requested.elapse(watch);
    tokio::pin!(window_end);
    loop {
        tokio::select! {
            biased;
            () = &mut window_end => break,
            signal = changes.next() => {
                let Some(signal) = signal else { break };
                let arrival_ns = timing::monotonic_now_ns();
                let Ok(args) = signal.args() else { continue };
                let name = args.name.as_str();
                if is_watched(name) {
                    let old = args.old_owner.as_ref().map_or("", |o| o.as_str());
                    let new = args.new_owner.as_ref().map_or("", |o| o.as_str());
                    records.push(owner_change_record(name, old, new, arrival_ns));
                    requested.spill(&mut records);
                }
            }
        }
    }
    Ok(records)
}

struct PortalDissector {
    descriptor: Descriptor,
    watch: Duration,
    /// The flag that has this run start a portal that is not running. Absent
    /// unless the user gave one.
    wake: Option<&'static str>,
    /// Where the watch is counted as a window the command was asked for.
    requested: Arc<RequestedWindow>,
}

#[async_trait::async_trait(?Send)]
impl Dissector for PortalDissector {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        Ok(observe_portal(self.watch, self.wake, &self.requested).await?)
    }
}

/// The portal dissector. With a zero `watch` it reads the present state and
/// returns; with a longer one it then records name-owner changes for that
/// long. With `wake`, the flag the user gave, it asks the bus to start a
/// portal that is not running, and records that it did and under which flag.
pub(crate) fn dissector(watch: Duration, wake: Option<&'static str>) -> Box<dyn Dissector> {
    watching_dissector(watch, wake, Arc::default())
}

/// The portal dissector with the window its watch belongs to, for the command
/// that was asked to watch for a time.
fn watching_dissector(
    watch: Duration,
    wake: Option<&'static str>,
    requested: Arc<RequestedWindow>,
) -> Box<dyn Dissector> {
    Box::new(PortalDissector {
        descriptor: Descriptor {
            mechanism_id: MECHANISM.0,
            function: "protocols",
            transport: "dbus",
            observability: if watch.is_zero() {
                "polled"
            } else {
                "passive-evented"
            },
            finding_prefix: MECHANISM.1,
            gates: Gates::NONE,
        },
        watch,
        wake,
        requested,
    })
}

// ── The commands ────────────────────────────────────────────────────────────

/// What `portal diagnose` and `portal probe` count from the records.
#[derive(Debug, Serialize)]
struct PortalSummary {
    /// Whether the frontend's name has an owner at the end of the read: after
    /// the instrument started it, when it did.
    frontend_has_owner: bool,
    /// Present when the instrument asked the bus to start the portal.
    frontend_activation: Option<ActivationSummary>,
    interfaces_exported: usize,
    backends_from_bus_names: usize,
    backends_from_portal_files: usize,
    /// What the `RemoteDesktop` version says about `ConnectToEIS`. The method
    /// is not called, so this says only whether the interface is new enough to
    /// have it.
    connect_to_eis: ConnectToEis,
    watched_seconds: u64,
    owner_changes: usize,
}

/// The instrument's start of the portal, from its record.
#[derive(Debug, Serialize, PartialEq, Eq)]
struct ActivationSummary {
    requested_by_the_instrument: bool,
    /// `started` or `already_running`, or nothing when the request failed.
    result: Option<String>,
    /// Why the request failed, when it did.
    failure: Option<String>,
    /// From the request to the bus's answer, on the instrument's clock.
    took_ns: Option<u64>,
}

fn activation_summary(records: &[Record]) -> Option<ActivationSummary> {
    let record = records.iter().find(|r| r.member == ACTIVATION_MEMBER)?;
    let result = record.field("result");
    Some(ActivationSummary {
        requested_by_the_instrument: true,
        result: result.and_then(Native::as_str).map(str::to_owned),
        failure: result.and_then(Native::why_not_read).map(str::to_owned),
        took_ns: record
            .stamp("answered")
            .zip(record.stamp("requested"))
            .and_then(|(end, start)| end.value_ns.checked_sub(start.value_ns)),
    })
}

#[derive(Debug, Serialize)]
struct ConnectToEis {
    remote_desktop_version: Option<u64>,
    method_since_version: u64,
    called: bool,
}

fn summarize(records: &[Record], watched_seconds: u64) -> PortalSummary {
    let backends_from = |source: &str| {
        records
            .iter()
            .filter(|r| r.member == "backend")
            .filter(|r| r.field("source").and_then(Native::as_str) == Some(source))
            .count()
    };
    let remote_desktop_version = records
        .iter()
        .filter(|r| r.member == "interface")
        .find(|r| r.field("interface").and_then(Native::as_str) == Some(SESSION_INTERFACES[0]))
        .and_then(|r| r.field("version"))
        .and_then(Native::as_u64);

    PortalSummary {
        // The last read is the state the rest of the records describe.
        frontend_has_owner: records
            .iter()
            .rfind(|r| r.member == "frontend")
            .and_then(|r| r.field("has_owner"))
            .is_some_and(|v| matches!(v, Native::Bool(true))),
        frontend_activation: activation_summary(records),
        interfaces_exported: records.iter().filter(|r| r.member == "interface").count(),
        backends_from_bus_names: backends_from("bus_name"),
        backends_from_portal_files: backends_from("portal_file"),
        connect_to_eis: ConnectToEis {
            remote_desktop_version,
            method_since_version: CONNECT_TO_EIS_SINCE,
            called: false,
        },
        watched_seconds,
        owner_changes: records
            .iter()
            .filter(|r| r.member == "NameOwnerChanged")
            .count(),
    }
}

fn text_of(record: &Record, key: &str) -> String {
    record.field(key).map_or_else(String::new, Native::to_text)
}

/// What the frontend lines say, from the records: how the portal was found,
/// what the instrument did about it if anything, and how it is now.
fn frontend_lines(records: &[Record], summary: &PortalSummary) -> Vec<String> {
    let Some(frontend) = records.iter().rfind(|r| r.member == "frontend") else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    let ms = |ns: Option<u64>| {
        ns.map_or_else(
            || "an unrecorded time".to_owned(),
            |ns| format!("{:.1} ms", ns as f64 / 1e6),
        )
    };
    // The flag the record of the start names, which is the one that was given.
    let flag = records
        .iter()
        .find(|r| r.member == ACTIVATION_MEMBER)
        .map_or(WAKE_FLAG, crate::lens::health::wake_flag);
    if let Some(activation) = &summary.frontend_activation {
        lines.push(format!(
            "Frontend: {PORTAL_NAME} had no owner on the session bus when this command began."
        ));
        lines.push(match (&activation.result, &activation.failure) {
            (Some(result), _) => format!(
                "  This instrument woke the portal: It asked D-Bus to start it ({flag}), \
                 and D-Bus answered `{result}` after {}.",
                ms(activation.took_ns)
            ),
            (None, failure) => format!(
                "  This instrument asked D-Bus to start it ({flag}), and that failed after \
                 {}: {}",
                ms(activation.took_ns),
                failure.as_deref().unwrap_or("no reason was recorded")
            ),
        });
    }
    if summary.frontend_has_owner {
        lines.push(format!(
            "{}{PORTAL_NAME} is owned by {}",
            if summary.frontend_activation.is_some() {
                "  Now: "
            } else {
                "Frontend: "
            },
            text_of(frontend, "owner")
        ));
        return lines;
    }
    if summary.frontend_activation.is_none() {
        lines.push(format!(
            "Frontend: {PORTAL_NAME} has no owner on the session bus: The portal is not running."
        ));
        lines.push(
            "  The portal is normally started on demand, by D-Bus, when a program first calls it. \
             Not running is therefore how a session looks before anything has used the portal."
                .to_owned(),
        );
        lines.push(match frontend.field("activatable") {
            Some(Native::Bool(true)) => {
                "  D-Bus lists the name as activatable, so a first caller would start it."
                    .to_owned()
            }
            Some(Native::Bool(false)) => {
                "  D-Bus does not list the name as activatable, so nothing would start it: The \
                 portal is not installed for this session bus."
                    .to_owned()
            }
            Some(unread) => format!(
                "  Whether D-Bus can start it was not read: {}",
                unread.why_not_read().unwrap_or("no reason was recorded")
            ),
            None => "  Whether D-Bus can start it is not in this capture.".to_owned(),
        });
        lines.push(format!(
            "  This command starts nothing by default. With {WAKE_FLAG} or \
             {WAKE_SERVICES_FLAG} it asks D-Bus to start the portal, and says that it did and \
             how long that took."
        ));
    } else {
        lines.push(format!("  Now: {PORTAL_NAME} still has no owner."));
    }
    lines
}

fn print_state(records: &[Record], summary: &PortalSummary) {
    for line in frontend_lines(records, summary) {
        println!("{line}");
    }

    println!("\nInterfaces exported ({}):", summary.interfaces_exported);
    for record in records.iter().filter(|r| r.member == "interface") {
        match record.field("version") {
            Some(version) => println!(
                "  {}  version {}",
                text_of(record, "interface"),
                version.to_text()
            ),
            None => println!("  {}", text_of(record, "interface")),
        }
    }
    if let Some(unread) = records.iter().find(|r| r.member == "interfaces") {
        println!("  {}", unread.payload.to_text());
    }

    println!("\nBackends found:");
    for record in records.iter().filter(|r| r.member == "backend") {
        if record.field("source").and_then(Native::as_str) == Some("bus_name") {
            println!(
                "  {}  owned by {}  (from the bus name)",
                text_of(record, "bus_name"),
                text_of(record, "owner")
            );
        } else {
            println!("  {}  (from the .portal file)", text_of(record, "path"));
            for key in ["DBusName", "UseIn", "Interfaces", "contents"] {
                if let Some(value) = record.field(key) {
                    println!("      {key} = {}", value.to_text());
                }
            }
        }
    }
    if summary.backends_from_bus_names + summary.backends_from_portal_files == 0 {
        println!(
            "  none: no owned name starts with {BACKEND_NAME_PREFIX} and no .portal file was found"
        );
    }

    for record in records.iter().filter(|r| r.member == "properties") {
        println!("\nProperties of {}:", text_of(record, "interface"));
        match record.field("properties") {
            Some(unread) if unread.why_not_read().is_some() => println!("  {}", unread.to_text()),
            Some(Native::Map(properties)) => {
                for (name, value) in properties {
                    println!(
                        "  {name} = {}{}",
                        value.to_text(),
                        bit_names_text(record, name)
                    );
                }
            }
            _ => {}
        }
    }

    let eis = &summary.connect_to_eis;
    match eis.remote_desktop_version {
        Some(version) => println!(
            "\nConnectToEIS: RemoteDesktop is version {version}; the method exists from version \
             {}. It was not called.",
            eis.method_since_version
        ),
        None => println!(
            "\nConnectToEIS: no RemoteDesktop version was read, so nothing can be said. The \
             method was not called."
        ),
    }
}

/// The names of a bitmask property's bits, for the text output: " (monitor,
/// window)". Nothing for a property that is not a bitmask.
fn bit_names_text(record: &Record, property: &str) -> String {
    let Some(decoded) = record.field("bitmasks").and_then(|all| all.get(property)) else {
        return String::new();
    };
    let mut names: Vec<String> = decoded
        .get("names")
        .and_then(Native::as_list)
        .unwrap_or_default()
        .iter()
        .filter_map(Native::as_str)
        .map(str::to_owned)
        .collect();
    if let Some(unnamed) = decoded.get("unnamed_bits").and_then(Native::as_u64) {
        names.push(format!("and bits with no name: {unnamed:#x}"));
    }
    if names.is_empty() {
        " (no bit set)".to_owned()
    } else {
        format!(" ({})", names.join(", "))
    }
}

fn print_changes(records: &[Record], summary: &PortalSummary, window_start_ns: u64) {
    println!(
        "\nName-owner changes in {} seconds: {}",
        summary.watched_seconds, summary.owner_changes
    );
    for record in records.iter().filter(|r| r.member == "NameOwnerChanged") {
        let shown = |key: &str| {
            let owner = text_of(record, key);
            if owner.is_empty() {
                "(none)".to_owned()
            } else {
                owner
            }
        };
        println!(
            "  [{:>8} ms] {}: {} -> {}",
            record.instrument_arrival_ns.saturating_sub(window_start_ns) / 1_000_000,
            text_of(record, "name"),
            shown("old_owner"),
            shown("new_owner")
        );
    }
}

/// `portal diagnose`: the present state, read once.
pub(crate) async fn run_diagnose(
    tool: &'static str,
    args: &PortalDiagnoseArgs,
    sink: &CaptureSink,
) -> Result<()> {
    let mut portal = dissector(Duration::ZERO, args.wake.portal());
    let capture = dissector::capture_from(tool, portal.as_mut()).await?;
    let summary = summarize(&capture.records, 0);
    if sink.emit(&capture.with_summary(&summary))? {
        return Ok(());
    }
    println!("=== Portal ===");
    print_state(&capture.records, &summary);
    Ok(())
}

/// What `portal diagnose` prints of a capture's records.
#[cfg(test)]
pub(crate) fn print_diagnosed(records: &[Record]) {
    println!("=== Portal ===");
    print_state(records, &summarize(records, 0));
}

/// `portal probe`: the present state, then the names watched for a while.
pub(crate) async fn run_probe(
    tool: &'static str,
    args: &PortalProbeArgs,
    sink: &CaptureSink,
    bounds: &Bounds,
) -> Result<()> {
    let stream = args.soak.plan(sink, "portal probe")?;
    let watch = stream
        .as_ref()
        .map_or(Duration::from_secs(args.duration), |long| long.duration);
    if !sink.json {
        println!("=== Portal, watched for {} seconds ===", watch.as_secs());
    }
    let mut portal = watching_dissector(watch, args.wake.portal(), Arc::clone(&bounds.window));
    let budget = bounds.working_time();
    if let Some(stream) = &stream {
        return dissector::stream_within(tool, portal.as_mut(), &budget, stream)
            .await?
            .finish(sink.json);
    }
    let taken = dissector::capture_within(tool, portal.as_mut(), &budget)
        .await
        .or_fault()?;
    let capture = &taken.capture;
    let summary = summarize(&capture.records, args.duration);
    if !sink.emit(&capture.with_summary(&summary))? {
        print_state(&capture.records, &summary);
        print_changes(&capture.records, &summary, capture.window.start.value_ns);
    }
    if let Some(note) = taken.cut_short_note().filter(|_| !sink.json) {
        eprintln!("{note}");
    }
    taken.verdict()
}

#[cfg(test)]
mod tests {
    use super::*;

    const INTROSPECTION: &str = include_str!("../../../tests/fixtures/portal-introspection.xml");
    const GNOME_DESCRIPTOR: &str =
        include_str!("../../../tests/fixtures/portals/example-gnome.portal");
    const WLR_DESCRIPTOR: &str = include_str!("../../../tests/fixtures/portals/example-wlr.portal");

    #[test]
    fn every_exported_interface_is_found_in_document_order() {
        assert_eq!(
            exported_interfaces(INTROSPECTION),
            [
                "org.freedesktop.DBus.Properties",
                "org.freedesktop.DBus.Introspectable",
                "org.freedesktop.portal.RemoteDesktop",
                "org.freedesktop.portal.ScreenCast",
                "org.freedesktop.portal.Settings",
            ]
        );
        assert_eq!(exported_interfaces("<node/>"), Vec::<String>::new());
    }

    #[test]
    fn a_descriptor_keeps_its_own_key_names_and_its_lists() {
        let keys = Native::Map(parse_descriptor(GNOME_DESCRIPTOR));
        assert_eq!(
            keys.get("DBusName").and_then(Native::as_str),
            Some("org.freedesktop.impl.portal.desktop.gnome")
        );
        // The trailing separator in the file adds no empty item.
        assert_eq!(
            keys.get("Interfaces")
                .and_then(Native::as_list)
                .map(<[Native]>::len),
            Some(4)
        );
        assert_eq!(
            keys.get("UseIn").map(Native::to_text).as_deref(),
            Some("[gnome]")
        );
    }

    #[test]
    fn a_descriptor_with_comments_spaces_and_two_desktops_reads_the_same_way() {
        let keys = Native::Map(parse_descriptor(WLR_DESCRIPTOR));
        assert_eq!(
            keys.get("DBusName").and_then(Native::as_str),
            Some("org.freedesktop.impl.portal.desktop.wlr")
        );
        assert_eq!(
            keys.get("UseIn").map(Native::to_text).as_deref(),
            Some("[wlroots, sway]")
        );
        // A key outside the [portal] group is not this file's business.
        assert!(parse_descriptor("[other]\nDBusName=x\n").is_empty());
    }

    #[test]
    fn each_backend_record_says_where_it_was_found() {
        let from_bus = bus_backend_record(
            "org.freedesktop.impl.portal.desktop.gnome",
            Native::Str(":1.50".to_owned()),
            1,
        );
        let from_file = descriptor_record(
            Path::new("/usr/share/xdg-desktop-portal/portals/example-gnome.portal"),
            Ok(GNOME_DESCRIPTOR.to_owned()),
            2,
        );
        assert_eq!(from_bus.member, "backend");
        assert_eq!(from_file.member, "backend");
        assert_eq!(
            from_bus.field("source").and_then(Native::as_str),
            Some("bus_name")
        );
        assert_eq!(
            from_file.field("source").and_then(Native::as_str),
            Some("portal_file")
        );
        assert!(from_file.field("DBusName").is_some());

        let unreadable = descriptor_record(
            Path::new("/x/broken.portal"),
            Err(Fault::refused("may not be read")),
            3,
        );
        assert!(
            unreadable
                .field("contents")
                .and_then(Native::why_not_read)
                .is_some_and(|reason| reason.contains("may not be read"))
        );
    }

    #[test]
    fn a_version_is_recorded_as_read_and_a_failed_read_keeps_its_reason() {
        let read = interface_record(
            "org.freedesktop.portal.RemoteDesktop",
            Some(read_or_reason(Ok(Native::U32(2)))),
            5,
        );
        assert!(matches!(read.field("version"), Some(Native::U32(2))));

        let unread = interface_record(
            "org.freedesktop.portal.Settings",
            Some(read_or_reason(Err(Fault::not_available(
                "no such property",
            )))),
            5,
        );
        let reason = unread
            .field("version")
            .and_then(Native::why_not_read)
            .unwrap();
        assert!(reason.contains("no such property"));
        // Never a zero standing in for a version.
        assert_eq!(unread.field("version").and_then(Native::as_u64), None);

        // An interface of D-Bus itself was not asked, so it has no version field.
        let not_asked = interface_record("org.freedesktop.DBus.Properties", None, 5);
        assert!(not_asked.field("version").is_none());
    }

    #[test]
    fn the_summary_counts_backends_by_source_and_reads_the_version() {
        let records = vec![
            frontend_record(Some(":1.42"), None, 1),
            interface_record(
                "org.freedesktop.portal.RemoteDesktop",
                Some(Native::U32(2)),
                2,
            ),
            properties_record(
                "org.freedesktop.portal.RemoteDesktop",
                Ok(vec![
                    ("AvailableDeviceTypes".to_owned(), Native::U32(7)),
                    ("version".to_owned(), Native::U32(2)),
                ]),
                3,
            ),
            bus_backend_record("org.freedesktop.impl.portal.desktop.gnome", Native::Null, 4),
            descriptor_record(
                Path::new("/a/gnome.portal"),
                Ok(GNOME_DESCRIPTOR.to_owned()),
                5,
            ),
            descriptor_record(Path::new("/a/wlr.portal"), Ok(WLR_DESCRIPTOR.to_owned()), 6),
            owner_change_record("org.freedesktop.portal.Desktop", ":1.42", "", 7),
        ];
        let summary = summarize(&records, 10);
        assert!(summary.frontend_has_owner);
        assert_eq!(summary.interfaces_exported, 1);
        assert_eq!(summary.backends_from_bus_names, 1);
        assert_eq!(summary.backends_from_portal_files, 2);
        assert_eq!(summary.connect_to_eis.remote_desktop_version, Some(2));
        assert!(!summary.connect_to_eis.called);
        assert_eq!(summary.owner_changes, 1);

        let properties = records[2].field("properties").unwrap();
        assert!(matches!(
            properties.get("AvailableDeviceTypes"),
            Some(Native::U32(7))
        ));
    }

    #[test]
    fn a_bitmask_property_is_named_bit_by_bit_beside_the_number_as_read() {
        let screen_cast = properties_record(
            "org.freedesktop.portal.ScreenCast",
            Ok(vec![
                ("AvailableCursorModes".to_owned(), Native::U32(6)),
                ("AvailableSourceTypes".to_owned(), Native::U32(11)),
                ("version".to_owned(), Native::U32(5)),
            ]),
            1,
        );
        // The property is still there exactly as read.
        assert!(matches!(
            screen_cast
                .field("properties")
                .unwrap()
                .get("AvailableSourceTypes"),
            Some(Native::U32(11))
        ));
        let sources = screen_cast
            .field("bitmasks")
            .unwrap()
            .get("AvailableSourceTypes")
            .unwrap();
        assert_eq!(sources.get("raw").and_then(Native::as_u64), Some(11));
        assert_eq!(sources.get("names").unwrap().to_text(), "[monitor, window]");
        // Bit 8 has no name in the interface's document, and is not given one.
        assert_eq!(
            sources.get("unnamed_bits").and_then(Native::as_u64),
            Some(8)
        );
        assert_eq!(
            bit_names_text(&screen_cast, "AvailableSourceTypes"),
            " (monitor, window, and bits with no name: 0x8)"
        );
        assert_eq!(
            bit_names_text(&screen_cast, "AvailableCursorModes"),
            " (embedded, metadata)"
        );
        // `version` is a number and not a set of bits.
        assert!(
            screen_cast
                .field("bitmasks")
                .unwrap()
                .get("version")
                .is_none()
        );
        assert_eq!(bit_names_text(&screen_cast, "version"), "");

        let remote_desktop = properties_record(
            "org.freedesktop.portal.RemoteDesktop",
            Ok(vec![("AvailableDeviceTypes".to_owned(), Native::U32(3))]),
            2,
        );
        assert_eq!(
            bit_names_text(&remote_desktop, "AvailableDeviceTypes"),
            " (keyboard, pointer)"
        );
        let input_capture = properties_record(
            "org.freedesktop.portal.InputCapture",
            Ok(vec![("SupportedCapabilities".to_owned(), Native::U32(0))]),
            3,
        );
        assert_eq!(
            bit_names_text(&input_capture, "SupportedCapabilities"),
            " (no bit set)"
        );
    }

    #[test]
    fn a_bitmask_that_was_not_read_is_decoded_into_nothing() {
        let unread = properties_record(
            "org.freedesktop.portal.ScreenCast",
            Err(Fault::failed("no reply")),
            1,
        );
        assert!(unread.field("bitmasks").is_none());

        // A property of the same name on another interface is not this one.
        let elsewhere = properties_record(
            "org.freedesktop.portal.Settings",
            Ok(vec![("AvailableSourceTypes".to_owned(), Native::U32(3))]),
            2,
        );
        assert!(elsewhere.field("bitmasks").is_none());

        let wrong_type = properties_record(
            "org.freedesktop.portal.ScreenCast",
            Ok(vec![(
                "AvailableSourceTypes".to_owned(),
                Native::Str("monitor".to_owned()),
            )]),
            3,
        );
        assert!(wrong_type.field("bitmasks").is_none());
    }

    #[test]
    fn a_frontend_without_an_owner_is_a_finding_and_not_an_error() {
        let record = frontend_record(None, None, 1);
        assert!(matches!(
            record.field("has_owner"),
            Some(Native::Bool(false))
        ));
        assert!(matches!(record.field("owner"), Some(Native::Null)));
        assert!(!summarize(&[record], 0).frontend_has_owner);
    }

    fn stamp(role: &str, value_ns: u64) -> Stamp {
        Stamp {
            clock: crate::timing::ClockSource::InstrumentArrival,
            value_ns,
            role: role.to_owned(),
        }
    }

    /// A portal that was not running, was started by the instrument in
    /// 412.5 ms, and is running afterwards.
    fn woken() -> Vec<Record> {
        let took = MeasuredDuration::between(
            stamp("requested", 2_000_000_000),
            stamp("answered", 2_412_500_000),
        );
        vec![
            frontend_record(None, Some(Ok(true)), 1_999_000_000),
            activation_record(&Ok(dbus::Started::Started), &took, WAKE_FLAG),
            frontend_record(Some(":1.77"), None, 2_413_000_000),
        ]
    }

    #[test]
    fn a_portal_that_is_not_running_says_it_starts_on_demand_and_names_the_flag() {
        let records = [frontend_record(None, Some(Ok(true)), 1)];
        assert!(matches!(
            records[0].field("activatable"),
            Some(Native::Bool(true))
        ));
        let summary = summarize(&records, 0);
        assert!(!summary.frontend_has_owner);
        assert_eq!(summary.frontend_activation, None);

        let text = frontend_lines(&records, &summary).join("\n");
        assert!(text.contains("The portal is not running"), "{text}");
        assert!(text.contains("normally started on demand"), "{text}");
        assert!(text.contains("lists the name as activatable"), "{text}");
        assert!(text.contains("--wake-portal"), "{text}");
        assert!(text.contains("starts nothing by default"), "{text}");

        // A name the bus cannot start is told apart, and so is not knowing.
        let absent = [frontend_record(None, Some(Ok(false)), 1)];
        let text = frontend_lines(&absent, &summarize(&absent, 0)).join("\n");
        assert!(
            text.contains("does not list the name as activatable"),
            "{text}"
        );
        let unknown = [frontend_record(
            None,
            Some(Err(Fault::failed("no reply"))),
            1,
        )];
        assert!(
            unknown[0]
                .field("activatable")
                .and_then(Native::why_not_read)
                .is_some()
        );
        let text = frontend_lines(&unknown, &summarize(&unknown, 0)).join("\n");
        assert!(text.contains("was not read: failed: no reply"), "{text}");
    }

    #[test]
    fn the_flag_that_covers_every_service_also_wakes_the_portal_and_is_the_one_named() {
        let none = WakeArgs::default();
        assert_eq!(none.portal(), None);
        assert!(!none.services());

        let portal_only = WakeArgs {
            wake_portal: true,
            wake_services: false,
        };
        assert_eq!(portal_only.portal(), Some("--wake-portal"));
        // The older flag names the portal and starts nothing else.
        assert!(!portal_only.services());

        for wake_portal in [false, true] {
            let all = WakeArgs {
                wake_portal,
                wake_services: true,
            };
            assert_eq!(all.portal(), Some("--wake-services"));
            assert!(all.services());
        }

        let took = MeasuredDuration::between(
            Stamp::instrument_now("requested"),
            Stamp::instrument_now("answered"),
        );
        let record = activation_record(&Ok(dbus::Started::Started), &took, WAKE_SERVICES_FLAG);
        assert_eq!(
            record.field("requested_by").and_then(Native::as_str),
            Some("the instrument, because --wake-services was given")
        );
        assert_eq!(crate::lens::health::wake_flag(&record), "--wake-services");
    }

    #[test]
    fn a_portal_the_instrument_woke_is_recorded_as_that_with_how_long_it_took() {
        let records = woken();
        let activation = &records[1];
        assert_eq!(activation.member, "frontend_activation");
        // Something the instrument did, not something it saw.
        assert!(matches!(activation.kind, Kind::Op { .. }));
        assert_eq!(activation.stamps.len(), 2);
        assert_eq!(activation.stamps[0].role, "requested");
        assert_eq!(activation.stamps[1].role, "answered");
        assert_eq!(activation.instrument_arrival_ns, 2_412_500_000);
        assert_eq!(
            activation.field("result").and_then(Native::as_str),
            Some("started")
        );
        assert!(
            activation
                .field("requested_by")
                .and_then(Native::as_str)
                .is_some_and(|by| by.contains("the instrument") && by.contains("--wake-portal"))
        );
        // How the session was found stays in the capture, ahead of the start.
        assert!(matches!(
            records[0].field("has_owner"),
            Some(Native::Bool(false))
        ));

        let summary = summarize(&records, 0);
        assert!(summary.frontend_has_owner);
        assert_eq!(
            summary.frontend_activation,
            Some(ActivationSummary {
                requested_by_the_instrument: true,
                result: Some("started".to_owned()),
                failure: None,
                took_ns: Some(412_500_000),
            })
        );
        let text = frontend_lines(&records, &summary).join("\n");
        assert!(text.contains("had no owner on the session bus when this command began"));
        assert!(text.contains("This instrument woke the portal"), "{text}");
        assert!(text.contains("after 412.5 ms"), "{text}");
        assert!(text.contains("is owned by :1.77"), "{text}");
    }

    #[test]
    fn a_start_that_failed_is_recorded_with_its_reason_and_the_portal_stays_down() {
        let took = MeasuredDuration::between(stamp("requested", 10), stamp("answered", 3_000_010));
        let refused = Err(Fault::not_available(
            "asking the bus to start org.freedesktop.portal.Desktop: not provided by any \
             .service files",
        ));
        let records = [
            frontend_record(None, Some(Ok(false)), 5),
            activation_record(&refused, &took, WAKE_FLAG),
            frontend_record(None, Some(Ok(false)), 3_000_020),
        ];
        assert!(
            records[1]
                .field("result")
                .and_then(Native::why_not_read)
                .is_some_and(|why| why.contains(".service files"))
        );
        let summary = summarize(&records, 0);
        assert!(!summary.frontend_has_owner);
        let text = frontend_lines(&records, &summary).join("\n");
        assert!(text.contains("that failed after 3.0 ms"), "{text}");
        assert!(text.contains("still has no owner"), "{text}");
    }

    #[test]
    fn only_portal_and_compositor_names_are_watched() {
        assert!(is_watched("org.freedesktop.portal.Desktop"));
        assert!(is_watched("org.freedesktop.impl.portal.desktop.kde"));
        assert!(is_watched("org.gnome.Mutter.RemoteDesktop"));
        assert!(!is_watched("org.freedesktop.Notifications"));
        assert!(!is_watched(":1.99"));
    }

    #[test]
    fn descriptor_directories_follow_the_override_then_the_data_directories() {
        assert_eq!(
            descriptor_directories(Some("/only/here"), Some("/h/data"), None, Some("/a:/b")),
            [PathBuf::from("/only/here")]
        );
        assert_eq!(
            descriptor_directories(None, None, Some("/home/user"), Some("/a:/b:/a")),
            [
                PathBuf::from("/home/user/.local/share/xdg-desktop-portal/portals"),
                PathBuf::from("/a/xdg-desktop-portal/portals"),
                PathBuf::from("/b/xdg-desktop-portal/portals"),
            ]
        );
        assert_eq!(
            descriptor_directories(None, None, None, None),
            [
                PathBuf::from("/usr/local/share/xdg-desktop-portal/portals"),
                PathBuf::from("/usr/share/xdg-desktop-portal/portals"),
            ]
        );
    }
    #[cfg(any(feature = "eis", feature = "capture"))]
    fn found(
        had_owner: Result<bool, Fault>,
        start: Option<Result<dbus::Started, Fault>>,
    ) -> Record {
        let stamp = |role: &str, value_ns: u64| Stamp {
            clock: crate::timing::ClockSource::InstrumentArrival,
            value_ns,
            role: role.to_owned(),
        };
        found_before_record(
            ("eis", "input.eis"),
            &dbus::FoundService {
                bus_name: PORTAL_NAME,
                had_owner,
                looked: stamp("observed", 1_000),
                start: start.map(|result| dbus::ServiceStart {
                    result,
                    took: MeasuredDuration::between(
                        stamp("phase_start", 2_000),
                        stamp("phase_end", 2_000 + 412_500_000),
                    ),
                }),
            },
        )
    }

    #[cfg(any(feature = "eis", feature = "capture"))]
    #[test]
    fn a_fault_as_a_value_names_the_bus_error_only_when_a_peer_raised_one() {
        let plain = fault_value(&Fault::timed_out("no answer"));
        assert_eq!(
            plain.get("kind").and_then(Native::as_str),
            Some("timed_out")
        );
        assert_eq!(
            plain.get("message").and_then(Native::as_str),
            Some("no answer")
        );
        assert!(plain.get("bus_error").is_none());

        let named = fault_value(&Fault::failed("calling X: org.example.Odd").raised_as(
            crate::fault::BusError {
                name: "org.example.Odd".to_owned(),
                message: None,
            },
        ));
        let answered = named.get("bus_error").expect("the bus error");
        assert_eq!(
            answered.get("name").and_then(Native::as_str),
            Some("org.example.Odd")
        );
        // A reply with no text has no message, and none is made up.
        assert!(answered.get("message").is_none());
    }

    #[cfg(feature = "eis")]
    #[test]
    fn a_session_that_was_not_opened_hands_back_its_steps_and_its_fault() {
        use crate::transport::portal_session::{Phase, Unopened};

        let stamp = |role: &str, value_ns| Stamp {
            clock: crate::timing::ClockSource::InstrumentArrival,
            value_ns,
            role: role.to_owned(),
        };
        let step = |name, awaits_person, from, to| Phase {
            name,
            awaits_person,
            span: MeasuredDuration::between(stamp("phase_start", from), stamp("phase_end", to)),
        };
        let fault = Fault::refused(
            "calling ConnectToEIS: org.freedesktop.DBus.Error.AccessDenied: not for this caller",
        )
        .raised_as(crate::fault::BusError {
            name: "org.freedesktop.DBus.Error.AccessDenied".to_owned(),
            message: Some("not for this caller".to_owned()),
        });
        let short = fell_short_opening(
            ("eis", "input.eis"),
            "remote_desktop_version",
            Box::new(Unopened {
                fault: fault.clone(),
                frontend: dbus::FoundService {
                    bus_name: PORTAL_NAME,
                    had_owner: Ok(true),
                    looked: stamp("observed", 500),
                    start: None,
                },
                phases: vec![
                    step("connect_portal", false, 1_000, 2_000),
                    step("create_session", false, 2_100, 3_000),
                    step("select_devices", false, 3_100, 4_000),
                    step("start", true, 4_100, 9_000),
                    step("connect_to_eis", false, 9_100, 9_500),
                ],
                version: Some(2),
                issued: None,
            }),
        );
        assert_eq!(short.fault, fault);
        let members: Vec<&str> = short.records.iter().map(|r| r.member.as_str()).collect();
        assert_eq!(
            members,
            [
                "frontend_before",
                "portal_connect_portal",
                "remote_desktop_version",
                "portal_create_session",
                "portal_select_devices",
                "portal_start",
                "portal_connect_to_eis",
                "session_fault",
            ]
        );
        assert!(short.records.iter().all(|r| r.mechanism_id == "eis"));
        let waited = &short.records[5];
        assert!(matches!(
            waited.field("awaits_person"),
            Some(Native::Bool(true))
        ));
        assert_eq!(waited.stamps.len(), 2);
        let recorded = short.records.last().unwrap();
        assert_eq!(
            recorded.field("kind").and_then(Native::as_str),
            Some("refused")
        );
        assert_eq!(
            recorded
                .field("bus_error")
                .and_then(|e| e.get("name"))
                .and_then(Native::as_str),
            Some("org.freedesktop.DBus.Error.AccessDenied")
        );
    }

    #[cfg(any(feature = "eis", feature = "capture"))]
    #[test]
    fn a_portal_found_running_is_a_snapshot_and_nothing_is_said_about_it() {
        let record = found(Ok(true), None);
        assert_eq!(record.member, "frontend_before");
        assert_eq!(record.mechanism_id, "eis");
        assert!(matches!(record.kind, Kind::Snapshot));
        assert!(matches!(
            record.field("had_owner"),
            Some(Native::Bool(true))
        ));
        assert!(matches!(
            record.field("start_requested"),
            Some(Native::Bool(false))
        ));
        assert!(record.field("result").is_none());
        assert_eq!(record.stamps.len(), 1);
        assert_eq!(found_before_text(&[record], "eis"), None);
    }

    #[cfg(any(feature = "eis", feature = "capture"))]
    #[test]
    fn a_portal_the_command_started_is_an_operation_with_both_times_and_is_said() {
        let record = found(Ok(false), Some(Ok(dbus::Started::Started)));
        assert!(matches!(record.kind, Kind::Op { .. }));
        assert!(matches!(
            record.field("had_owner"),
            Some(Native::Bool(false))
        ));
        assert_eq!(
            record.field("method").and_then(Native::as_str),
            Some("org.freedesktop.DBus.StartServiceByName")
        );
        assert_eq!(
            record.field("result").and_then(Native::as_str),
            Some("started")
        );
        assert_eq!(record.stamp("requested").unwrap().value_ns, 2_000);
        assert_eq!(record.stamp("answered").unwrap().value_ns, 412_502_000);
        // The record is stamped with when the portal was looked for.
        assert_eq!(record.instrument_arrival_ns, 1_000);

        let said = found_before_text(std::slice::from_ref(&record), "eis").unwrap();
        assert!(
            said.contains("was not running before this command"),
            "{said}"
        );
        assert!(
            said.contains("D-Bus answered `started` after 412.5 ms"),
            "{said}"
        );
        assert!(said.contains("activate_portal"), "{said}");
        // Another dissector's record is not this one's.
        assert_eq!(found_before_text(&[record], "portal-screencast"), None);
    }

    #[cfg(any(feature = "eis", feature = "capture"))]
    #[test]
    fn a_start_that_failed_and_a_state_that_was_not_read_are_both_said() {
        let failed = found(
            Ok(false),
            Some(Err(Fault::not_available("no .service file provides it"))),
        );
        assert!(failed.field("result").unwrap().why_not_read().is_some());
        let said = found_before_text(&[failed], "eis").unwrap();
        assert!(said.contains("that failed after 412.5 ms"), "{said}");
        assert!(said.contains("no .service file"), "{said}");

        let unread = found(Err(Fault::failed("the session bus did not answer")), None);
        assert!(unread.field("had_owner").unwrap().why_not_read().is_some());
        let said = found_before_text(&[unread], "eis").unwrap();
        assert!(said.contains("was not read"), "{said}");
    }
}
