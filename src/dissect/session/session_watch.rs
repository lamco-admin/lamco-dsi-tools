//! The state of the display session, watched beside a command that records
//! for a window.
//!
//! A ten minute screen cast on `KWin` 6.8.2 ran at 60 buffers a second for
//! five minutes, and then the desktop's idle timer locked the session and
//! switched the display off (2026-11-28). The capture fell to two buffers a
//! second, and nothing in it said why. This is what says it: While a command
//! records, the session's `LockedHint`, `IdleHint`, `Active` and `State` are
//! read once and then followed through the `PropertiesChanged` signals of the
//! session object, with its `Lock` and `Unlock` signals, each as a record
//! with the time it arrived.
//!
//! The session that is followed is the display session: The one the
//! compositor the instrument is connected to runs in, which
//! `transport/logind` finds and says how. The first watch followed the
//! session of the instrument's own process, and one started from an SSH
//! login then followed the SSH session and said it never locked while the
//! graphical session was locked (2026-11-28). Where the instrument's own
//! session is another than the display's, it is read too, at the start and
//! at the end, as a record of its own (`instrument_session`): That a
//! capture was taken from a remote shell is a fact it should state.
//!
//! logind gives a time of its own for one of them: `IdleSinceHintMonotonic`,
//! the last change of the idle hint on `CLOCK_MONOTONIC` in microseconds,
//! which comes in the same signal as `IdleHint`. It is recorded as a second
//! stamp. A lock, an unlock and a change of `Active` come with no time, and
//! have the arrival alone.
//!
//! The watch is no dissector of its own: It runs beside one, on the same
//! task, and its records are listed under a mechanism of their own
//! (`session-state`), as the machine's state is. It reads and listens, and
//! calls nothing that changes the session.

use std::convert::Infallible;
use std::time::Duration;

use crate::cli::RequestedWindow;
use crate::record::{Kind, Native, Record};
use crate::timing::{self, ClockSource, Stamp};
use crate::transport::dbus::{self, Bus};
use crate::transport::logind::{self, Described, SessionSignal, Sessions};
use crate::transport::{Fault, machine, wayland};

/// The mechanism the watch's records go under. It is listed in a capture
/// like a dissector.
pub(crate) const MECHANISM: (&str, &str) = ("session-state", "session.state");

/// The display session as it was when the watch began and when it ended.
/// A build from before 2026-11-28 wrote the session of the instrument's own
/// process, as `own_session`, which the lens still reads.
pub(crate) const DISPLAY_SESSION_MEMBER: &str = "display_session";
/// The instrument's own session, where it is another than the display's.
pub(crate) const INSTRUMENT_SESSION_MEMBER: &str = "instrument_session";
/// A `PropertiesChanged` signal of the session's interface.
pub(crate) const CHANGED_MEMBER: &str = "session_changed";
/// A `Lock` or an `Unlock` signal.
pub(crate) const SIGNAL_MEMBER: &str = "session_signal";
/// Whether the power of the outputs is watched.
pub(crate) const POWER_MEMBER: &str = "output_power_watch";

/// The properties of a session the watch reads, by logind's name and by the
/// name the record gives each. The second column is that of the `logind`
/// dissector's `session_state`.
const READ: [(&str, &str); 10] = [
    ("Id", "session_id"),
    ("Type", "type"),
    ("Class", "class"),
    ("Seat", "seat"),
    ("Remote", "remote"),
    ("State", "state"),
    ("Active", "active"),
    ("IdleHint", "idle_hint"),
    ("LockedHint", "locked_hint"),
    ("IdleSinceHintMonotonic", "idle_since_monotonic_us"),
];

/// The properties whose changes are followed. One of them that a signal
/// names without its value is read again.
const FOLLOWED: [&str; 4] = ["LockedHint", "IdleHint", "Active", "State"];

/// How long logind is given to answer when the watch begins, and again when
/// it ends. A command is not held up by a system bus that does not answer.
const LOGIND_WAIT: Duration = Duration::from_secs(3);

/// How often the watch takes over what the outputs' power watch recorded.
const POWER_LOOK: Duration = Duration::from_millis(250);

fn value_or_reason(read: Result<Native, Fault>) -> Native {
    read.unwrap_or_else(|fault| Native::not_read(fault.to_string()))
}

/// Each thing logind was asked on the way to the session, with its answer.
fn asked_native(sessions: &Sessions) -> Native {
    Native::List(
        sessions
            .asked
            .iter()
            .map(|asked| {
                Native::Map(vec![
                    ("what".to_owned(), Native::Str(asked.what.to_owned())),
                    (
                        "answered".to_owned(),
                        match &asked.answered {
                            Ok(answer) => Native::Str(answer.clone()),
                            Err(fault) => Native::not_read(fault.to_string()),
                        },
                    ),
                ])
            })
            .collect(),
    )
}

