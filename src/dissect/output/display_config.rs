//! The display configuration interfaces GNOME and KDE keep on the session
//! bus, read and never written.
//!
//! Neither desktop offers `wlr-output-management`. Mutter exports
//! `org.gnome.Mutter.DisplayConfig`, whose `GetCurrentState` answers with the
//! monitors, their modes and the logical monitors they are arranged as.
//! `KScreen` exports `org.kde.kscreen.Backend` on the name `org.kde.KScreen`,
//! whose `getConfig` answers with one map of the whole configuration. Each is
//! the interface its desktop's own settings program uses.
//!
//! Each dissector makes that one call and records the answer raw: The values
//! as sent, in order, under the argument names the interface's own
//! description gives them, with the signature the reply carried. Nothing in
//! an answer is renamed or reshaped.
//!
//! A name with no owner is not called: A call to it would have the bus start
//! a service, and these commands start nothing they were not told to. Such a
//! service is normally started on demand, by its first caller, so a name with
//! no owner says nothing about which desktop this is. What is recorded is
//! whether the bus lists the name among those it can start a program for.
//! Only with `--wake-services` does the dissector ask the bus to start it,
//! and then the request, its two stamps and its answer are a record of their
//! own, so that a capture never shows the service answering without also
//! showing that the instrument started it.

use crate::capture::Gates;
use crate::dissect::protocols::portal::WAKE_SERVICES_FLAG;
use crate::dissector::{Descriptor, Dissector, FellShort};
use crate::record::{Initiative, Kind, Native, Record};
use crate::timing::{self, ClockSource, MeasuredDuration, Stamp};
use crate::transport::Fault;
use crate::transport::dbus::{self, Bus, Interface};

/// One desktop's interface, and what its answer is recorded as.
#[derive(Debug)]
pub(crate) struct StateCall {
    pub mechanism: (&'static str, &'static str),
    pub at: Interface<'static>,
    pub method: &'static str,
    /// The member the answer is recorded under.
    pub member: &'static str,
    /// The names of the answer's values, when it is several: The out
    /// arguments of the method, as the interface describes them. Empty when
    /// the answer is one map, whose keys are its own.
    pub arguments: &'static [&'static str],
    pub desktop: &'static str,
}

/// Mutter: `GetCurrentState() -> (serial, monitors, logical_monitors,
/// properties)`.
pub(crate) const MUTTER: StateCall = StateCall {
    mechanism: ("mutter-display-config", "output.mutter_display_config"),
    at: Interface {
        destination: "org.gnome.Mutter.DisplayConfig",
        path: "/org/gnome/Mutter/DisplayConfig",
        name: "org.gnome.Mutter.DisplayConfig",
    },
    method: "GetCurrentState",
    member: "current_state",
    arguments: &["serial", "monitors", "logical_monitors", "properties"],
    desktop: "GNOME",
};

/// `KScreen`: `getConfig() -> a{sv}`.
pub(crate) const KSCREEN: StateCall = StateCall {
    mechanism: ("kscreen", "output.kscreen"),
    at: Interface {
        destination: "org.kde.KScreen",
        path: "/backend",
        name: "org.kde.kscreen.Backend",
    },
    method: "getConfig",
    member: "config",
    arguments: &[],
    desktop: "KDE",
};

/// The answer as a record: Its values under the interface's argument names,
/// with when the call was made and when it was answered. Values beyond the
/// names known, which a later version of the interface could add, are kept
/// under `argument_<n>`. The reply's signature is a record of its own
/// ([`reply_record`]), so that no key of the answer can be mistaken for it.
pub(super) fn state_record(
    call: &StateCall,
    reply: dbus::Reply,
    (requested_ns, answered_ns): (u64, u64),
) -> Record {
    let payload = match reply.values {
        Native::List(values) if !call.arguments.is_empty() => Native::Map(
            values
                .into_iter()
                .enumerate()
                .map(|(index, value)| {
                    let name = call
                        .arguments
                        .get(index)
                        .map_or_else(|| format!("argument_{index}"), |name| (*name).to_owned());
                    (name, value)
                })
                .collect(),
        ),
        other => other,
    };
    let mut record = Record::observed_at(
        call.mechanism,
        call.member,
        Kind::Snapshot,
        payload,
        answered_ns,
    );
    let at = |role: &str, value_ns: u64| Stamp {
        clock: ClockSource::InstrumentArrival,
        value_ns,
        role: role.to_owned(),
    };
    record.stamps = vec![at("requested", requested_ns), at("answered", answered_ns)];
    record
}

