//! `dsido session inhibit`, and the idle inhibitor `dsido screen animate
//! --inhibit-idle` holds: Locks that ask the machine not to treat the session
//! as idle while a long run is taken.
//!
//! A soak on `KWin` 6.8.2 was locked by the desktop's idle timer after five
//! minutes (2026-11-28), and its capture then measured a lock screen. The
//! watcher may not change how the machine behaves, so holding the session
//! awake is `dsido`'s to do, and every step of it is recorded.
//!
//! Two interfaces are asked, since desktops honor different ones:
//!
//! - logind's `Inhibit` on the system bus, with what `idle` and mode
//!   `block`. `org.freedesktop.login1(5)` of systemd 257 says what that
//!   holds off: "the automatic idle logic" of logind itself, which is its
//!   `IdleAction` (`logind.conf`, `ignore` unless configured). It says
//!   nothing of a desktop's own lock or blanking timer, so nothing here
//!   claims the lock stops one. The capture holds logind's `IdleAction` and
//!   its `BlockInhibited` after the call, so a reader sees what the lock was
//!   set against.
//! - `org.freedesktop.ScreenSaver.Inhibit` on the session bus, where a
//!   service owns that name. Which service that is, and what it does with
//!   the request, is the desktop's. Nothing of it is assumed: The names that
//!   had an owner are recorded with the program that owned each, the
//!   object's own introspection document is read, and `Inhibit` is called
//!   only where that document declares it as taking two strings and
//!   answering with a number. A name with no owner is never called, since
//!   the call would have the bus start a service.
//!
//! Whether either kept the session from locking is not this driver's to
//! say. The session's watch runs beside it (`session-state`), and a lock
//! that came while an inhibitor was held is in the same capture.

use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use serde::Serialize;

use crate::capture::{CaptureSink, Gates};
use crate::cli::{Bounds, RequestedWindow};
use crate::dissect::session::remote_desktop_interface::parse_introspection;
use crate::dissector::{self, Descriptor, Dissector, FellShort};
use crate::lens::session_state::SessionSeen;
use crate::record::{Initiative, Kind, Native, Record};
use crate::timing::{self, ClockSource, Stamp};
use crate::transport::dbus::{self, Bus};
use crate::transport::{Fault, host, logind, machine, screen_saver};

/// The mechanism of the command that only holds an inhibitor. It is a
/// driver.
pub(crate) const MECHANISM: (&str, &str) = ("inhibit-idle", "session.inhibit_idle");

/// What logind is asked to hold off, and how.
const LOGIND_WHAT: &str = "idle";
const LOGIND_MODE: &str = "block";

/// Who asks, as both services are told.
const WHO: &str = "dsido";
const WHY: &str = "a measurement of the desktop is running";

/// The session bus names that are looked up, and only looked up, so that a
/// capture says which idle and power services a session had. Only the first
/// is ever called.
const LOOKED_FOR: [&str; 7] = [
    screen_saver::BUS_NAME,
    "org.freedesktop.PowerManagement.Inhibit",
    "org.gnome.SessionManager",
    "org.gnome.ScreenSaver",
    "org.kde.Solid.PowerManagement.PolicyAgent",
    "org.kde.screensaver",
    "org.xfce.ScreenSaver",
];

/// What may be held off. Only the idle handling is built.
#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum What {
    /// The session being treated as idle: Its lock, its blanking
    #[default]
    Idle,
}

/// Arguments for `session inhibit`.
#[derive(clap::Args, Debug, Clone)]
pub(crate) struct SessionInhibitArgs {
    /// What to hold off
    #[arg(long, value_enum, default_value_t)]
    pub what: What,

    /// How long the inhibitor is held (as 90s, 30m or 2h)
    #[arg(short, long, value_name = "DURATION", default_value = "10m", value_parser = timing::parse_span)]
    pub duration: Duration,
}

fn op(
    mechanism: (&'static str, &'static str),
    member: &str,
    fields: Vec<(&str, Native)>,
) -> Record {
    Record::observed_now(
        mechanism,
        member,
        Kind::Op {
            initiative: Initiative::ProtocolPush,
        },
        Native::Map(
            fields
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value))
                .collect(),
        ),
    )
}

