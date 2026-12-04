//! Faithful logind (`org.freedesktop.login1`) dissector.
//!
//! The opposite stress case from capture. D-Bus carries no native timestamp, so
//! the only time a session-state observation has is when the instrument read
//! it (`InstrumentArrival`). Each session read is a [`Kind::Snapshot`]: a full,
//! replaceable state read, not an event.
//!
//! logind is async (D-Bus), so its [`Dissector::observe`] awaits its zbus work
//! directly, where capture, fronting a blocking Wayland loop, bridges onto a
//! blocking task. One trait, two transports.

use anyhow::{Context, Result};
use zbus::OwnedObjectPath;

use crate::capture::{CaptureSink, Gates};
use crate::dissector::{self, Descriptor, Dissector, FellShort};
use crate::record::{Kind, Native, Phase, Record, Resource};
use crate::timing::{self, ClockSource, Stamp};
use crate::transport::Fault;
use crate::transport::dbus::{self, Bus};

const MECHANISM_ID: &str = "logind";
const FINDING_PREFIX: &str = "session.logind";

/// Arguments for the logind observe subcommand.
#[derive(clap::Parser, Debug, Clone)]
pub(crate) struct LogindObserveArgs {}

/// Build a faithful snapshot record for one session's state.
#[must_use]
fn session_snapshot_record(idx: u64, props: Vec<(String, Native)>, arrival_ns: u64) -> Record {
    Record {
        mechanism_id: MECHANISM_ID.into(),
        finding_prefix: FINDING_PREFIX.into(),
        member: "session_state".to_owned(),
        kind: Kind::Snapshot,
        // D-Bus carries no native timestamp: The only time there is to give
        // is when the instrument read it.
        stamps: vec![Stamp {
            clock: ClockSource::InstrumentArrival,
            value_ns: arrival_ns,
            role: "observed".to_owned(),
        }],
        instrument_arrival_ns: arrival_ns,
        batch_ref: None,
        correlation: None,
        resource: Some(Resource {
            kind: "session".to_owned(),
            id: idx,
            phase: Phase::Updated,
        }),
        payload: Native::Map(props),
    }
}

/// One property of a session as it goes in the record: the value, or the
/// reason it could not be read. A default in its place would read as an
/// observation: `false` for `Active` says the session is in the background.
fn value_or_reason<T>(property: &str, read: zbus::Result<T>, wrap: fn(T) -> Native) -> Native {
    match read {
        Ok(value) => wrap(value),
        Err(error) => Native::not_read(
            dbus::fault_of_zbus(&error, &format!("reading {property}")).to_string(),
        ),
    }
}

async fn collect() -> Result<Vec<Record>> {
    let conn = dbus::connect(Bus::System).await?;
    let mgr = zbus::Proxy::new(
        &conn,
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )
    .await
    .context("login1 Manager proxy")?;

    let sessions: Vec<(String, u32, String, String, OwnedObjectPath)> = mgr
        .call("ListSessions", &())
        .await
        .context("ListSessions")?;

    let mut records = Vec::with_capacity(sessions.len());
    for (idx, (sid, uid, user, seat, path)) in sessions.iter().enumerate() {
        let sp = zbus::Proxy::new(
            &conn,
            "org.freedesktop.login1",
            path.as_str(),
            "org.freedesktop.login1.Session",
        )
        .await
        .context("login1 Session proxy")?;

        // One property that cannot be read does not fail the session's
        // record, and is recorded as not read in its own place.
        let flag = |name: &'static str| {
            let sp = &sp;
            async move { value_or_reason(name, sp.get_property::<bool>(name).await, Native::Bool) }
        };
        let word = |name: &'static str| {
            let sp = &sp;
            async move { value_or_reason(name, sp.get_property::<String>(name).await, Native::Str) }
        };
        let active = flag("Active").await;
        let state = word("State").await;
        let idle = flag("IdleHint").await;
        let locked = flag("LockedHint").await;
        let typ = word("Type").await;
        let class = word("Class").await;

        let arrival = timing::monotonic_now_ns();
        let props = vec![
            ("session_id".to_owned(), Native::Str(sid.clone())),
            ("uid".to_owned(), Native::U32(*uid)),
            ("user".to_owned(), Native::Str(user.clone())),
            ("seat".to_owned(), Native::Str(seat.clone())),
            (
                "object_path".to_owned(),
                Native::Str(path.as_str().to_owned()),
            ),
            ("active".to_owned(), active),
            ("state".to_owned(), state),
            ("idle_hint".to_owned(), idle),
            ("locked_hint".to_owned(), locked),
            ("type".to_owned(), typ),
            ("class".to_owned(), class),
        ];
        records.push(session_snapshot_record(idx as u64, props, arrival));
    }
    Ok(records)
}