fn or_not_read<T>(value: Option<&T>, of: impl FnOnce(&T) -> Native) -> Native {
    value.map_or_else(|| Native::not_read("logind did not answer it"), of)
}

/// A session as it describes itself, for a list of candidates.
fn described_fields(described: &Result<Described, String>) -> Vec<(String, Native)> {
    let text = |value: &String| Native::Str(value.clone());
    let flag = |value: &bool| Native::Bool(*value);
    match described {
        Ok(described) => vec![
            (
                "session_id".to_owned(),
                or_not_read(described.id.as_ref(), text),
            ),
            (
                "type".to_owned(),
                or_not_read(described.kind.as_ref(), text),
            ),
            (
                "class".to_owned(),
                or_not_read(described.class.as_ref(), text),
            ),
            (
                "seat".to_owned(),
                or_not_read(described.seat.as_ref(), text),
            ),
            (
                "state".to_owned(),
                or_not_read(described.state.as_ref(), text),
            ),
            (
                "active".to_owned(),
                or_not_read(described.active.as_ref(), flag),
            ),
            (
                "remote".to_owned(),
                or_not_read(described.remote.as_ref(), flag),
            ),
        ],
        Err(why) => vec![("described".to_owned(), Native::not_read(why.clone()))],
    }
}

/// Every session that was named on the way, with what named it, what it
/// says of itself and whether it is the one that was taken.
fn candidates_native(sessions: &Sessions) -> Native {
    Native::List(
        sessions
            .candidates
            .iter()
            .map(|candidate| {
                let mut fields = vec![
                    (
                        "object_path".to_owned(),
                        Native::Str(candidate.path.clone()),
                    ),
                    (
                        "named_by".to_owned(),
                        Native::List(
                            candidate
                                .named_by
                                .iter()
                                .map(|by| Native::Str((*by).to_owned()))
                                .collect(),
                        ),
                    ),
                ];
                fields.extend(described_fields(&candidate.described));
                fields.push((
                    "chosen".to_owned(),
                    Native::Bool(
                        sessions
                            .display
                            .as_ref()
                            .is_some_and(|chosen| chosen.path == candidate.path),
                    ),
                ));
                fields.push((
                    "instruments_own".to_owned(),
                    Native::Bool(sessions.instrument.as_ref() == Some(&candidate.path)),
                ));
                Native::Map(fields)
            })
            .collect(),
    )
}

/// Whether the instrument's own process is in the display session: Yes, no,
/// or not read where logind named no session for the process.
fn instrument_in_display_session(sessions: &Sessions) -> Native {
    match (&sessions.instrument, &sessions.display) {
        (Some(own), Some(chosen)) => Native::Bool(own == &chosen.path),
        (None, _) => Native::not_read(
            "logind named no session for the instrument's process, as it does for a program \
             the user's service manager started",
        ),
        (Some(_), None) => Native::not_read("no display session was found"),
    }
}

/// The notes of the idle inhibitors that `dsido` commands hold, as values.
fn inhibitors_native(notes: &Result<Vec<String>, Fault>) -> Native {
    match notes {
        Ok(notes) => Native::List(
            notes
                .iter()
                .filter_map(|note| serde_json::from_str::<serde_json::Value>(note).ok())
                .map(|note| Native::from_json(&note))
                .collect(),
        ),
        Err(fault) => Native::not_read(fault.message.clone()),
    }
}