fn stamp(role: &str, value_ns: u64) -> Stamp {
    Stamp {
        clock: ClockSource::InstrumentArrival,
        value_ns,
        role: role.to_owned(),
    }
}

fn text(value: &str) -> Native {
    Native::Str(value.to_owned())
}

fn value_or_reason(read: Result<Native, Fault>) -> Native {
    read.unwrap_or_else(|fault| Native::not_read(fault.to_string()))
}

/// One bus name as it was found: Whether something owned it, the program
/// that did, and whether the bus could start one.
#[derive(Debug, Clone)]
pub(crate) struct NameFound {
    pub name: &'static str,
    pub owner: Result<Option<String>, Fault>,
    /// The owner's program, by its process's name.
    pub program: Option<Result<String, Fault>>,
    pub activatable: Result<bool, Fault>,
}

/// The names that were looked up, as one record.
pub(crate) fn names_record(mechanism: (&'static str, &'static str), names: &[NameFound]) -> Record {
    let listed = names
        .iter()
        .map(|found| {
            let mut fields = vec![
                ("name".to_owned(), text(found.name)),
                (
                    "owner".to_owned(),
                    match &found.owner {
                        Ok(Some(owner)) => text(owner),
                        Ok(None) => Native::Null,
                        Err(fault) => Native::not_read(fault.to_string()),
                    },
                ),
                (
                    "activatable".to_owned(),
                    match &found.activatable {
                        Ok(can) => Native::Bool(*can),
                        Err(fault) => Native::not_read(fault.to_string()),
                    },
                ),
            ];
            if let Some(program) = &found.program {
                fields.push((
                    "owner_program".to_owned(),
                    match program {
                        Ok(name) => text(name),
                        Err(fault) => Native::not_read(fault.to_string()),
                    },
                ));
            }
            Native::Map(fields)
        })
        .collect();
    let mut record = op(
        mechanism,
        "inhibitor_names",
        vec![("bus", text("session")), ("names", Native::List(listed))],
    );
    record.kind = Kind::Snapshot;
    record
}

/// Whether an introspection document declares `Inhibit` of the screen saver
/// interface as taking two strings and answering with one unsigned number,
/// which is the only shape this driver calls.
pub(crate) fn declares_inhibit(xml: &str) -> bool {
    parse_introspection(xml)
        .interfaces
        .iter()
        .filter(|interface| interface.name == screen_saver::INTERFACE)
        .flat_map(|interface| &interface.methods)
        .filter(|method| method.name == "Inhibit")
        .any(|method| {
            let of = |direction: &str| -> Vec<&str> {
                method
                    .arguments
                    .iter()
                    .filter(|argument| argument.direction.as_deref().unwrap_or("in") == direction)
                    .map(|argument| argument.signature.as_str())
                    .collect()
            };
            of("in") == ["s", "s"] && of("out") == ["u"]
        })
}

