//! The session bus and the system bus.
//!
//! One connect path, and the four reads the dissectors make over it: who owns
//! a name, which names are owned, what a property holds, and the stream of
//! names changing owner. A value read from the bus is turned into the record's
//! [`Native`] tree here, keeping its wire type.

use zbus::fdo;
use zbus::names::{BusName, InterfaceName};
use zbus::{Connection, Variant};

use super::Fault;
use crate::fault::BusError;
use crate::record::Native;

/// Which of the two buses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Bus {
    Session,
    System,
}

impl Bus {
    fn label(self) -> &'static str {
        match self {
            Self::Session => "session bus",
            Self::System => "system bus",
        }
    }
}

/// Where a D-Bus interface is: the name that owns it, the object, and the
/// interface itself.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Interface<'a> {
    pub destination: &'a str,
    pub path: &'a str,
    pub name: &'a str,
}

pub(crate) async fn connect(bus: Bus) -> Result<Connection, Fault> {
    let attempt = match bus {
        Bus::Session => Connection::session().await,
        Bus::System => Connection::system().await,
    };
    attempt.map_err(|e| fault_of_connect(bus, &e))
}

/// Why a bus could not be connected to. No address to try, or an address
/// with nothing listening behind it, means this machine or session has no
/// such bus, which is an answer. Anything else is a failure.
fn fault_of_connect(bus: Bus, error: &zbus::Error) -> Fault {
    let absent = match error {
        zbus::Error::Address(_) => true,
        zbus::Error::Connection(io, _) | zbus::Error::InputOutput(io) => bus_is_absent(io.kind()),
        _ => false,
    };
    if absent {
        Fault::not_available(format!("no {}: {error}", bus.label()))
    } else {
        Fault::failed(format!("connecting to the {}: {error}", bus.label()))
    }
}

fn bus_is_absent(kind: std::io::ErrorKind) -> bool {
    matches!(
        kind,
        std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
    )
}

/// The unique name that owns `name`, or nothing when it has no owner.
pub(crate) async fn name_owner(conn: &Connection, name: &str) -> Result<Option<String>, Fault> {
    let bus_name =
        BusName::try_from(name).map_err(|e| Fault::failed(format!("bus name `{name}`: {e}")))?;
    let proxy = bus_proxy(conn).await?;
    match proxy.get_name_owner(bus_name).await {
        Ok(owner) => Ok(Some(owner.to_string())),
        Err(fdo::Error::NameHasNoOwner(_)) => Ok(None),
        Err(e) => Err(fault_of_fdo(&e, &format!("asking who owns {name}"))),
    }
}

/// Whether the bus knows how to start a program for `name` when nobody owns
/// it: The name is among the bus's activatable names. Asking changes nothing.
pub(crate) async fn is_activatable(conn: &Connection, name: &str) -> Result<bool, Fault> {
    let proxy = bus_proxy(conn).await?;
    let names = proxy
        .list_activatable_names()
        .await
        .map_err(|e| fault_of_fdo(&e, "listing the activatable bus names"))?;
    Ok(names.iter().any(|known| known.as_str() == name))
}

/// What the bus answered to a request to start a service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Started {
    /// The bus started the program and it now owns the name.
    Started,
    /// Something owned the name by the time the request was handled.
    AlreadyRunning,
}

impl Started {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Started => "started",
            Self::AlreadyRunning => "already_running",
        }
    }
}

/// Ask the bus to start the program that provides `name`
/// (`StartServiceByName`). This changes the session: A program that was not
/// running is running afterwards. Only a caller the user told to do so calls
/// it, or one whose command has to call the service anyway and says so
/// ([`start_unless_running`]).
pub(crate) async fn start_service(conn: &Connection, name: &str) -> Result<Started, Fault> {
    let doing = format!("asking the bus to start {name}");
    let well_known = zbus::names::WellKnownName::try_from(name)
        .map_err(|e| Fault::failed(format!("bus name `{name}`: {e}")))?;
    let proxy = bus_proxy(conn).await?;
    match proxy.start_service_by_name(well_known, 0).await {
        Ok(fdo::StartServiceReply::Success) => Ok(Started::Started),
        Ok(fdo::StartServiceReply::AlreadyRunning) => Ok(Started::AlreadyRunning),
        Err(e) => Err(fault_of_fdo(&e, &doing)),
    }
}