/// Which session a record is of, as far as it says.
pub(crate) enum Own<'a> {
    /// What logind answered when it was asked for the session.
    Asked(&'a Sessions),
    /// logind could not be asked, and why.
    NotAsked(&'a Fault),
    /// The session an earlier record of the watch named, by its path.
    Named(&'a str),
}

/// What the watch found and read when it began or ended.
pub(crate) struct SessionRead<'a> {
    /// `start` or `end`.
    pub when: &'a str,
    pub own: Own<'a>,
    /// The properties of [`READ`], by the record's name for each.
    pub properties: Vec<(&'static str, Native)>,
    /// Whether the session's signals are subscribed to, or why not.
    pub watching: Result<(), &'a Fault>,
    pub inhibitors: &'a Result<Vec<String>, Fault>,
    /// How many signals the watch has recorded, for the record at its end.
    pub signals_recorded: Option<u64>,
}

/// The session as one record.
pub(crate) fn display_session_record(read: SessionRead<'_>, arrival_ns: u64) -> Record {
    let mut fields = vec![("when".to_owned(), Native::Str(read.when.to_owned()))];
    match read.own {
        Own::Named(path) => {
            fields.push(("object_path".to_owned(), Native::Str(path.to_owned())));
        }
        Own::Asked(sessions) => {
            let (path, found_by, because) = if let Some(chosen) = &sessions.display {
                (
                    Native::Str(chosen.path.clone()),
                    Native::Str(chosen.found_by.label().to_owned()),
                    Native::Str(chosen.because.clone()),
                )
            } else {
                let why = "logind named no session for the compositor's process, no display \
                           session and no graphical session on a seat for the user, and no \
                           session for the instrument's process";
                (
                    Native::not_read(why),
                    Native::not_read(why),
                    Native::not_read(why),
                )
            };
            fields.push(("found_by".to_owned(), found_by));
            fields.push(("chosen_because".to_owned(), because));
            fields.push(("object_path".to_owned(), path));
            fields.push(("asked".to_owned(), asked_native(sessions)));
            fields.push(("candidates".to_owned(), candidates_native(sessions)));
            fields.push((
                "instrument_in_display_session".to_owned(),
                instrument_in_display_session(sessions),
            ));
        }
        Own::NotAsked(fault) => {
            fields.push(("found_by".to_owned(), Native::not_read(fault.to_string())));
        }
    }
    fields.extend(
        read.properties
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value)),
    );
    fields.push((
        "watching".to_owned(),
        match read.watching {
            Ok(()) => Native::Bool(true),
            Err(fault) => Native::not_read(fault.to_string()),
        },
    ));
    fields.push((
        "inhibitors_running".to_owned(),
        inhibitors_native(read.inhibitors),
    ));
    if let Some(count) = read.signals_recorded {
        fields.push(("signals_recorded".to_owned(), Native::U64(count)));
    }
    Record::observed_at(
        MECHANISM,
        DISPLAY_SESSION_MEMBER,
        Kind::Snapshot,
        Native::Map(fields),
        arrival_ns,
    )
}

/// The instrument's own session, where it is another than the display's, as
/// it was read at the start or at the end. It is read and never followed:
/// What the display did is the display session's to say.
pub(crate) fn instrument_session_record(
    when: &str,
    path: &str,
    display: &str,
    properties: Vec<(&'static str, Native)>,
    arrival_ns: u64,
) -> Record {
    let mut fields = vec![
        ("when".to_owned(), Native::Str(when.to_owned())),
        ("object_path".to_owned(), Native::Str(path.to_owned())),
        (
            "display_session".to_owned(),
            Native::Str(display.to_owned()),
        ),
        (
            "what".to_owned(),
            Native::Str(
                "the session of the instrument's own process, which is another than the \
                 display session: The command was started from outside it"
                    .to_owned(),
            ),
        ),
    ];
    fields.extend(
        properties
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value)),
    );
    Record::observed_at(
        MECHANISM,
        INSTRUMENT_SESSION_MEMBER,
        Kind::Snapshot,
        Native::Map(fields),
        arrival_ns,
    )
}

/// One `PropertiesChanged` signal as a record: The properties as logind
/// named and sent them, the ones it named without a value, and what a read
/// that followed gave for those of them the watch follows.
pub(crate) fn changed_record(
    changed: &[(String, Native)],
    invalidated: &[String],
    read_after: Vec<(String, Native)>,
    arrival_ns: u64,
) -> Record {
    let mut fields = vec![
        ("changed".to_owned(), Native::Map(changed.to_vec())),
        (
            "invalidated".to_owned(),
            Native::List(invalidated.iter().cloned().map(Native::Str).collect()),
        ),
    ];
    if !read_after.is_empty() {
        fields.push(("read_after".to_owned(), Native::Map(read_after)));
    }
    let mut record = Record::observed_at(
        MECHANISM,
        CHANGED_MEMBER,
        Kind::Event,
        Native::Map(fields),
        arrival_ns,
    );
    // logind's own time of the last change of the idle hint, which it sends
    // with the hint. Zero is its "never".
    let idle_since_us = changed
        .iter()
        .find(|(name, _)| name == "IdleSinceHintMonotonic")
        .and_then(|(_, value)| value.as_u64())
        .filter(|us| *us != 0);
    if let Some(us) = idle_since_us {
        record.stamps.insert(
            0,
            Stamp {
                clock: ClockSource::KernelMonotonic,
                value_ns: us.saturating_mul(1000),
                role: "idle_since".to_owned(),
            },
        );
    }
    record
}

/// A `Lock` or an `Unlock` signal as a record. The signal asks the session
/// to lock or unlock; whether it did is what `LockedHint` then says.
pub(crate) fn signal_record(signal: &str, arrival_ns: u64) -> Record {
    Record::observed_at(
        MECHANISM,
        SIGNAL_MEMBER,
        Kind::Event,
        Native::Map(vec![("signal".to_owned(), Native::Str(signal.to_owned()))]),
        arrival_ns,
    )
}