/// One interface that was asked for an inhibitor, and what came of it.
#[derive(Debug, Clone)]
pub(crate) struct Tried {
    /// `logind` or `screen_saver`.
    pub interface: &'static str,
    pub call: String,
    /// What the service answered: A word for a lock that is held, or the
    /// fault.
    pub answered: Result<String, Fault>,
    pub requested_ns: u64,
    pub answered_ns: u64,
    /// What else was read around the call, by name.
    pub beside: Vec<(&'static str, Native)>,
}

/// The record of one attempt, with both of its stamps.
pub(crate) fn inhibitor_record(mechanism: (&'static str, &'static str), tried: &Tried) -> Record {
    let mut fields = vec![
        ("interface", text(tried.interface)),
        ("call", text(&tried.call)),
        ("held", Native::Bool(tried.answered.is_ok())),
        (
            "answered",
            match &tried.answered {
                Ok(answer) => text(answer),
                Err(fault) => text(&fault.to_string()),
            },
        ),
    ];
    if let Err(fault) = &tried.answered {
        fields.push(("fault_kind", text(fault.kind.label())));
    }
    fields.extend(tried.beside.iter().cloned());
    let mut record = op(mechanism, "inhibitor", fields);
    record.stamps = vec![
        stamp("requested", tried.requested_ns),
        stamp("answered", tried.answered_ns),
    ];
    record.instrument_arrival_ns = tried.answered_ns;
    record
}

/// The record of one inhibitor given back, with both of its stamps.
fn released_record(
    mechanism: (&'static str, &'static str),
    interface: &str,
    how: &str,
    answered: Result<(), Fault>,
    requested_ns: u64,
    beside: Vec<(&'static str, Native)>,
) -> Record {
    let mut fields = vec![
        ("interface", text(interface)),
        ("how", text(how)),
        ("released", Native::Bool(answered.is_ok())),
    ];
    if let Err(fault) = answered {
        fields.push(("answered", text(&fault.to_string())));
    }
    fields.extend(beside);
    let mut record = op(mechanism, "inhibitor_released", fields);
    record.stamps = vec![
        stamp("requested", requested_ns),
        stamp("answered", record.instrument_arrival_ns),
    ];
    record
}

/// The note a held inhibitor leaves for a capture taken meanwhile.
#[derive(Debug, Serialize)]
struct Note<'a> {
    command: &'a str,
    what: &'static str,
    /// The interfaces a lock is held through, joined with a comma.
    interfaces: String,
    pid: u32,
    started_ns: u64,
}

/// The inhibitors a command holds. Dropping it releases logind's lock, and
/// the session bus drops the other when the process ends; [`release`]
/// gives both back in order and records it.
pub(crate) struct Held {
    logind: Option<(zbus::Connection, OwnedFd)>,
    screen_saver: Option<(zbus::Connection, &'static str, u32)>,
    note: Option<PathBuf>,
    pub from_ns: u64,
}

impl Held {
    pub(crate) fn any(&self) -> bool {
        self.logind.is_some() || self.screen_saver.is_some()
    }