/// A start the instrument asked the bus for: What the bus answered, and from
/// the request to the answer on the instrument's clock.
#[cfg(any(feature = "eis", feature = "capture"))]
#[derive(Debug, Clone)]
pub(crate) struct ServiceStart {
    pub result: Result<Started, Fault>,
    pub took: crate::timing::MeasuredDuration,
}

/// How a bus name was found before a command's first call to it, and the
/// start the command then asked for when nobody owned it.
#[cfg(any(feature = "eis", feature = "capture"))]
#[derive(Debug, Clone)]
pub(crate) struct FoundService {
    pub bus_name: &'static str,
    /// Whether the name had an owner, or why that could not be read.
    pub had_owner: Result<bool, Fault>,
    /// When the owner was asked for.
    pub looked: crate::timing::Stamp,
    /// Present when the name had no owner.
    pub start: Option<ServiceStart>,
}

/// Look whether `name` has an owner, and ask the bus to start it when it has
/// none.
///
/// This is for a command that has to call the service: Its first call would
/// have the bus start the program anyway, unseen and inside the time of that
/// call. Looking first and starting it apart makes the start a fact of its
/// own, with its own length. Nothing here is a fault of the caller: A bus that
/// cannot be reached or a start that fails is kept in what is handed back,
/// and the call that follows says what it then finds.
#[cfg(any(feature = "eis", feature = "capture"))]
pub(crate) async fn start_unless_running(name: &'static str) -> FoundService {
    use crate::timing::{MeasuredDuration, Stamp};

    let looked = Stamp::instrument_now("observed");
    let conn = match connect(Bus::Session).await {
        Ok(conn) => conn,
        Err(fault) => {
            return FoundService {
                bus_name: name,
                had_owner: Err(fault),
                looked,
                start: None,
            };
        }
    };
    let had_owner = name_owner(&conn, name).await.map(|owner| owner.is_some());
    let start = if matches!(had_owner, Ok(false)) {
        let begun = Stamp::instrument_now("phase_start");
        let result = start_service(&conn, name).await;
        Some(ServiceStart {
            result,
            took: MeasuredDuration::between(begun, Stamp::instrument_now("phase_end")),
        })
    } else {
        None
    };
    FoundService {
        bus_name: name,
        had_owner,
        looked,
        start,
    }
}

/// The process that owns a name, as the bus knows it.
pub(crate) async fn owner_process_id(conn: &Connection, name: &str) -> Result<u32, Fault> {
    let bus_name =
        BusName::try_from(name).map_err(|e| Fault::failed(format!("bus name `{name}`: {e}")))?;
    let proxy = bus_proxy(conn).await?;
    proxy
        .get_connection_unix_process_id(bus_name)
        .await
        .map_err(|e| fault_of_fdo(&e, &format!("asking which process owns {name}")))
}

/// Every name that has an owner, well-known and unique, sorted.
pub(crate) async fn owned_names(conn: &Connection) -> Result<Vec<String>, Fault> {
    let proxy = bus_proxy(conn).await?;
    let mut names: Vec<String> = proxy
        .list_names()
        .await
        .map_err(|e| fault_of_fdo(&e, "listing bus names"))?
        .into_iter()
        .map(|name| name.to_string())
        .collect();
    names.sort_unstable();
    Ok(names)
}

/// The stream of `NameOwnerChanged` signals from the bus itself.
pub(crate) async fn owner_changes(conn: &Connection) -> Result<fdo::NameOwnerChangedStream, Fault> {
    let proxy = bus_proxy(conn).await?;
    proxy
        .receive_name_owner_changed()
        .await
        .map_err(|e| fault_of_zbus(&e, "subscribing to NameOwnerChanged"))
}

async fn bus_proxy(conn: &Connection) -> Result<fdo::DBusProxy<'static>, Fault> {
    fdo::DBusProxy::new(conn)
        .await
        .map_err(|e| fault_of_zbus(&e, "reaching the bus daemon"))
}