/// The member that says of what types an answer was sent.
const REPLY_MEMBER: &str = "reply";

/// The reply as the bus carried it: The method, the signature of its body,
/// and whether this build turned the body into values. An answer of a shape
/// nobody has seen yet is in the capture by its signature all the same.
pub(super) fn reply_record(
    call: &StateCall,
    signature: &str,
    unread: Option<(usize, &Fault)>,
    arrival_ns: u64,
) -> Record {
    let mut fields = vec![
        ("interface".to_owned(), Native::Str(call.at.name.to_owned())),
        ("method".to_owned(), Native::Str(call.method.to_owned())),
        ("signature".to_owned(), Native::Str(signature.to_owned())),
        ("read".to_owned(), Native::Bool(unread.is_none())),
    ];
    if let Some((bytes, fault)) = unread {
        fields.push(("body_bytes".to_owned(), Native::U64(bytes as u64)));
        fields.push(("values".to_owned(), Native::not_read(fault.to_string())));
    }
    Record::observed_at(
        call.mechanism,
        REPLY_MEMBER,
        Kind::Snapshot,
        Native::Map(fields),
        arrival_ns,
    )
}

/// Who answers for the interface: The bus name and the connection that owns
/// it, or that nothing owns it.
///
/// `activatable` is read only when there is no owner: Whether the bus lists
/// the name among those it can start a program for. A display configuration
/// service is normally started that way, by its first caller.
pub(super) fn service_record(
    call: &StateCall,
    owner: Option<&str>,
    activatable: Option<Result<bool, Fault>>,
    arrival_ns: u64,
) -> Record {
    let mut fields = vec![
        (
            "bus_name".to_owned(),
            Native::Str(call.at.destination.to_owned()),
        ),
        ("has_owner".to_owned(), Native::Bool(owner.is_some())),
        (
            "owner".to_owned(),
            owner.map_or(Native::Null, |owner| Native::Str(owner.to_owned())),
        ),
    ];
    if let Some(activatable) = activatable {
        fields.push((
            "activatable".to_owned(),
            match activatable {
                Ok(listed) => Native::Bool(listed),
                Err(fault) => Native::not_read(fault.to_string()),
            },
        ));
    }
    fields.extend([
        ("interface".to_owned(), Native::Str(call.at.name.to_owned())),
        ("method".to_owned(), Native::Str(call.method.to_owned())),
    ]);
    Record::observed_at(
        call.mechanism,
        "service",
        Kind::Snapshot,
        Native::Map(fields),
        arrival_ns,
    )
}

/// The member under which the instrument's own start of the service is
/// recorded.
const ACTIVATION_MEMBER: &str = "service_activation";