    fn interfaces(&self) -> String {
        let mut through = Vec::new();
        if self.logind.is_some() {
            through.push("logind");
        }
        if self.screen_saver.is_some() {
            through.push("screen_saver");
        }
        through.join(", ")
    }
}

/// Ask logind for its idle inhibitor. Everything read on the way is in what
/// comes back, whether or not a lock was given.
async fn take_logind() -> (Tried, Option<(zbus::Connection, OwnedFd)>) {
    let call = format!(
        "org.freedesktop.login1.Manager.Inhibit(\"{LOGIND_WHAT}\", \"{WHO}\", \"{WHY}\", \
         \"{LOGIND_MODE}\")"
    );
    let requested_ns = timing::monotonic_now_ns();
    let fell_short = |fault: Fault| Tried {
        interface: "logind",
        call: call.clone(),
        answered: Err(fault),
        requested_ns,
        answered_ns: timing::monotonic_now_ns(),
        beside: Vec::new(),
    };
    let conn = match dbus::connect(Bus::System).await {
        Ok(conn) => conn,
        Err(fault) => return (fell_short(fault), None),
    };
    match dbus::name_owner(&conn, logind::BUS_NAME).await {
        Ok(Some(_)) => {}
        Ok(None) => {
            return (
                fell_short(Fault::not_available(format!(
                    "{} has no owner on the system bus, and it was not called",
                    logind::BUS_NAME
                ))),
                None,
            );
        }
        Err(fault) => return (fell_short(fault), None),
    }
    let requested_ns = timing::monotonic_now_ns();
    let taken = logind::inhibit(&conn, LOGIND_WHAT, WHO, WHY, LOGIND_MODE).await;
    let answered_ns = timing::monotonic_now_ns();
    // What the lock is set against, and what logind then says it holds.
    let beside = vec![
        ("what", text(LOGIND_WHAT)),
        ("mode", text(LOGIND_MODE)),
        (
            "idle_action",
            value_or_reason(logind::manager_property(&conn, "IdleAction").await),
        ),
        (
            "idle_action_usec",
            value_or_reason(logind::manager_property(&conn, "IdleActionUSec").await),
        ),
        (
            "block_inhibited_after",
            value_or_reason(logind::manager_property(&conn, "BlockInhibited").await),
        ),
    ];
    let (answered, lock) = match taken {
        Ok(lock) => (
            Ok("a file descriptor that holds the lock while it is open".to_owned()),
            Some((conn, lock)),
        ),
        Err(fault) => (Err(fault), None),
    };
    (
        Tried {
            interface: "logind",
            call,
            answered,
            requested_ns,
            answered_ns,
            beside,
        },
        lock,
    )
}

/// Look up the names of [`LOOKED_FOR`] on the session bus.
async fn look_for_names(conn: &zbus::Connection) -> Vec<NameFound> {
    let mut found = Vec::with_capacity(LOOKED_FOR.len());
    for name in LOOKED_FOR {
        let owner = dbus::name_owner(conn, name).await;
        let program = match &owner {
            Ok(Some(_)) => Some(match dbus::owner_process_id(conn, name).await {
                Ok(pid) => i32::try_from(pid)
                    .map_err(|_| Fault::failed(format!("process id {pid} is out of range")))
                    .and_then(host::process_name),
                Err(fault) => Err(fault),
            }),
            _ => None,
        };
        found.push(NameFound {
            name,
            owner,
            program,
            activatable: dbus::is_activatable(conn, name).await,
        });
    }
    found
}

/// Ask the session's screen saver service for its inhibitor, at the first
/// of the two object paths whose own description declares the call.
async fn take_screen_saver(
    conn: zbus::Connection,
    names: &[NameFound],
) -> (Tried, Option<(zbus::Connection, &'static str, u32)>) {
    let requested_ns = timing::monotonic_now_ns();
    let fell_short = |call: String, fault: Fault, beside: Vec<(&'static str, Native)>| Tried {
        interface: "screen_saver",
        call,
        answered: Err(fault),
        requested_ns,
        answered_ns: timing::monotonic_now_ns(),
        beside,
    };
    let plain = format!("{}.Inhibit", screen_saver::INTERFACE);
    let owned = names
        .iter()
        .find(|found| found.name == screen_saver::BUS_NAME)
        .map(|found| found.owner.clone());
    match owned {
        Some(Ok(Some(_))) => {}
        Some(Err(fault)) => return (fell_short(plain, fault, Vec::new()), None),
        Some(Ok(None)) | None => {
            let fault = Fault::not_available(format!(
                "{} has no owner on the session bus, and it was not called, since a call would \
                 have the bus start a service",
                screen_saver::BUS_NAME
            ));
            return (fell_short(plain, fault, Vec::new()), None);
        }
    }
    let mut described = Vec::new();
    let mut at: Option<&'static str> = None;
    for path in screen_saver::PATHS {
        let declared = dbus::introspection_xml(&conn, screen_saver::BUS_NAME, path)
            .await
            .map(|xml| declares_inhibit(&xml));
        described.push(Native::Map(vec![
            ("object_path".to_owned(), text(path)),
            (
                "declares_inhibit".to_owned(),
                match &declared {
                    Ok(yes) => Native::Bool(*yes),
                    Err(fault) => Native::not_read(fault.to_string()),
                },
            ),
        ]));
        if declared == Ok(true) {
            at = Some(path);
            break;
        }
    }
    let beside = vec![("objects_described", Native::List(described))];
    let Some(path) = at else {
        let fault = Fault::not_available(format!(
            "no object of {} declares Inhibit as taking two strings and answering with a \
             number, and nothing was called",
            screen_saver::BUS_NAME
        ));
        return (fell_short(plain, fault, beside), None);
    };
    let call = format!(
        "{}.Inhibit(\"{WHO}\", \"{WHY}\") at {path}",
        screen_saver::INTERFACE
    );
    let requested_ns = timing::monotonic_now_ns();
    let taken = screen_saver::inhibit(&conn, path, WHO, WHY).await;
    let answered_ns = timing::monotonic_now_ns();
    let mut beside = beside;
    beside.push(("object_path", text(path)));
    match taken {
        Ok(cookie) => {
            beside.push(("cookie", Native::U32(cookie)));
            (
                Tried {
                    interface: "screen_saver",
                    call,
                    answered: Ok(format!("the cookie {cookie}")),
                    requested_ns,
                    answered_ns,
                    beside,
                },
                Some((conn, path, cookie)),
            )
        }
        Err(fault) => (
            Tried {
                interface: "screen_saver",
                call,
                answered: Err(fault),
                requested_ns,
                answered_ns,
                beside,
            },
            None,
        ),
    }
}

/// Take the inhibitors, recording each step under `mechanism`. `command` is
/// the command that holds them, for the note a capture taken meanwhile
/// reads.
pub(crate) async fn take(
    mechanism: (&'static str, &'static str),
    command: &str,
    records: &mut Vec<Record>,
) -> Held {
    let from_ns = timing::monotonic_now_ns();
    let (tried, logind) = take_logind().await;
    records.push(inhibitor_record(mechanism, &tried));

    let screen_saver = match dbus::connect(Bus::Session).await {
        Ok(conn) => {
            let names = look_for_names(&conn).await;
            records.push(names_record(mechanism, &names));
            let (tried, taken) = take_screen_saver(conn, &names).await;
            records.push(inhibitor_record(mechanism, &tried));
            taken
        }
        Err(fault) => {
            let now_ns = timing::monotonic_now_ns();
            records.push(inhibitor_record(
                mechanism,
                &Tried {
                    interface: "screen_saver",
                    call: format!("{}.Inhibit", screen_saver::INTERFACE),
                    answered: Err(fault),
                    requested_ns: now_ns,
                    answered_ns: now_ns,
                    beside: Vec::new(),
                },
            ));
            None
        }
    };

    let mut held = Held {
        logind,
        screen_saver,
        note: None,
        from_ns,
    };
    if held.any() {
        let note = machine::announce_inhibitor(
            &serde_json::to_string(&Note {
                command,
                what: LOGIND_WHAT,
                interfaces: held.interfaces(),
                pid: std::process::id(),
                started_ns: from_ns,
            })
            .unwrap_or_default(),
        );
        records.push(op(
            mechanism,
            "inhibitor_announced",
            vec![(
                "note",
                match &note {
                    Ok(path) => text(&path.display().to_string()),
                    Err(fault) => Native::not_read(fault.message.clone()),
                },
            )],
        ));
        held.note = note.ok();
    }
    held
}

/// Give the inhibitors back, recording each step under `mechanism`.
pub(crate) async fn release(
    held: Held,
    mechanism: (&'static str, &'static str),
    records: &mut Vec<Record>,
) {
    if let Some((conn, path, cookie)) = held.screen_saver {
        let requested_ns = timing::monotonic_now_ns();
        let answered = screen_saver::uninhibit(&conn, path, cookie).await;
        records.push(released_record(
            mechanism,
            "screen_saver",
            "UnInhibit was called with the cookie",
            answered,
            requested_ns,
            vec![("cookie", Native::U32(cookie))],
        ));
    }
    if let Some((conn, lock)) = held.logind {
        let requested_ns = timing::monotonic_now_ns();
        drop(lock);
        let after = value_or_reason(logind::manager_property(&conn, "BlockInhibited").await);
        records.push(released_record(
            mechanism,
            "logind",
            "the lock's file descriptor was closed",
            Ok(()),
            requested_ns,
            vec![("block_inhibited_after", after)],
        ));
    }
    if let Some(note) = &held.note {
        machine::withdraw_load(note);
    }
}

/// A dissector run with the idle inhibitors held around it: Taken before it
/// starts and given back when it has returned, however it ended. The
/// records of both go under the mechanism of the dissector it wraps, in
/// front of and behind that dissector's own.
#[cfg(feature = "input")]
pub(crate) struct WhileInhibited<'a> {
    pub inner: &'a mut dyn Dissector,
    pub command: &'static str,
    pub window: Arc<RequestedWindow>,
}

#[cfg(feature = "input")]
#[async_trait::async_trait(?Send)]
impl Dissector for WhileInhibited<'_> {
    fn descriptor(&self) -> &Descriptor {
        self.inner.descriptor()
    }

    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        let descriptor = self.inner.descriptor();
        let mechanism = (descriptor.mechanism_id, descriptor.finding_prefix);
        let mut before = Vec::new();
        let held = take(mechanism, self.command, &mut before).await;
        // A long run writes them before its first frame.
        self.window.spill(&mut before);
        let ran = self.inner.observe().await;
        let mut after = Vec::new();
        release(held, mechanism, &mut after).await;
        match ran {
            Ok(mut records) => {
                before.append(&mut records);
                before.append(&mut after);
                Ok(before)
            }
            Err(mut short) => {
                before.append(&mut short.records);
                before.append(&mut after);
                Err(FellShort::after(before, short.fault))
            }
        }
    }
}