/// One property, as the value the object returned.
pub(crate) async fn property(
    conn: &Connection,
    at: Interface<'_>,
    name: &str,
) -> Result<Native, Fault> {
    let doing = format!("reading {}.{name}", at.name);
    let proxy = properties_proxy(conn, at, &doing).await?;
    match proxy.get(interface_name(at.name)?, name).await {
        Ok(value) => Ok(native_of(&value)),
        Err(error) => Err(fault_of_property_read(conn, at, &error, &doing).await),
    }
}

/// Every property of an interface, sorted by name so that two reads of the
/// same state print the same.
pub(crate) async fn properties(
    conn: &Connection,
    at: Interface<'_>,
) -> Result<Vec<(String, Native)>, Fault> {
    let doing = format!("reading the properties of {}", at.name);
    let proxy = properties_proxy(conn, at, &doing).await?;
    let read = match proxy.get_all(interface_name(at.name)?).await {
        Ok(read) => read,
        Err(error) => return Err(fault_of_property_read(conn, at, &error, &doing).await),
    };
    let mut all: Vec<(String, Native)> = read
        .iter()
        .map(|(name, value)| (name.clone(), native_of(value)))
        .collect();
    all.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(all)
}

/// Why a property read went wrong.
///
/// An object asked for a property of an interface it does not have answers
/// `InvalidArgs`, the error a malformed call gets too, and nothing in the
/// error tells the two apart. The object's own list of its interfaces does,
/// so an `InvalidArgs` answer is followed by one look at that list.
async fn fault_of_property_read(
    conn: &Connection,
    at: Interface<'_>,
    error: &fdo::Error,
    doing: &str,
) -> Fault {
    let fault = fault_of_fdo(error, doing);
    if is_invalid_args_fdo(error) {
        absent_or(conn, at, fault).await
    } else {
        fault
    }
}

/// `fault`, or "not available" in its place when the object's introspection
/// document does not list the interface. A document that cannot be read
/// changes nothing: What is not known is not turned into an answer.
pub(crate) async fn absent_or(conn: &Connection, at: Interface<'_>, fault: Fault) -> Fault {
    match introspection_xml(conn, at.destination, at.path).await {
        Ok(xml) => absent_among(&introspected_interfaces(&xml), at, fault),
        Err(_) => fault,
    }
}

fn absent_among(listed: &[String], at: Interface<'_>, fault: Fault) -> Fault {
    if listed.iter().any(|interface| interface == at.name) {
        return fault;
    }
    Fault {
        bus_error: fault.bus_error,
        ..Fault::not_available(format!(
            "{}; the object {} of {} lists {} interfaces and {} is not among them",
            fault.message,
            at.path,
            at.destination,
            listed.len(),
            at.name
        ))
    }
}

fn is_invalid_args_fdo(error: &fdo::Error) -> bool {
    match error {
        fdo::Error::InvalidArgs(_) => true,
        fdo::Error::ZBus(inner) => is_invalid_args(inner),
        _ => false,
    }
}

/// Whether a bus error is `org.freedesktop.DBus.Error.InvalidArgs`.
pub(crate) fn is_invalid_args(error: &zbus::Error) -> bool {
    match error {
        zbus::Error::FDO(inner) => is_invalid_args_fdo(inner),
        zbus::Error::MethodError(name, _, _) => {
            name.as_str() == "org.freedesktop.DBus.Error.InvalidArgs"
        }
        _ => false,
    }
}

/// The interface names in an introspection document, in document order.
///
/// The document is machine-written XML with one `<interface name="...">` per
/// interface, so the names are taken by scanning for that tag and no XML
/// parser is brought in for it.
pub(crate) fn introspected_interfaces(xml: &str) -> Vec<String> {
    xml.split("<interface")
        .skip(1)
        .filter_map(|after_tag| {
            let attributes = after_tag.split('>').next()?;
            let after_name = attributes.split("name=").nth(1)?;
            let quote = after_name
                .chars()
                .next()
                .filter(|c| matches!(c, '"' | '\''))?;
            let name = after_name[1..].split(quote).next()?;
            (!name.is_empty()).then(|| name.to_owned())
        })
        .collect()
}