/// The instrument asking the bus to start the service. It is an operation of
/// the instrument, with when it asked and when the bus answered, so that
/// nobody reads the service's being up as how the session was found.
fn activation_record(
    call: &StateCall,
    result: &Result<dbus::Started, Fault>,
    took: &MeasuredDuration,
) -> Record {
    let mut record = Record::observed_at(
        call.mechanism,
        ACTIVATION_MEMBER,
        Kind::Op {
            initiative: Initiative::ProtocolPush,
        },
        Native::Map(vec![
            (
                "bus_name".to_owned(),
                Native::Str(call.at.destination.to_owned()),
            ),
            (
                "method".to_owned(),
                Native::Str("org.freedesktop.DBus.StartServiceByName".to_owned()),
            ),
            (
                "requested_by".to_owned(),
                Native::Str(format!(
                    "the instrument, because {WAKE_SERVICES_FLAG} was given"
                )),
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

/// Why a service nobody owns was not read. It says what the bus said and
/// never which desktop this is: A service started on demand has no owner on
/// its own desktop until something calls it.
fn not_running(call: &StateCall, activatable: Option<&Result<bool, Fault>>, woken: bool) -> Fault {
    let name = call.at.destination;
    let what = match (activatable, woken) {
        (_, true) => format!(
            "the bus name {name} still has no owner after the instrument asked D-Bus to start \
             it ({WAKE_SERVICES_FLAG})"
        ),
        (Some(Ok(true)), false) => format!(
            "the bus name {name} has no owner, and D-Bus lists it as a name it can start a \
             program for: The display configuration service of {} is normally started on \
             demand, and nothing had started it. This command starts nothing unless it is \
             given {WAKE_SERVICES_FLAG}",
            call.desktop
        ),
        (Some(Ok(false)), false) => format!(
            "the bus name {name} has no owner, and D-Bus does not list it among the names it \
             can start a program for: The display configuration service of {} is not there to \
             be started in this session",
            call.desktop
        ),
        (Some(Err(fault)), false) => format!(
            "the bus name {name} has no owner, and whether D-Bus can start it was not read \
             ({fault})"
        ),
        (None, false) => format!("the bus name {name} has no owner"),
    };
    Fault::not_available(what)
}

/// The service as it is now: One record, the owner, and what the bus said of
/// starting it when it has none.
async fn read_service(
    conn: &zbus::Connection,
    call: &StateCall,
) -> Result<(Record, Option<String>, Option<Result<bool, Fault>>), Fault> {
    let owner = dbus::name_owner(conn, call.at.destination).await?;
    let activatable = match owner {
        Some(_) => None,
        None => Some(dbus::is_activatable(conn, call.at.destination).await),
    };
    let record = service_record(
        call,
        owner.as_deref(),
        activatable.clone(),
        timing::monotonic_now_ns(),
    );
    Ok((record, owner, activatable))
}

async fn read_state(call: &StateCall, wake: bool) -> Result<Vec<Record>, FellShort> {
    let conn = dbus::connect(Bus::Session).await?;
    // The state as found is recorded before anything is done about it.
    let (found, mut owner, activatable) = read_service(&conn, call).await?;
    let mut records = vec![found];
    let mut woken = false;
    // A name the bus cannot start is not asked for: The request could only
    // fail, and would say nothing the listing has not said.
    if owner.is_none() && wake && !matches!(activatable, Some(Ok(false))) {
        let begun = Stamp::instrument_now("requested");
        let result = dbus::start_service(&conn, call.at.destination).await;
        let took = MeasuredDuration::between(begun, Stamp::instrument_now("answered"));
        records.push(activation_record(call, &result, &took));
        woken = true;
        match read_service(&conn, call).await {
            Ok((after, now_owner, _)) => {
                records.push(after);
                owner = now_owner;
            }
            Err(fault) => return Err(FellShort::after(records, fault)),
        }
    }
    if owner.is_none() {
        let fault = not_running(call, activatable.as_ref(), woken);
        return Err(FellShort::after(records, fault));
    }
    let requested_ns = timing::monotonic_now_ns();
    match dbus::call_for_reply(&conn, call.at, call.method).await {
        Ok(reply) => {
            let answered_ns = timing::monotonic_now_ns();
            records.push(reply_record(call, &reply.signature, None, answered_ns));
            records.push(state_record(call, reply, (requested_ns, answered_ns)));
            Ok(records)
        }
        Err(unread) => {
            if let Some((signature, bytes)) = &unread.body {
                records.push(reply_record(
                    call,
                    signature,
                    Some((*bytes, &unread.fault)),
                    timing::monotonic_now_ns(),
                ));
            }
            Err(FellShort::after(records, unread.fault))
        }
    }
}

struct DisplayConfigDissector {
    descriptor: Descriptor,
    call: &'static StateCall,
    /// Start a service that is not running. Off unless the user asked.
    wake: bool,
}

#[async_trait::async_trait(?Send)]
impl Dissector for DisplayConfigDissector {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        read_state(self.call, self.wake).await
    }
}

/// The dissector of one desktop's display configuration interface. It makes
/// one call that reads, so it has no gate. With `wake` it first asks the bus
/// to start a service that is not running, and records that it did.
pub(crate) fn dissector(call: &'static StateCall, wake: bool) -> Box<dyn Dissector> {
    Box::new(DisplayConfigDissector {
        descriptor: Descriptor {
            mechanism_id: call.mechanism.0,
            function: "outputs",
            transport: "dbus",
            observability: "polled",
            finding_prefix: call.mechanism.1,
            gates: Gates::NONE,
        },
        call,
        wake,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mutters_answer_is_recorded_under_the_interfaces_own_argument_names() {
        let answer = Native::List(vec![
            Native::U32(7),
            Native::List(vec![Native::List(vec![Native::Str("DP-1".to_owned())])]),
            Native::List(Vec::new()),
            Native::Map(vec![("layout-mode".to_owned(), Native::U32(1))]),
            // A value a later version of the interface adds is kept.
            Native::Bool(true),
        ]);
        let record = state_record(
            &MUTTER,
            dbus::Reply {
                values: answer,
                signature: "(ua((ssss)a(siiddada{sv})a{sv})a(iiduba(ssss)a{sv})a{sv})".to_owned(),
            },
            (100, 350),
        );
        assert_eq!(record.member, "current_state");
        assert_eq!(record.mechanism_id, "mutter-display-config");
        assert_eq!(record.field("serial").and_then(Native::as_u64), Some(7));
        // What is inside an argument is as sent: A list of lists.
        assert_eq!(record.field("monitors").unwrap().to_text(), "[[DP-1]]");
        assert_eq!(
            record
                .payload
                .at(&["properties", "layout-mode"])
                .and_then(Native::as_u64),
            Some(1)
        );
        assert!(matches!(
            record.field("argument_4"),
            Some(Native::Bool(true))
        ));
        assert_eq!(record.stamp("requested").unwrap().value_ns, 100);
        assert_eq!(record.stamp("answered").unwrap().value_ns, 350);
        assert_eq!(record.instrument_arrival_ns, 350);
    }

    #[test]
    fn kscreens_answer_is_one_map_and_is_recorded_as_that_map() {
        let answer = Native::Map(vec![
            ("outputs".to_owned(), Native::List(Vec::new())),
            ("tabletModeAvailable".to_owned(), Native::Bool(false)),
        ]);
        let record = state_record(
            &KSCREEN,
            dbus::Reply {
                values: answer,
                signature: "a{sv}".to_owned(),
            },
            (1, 2),
        );
        assert_eq!(record.member, "config");
        assert_eq!(record.mechanism_id, "kscreen");
        assert!(record.field("outputs").is_some());
        assert!(record.field("serial").is_none());
    }

    #[test]
    fn both_dissectors_only_read() {
        for (call, id) in [(&MUTTER, "mutter-display-config"), (&KSCREEN, "kscreen")] {
            let dissector = dissector(call, false);
            let descriptor = dissector.descriptor();
            assert_eq!(descriptor.mechanism_id, id);
            assert_eq!(descriptor.function, "outputs");
            assert_eq!(descriptor.gates, Gates::NONE);
        }
        let service = service_record(&KSCREEN, Some(":1.42"), None, 9);
        assert_eq!(
            service.field("bus_name").and_then(Native::as_str),
            Some("org.kde.KScreen")
        );
        assert_eq!(
            service.field("method").and_then(Native::as_str),
            Some("getConfig")
        );
        assert!(matches!(
            service.field("has_owner"),
            Some(Native::Bool(true))
        ));
        assert!(service.field("activatable").is_none());
    }

    /// As on KDE 6.5.6 before anything had opened the display settings: The
    /// name had no owner, and the bus could start it.
    #[test]
    fn a_service_nobody_owns_is_recorded_with_whether_the_bus_can_start_it() {
        let idle = service_record(&KSCREEN, None, Some(Ok(true)), 5);
        assert!(matches!(idle.field("has_owner"), Some(Native::Bool(false))));
        assert!(matches!(idle.field("owner"), Some(Native::Null)));
        assert!(matches!(
            idle.field("activatable"),
            Some(Native::Bool(true))
        ));

        let unread = service_record(
            &KSCREEN,
            None,
            Some(Err(Fault::failed("listing the activatable bus names: no"))),
            5,
        );
        assert!(
            unread
                .field("activatable")
                .and_then(Native::why_not_read)
                .is_some_and(|why| why.contains("listing"))
        );
    }

    #[test]
    fn no_reason_for_a_missing_owner_says_which_desktop_this_is() {
        let startable = not_running(&KSCREEN, Some(&Ok(true)), false);
        let text = startable.to_string();
        assert_eq!(startable.kind, crate::fault::FaultKind::NotAvailable);
        assert!(text.contains("normally started on demand"), "{text}");
        assert!(text.contains(WAKE_SERVICES_FLAG), "{text}");

        let cases = [
            startable,
            not_running(&KSCREEN, Some(&Ok(false)), false),
            not_running(&KSCREEN, Some(&Err(Fault::failed("x"))), false),
            not_running(&KSCREEN, None, false),
            not_running(&KSCREEN, Some(&Ok(true)), true),
            not_running(&MUTTER, Some(&Ok(false)), false),
        ];
        for fault in &cases {
            let text = fault.to_string();
            assert!(!text.contains("not a KDE session"), "{text}");
            assert!(!text.contains("not a GNOME session"), "{text}");
            assert!(text.contains("has no owner"), "{text}");
        }
        assert!(cases[1].to_string().contains("does not list it"));
        assert!(cases[4].to_string().contains("still has no owner"));
    }

    #[test]
    fn a_start_the_instrument_asked_for_has_its_two_times_and_names_the_flag() {
        let took = MeasuredDuration::between(
            Stamp {
                clock: ClockSource::InstrumentArrival,
                value_ns: 1_000,
                role: "requested".to_owned(),
            },
            Stamp {
                clock: ClockSource::InstrumentArrival,
                value_ns: 181_001_000,
                role: "answered".to_owned(),
            },
        );
        let started = activation_record(&KSCREEN, &Ok(dbus::Started::Started), &took);
        assert_eq!(started.member, "service_activation");
        assert!(matches!(started.kind, Kind::Op { .. }));
        assert_eq!(started.stamp("requested").unwrap().value_ns, 1_000);
        assert_eq!(started.stamp("answered").unwrap().value_ns, 181_001_000);
        assert_eq!(
            started.field("result").and_then(Native::as_str),
            Some("started")
        );
        assert!(
            started
                .field("requested_by")
                .and_then(Native::as_str)
                .is_some_and(|by| by.contains("the instrument") && by.contains("--wake-services"))
        );

        let failed = activation_record(
            &KSCREEN,
            &Err(Fault::failed("the service file names no program")),
            &took,
        );
        assert!(
            failed
                .field("result")
                .and_then(Native::why_not_read)
                .is_some_and(|why| why.contains("names no program"))
        );
    }

    #[test]
    fn the_replys_signature_is_recorded_whether_or_not_its_body_was_read() {
        let read = reply_record(&KSCREEN, "a{sv}", None, 7);
        assert_eq!(read.member, "reply");
        assert_eq!(
            read.field("signature").and_then(Native::as_str),
            Some("a{sv}")
        );
        assert!(matches!(read.field("read"), Some(Native::Bool(true))));
        assert!(read.field("values").is_none());

        let fault = Fault::failed("its reply, of signature `s`, could not be read");
        let unread = reply_record(&KSCREEN, "s", Some((412, &fault)), 7);
        assert!(matches!(unread.field("read"), Some(Native::Bool(false))));
        assert_eq!(
            unread.field("body_bytes").and_then(Native::as_u64),
            Some(412)
        );
        assert!(
            unread
                .field("values")
                .and_then(Native::why_not_read)
                .is_some()
        );
    }
}