/// The record that says whether the power of the outputs is being watched.
pub(crate) fn power_watch_record(watching: Result<usize, &str>, arrival_ns: u64) -> Record {
    let mut fields = vec![(
        "interface".to_owned(),
        Native::Str("zwlr_output_power_manager_v1".to_owned()),
    )];
    match watching {
        Ok(outputs) => fields.push(("outputs_watched".to_owned(), Native::U64(outputs as u64))),
        Err(why) => fields.push(("outputs_watched".to_owned(), Native::not_read(why))),
    }
    Record::observed_at(
        MECHANISM,
        POWER_MEMBER,
        Kind::Snapshot,
        Native::Map(fields),
        arrival_ns,
    )
}

/// The session's properties, each as it was read or with why it was not.
async fn read_properties(conn: &zbus::Connection, session: &str) -> Vec<(&'static str, Native)> {
    let mut read = Vec::with_capacity(READ.len());
    for (property, name) in READ {
        let value = logind::session_property(conn, session, property).await;
        read.push((
            name,
            value_or_reason(if property == "Seat" {
                value.map(|seat| seat_identifier(&seat))
            } else {
                value
            }),
        ));
    }
    read
}

/// The identifier of a session's seat, from the structure of an identifier
/// and an object path logind gives. A session on no seat has it empty.
fn seat_identifier(seat: &Native) -> Native {
    seat.as_list()
        .and_then(<[Native]>::first)
        .cloned()
        .unwrap_or_else(|| seat.clone())
}

/// What the watch holds of logind once it has begun.
struct Followed {
    conn: zbus::Connection,
    session: String,
    /// The instrument's own session, where it is another.
    instrument: Option<String>,
    signals: Option<zbus::MessageStream>,
}

/// A watch of the display session that is running.
pub(crate) struct SessionWatch {
    followed: Option<Followed>,
    #[cfg(any(
        feature = "capture",
        feature = "input",
        feature = "clipboard",
        feature = "outputs"
    ))]
    power: Option<super::output_power::PowerWatch>,
    records: Vec<Record>,
    signals_recorded: u64,
}

/// Connect, find the session, subscribe to its signals and read it, in that
/// order: A change that comes between the subscription and the read is then
/// in the stream, and none is missed.
async fn open(records: &mut Vec<Record>) -> Option<Followed> {
    let inhibitors = machine::inhibitors_announced();
    let conn = match dbus::connect(Bus::System).await {
        Ok(conn) => conn,
        Err(fault) => {
            records.push(display_session_record(
                SessionRead {
                    when: "start",
                    own: Own::NotAsked(&fault),
                    properties: Vec::new(),
                    watching: Err(&fault),
                    inhibitors: &inhibitors,
                    signals_recorded: None,
                },
                timing::monotonic_now_ns(),
            ));
            return None;
        }
    };
    let compositor = wayland::socket_peer().and_then(|peer| {
        u32::try_from(peer.pid).map_err(|_| {
            Fault::failed(format!(
                "the kernel named process {} for the Wayland socket",
                peer.pid
            ))
        })
    });
    let own = logind::find_sessions(&conn, compositor).await;
    let Some(session) = own.display.as_ref().map(|chosen| chosen.path.clone()) else {
        let none = Fault::not_available("no session was found to watch");
        records.push(display_session_record(
            SessionRead {
                when: "start",
                own: Own::Asked(&own),
                properties: Vec::new(),
                watching: Err(&none),
                inhibitors: &inhibitors,
                signals_recorded: None,
            },
            timing::monotonic_now_ns(),
        ));
        return None;
    };
    let signals = logind::session_signals(&conn, &session).await;
    let properties = read_properties(&conn, &session).await;
    records.push(display_session_record(
        SessionRead {
            when: "start",
            own: Own::Asked(&own),
            properties,
            watching: signals.as_ref().map(|_| ()),
            inhibitors: &inhibitors,
            signals_recorded: None,
        },
        timing::monotonic_now_ns(),
    ));
    let instrument = own.instrument_elsewhere().map(|other| other.path.clone());
    if let Some(instrument) = &instrument {
        let properties = read_properties(&conn, instrument).await;
        records.push(instrument_session_record(
            "start",
            instrument,
            &session,
            properties,
            timing::monotonic_now_ns(),
        ));
    }
    Some(Followed {
        conn,
        session,
        instrument,
        signals: signals.ok(),
    })
}

/// The next message of the session's object. Never, for a watch with no
/// subscription or one whose stream has ended.
async fn next_message(signals: &mut Option<zbus::MessageStream>) -> zbus::Message {
    use futures::StreamExt;
    loop {
        let Some(stream) = signals else {
            return std::future::pending().await;
        };
        match stream.next().await {
            Some(Ok(message)) => return message,
            Some(Err(_)) => {}
            None => *signals = None,
        }
    }
}