/// The introspection document of one object.
pub(crate) async fn introspection_xml(
    conn: &Connection,
    destination: &str,
    path: &str,
) -> Result<String, Fault> {
    let doing = format!("introspecting {path} on {destination}");
    let proxy = fdo::IntrospectableProxy::builder(conn)
        .destination(destination.to_owned())
        .path(path.to_owned())
        .build()
        .await
        .map_err(|e| fault_of_zbus(&e, &doing))?;
    proxy
        .introspect()
        .await
        .map_err(|e| fault_of_fdo(&e, &doing))
}

async fn properties_proxy(
    conn: &Connection,
    at: Interface<'_>,
    doing: &str,
) -> Result<fdo::PropertiesProxy<'static>, Fault> {
    fdo::PropertiesProxy::builder(conn)
        .destination(at.destination.to_owned())
        .path(at.path.to_owned())
        .build()
        .await
        .map_err(|e| fault_of_zbus(&e, doing))
}

fn interface_name(interface: &str) -> Result<InterfaceName<'_>, Fault> {
    InterfaceName::try_from(interface)
        .map_err(|e| Fault::failed(format!("interface name `{interface}`: {e}")))
}

/// A bus error as a fault. See [`fault_of_zbus`], which this goes through.
pub(crate) fn fault_of_fdo(error: &fdo::Error, doing: &str) -> Fault {
    fault_of_zbus(&zbus::Error::from(error.clone()), doing)
}

/// A bus error as a fault: The one conversion every D-Bus and portal caller
/// goes through.
///
/// An error a peer answered with keeps the peer's own name for it and the
/// message beside the name, in the fault's text and as its `bus_error`. An
/// error that is no peer's answer (a connection that broke, a reply that
/// could not be read) is a plain failure with the library's wording.
pub(crate) fn fault_of_zbus(error: &zbus::Error, doing: &str) -> Fault {
    match bus_error_of(error) {
        Some(answered) => fault_of_bus_error(answered, doing),
        None => Fault::failed(format!("{doing}: {error}")),
    }
}

/// The error a peer answered with, when `error` is one: Its name and its
/// message, whichever of its own types the library turned the reply into.
pub(crate) fn bus_error_of(error: &zbus::Error) -> Option<BusError> {
    use zbus::DBusError;

    match error {
        zbus::Error::FDO(inner) => match inner.as_ref() {
            fdo::Error::ZBus(wrapped) => bus_error_of(wrapped),
            named => Some(BusError {
                name: named.name().to_string(),
                message: named.description().map(str::to_owned),
            }),
        },
        zbus::Error::MethodError(name, message, _) => Some(BusError {
            name: name.to_string(),
            message: message.clone(),
        }),
        zbus::Error::DBus(named) => Some(BusError {
            name: named.name().to_string(),
            message: named.description().map(str::to_owned),
        }),
        _ => None,
    }
}

/// A peer's error as a fault, by its name. A name with no owner, or an
/// object without the interface, property or method asked for, is "not
/// available": The thing is not there, which is an answer and not a
/// malfunction. A name this table does not hold is a failure.
pub(crate) fn fault_of_bus_error(answered: BusError, doing: &str) -> Fault {
    let message = format!("{doing}: {answered}");
    let fault = match answered.name.as_str() {
        "org.freedesktop.DBus.Error.ServiceUnknown"
        | "org.freedesktop.DBus.Error.NameHasNoOwner"
        | "org.freedesktop.DBus.Error.UnknownInterface"
        | "org.freedesktop.DBus.Error.UnknownProperty"
        | "org.freedesktop.DBus.Error.UnknownMethod"
        | "org.freedesktop.DBus.Error.UnknownObject" => Fault::not_available(message),
        "org.freedesktop.DBus.Error.AccessDenied"
        | "org.freedesktop.DBus.Error.AuthFailed"
        | "org.freedesktop.portal.Error.NotAllowed" => Fault::refused(message),
        "org.freedesktop.DBus.Error.NoReply"
        | "org.freedesktop.DBus.Error.Timeout"
        | "org.freedesktop.DBus.Error.TimedOut" => Fault::timed_out(message),
        _ => Fault::failed(message),
    };
    fault.raised_as(answered)
}