/// How the hold ended, in the word its last record carries.
fn ended_how(window: &RequestedWindow) -> &'static str {
    use crate::capture::CutShortBy;
    match window.cut() {
        Some(CutShortBy::CommandTimeLimit) => "cut_short_by_time_limit",
        Some(CutShortBy::Interrupted) => "cut_short_by_interrupt",
        Some(CutShortBy::Terminated) => "cut_short_by_termination",
        Some(CutShortBy::SizeCap | CutShortBy::WriteFailed) => "cut_short_by_its_capture_file",
        Some(CutShortBy::UntilFile) => "ended_by_until_file",
        None => "duration_elapsed",
    }
}

struct InhibitDriver {
    descriptor: Descriptor,
    duration: Duration,
    window: Arc<RequestedWindow>,
}

#[async_trait::async_trait(?Send)]
impl Dissector for InhibitDriver {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        let mut records = vec![op(
            MECHANISM,
            "action",
            vec![
                ("action", text("inhibit")),
                ("what", text(LOGIND_WHAT)),
                (
                    "duration_ms",
                    Native::U64(u64::try_from(self.duration.as_millis()).unwrap_or(u64::MAX)),
                ),
                ("who", text(WHO)),
                ("why", text(WHY)),
            ],
        )];
        let held = take(MECHANISM, "session inhibit", &mut records).await;
        if !held.any() {
            return Err(FellShort::after(
                records,
                Fault::not_available(
                    "no idle inhibitor could be taken: Neither logind nor a screen saver service \
                     of the session gave one. The capture holds what each answered",
                ),
            ));
        }
        let from_ns = held.from_ns;
        self.window.elapse(self.duration).await;
        release(held, MECHANISM, &mut records).await;
        let mut ended = op(
            MECHANISM,
            "inhibit_ended",
            vec![("how", text(ended_how(&self.window)))],
        );
        ended.stamps = vec![
            stamp("held_from", from_ns),
            stamp("held_until", ended.instrument_arrival_ns),
        ];
        records.push(ended);
        Ok(records)
    }
}