/// The logind dissector, observed over the async D-Bus transport.
struct LogindDissector {
    descriptor: Descriptor,
}

#[async_trait::async_trait(?Send)]
impl Dissector for LogindDissector {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        Ok(collect().await.map_err(|e| Fault::of_error(&e))?)
    }
}

/// Construct the logind dissector.
pub(crate) fn dissector() -> Box<dyn Dissector> {
    Box::new(LogindDissector {
        descriptor: Descriptor {
            mechanism_id: MECHANISM_ID,
            function: "session",
            transport: "dbus",
            observability: "polled",
            finding_prefix: FINDING_PREFIX,
            gates: Gates::NONE,
        },
    })
}

/// Run the faithful logind observer and emit records (JSON or a text summary).
pub(crate) async fn run(
    tool: &'static str,
    _args: &LogindObserveArgs,
    sink: &CaptureSink,
) -> Result<()> {
    if !sink.json {
        println!("=== Faithful logind Dissector (org.freedesktop.login1) ===");
        println!(
            "D-Bus has no timestamp of its own: snapshot records, instrument arrival time only.\n"
        );
    }

    let capture = dissector::capture_from(tool, dissector().as_mut()).await?;
    if !sink.emit(&capture)? {
        print_summary(&capture.records);
    }
    Ok(())
}

fn payload_get<'a>(rec: &'a Record, key: &str) -> Option<&'a Native> {
    match &rec.payload {
        Native::Map(kv) => kv.iter().find(|(k, _)| k == key).map(|(_, v)| v),
        _ => None,
    }
}

pub(crate) fn print_summary(records: &[Record]) {
    println!("Sessions observed: {}", records.len());
    for rec in records {
        let sid = match payload_get(rec, "session_id") {
            Some(Native::Str(s)) => s.as_str(),
            _ => "?",
        };
        let user = match payload_get(rec, "user") {
            Some(Native::Str(s)) => s.as_str(),
            _ => "?",
        };
        let state = match payload_get(rec, "state") {
            Some(Native::Str(s)) => s.as_str(),
            Some(unread) if unread.why_not_read().is_some() => "not read",
            _ => "?",
        };
        println!(
            "  session {sid:<4} user={user:<12} state={state:<8} kind={:?} clock={:?}",
            rec.kind, rec.stamps[0].clock
        );
    }
    if !records.is_empty() {
        println!(
            "\n-> every record is a Snapshot timestamped only by the instrument's read \
             (logind carries no native time of its own)."
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_snapshot_has_no_native_timestamp() {
        let r = session_snapshot_record(0, vec![("active".to_owned(), Native::Bool(true))], 42);
        assert!(matches!(r.kind, Kind::Snapshot));
        assert_eq!(r.stamps.len(), 1);
        // The only clock is the instrument's read: logind has no native one.
        assert_eq!(r.stamps[0].clock, ClockSource::InstrumentArrival);
        assert!(r.batch_ref.is_none());
    }

    #[test]
    fn a_property_that_cannot_be_read_is_recorded_as_not_read_and_never_as_a_default() {
        let denied: zbus::Result<bool> = Err(zbus::Error::FDO(Box::new(
            zbus::fdo::Error::AccessDenied("not for this caller".to_owned()),
        )));
        let active = value_or_reason("Active", denied, Native::Bool);
        assert!(!matches!(active, Native::Bool(_)));
        let reason = active.why_not_read().unwrap();
        assert!(reason.contains("reading Active"), "{reason}");
        assert!(reason.contains("not for this caller"), "{reason}");

        let unknown: zbus::Result<String> = Err(zbus::Error::FDO(Box::new(
            zbus::fdo::Error::UnknownProperty("Class".to_owned()),
        )));
        let class = value_or_reason("Class", unknown, Native::Str);
        assert!(class.as_str().is_none());
        assert!(class.why_not_read().is_some());

        assert!(matches!(
            value_or_reason("Active", Ok(true), Native::Bool),
            Native::Bool(true)
        ));
        assert_eq!(
            value_or_reason("Type", Ok("wayland".to_owned()), Native::Str).as_str(),
            Some("wayland")
        );
    }
}