/// What a method answered: Its values as record values, and the signature
/// the reply carried, which says of what types they were sent.
#[derive(Debug, Clone)]
pub(crate) struct Reply {
    pub values: Native,
    pub signature: String,
}

/// A reply whose body could not be turned into record values. The signature
/// and the length are kept, so that the shape of an answer this build does
/// not read is in the capture all the same.
#[derive(Debug, Clone)]
pub(crate) struct UnreadReply {
    pub fault: Fault,
    /// Present when a reply arrived: Its signature and the bytes of its body.
    pub body: Option<(String, usize)>,
}

/// Call a method that takes no argument, and hand back what it answered as a
/// record value: A reply of several values as the list of them, in order, a
/// reply of one dictionary as that map, and a reply of one array as that
/// list.
///
/// The caller looks first whether the name has an owner. A call to a name
/// that has none would have the bus start its service, and the commands that
/// read state start nothing unless they were told to.
pub(crate) async fn call_for_reply(
    conn: &Connection,
    at: Interface<'_>,
    method: &str,
) -> Result<Reply, UnreadReply> {
    let doing = format!("calling {}.{method}", at.name);
    let reply = conn
        .call_method(Some(at.destination), at.path, Some(at.name), method, &())
        .await
        .map_err(|e| UnreadReply {
            fault: fault_of_zbus(&e, &doing),
            body: None,
        })?;
    let body = reply.body();
    let signature = body.signature().to_string();
    let read = |values: Native| Reply {
        values,
        signature: signature.clone(),
    };
    if let Ok(fields) = body.deserialize::<zbus::Structure<'_>>() {
        return Ok(read(native_of(&Variant::Structure(fields))));
    }
    if let Ok(entries) = body.deserialize::<std::collections::HashMap<String, zbus::OwnedVariant>>()
    {
        let mut fields: Vec<(String, Native)> = entries
            .iter()
            .map(|(key, value)| (key.clone(), native_of(value)))
            .collect();
        // A dictionary has no order of its own, so two reads of one state
        // are made to print alike.
        fields.sort_by(|a, b| a.0.cmp(&b.0));
        return Ok(read(Native::Map(fields)));
    }
    match body.deserialize::<zbus::wire::Array<'_>>() {
        Ok(items) => Ok(read(native_of(&Variant::Array(items)))),
        Err(error) => Err(UnreadReply {
            fault: Fault::failed(format!(
                "{doing}: its reply, of signature `{signature}`, could not be read: {error}"
            )),
            body: Some((signature, body.data().bytes().len())),
        }),
    }
}

/// Call a method with arguments, whose answer carries no value this needs.
///
/// Three things can come back, and they are kept apart. The method returned:
/// `Ok(Ok(()))`. The peer answered with an error, which is its answer and is
/// handed on by name and message: `Ok(Err(..))`. Or no answer arrived at
/// all, which is a fault of the call.
///
/// The caller looks first whether the name has an owner, as for
/// [`call_for_reply`].
#[cfg(feature = "outputs")]
pub(crate) async fn call_with<B>(
    conn: &Connection,
    at: Interface<'_>,
    method: &str,
    body: &B,
) -> Result<Result<(), BusError>, Fault>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    let called = conn
        .call_method(Some(at.destination), at.path, Some(at.name), method, body)
        .await;
    match called {
        Ok(_) => Ok(Ok(())),
        Err(error) => match bus_error_of(&error) {
            Some(answered) => Ok(Err(answered)),
            None => Err(fault_of_zbus(
                &error,
                &format!("calling {}.{method}", at.name),
            )),
        },
    }
}

/// Subscribe to one signal of an interface. Each item is a message that
/// matched, as it was sent. The match is on the sender, the object, the
/// interface and the member, so nothing else is delivered.
#[cfg(feature = "outputs")]
pub(crate) async fn signals(
    conn: &Connection,
    at: Interface<'_>,
    member: &str,
) -> Result<zbus::MessageStream, Fault> {
    let doing = format!("subscribing to {}.{member}", at.name);
    let failed = |error: zbus::Error| fault_of_zbus(&error, &doing);
    // A name that is not well formed is reported when the rule is built.
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(at.destination)
        .path(at.path)
        .interface(at.name)
        .member(member)
        .build()
        .map_err(failed)?
        .to_owned();
    zbus::MessageStream::for_match_rule(rule, conn, None)
        .await
        .map_err(failed)
}