fn driver(duration: Duration, window: Arc<RequestedWindow>) -> InhibitDriver {
    InhibitDriver {
        descriptor: Descriptor {
            mechanism_id: MECHANISM.0,
            function: "session",
            transport: "dbus",
            observability: "first-party",
            finding_prefix: MECHANISM.1,
            gates: Gates {
                side_effects: true,
                ..Gates::NONE
            },
        },
        duration,
        window,
    }
}

/// What the command says of a capture: The inhibitors, and what the session
/// did meanwhile.
pub(crate) fn summary_text(seen: &SessionSeen) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    let held = seen.inhibitors.iter().filter(|held| held.held).count();
    let _ = writeln!(
        out,
        "Idle inhibitors: {held} of {} interface(s) asked gave a lock.",
        seen.inhibitors.len()
    );
    for tried in &seen.inhibitors {
        let _ = writeln!(
            out,
            "  {}: {} ({})",
            tried.interface,
            if tried.held { "held" } else { "not taken" },
            tried.answered
        );
    }
    out.push_str(
        "logind's idle inhibitor holds off logind's own idle action (IdleAction, which the \
         inhibitor record holds as it was read). Whether the desktop's lock and blanking honor \
         either lock is the desktop's, and is read from what the session did:\n",
    );
    let session = seen.to_text();
    if session.is_empty() {
        out.push_str("  The capture holds no watch of the session.\n");
    }
    for line in session
        .lines()
        .filter(|line| !line.contains("Idle inhibitor through"))
    {
        let _ = writeln!(out, "  {line}");
    }
    for (inhibitor, span) in seen.held_when_it_went_away() {
        let _ = writeln!(
            out,
            "  While the lock through {} was held, the session went {}.",
            inhibitor.interface,
            span.text()
        );
    }
    out
}

/// What the command prints of a capture's records, for the sweep of every
/// command's text. The offsets count from the first record.
#[cfg(test)]
pub(crate) fn print_text(records: &[Record]) -> String {
    let start_ns = records.first().map_or(0, |r| r.instrument_arrival_ns);
    summary_text(&SessionSeen::of(records, start_ns))
}