impl SessionWatch {
    /// Begin the watch. What could not be found or read is in its first
    /// record, and the watch then follows what it can.
    pub(crate) async fn begin() -> Self {
        let mut records = Vec::new();
        let opened = tokio::time::timeout(LOGIND_WAIT, open(&mut records)).await;
        let followed = if let Ok(followed) = opened {
            followed
        } else {
            let late = Fault::timed_out(format!(
                "logind did not answer within {} seconds",
                LOGIND_WAIT.as_secs()
            ));
            records.clear();
            records.push(display_session_record(
                SessionRead {
                    when: "start",
                    own: Own::NotAsked(&late),
                    properties: Vec::new(),
                    watching: Err(&late),
                    inhibitors: &machine::inhibitors_announced(),
                    signals_recorded: None,
                },
                timing::monotonic_now_ns(),
            ));
            None
        };
        #[cfg(not(any(
            feature = "capture",
            feature = "input",
            feature = "clipboard",
            feature = "outputs"
        )))]
        records.push(power_watch_record(
            Err(
                "this build has no feature that brings in the wlr-output-power-management \
                 definition (capture, input, clipboard or outputs)",
            ),
            timing::monotonic_now_ns(),
        ));
        Self {
            followed,
            #[cfg(any(
                feature = "capture",
                feature = "input",
                feature = "clipboard",
                feature = "outputs"
            ))]
            power: Some(super::output_power::begin()),
            records,
            signals_recorded: 0,
        }
    }

    /// Take over what the outputs' power watch recorded since the last look.
    #[cfg(any(
        feature = "capture",
        feature = "input",
        feature = "clipboard",
        feature = "outputs"
    ))]
    fn take_power(&mut self) {
        if let Some(power) = &self.power {
            self.records.extend(power.take());
        }
    }

    /// Record one message of the session's object, stamped as it arrived.
    async fn record(&mut self, message: &zbus::Message, arrival_ns: u64) {
        let Some(followed) = &self.followed else {
            return;
        };
        match logind::session_signal_of(message) {
            Some(SessionSignal::Changed {
                changed,
                invalidated,
            }) => {
                let mut read_after = Vec::new();
                for name in FOLLOWED {
                    if invalidated.iter().any(|named| named == name) {
                        let read =
                            logind::session_property(&followed.conn, &followed.session, name).await;
                        read_after.push((name.to_owned(), value_or_reason(read)));
                    }
                }
                self.records.push(changed_record(
                    &changed,
                    &invalidated,
                    read_after,
                    arrival_ns,
                ));
            }
            Some(SessionSignal::Lock) => self.records.push(signal_record("Lock", arrival_ns)),
            Some(SessionSignal::Unlock) => self.records.push(signal_record("Unlock", arrival_ns)),
            None => return,
        }
        self.signals_recorded += 1;
    }

    /// Follow the session for as long as this is polled, which is as long as
    /// the dissector beside it runs. Each record is handed over as it is
    /// made, so that a long run writes a lock where it happened.
    pub(crate) async fn follow(&mut self, window: &RequestedWindow) -> Infallible {
        window.spill(&mut self.records);
        loop {
            let arrived = {
                let signals = self.followed.as_mut().map(|followed| &mut followed.signals);
                let mut none = None;
                tokio::select! {
                    message = next_message(signals.unwrap_or(&mut none)) => {
                        Some((message, timing::monotonic_now_ns()))
                    }
                    () = tokio::time::sleep(POWER_LOOK) => None,
                }
            };
            if let Some((message, arrival_ns)) = arrived {
                self.record(&message, arrival_ns).await;
            }
            #[cfg(any(
                feature = "capture",
                feature = "input",
                feature = "clipboard",
                feature = "outputs"
            ))]
            self.take_power();
            window.spill(&mut self.records);
        }
    }

    /// End the watch: Take the signals that had arrived and were not yet
    /// read, read the session once more, and hand back every record that was
    /// not handed over.
    pub(crate) async fn end(mut self) -> Vec<Record> {
        use futures::FutureExt;
        loop {
            let waiting = self
                .followed
                .as_mut()
                .and_then(|followed| followed.signals.as_mut())
                .and_then(|signals| futures::StreamExt::next(signals).now_or_never())
                .flatten();
            let Some(message) = waiting else {
                break;
            };
            if let Ok(message) = message {
                self.record(&message, timing::monotonic_now_ns()).await;
            }
        }
        #[cfg(any(
            feature = "capture",
            feature = "input",
            feature = "clipboard",
            feature = "outputs"
        ))]
        if let Some(power) = self.power.take() {
            self.records.extend(power.end().await);
        }
        if let Some(followed) = &self.followed {
            let read = tokio::time::timeout(
                LOGIND_WAIT,
                read_properties(&followed.conn, &followed.session),
            )
            .await;
            let late = Fault::timed_out("logind did not answer when the watch ended");
            let record = display_session_record(
                SessionRead {
                    when: "end",
                    own: Own::Named(&followed.session),
                    properties: read.unwrap_or_default(),
                    watching: if followed.signals.is_some() {
                        Ok(())
                    } else {
                        Err(&late)
                    },
                    inhibitors: &machine::inhibitors_announced(),
                    signals_recorded: Some(self.signals_recorded),
                },
                timing::monotonic_now_ns(),
            );
            self.records.push(record);
            if let Some(instrument) = &followed.instrument {
                let read =
                    tokio::time::timeout(LOGIND_WAIT, read_properties(&followed.conn, instrument))
                        .await;
                self.records.push(instrument_session_record(
                    "end",
                    instrument,
                    &followed.session,
                    read.unwrap_or_default(),
                    timing::monotonic_now_ns(),
                ));
            }
        }
        self.records
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::logind::{Asked, Candidate, Chosen, FoundBy};

    const GRAPHICAL: &str = "/org/freedesktop/login1/session/_31";
    const SSH: &str = "/org/freedesktop/login1/session/_37";

    fn described(id: &str, kind: &str, seat: &str, remote: bool) -> Described {
        Described {
            id: Some(id.to_owned()),
            kind: Some(kind.to_owned()),
            class: Some("user".to_owned()),
            seat: Some(seat.to_owned()),
            state: Some("active".to_owned()),
            active: Some(true),
            remote: Some(remote),
        }
    }

    /// What logind answers a watch started from an SSH login while a
    /// Wayland session runs on seat0, with no Wayland socket in the shell's
    /// environment: The run of 2026-11-28.
    fn from_a_remote_shell() -> Sessions {
        Sessions {
            display: Some(Chosen {
                path: GRAPHICAL.to_owned(),
                found_by: FoundBy::UserDisplay,
                because: "the Display property of the user object names it".to_owned(),
            }),
            instrument: Some(SSH.to_owned()),
            candidates: vec![
                Candidate {
                    path: GRAPHICAL.to_owned(),
                    named_by: vec!["User.Display", "User.Sessions"],
                    described: Ok(described("1", "wayland", "seat0", false)),
                },
                Candidate {
                    path: SSH.to_owned(),
                    named_by: vec!["User.Sessions", logind::BY_OWN_PID],
                    described: Ok(described("7", "tty", "", true)),
                },
            ],
            asked: vec![
                Asked {
                    what: logind::COMPOSITOR_PROCESS,
                    answered: Err(Fault::not_available(
                        "no Wayland display: WAYLAND_DISPLAY is not set",
                    )),
                },
                Asked {
                    what: "User.Display",
                    answered: Ok(GRAPHICAL.to_owned()),
                },
            ],
        }
    }

    #[test]
    fn the_first_record_says_how_the_session_was_found_and_what_it_held() {
        let own = from_a_remote_shell();
        let inhibitors = Ok(vec![r#"{"what":"idle","pid":77}"#.to_owned()]);
        let record = display_session_record(
            SessionRead {
                when: "start",
                own: Own::Asked(&own),
                properties: vec![
                    ("locked_hint", Native::Bool(false)),
                    ("idle_hint", Native::not_read("denied")),
                    ("active", Native::Bool(true)),
                ],
                watching: Ok(()),
                inhibitors: &inhibitors,
                signals_recorded: None,
            },
            42,
        );
        assert_eq!(record.mechanism_id, "session-state");
        assert_eq!(record.member, DISPLAY_SESSION_MEMBER);
        assert_eq!(record.instrument_arrival_ns, 42);
        assert_eq!(
            record.field("found_by").and_then(Native::as_str),
            Some("display_session")
        );
        // The session that is followed is the graphical one, never the
        // shell's own.
        assert_eq!(
            record.field("object_path").and_then(Native::as_str),
            Some(GRAPHICAL)
        );
        assert!(
            record
                .field("chosen_because")
                .and_then(Native::as_str)
                .is_some_and(|why| why.contains("Display property"))
        );
        let asked = record.field("asked").and_then(Native::as_list).unwrap();
        assert_eq!(asked.len(), 2);
        assert!(
            asked[0]
                .get("answered")
                .and_then(Native::why_not_read)
                .is_some_and(|why| why.contains("WAYLAND_DISPLAY"))
        );
        // Every session that was named is there, with which was taken and
        // which is the instrument's own.
        let candidates = record
            .field("candidates")
            .and_then(Native::as_list)
            .unwrap();
        assert_eq!(candidates.len(), 2);
        let flag = |candidate: &Native, key: &str| match candidate.get(key) {
            Some(Native::Bool(flag)) => Some(*flag),
            _ => None,
        };
        assert_eq!(
            candidates[0].get("type").and_then(Native::as_str),
            Some("wayland")
        );
        assert_eq!(
            candidates[0].get("seat").and_then(Native::as_str),
            Some("seat0")
        );
        assert_eq!(flag(&candidates[0], "chosen"), Some(true));
        assert_eq!(flag(&candidates[0], "instruments_own"), Some(false));
        assert_eq!(
            candidates[1].get("type").and_then(Native::as_str),
            Some("tty")
        );
        assert_eq!(flag(&candidates[1], "remote"), Some(true));
        assert_eq!(flag(&candidates[1], "chosen"), Some(false));
        assert_eq!(flag(&candidates[1], "instruments_own"), Some(true));
        assert!(matches!(
            record.field("instrument_in_display_session"),
            Some(Native::Bool(false))
        ));
        assert!(matches!(
            record.field("locked_hint"),
            Some(Native::Bool(false))
        ));
        // A property that could not be read is no `false`.
        assert_eq!(
            record.field("idle_hint").and_then(Native::why_not_read),
            Some("denied")
        );
        assert!(matches!(record.field("watching"), Some(Native::Bool(true))));
        let running = record
            .field("inhibitors_running")
            .and_then(Native::as_list)
            .unwrap();
        assert_eq!(
            running[0].get("what").and_then(Native::as_str),
            Some("idle")
        );
        assert!(record.field("signals_recorded").is_none());
    }

    #[test]
    fn a_session_that_was_not_found_is_said_with_every_answer_and_never_guessed() {
        let own = Sessions {
            display: None,
            instrument: None,
            candidates: Vec::new(),
            asked: vec![Asked {
                what: "GetNameOwner",
                answered: Err(Fault::not_available("org.freedesktop.login1 has no owner")),
            }],
        };
        let none = Fault::not_available("no session was found to watch");
        let record = display_session_record(
            SessionRead {
                when: "start",
                own: Own::Asked(&own),
                properties: Vec::new(),
                watching: Err(&none),
                inhibitors: &Err(Fault::not_available("XDG_RUNTIME_DIR is not set")),
                signals_recorded: None,
            },
            1,
        );
        assert!(
            record
                .field("found_by")
                .and_then(Native::why_not_read)
                .is_some()
        );
        assert!(record.field("locked_hint").is_none());
        assert!(
            record
                .field("watching")
                .and_then(Native::why_not_read)
                .is_some_and(|why| why.contains("no session was found"))
        );
        assert!(
            record
                .field("inhibitors_running")
                .and_then(Native::why_not_read)
                .is_some()
        );

        let no_bus = Fault::not_available("no system bus");
        let record = display_session_record(
            SessionRead {
                when: "start",
                own: Own::NotAsked(&no_bus),
                properties: Vec::new(),
                watching: Err(&no_bus),
                inhibitors: &Ok(Vec::new()),
                signals_recorded: None,
            },
            1,
        );
        assert!(
            record
                .field("found_by")
                .and_then(Native::why_not_read)
                .is_some_and(|why| why.contains("no system bus"))
        );
        assert!(record.field("object_path").is_none());
    }

    #[test]
    fn a_change_keeps_loginds_names_and_carries_its_time_of_the_idle_hint() {
        let changed = vec![
            ("IdleHint".to_owned(), Native::Bool(true)),
            (
                "IdleSinceHint".to_owned(),
                Native::U64(1_764_000_000_000_000),
            ),
            ("IdleSinceHintMonotonic".to_owned(), Native::U64(5_000_000)),
        ];
        let record = changed_record(&changed, &[], Vec::new(), 5_000_400_000);
        assert_eq!(record.member, CHANGED_MEMBER);
        assert!(matches!(
            record.payload.at(&["changed", "IdleHint"]),
            Some(Native::Bool(true))
        ));
        // Two stamps: logind's own time of the change, and the arrival.
        let since = record.stamp("idle_since").unwrap();
        assert_eq!(since.clock, ClockSource::KernelMonotonic);
        assert_eq!(since.value_ns, 5_000_000_000);
        let seen = record.stamp("observed").unwrap();
        assert_eq!(seen.clock, ClockSource::InstrumentArrival);
        assert_eq!(seen.value_ns, 5_000_400_000);
        assert!(record.field("read_after").is_none());
    }

    #[test]
    fn a_lock_has_the_arrival_alone_and_an_invalidated_property_is_read_again() {
        let locked = vec![("LockedHint".to_owned(), Native::Bool(true))];
        let record = changed_record(&locked, &[], Vec::new(), 9);
        assert_eq!(record.stamps.len(), 1);
        assert!(record.stamp("idle_since").is_none());

        let record = changed_record(
            &[],
            &["Active".to_owned()],
            vec![("Active".to_owned(), Native::Bool(false))],
            9,
        );
        assert_eq!(
            record
                .field("invalidated")
                .and_then(Native::as_list)
                .map(<[Native]>::len),
            Some(1)
        );
        assert!(matches!(
            record.payload.at(&["read_after", "Active"]),
            Some(Native::Bool(false))
        ));
    }

    #[test]
    fn a_lock_signal_is_recorded_as_the_request_it_is() {
        let record = signal_record("Lock", 7);
        assert_eq!(record.member, SIGNAL_MEMBER);
        assert_eq!(
            record.field("signal").and_then(Native::as_str),
            Some("Lock")
        );
        assert_eq!(record.instrument_arrival_ns, 7);
    }

    #[test]
    fn a_build_or_a_compositor_without_the_power_interface_says_power_was_not_read() {
        let none = power_watch_record(Err("the compositor does not advertise it"), 5);
        assert_eq!(none.member, POWER_MEMBER);
        assert_eq!(
            none.field("outputs_watched").and_then(Native::why_not_read),
            Some("the compositor does not advertise it")
        );
        let two = power_watch_record(Ok(2), 5);
        assert_eq!(
            two.field("outputs_watched").and_then(Native::as_u64),
            Some(2)
        );
    }

    #[test]
    fn the_end_record_names_the_session_by_its_path_alone() {
        let record = display_session_record(
            SessionRead {
                when: "end",
                own: Own::Named("/org/freedesktop/login1/session/_34"),
                properties: vec![("locked_hint", Native::Bool(true))],
                watching: Ok(()),
                inhibitors: &Ok(Vec::new()),
                signals_recorded: Some(3),
            },
            9,
        );
        assert_eq!(record.field("when").and_then(Native::as_str), Some("end"));
        assert!(record.field("found_by").is_none() && record.field("asked").is_none());
        assert_eq!(
            record.field("object_path").and_then(Native::as_str),
            Some("/org/freedesktop/login1/session/_34")
        );
        assert_eq!(
            record.field("signals_recorded").and_then(Native::as_u64),
            Some(3)
        );
    }

    #[test]
    fn the_instruments_own_session_is_a_record_of_its_own_and_says_what_it_is() {
        let record = instrument_session_record(
            "start",
            SSH,
            GRAPHICAL,
            vec![
                ("session_id", Native::Str("7".to_owned())),
                ("type", Native::Str("tty".to_owned())),
                ("remote", Native::Bool(true)),
                ("locked_hint", Native::Bool(false)),
            ],
            11,
        );
        assert_eq!(record.mechanism_id, "session-state");
        assert_eq!(record.member, INSTRUMENT_SESSION_MEMBER);
        assert_eq!(
            record.field("object_path").and_then(Native::as_str),
            Some(SSH)
        );
        assert_eq!(
            record.field("display_session").and_then(Native::as_str),
            Some(GRAPHICAL)
        );
        assert!(
            record
                .field("what")
                .and_then(Native::as_str)
                .is_some_and(|what| what.contains("started from outside"))
        );
        assert!(matches!(record.field("remote"), Some(Native::Bool(true))));
    }

    #[test]
    fn a_process_in_no_session_is_not_said_to_be_outside_the_display_session() {
        let mut sessions = from_a_remote_shell();
        sessions.instrument = None;
        assert!(
            instrument_in_display_session(&sessions)
                .why_not_read()
                .is_some_and(|why| why.contains("service manager"))
        );
        sessions.instrument = Some(GRAPHICAL.to_owned());
        assert!(matches!(
            instrument_in_display_session(&sessions),
            Native::Bool(true)
        ));
    }

    #[test]
    fn a_seat_is_recorded_by_its_identifier() {
        let seat = Native::List(vec![
            Native::Str("seat0".to_owned()),
            Native::Str("/org/freedesktop/login1/seat/seat0".to_owned()),
        ]);
        assert_eq!(seat_identifier(&seat).as_str(), Some("seat0"));
        let none = Native::List(vec![
            Native::Str(String::new()),
            Native::Str("/".to_owned()),
        ]);
        assert_eq!(seat_identifier(&none).as_str(), Some(""));
    }

    #[test]
    fn the_watch_calls_nothing_that_changes_the_session() {
        let source = include_str!("session_watch.rs");
        let code = source.split("#[cfg(test)]\nmod tests").next().unwrap_or("");
        assert!(code.len() < source.len());
        for call in [
            "SetLockedHint",
            "SetIdleHint",
            "Activate",
            "Terminate",
            "inhibit(",
        ] {
            assert!(!code.contains(call), "the watch names `{call}`");
        }
    }
}