/// Subscribe to every signal one object of a service sends. Each item is a
/// message that matched, as it was sent. The match is on the sender and the
/// object, so that the signals of two interfaces of it arrive as one stream,
/// in the order the bus delivered them.
pub(crate) async fn signals_of_object(
    conn: &Connection,
    destination: &str,
    path: &str,
) -> Result<zbus::MessageStream, Fault> {
    let doing = format!("subscribing to the signals of {path} on {destination}");
    let failed = |error: zbus::Error| fault_of_zbus(&error, &doing);
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(destination)
        .path(path)
        .build()
        .map_err(failed)?
        .to_owned();
    zbus::MessageStream::for_match_rule(rule, conn, None)
        .await
        .map_err(failed)
}

/// A bus value as a record value, keeping the wire type where the record has
/// one for it. Integer types the record has no variant for are widened to the
/// next one that holds them without loss. A file descriptor is recorded as a
/// marker, because a descriptor is not a value.
pub(crate) fn native_of(value: &Variant<'_>) -> Native {
    match value {
        Variant::Bool(v) => Native::Bool(*v),
        Variant::U8(v) => Native::U32(u32::from(*v)),
        Variant::U16(v) => Native::U32(u32::from(*v)),
        Variant::U32(v) => Native::U32(*v),
        Variant::U64(v) => Native::U64(*v),
        Variant::I16(v) => Native::I32(i32::from(*v)),
        Variant::I32(v) => Native::I32(*v),
        Variant::I64(v) => Native::I64(*v),
        Variant::F64(v) => Native::F64(*v),
        Variant::Str(v) => Native::Str(v.as_str().to_owned()),
        Variant::ObjectPath(v) => Native::Str(v.as_str().to_owned()),
        Variant::Signature(v) => Native::Str(v.to_string()),
        Variant::Variant(inner) => native_of(inner),
        Variant::Array(items) => Native::List(items.inner().iter().map(native_of).collect()),
        Variant::Structure(fields) => Native::List(fields.fields().iter().map(native_of).collect()),
        Variant::Dict(entries) => Native::Map(
            entries
                .iter()
                .map(|(key, value)| (dict_key(key), native_of(value)))
                .collect(),
        ),
        other @ Variant::Fd(_) => Native::OpaqueRes {
            kind: crate::record::ResKind::LiveHandle,
            meta: vec![("dbus_value".to_owned(), Native::Str(format!("{other:?}")))],
        },
    }
}