/// `session inhibit`: Take the idle inhibitors, hold them for the time
/// asked, give them back, and write the capture of each step.
pub(crate) async fn run(
    args: &SessionInhibitArgs,
    sink: &CaptureSink,
    bounds: &Bounds,
) -> Result<()> {
    if args.duration.is_zero() {
        clap::Error::raw(
            clap::error::ErrorKind::ValueValidation,
            "--duration 0 holds nothing\n",
        )
        .exit()
    }
    let What::Idle = args.what;
    if !sink.json {
        println!("=== Idle inhibitors, taken and recorded by the tool ===");
        eprintln!(
            "The inhibitors are held for {} seconds, or until the command is interrupted.",
            args.duration.as_secs()
        );
    }
    let mut driver = driver(args.duration, Arc::clone(&bounds.window));
    let budget = bounds.working_time();
    let taken = dissector::capture_within("dsido", &mut driver, &budget).await;
    let seen = SessionSeen::of(&taken.capture.records, taken.capture.window.start.value_ns);
    if !sink.emit(&taken.capture.with_summary(&seen))? {
        print!("{}", summary_text(&seen));
    }
    if let Some(note) = taken.cut_short_note().filter(|_| !sink.json) {
        eprintln!("{note}");
    }
    taken.verdict()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fault::FaultKind;

    /// What `KWin`'s service answers for its object, cut to the method.
    const DECLARED: &str = r#"<node>
      <interface name="org.freedesktop.ScreenSaver">
        <method name="Inhibit">
          <arg name="application_name" type="s" direction="in"/>
          <arg name="reason_for_inhibit" type="s" direction="in"/>
          <arg name="cookie" type="u" direction="out"/>
        </method>
        <method name="UnInhibit"><arg name="cookie" type="u" direction="in"/></method>
      </interface>
    </node>"#;

    #[test]
    fn inhibit_is_called_only_where_the_object_declares_the_shape_that_is_sent() {
        assert!(declares_inhibit(DECLARED));
        // Another interface's Inhibit, as a session manager has it.
        let other = DECLARED.replace("org.freedesktop.ScreenSaver", "org.gnome.SessionManager");
        assert!(!declares_inhibit(&other));
        // The right name with other arguments.
        let wider = DECLARED.replace(
            r#"<arg name="reason_for_inhibit" type="s" direction="in"/>"#,
            r#"<arg name="reason_for_inhibit" type="s" direction="in"/>
               <arg name="flags" type="u" direction="in"/>"#,
        );
        assert!(!declares_inhibit(&wider));
        assert!(!declares_inhibit("<node/>"));
    }

    #[test]
    fn an_attempt_is_recorded_with_both_stamps_and_what_the_service_said() {
        let held = inhibitor_record(
            MECHANISM,
            &Tried {
                interface: "logind",
                call: "org.freedesktop.login1.Manager.Inhibit".to_owned(),
                answered: Ok("a file descriptor".to_owned()),
                requested_ns: 100,
                answered_ns: 180,
                beside: vec![
                    ("idle_action", text("ignore")),
                    ("block_inhibited_after", text("idle")),
                ],
            },
        );
        assert_eq!(held.mechanism_id, "inhibit-idle");
        assert_eq!(held.member, "inhibitor");
        assert!(matches!(held.field("held"), Some(Native::Bool(true))));
        assert_eq!(held.stamp("requested").map(|s| s.value_ns), Some(100));
        assert_eq!(held.stamp("answered").map(|s| s.value_ns), Some(180));
        assert_eq!(held.instrument_arrival_ns, 180);
        assert_eq!(
            held.field("idle_action").and_then(Native::as_str),
            Some("ignore")
        );
        assert!(held.field("fault_kind").is_none());

        let refused = inhibitor_record(
            MECHANISM,
            &Tried {
                interface: "screen_saver",
                call: "org.freedesktop.ScreenSaver.Inhibit".to_owned(),
                answered: Err(Fault::not_available("the name has no owner")),
                requested_ns: 5,
                answered_ns: 6,
                beside: Vec::new(),
            },
        );
        assert!(matches!(refused.field("held"), Some(Native::Bool(false))));
        assert_eq!(
            refused.field("fault_kind").and_then(Native::as_str),
            Some(FaultKind::NotAvailable.label())
        );
        assert!(
            refused
                .field("answered")
                .and_then(Native::as_str)
                .is_some_and(|said| said.contains("no owner"))
        );
    }

    #[test]
    fn the_names_that_were_looked_up_are_recorded_with_who_owned_each() {
        let names = [
            NameFound {
                name: "org.freedesktop.ScreenSaver",
                owner: Ok(Some(":1.23".to_owned())),
                program: Some(Ok("kwin_wayland".to_owned())),
                activatable: Ok(false),
            },
            NameFound {
                name: "org.gnome.ScreenSaver",
                owner: Ok(None),
                program: None,
                activatable: Ok(true),
            },
            NameFound {
                name: "org.gnome.SessionManager",
                owner: Err(Fault::failed("the bus did not answer")),
                program: None,
                activatable: Err(Fault::failed("the bus did not answer")),
            },
        ];
        let record = names_record(MECHANISM, &names);
        assert_eq!(record.member, "inhibitor_names");
        assert!(matches!(record.kind, Kind::Snapshot));
        let listed = record.field("names").and_then(Native::as_list).unwrap();
        assert_eq!(
            listed[0].get("owner_program").and_then(Native::as_str),
            Some("kwin_wayland")
        );
        assert!(matches!(listed[1].get("owner"), Some(Native::Null)));
        assert!(matches!(
            listed[1].get("activatable"),
            Some(Native::Bool(true))
        ));
        assert!(listed[1].get("owner_program").is_none());
        assert!(
            listed[2]
                .get("owner")
                .and_then(Native::why_not_read)
                .is_some()
        );
    }

    #[test]
    fn a_release_is_recorded_with_both_stamps_and_how_it_was_made() {
        let record = released_record(
            MECHANISM,
            "screen_saver",
            "UnInhibit was called with the cookie",
            Err(Fault::failed("the service was gone")),
            50,
            vec![("cookie", Native::U32(7))],
        );
        assert_eq!(record.member, "inhibitor_released");
        assert!(matches!(
            record.field("released"),
            Some(Native::Bool(false))
        ));
        assert_eq!(record.stamp("requested").map(|s| s.value_ns), Some(50));
        assert!(record.stamp("answered").is_some());
        assert_eq!(record.field("cookie").and_then(Native::as_u64), Some(7));
    }

    #[test]
    fn only_the_screen_saver_name_is_ever_called() {
        let source = include_str!("session_inhibit.rs");
        let code = source.split("#[cfg(test)]\nmod tests").next().unwrap_or("");
        assert!(code.len() < source.len());
        // The other names are in one list, which is only looked up.
        for name in &LOOKED_FOR[1..] {
            assert_eq!(code.matches(name).count(), 1, "{name}");
        }
        assert_eq!(LOOKED_FOR[0], screen_saver::BUS_NAME);
    }

    #[test]
    fn the_command_declares_that_it_changes_the_machine() {
        let driver = driver(Duration::from_secs(1), Arc::default());
        assert_eq!(driver.descriptor.mechanism_id, "inhibit-idle");
        assert_eq!(driver.descriptor.function, "session");
        let gates = driver.descriptor.gates;
        assert!(gates.side_effects && !gates.needs_privilege && !gates.permission_dialog);
    }

    #[test]
    fn the_summary_says_what_was_held_and_leaves_the_verdict_to_the_session() {
        use crate::lens::session_state::tests::{began, changed};
        let held = inhibitor_record(
            MECHANISM,
            &Tried {
                interface: "logind",
                call: String::new(),
                answered: Ok("a file descriptor".to_owned()),
                requested_ns: 1_000_000_000,
                answered_ns: 1_000_000_100,
                beside: Vec::new(),
            },
        );
        let records = vec![began(0), held, changed("LockedHint", true, 300_000_000_000)];
        let said = summary_text(&SessionSeen::of(&records, 0));
        assert!(
            said.contains("1 of 1 interface(s) asked gave a lock"),
            "{said}"
        );
        assert!(said.contains("logind: held"), "{said}");
        assert!(
            said.contains(
                "While the lock through logind was held, the session went from +5:00.000"
            ),
            "{said}"
        );
    }
}