/// A dictionary key as the text of a map key. D-Bus keys are basic types, so
/// each has one plain spelling.
fn dict_key(key: &Variant<'_>) -> String {
    match key {
        Variant::Str(v) => v.as_str().to_owned(),
        Variant::ObjectPath(v) => v.as_str().to_owned(),
        Variant::Bool(v) => v.to_string(),
        Variant::U8(v) => v.to_string(),
        Variant::U16(v) => v.to_string(),
        Variant::U32(v) => v.to_string(),
        Variant::U64(v) => v.to_string(),
        Variant::I16(v) => v.to_string(),
        Variant::I32(v) => v.to_string(),
        Variant::I64(v) => v.to_string(),
        other => format!("{other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::super::FaultKind;
    use super::*;

    #[test]
    fn scalars_keep_their_type_and_small_integers_widen() {
        assert!(matches!(native_of(&Variant::U32(7)), Native::U32(7)));
        assert!(matches!(native_of(&Variant::U8(7)), Native::U32(7)));
        assert!(matches!(native_of(&Variant::I64(-9)), Native::I64(-9)));
        assert!(matches!(
            native_of(&Variant::Bool(true)),
            Native::Bool(true)
        ));
        let Native::Str(text) = native_of(&Variant::from("portal")) else {
            panic!("expected a string");
        };
        assert_eq!(text, "portal");
    }

    #[test]
    fn a_nested_variant_is_unwrapped_to_the_value_it_holds() {
        let wrapped = Variant::Variant(Box::new(Variant::U32(5)));
        assert!(matches!(native_of(&wrapped), Native::U32(5)));
    }

    #[test]
    fn an_array_becomes_a_list_in_order() {
        let array = Variant::from(vec![3u32, 1, 2]);
        let Native::List(items) = native_of(&array) else {
            panic!("expected a list");
        };
        assert!(matches!(
            items.as_slice(),
            [Native::U32(3), Native::U32(1), Native::U32(2)]
        ));
    }

    #[test]
    fn an_absent_name_or_member_is_not_available_and_a_denial_is_refused() {
        let cases = [
            (
                fdo::Error::ServiceUnknown("x".to_owned()),
                FaultKind::NotAvailable,
            ),
            (
                fdo::Error::UnknownProperty("x".to_owned()),
                FaultKind::NotAvailable,
            ),
            (
                fdo::Error::UnknownInterface("x".to_owned()),
                FaultKind::NotAvailable,
            ),
            (fdo::Error::AccessDenied("x".to_owned()), FaultKind::Refused),
            (fdo::Error::NoReply("x".to_owned()), FaultKind::TimedOut),
            (fdo::Error::Failed("x".to_owned()), FaultKind::Failed),
        ];
        for (error, kind) in cases {
            assert_eq!(fault_of_fdo(&error, "reading").kind, kind, "{error:?}");
        }
    }

    #[test]
    fn a_bus_that_is_not_there_is_not_available_and_a_broken_one_has_failed() {
        use std::io::{Error as IoError, ErrorKind};
        use std::sync::Arc;

        let address: zbus::Address = "unix:path=/nonexistent/dsi-tools/bus".parse().unwrap();
        let no_socket = zbus::Error::Connection(
            Arc::new(IoError::from(ErrorKind::NotFound)),
            Box::new(address.clone()),
        );
        let fault = fault_of_connect(Bus::Session, &no_socket);
        assert_eq!(fault.kind, FaultKind::NotAvailable);
        assert!(fault.message.starts_with("no session bus"));

        let nobody_listening =
            zbus::Error::InputOutput(Arc::new(IoError::from(ErrorKind::ConnectionRefused)));
        assert_eq!(
            fault_of_connect(Bus::System, &nobody_listening).kind,
            FaultKind::NotAvailable
        );

        let denied = zbus::Error::Connection(
            Arc::new(IoError::from(ErrorKind::PermissionDenied)),
            Box::new(address),
        );
        assert_eq!(
            fault_of_connect(Bus::Session, &denied).kind,
            FaultKind::Failed
        );
        assert_eq!(
            fault_of_connect(Bus::Session, &zbus::Error::Handshake("bad".to_owned())).kind,
            FaultKind::Failed
        );
    }

    #[test]
    fn invalid_args_on_an_interface_the_object_does_not_list_is_not_available() {
        let at = Interface {
            destination: "org.freedesktop.portal.Desktop",
            path: "/org/freedesktop/portal/desktop",
            name: "org.freedesktop.portal.ScreenCast",
        };
        let error = fdo::Error::InvalidArgs("No such interface".to_owned());
        assert!(is_invalid_args_fdo(&error));
        let failed = || fault_of_fdo(&error, "reading version");
        assert_eq!(failed().kind, FaultKind::Failed);

        let without = introspected_interfaces(
            r#"<node><interface name="org.freedesktop.DBus.Properties"/>
               <interface name='org.freedesktop.portal.Settings'></interface></node>"#,
        );
        assert_eq!(without.len(), 2);
        let absent = absent_among(&without, at, failed());
        assert_eq!(absent.kind, FaultKind::NotAvailable);
        assert!(absent.message.contains("No such interface"));
        assert!(absent.message.contains("lists 2 interfaces"));
        assert!(
            absent
                .message
                .contains("org.freedesktop.portal.ScreenCast is not among them")
        );

        // The interface is there, so the call itself was wrong: A failure.
        let with = [at.name.to_owned()];
        assert_eq!(absent_among(&with, at, failed()).kind, FaultKind::Failed);
    }

    #[test]
    fn invalid_args_is_recognized_however_the_bus_error_arrives() {
        let typed = zbus::Error::FDO(Box::new(fdo::Error::InvalidArgs("x".to_owned())));
        assert!(is_invalid_args(&typed));
        let nested = fdo::Error::ZBus(typed);
        assert!(is_invalid_args_fdo(&nested));
        assert!(!is_invalid_args_fdo(&fdo::Error::UnknownProperty(
            "x".to_owned()
        )));
        assert!(!is_invalid_args(&zbus::Error::Handshake("bad".to_owned())));
    }

    #[test]
    fn a_peers_error_keeps_its_name_and_its_message_however_it_arrives() {
        let said = |error: &zbus::Error| {
            let fault = fault_of_zbus(error, "calling OpenPipeWireRemote");
            (
                fault.message.clone(),
                fault.bus_error.expect("a peer's error"),
            )
        };

        // What KWin's portal answers when a session has no stream.
        let typed = zbus::Error::FDO(Box::new(fdo::Error::Failed(
            "No streams available".to_owned(),
        )));
        let (text, answered) = said(&typed);
        assert_eq!(
            text,
            "calling OpenPipeWireRemote: org.freedesktop.DBus.Error.Failed: No streams available"
        );
        assert_eq!(answered.name, "org.freedesktop.DBus.Error.Failed");
        assert_eq!(answered.message.as_deref(), Some("No streams available"));

        // The same error with the library's own wrapper around it.
        let nested = zbus::Error::FDO(Box::new(fdo::Error::ZBus(typed.clone())));
        assert_eq!(said(&nested), said(&typed));
        let through_fdo = fault_of_fdo(
            &fdo::Error::Failed("No streams available".to_owned()),
            "calling OpenPipeWireRemote",
        );
        assert_eq!(
            through_fdo,
            fault_of_zbus(&typed, "calling OpenPipeWireRemote")
        );
    }

    #[test]
    fn a_named_error_is_sorted_by_its_name_and_an_unknown_name_is_a_failure() {
        let named = |name: &str, message: Option<&str>| {
            fault_of_bus_error(
                BusError {
                    name: name.to_owned(),
                    message: message.map(str::to_owned),
                },
                "calling Start",
            )
        };
        let odd = named("org.example.Error.Odd", None);
        assert_eq!(odd.kind, FaultKind::Failed);
        assert_eq!(
            odd.message,
            "calling Start: org.example.Error.Odd (with no message)"
        );
        assert_eq!(
            named("org.freedesktop.portal.Error.NotAllowed", Some("no")).kind,
            FaultKind::Refused
        );
        assert_eq!(
            named("org.freedesktop.DBus.Error.UnknownMethod", Some("no")).kind,
            FaultKind::NotAvailable
        );
        assert_eq!(
            named("org.freedesktop.DBus.Error.NoReply", Some("late")).kind,
            FaultKind::TimedOut
        );
    }

    #[test]
    fn an_error_no_peer_answered_names_no_bus_error() {
        let broken = zbus::Error::Handshake("bad".to_owned());
        assert_eq!(bus_error_of(&broken), None);
        let fault = fault_of_zbus(&broken, "connecting");
        assert_eq!(fault.kind, FaultKind::Failed);
        assert_eq!(fault.bus_error, None);
        assert!(fault.message.starts_with("connecting: "));
    }

    #[test]
    fn an_absent_interface_keeps_the_error_the_object_answered_with() {
        let at = Interface {
            destination: "org.example.Service",
            path: "/org/example",
            name: "org.example.Missing",
        };
        let answered = fault_of_fdo(
            &fdo::Error::InvalidArgs("No such interface".to_owned()),
            "reading",
        );
        let absent = absent_among(&[], at, answered);
        assert_eq!(absent.kind, FaultKind::NotAvailable);
        assert_eq!(
            absent.bus_error.map(|e| e.name).as_deref(),
            Some("org.freedesktop.DBus.Error.InvalidArgs")
        );
    }

    #[test]
    fn an_fdo_error_inside_a_zbus_error_keeps_its_kind() {
        let wrapped = zbus::Error::FDO(Box::new(fdo::Error::ServiceUnknown("x".to_owned())));
        assert_eq!(
            fault_of_zbus(&wrapped, "reading").kind,
            FaultKind::NotAvailable
        );
    }
}
