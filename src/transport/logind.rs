//! systemd-logind on the system bus, as far as the session the instrument
//! measures goes: Which session that is, what it says of itself, the signals
//! its object sends, and an inhibitor lock.
//!
//! The session that matters to a capture is the display session, the one the
//! compositor runs in, and not the one the instrument was started from. A
//! watch started from an SSH login on `KWin` 6.8.2 (2026-11-28) asked logind
//! for the session of its own process, was named the SSH session, and said
//! that session never locked while the graphical one (seat0, type `wayland`)
//! had `LockedHint` true. So the display session is looked for in four ways,
//! in this order, and the first that names one is taken:
//!
//! 1. `GetSessionByPID` of the process on the other end of the Wayland
//!    socket, which the kernel names (`SO_PEERCRED`). A compositor that its
//!    user's service manager started is in no session's scope, and logind
//!    then answers `NoSessionForPID`.
//! 2. The `Display` property of the user object, which logind documents as
//!    the session that is the user's primary graphical one. The user is the
//!    compositor's (`GetUserByPID` of its process) where the socket named
//!    one, and the instrument's otherwise.
//! 3. Among the user's `Sessions`, one on a seat whose `Type` is `wayland` or
//!    `x11` and whose `Class` is `user`: The first that is `Active`, or the
//!    first in logind's order.
//! 4. `GetSessionByPID` of the instrument's own process.
//!
//! The instrument's own session is asked for in every case, so that a
//! capture taken from a remote shell says so. Every session that was named
//! on the way is handed back as a candidate, with what named it, and every
//! call that was made with what it answered.
//!
//! What is written here of the interface is what the service on a machine
//! with systemd 257 lists for itself and what `org.freedesktop.login1(5)` of
//! that release says (read on 2026-11-28): `Active`, `State`, `IdleHint`,
//! `IdleSinceHint`, `IdleSinceHintMonotonic` and `LockedHint` of a session
//! are announced when they change, `Lock` and `Unlock` are signals of the
//! session object sent when the session is asked to lock or unlock, a
//! session's `Seat` is a structure of the seat's identifier and object path
//! (both empty and `/` for a session on no seat), a user's `Display` is such
//! a structure of a session and its `Sessions` an array of them, and
//! `Inhibit` takes four strings and answers with a file descriptor that
//! holds the lock for as long as it is open.

use std::collections::HashMap;
use std::os::fd::OwnedFd;

use zbus::Connection;

use super::Fault;
use super::dbus::{self, Interface};
use crate::record::Native;

pub(crate) const BUS_NAME: &str = "org.freedesktop.login1";
const MANAGER_PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const SESSION: &str = "org.freedesktop.login1.Session";
const USER: &str = "org.freedesktop.login1.User";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

/// What [`Asked`] calls the kernel's answer for the process on the other
/// end of the Wayland socket.
pub(crate) const COMPOSITOR_PROCESS: &str = "SO_PEERCRED of the Wayland socket";
/// `GetSessionByPID` of that process, and of the instrument's own.
pub(crate) const BY_COMPOSITOR: &str = "GetSessionByPID of the compositor";
pub(crate) const BY_OWN_PID: &str = "GetSessionByPID of the instrument";

/// How the display session was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FoundBy {
    /// logind named the session of the process on the other end of the
    /// Wayland socket.
    CompositorPid,
    /// The `Display` property of the user object named it.
    UserDisplay,
    /// It is a graphical session of the user on a seat.
    GraphicalOnSeat,
    /// logind named the session the instrument's own process is in, and
    /// nothing said which session the display is of.
    Pid,
}

impl FoundBy {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::CompositorPid => "compositor_pid",
            Self::UserDisplay => "display_session",
            Self::GraphicalOnSeat => "graphical_session_on_seat",
            Self::Pid => "pid",
        }
    }
}

/// One thing logind was asked on the way to the session, and its answer:
/// An object path or another value as text, or the fault.
#[derive(Debug, Clone)]
pub(crate) struct Asked {
    pub what: &'static str,
    pub answered: Result<String, Fault>,
}

/// What a session object says of itself, as far as choosing among sessions
/// and telling a remote login from a local one needs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Described {
    pub id: Option<String>,
    pub kind: Option<String>,
    pub class: Option<String>,
    /// The seat's identifier. Empty for a session on no seat.
    pub seat: Option<String>,
    pub state: Option<String>,
    pub active: Option<bool>,
    pub remote: Option<bool>,
}

impl Described {
    /// Read what [`Self`] holds from the properties of a session object, as
    /// `GetAll` answers them.
    pub(crate) fn of(properties: &[(String, Native)]) -> Self {
        let value = |name: &str| {
            properties
                .iter()
                .find(|(named, _)| named == name)
                .map(|(_, value)| value)
        };
        let text = |name: &str| value(name).and_then(Native::as_str).map(str::to_owned);
        let flag = |name: &str| match value(name) {
            Some(Native::Bool(flag)) => Some(*flag),
            _ => None,
        };
        Self {
            id: text("Id"),
            kind: text("Type"),
            class: text("Class"),
            seat: value("Seat")
                .and_then(Native::as_list)
                .and_then(<[Native]>::first)
                .and_then(Native::as_str)
                .map(str::to_owned),
            state: text("State"),
            active: flag("Active"),
            remote: flag("Remote"),
        }
    }

    /// A session a person sits at: On a seat, graphical, and a user's own.
    fn is_graphical_on_a_seat(&self) -> bool {
        self.seat.as_deref().is_some_and(|seat| !seat.is_empty())
            && matches!(self.kind.as_deref(), Some("wayland" | "x11"))
            && self.class.as_deref() == Some("user")
    }
}

/// A session that was named on the way to the display session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Candidate {
    pub path: String,
    /// What named it, each a `what` of [`Asked`].
    pub named_by: Vec<&'static str>,
    /// What the session says of itself, or why that was not read.
    pub described: Result<Described, String>,
}

/// The paths each way of finding the display session gave.
#[derive(Debug, Clone, Default)]
pub(crate) struct Named {
    pub by_compositor: Option<String>,
    pub user_display: Option<String>,
    /// The user's sessions, in logind's order.
    pub of_user: Vec<String>,
    pub by_own_pid: Option<String>,
}

/// The display session, how it was found and why it was the one taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Chosen {
    pub path: String,
    pub found_by: FoundBy,
    pub because: String,
}

/// Choose the display session from what logind named, in the module's order.
pub(crate) fn choose(named: &Named, candidates: &[Candidate]) -> Option<Chosen> {
    if let Some(path) = &named.by_compositor {
        return Some(Chosen {
            path: path.clone(),
            found_by: FoundBy::CompositorPid,
            because: "logind named it as the session of the process on the other end of the \
                      Wayland socket, which is the compositor"
                .to_owned(),
        });
    }
    if let Some(path) = &named.user_display {
        return Some(Chosen {
            path: path.clone(),
            found_by: FoundBy::UserDisplay,
            because: "the Display property of the user object names it, and logind named no \
                      session for a compositor's process"
                .to_owned(),
        });
    }
    let graphical: Vec<&Candidate> = named
        .of_user
        .iter()
        .filter_map(|path| candidates.iter().find(|candidate| &candidate.path == path))
        .filter(|candidate| {
            candidate
                .described
                .as_ref()
                .is_ok_and(Described::is_graphical_on_a_seat)
        })
        .collect();
    let active = graphical.iter().find(|candidate| {
        candidate
            .described
            .as_ref()
            .is_ok_and(|described| described.active == Some(true))
    });
    if let Some(candidate) = active.or(graphical.first()) {
        return Some(Chosen {
            path: candidate.path.clone(),
            found_by: FoundBy::GraphicalOnSeat,
            because: format!(
                "it is {} of {} session(s) of the user on a seat with the type wayland or x11 \
                 and the class user, and neither a compositor's process nor the user's Display \
                 property named one",
                if active.is_some() {
                    "the active one"
                } else {
                    "the first"
                },
                graphical.len()
            ),
        });
    }
    named.by_own_pid.as_ref().map(|path| Chosen {
        path: path.clone(),
        found_by: FoundBy::Pid,
        because: "it is the session of the instrument's own process, and nothing named a \
                  display session: It need not be the one the display is of"
            .to_owned(),
    })
}

/// The display session and the instrument's own, or that none was found,
/// with everything that was asked on the way.
#[derive(Debug, Clone)]
pub(crate) struct Sessions {
    pub display: Option<Chosen>,
    /// The session of the instrument's own process, where it is in one.
    pub instrument: Option<String>,
    pub candidates: Vec<Candidate>,
    pub asked: Vec<Asked>,
}

impl Sessions {
    /// The instrument's own session, when it is another than the display's.
    pub(crate) fn instrument_elsewhere(&self) -> Option<&Candidate> {
        let own = self.instrument.as_ref()?;
        if self
            .display
            .as_ref()
            .is_some_and(|chosen| &chosen.path == own)
        {
            return None;
        }
        self.candidates
            .iter()
            .find(|candidate| &candidate.path == own)
    }
}

async fn path_from_manager(conn: &Connection, method: &str, pid: u32) -> Result<String, Fault> {
    let doing = format!("calling {MANAGER}.{method}");
    let reply = conn
        .call_method(Some(BUS_NAME), MANAGER_PATH, Some(MANAGER), method, &(pid,))
        .await
        .map_err(|e| dbus::fault_of_zbus(&e, &doing))?;
    reply
        .body()
        .deserialize::<zbus::OwnedObjectPath>()
        .map(|path| path.as_str().to_owned())
        .map_err(|e| Fault::failed(format!("{doing}: Its reply could not be read: {e}")))
}

/// The session a user object's `Display` property names: A structure of the
/// session's identifier and its object path. A user with no graphical
/// session has an empty identifier and the root path there.
pub(crate) fn display_session_of(display: &Native) -> Result<String, Fault> {
    let named = display.as_list().and_then(|fields| match fields {
        [id, path] => Some((id.as_str()?, path.as_str()?)),
        _ => None,
    });
    match named {
        Some((id, path)) if !id.is_empty() && path != "/" => Ok(path.to_owned()),
        Some(_) => Err(Fault::not_available(
            "the user has no display session: The Display property of its user object names none",
        )),
        None => Err(Fault::failed(format!(
            "the Display property of the user object is not a session identifier and an object \
             path: {}",
            display.to_text()
        ))),
    }
}

/// The sessions a user object's `Sessions` property lists, by object path
/// and in its order: An array of structures of an identifier and a path.
pub(crate) fn sessions_of_user(sessions: &Native) -> Result<Vec<String>, Fault> {
    let listed = sessions.as_list().and_then(|listed| {
        listed
            .iter()
            .map(|session| match session.as_list()? {
                [_, path] => path.as_str().map(str::to_owned),
                _ => None,
            })
            .collect::<Option<Vec<String>>>()
    });
    listed.ok_or_else(|| {
        Fault::failed(format!(
            "the Sessions property of the user object is not a list of session identifiers and \
             object paths: {}",
            sessions.to_text()
        ))
    })
}

fn note(candidates: &mut Vec<Candidate>, path: &str, named_by: &'static str) {
    if let Some(known) = candidates.iter_mut().find(|known| known.path == path) {
        known.named_by.push(named_by);
    } else {
        candidates.push(Candidate {
            path: path.to_owned(),
            named_by: vec![named_by],
            described: Err("not read".to_owned()),
        });
    }
}

/// What the user object of the process `pid` says: Its display session and
/// its sessions.
async fn ask_user(conn: &Connection, pid: u32, named: &mut Named, asked: &mut Vec<Asked>) {
    let user = path_from_manager(conn, "GetUserByPID", pid).await;
    asked.push(Asked {
        what: "GetUserByPID",
        answered: user.clone(),
    });
    let Ok(user) = user else {
        return;
    };
    let at = Interface {
        destination: BUS_NAME,
        path: &user,
        name: USER,
    };
    let display = dbus::property(conn, at, "Display")
        .await
        .and_then(|value| display_session_of(&value));
    asked.push(Asked {
        what: "User.Display",
        answered: display.clone(),
    });
    named.user_display = display.ok();
    let sessions = dbus::property(conn, at, "Sessions")
        .await
        .and_then(|value| sessions_of_user(&value));
    asked.push(Asked {
        what: "User.Sessions",
        answered: sessions.clone().map(|paths| paths.join(" ")),
    });
    named.of_user = sessions.unwrap_or_default();
}

/// Find the display session and the instrument's own. `compositor` is the
/// process on the other end of the Wayland socket, or why none is known.
/// Nothing is called on a name with no owner, since that call would have the
/// bus start the service.
pub(crate) async fn find_sessions(conn: &Connection, compositor: Result<u32, Fault>) -> Sessions {
    let mut asked = Vec::new();
    let owner = match dbus::name_owner(conn, BUS_NAME).await {
        Ok(Some(owner)) => Ok(owner),
        Ok(None) => Err(Fault::not_available(format!(
            "{BUS_NAME} has no owner on the system bus, and nothing was called on it, since a \
             call would have the bus start it"
        ))),
        Err(fault) => Err(fault),
    };
    let running = owner.is_ok();
    asked.push(Asked {
        what: "GetNameOwner",
        answered: owner,
    });
    asked.push(Asked {
        what: COMPOSITOR_PROCESS,
        answered: compositor.clone().map(|pid| pid.to_string()),
    });
    if !running {
        return Sessions {
            display: None,
            instrument: None,
            candidates: Vec::new(),
            asked,
        };
    }

    let mut named = Named::default();
    let own_pid = std::process::id();
    let compositor = compositor.ok();
    if let Some(pid) = compositor {
        let by_compositor = path_from_manager(conn, "GetSessionByPID", pid).await;
        asked.push(Asked {
            what: BY_COMPOSITOR,
            answered: by_compositor.clone(),
        });
        named.by_compositor = by_compositor.ok();
    }
    ask_user(conn, compositor.unwrap_or(own_pid), &mut named, &mut asked).await;
    let by_own_pid = path_from_manager(conn, "GetSessionByPID", own_pid).await;
    asked.push(Asked {
        what: BY_OWN_PID,
        answered: by_own_pid.clone(),
    });
    named.by_own_pid = by_own_pid.ok();

    let mut candidates = Vec::new();
    for (path, named_by) in [
        (&named.by_compositor, BY_COMPOSITOR),
        (&named.user_display, "User.Display"),
    ] {
        if let Some(path) = path {
            note(&mut candidates, path, named_by);
        }
    }
    for path in &named.of_user {
        note(&mut candidates, path, "User.Sessions");
    }
    if let Some(path) = &named.by_own_pid {
        note(&mut candidates, path, BY_OWN_PID);
    }
    for candidate in &mut candidates {
        let at = Interface {
            destination: BUS_NAME,
            path: &candidate.path,
            name: SESSION,
        };
        candidate.described = dbus::properties(conn, at)
            .await
            .map(|properties| Described::of(&properties))
            .map_err(|fault| fault.to_string());
    }
    Sessions {
        display: choose(&named, &candidates),
        instrument: named.by_own_pid,
        candidates,
        asked,
    }
}

/// One property of a session object.
pub(crate) async fn session_property(
    conn: &Connection,
    session: &str,
    name: &str,
) -> Result<Native, Fault> {
    let at = Interface {
        destination: BUS_NAME,
        path: session,
        name: SESSION,
    };
    dbus::property(conn, at, name).await
}

/// One property of the manager object.
pub(crate) async fn manager_property(conn: &Connection, name: &str) -> Result<Native, Fault> {
    let at = Interface {
        destination: BUS_NAME,
        path: MANAGER_PATH,
        name: MANAGER,
    };
    dbus::property(conn, at, name).await
}

/// Every signal the session's object sends, as one stream.
pub(crate) async fn session_signals(
    conn: &Connection,
    session: &str,
) -> Result<zbus::MessageStream, Fault> {
    dbus::signals_of_object(conn, BUS_NAME, session).await
}

/// A signal of a session object, as far as the watch reads it.
#[derive(Debug, Clone)]
pub(crate) enum SessionSignal {
    /// Properties of the session interface changed. `changed` is sorted by
    /// name; `invalidated` names the ones announced without their value.
    Changed {
        changed: Vec<(String, Native)>,
        invalidated: Vec<String>,
    },
    /// The session was asked to lock.
    Lock,
    /// The session was asked to unlock.
    Unlock,
}

/// Read a message of the session's object. Nothing for a signal the watch
/// does not read: Another interface's properties, or another member.
pub(crate) fn session_signal_of(message: &zbus::Message) -> Option<SessionSignal> {
    let header = message.header();
    let interface = header.interface()?.as_str();
    let member = header.member()?.as_str();
    match (interface, member) {
        (PROPERTIES, "PropertiesChanged") => {
            let body = message.body();
            let (of, changed, invalidated) = body
                .deserialize::<(String, HashMap<String, zbus::OwnedVariant>, Vec<String>)>()
                .ok()?;
            if of != SESSION {
                return None;
            }
            let mut changed: Vec<(String, Native)> = changed
                .iter()
                .map(|(name, value)| (name.clone(), dbus::native_of(value)))
                .collect();
            changed.sort_by(|a, b| a.0.cmp(&b.0));
            Some(SessionSignal::Changed {
                changed,
                invalidated,
            })
        }
        (SESSION, "Lock") => Some(SessionSignal::Lock),
        (SESSION, "Unlock") => Some(SessionSignal::Unlock),
        _ => None,
    }
}

/// Take an inhibitor lock. `what` is logind's colon-separated list, `mode`
/// its `block` or `delay`. The lock is held for as long as the descriptor
/// that comes back is open, and logind releases it when the process ends,
/// however it ends.
pub(crate) async fn inhibit(
    conn: &Connection,
    what: &str,
    who: &str,
    why: &str,
    mode: &str,
) -> Result<OwnedFd, Fault> {
    let doing = format!("calling {MANAGER}.Inhibit for {what} in mode {mode}");
    let reply = conn
        .call_method(
            Some(BUS_NAME),
            MANAGER_PATH,
            Some(MANAGER),
            "Inhibit",
            &(what, who, why, mode),
        )
        .await
        .map_err(|e| dbus::fault_of_zbus(&e, &doing))?;
    reply
        .body()
        .deserialize::<zbus::OwnedFd>()
        .map(OwnedFd::from)
        .map_err(|e| Fault::failed(format!("{doing}: Its reply held no descriptor: {e}")))
}

#[cfg(test)]
mod tests {
    use super::super::FaultKind;
    use super::*;

    fn display(id: &str, path: &str) -> Native {
        Native::List(vec![
            Native::Str(id.to_owned()),
            Native::Str(path.to_owned()),
        ])
    }

    #[test]
    fn a_users_display_session_is_the_path_its_display_property_names() {
        assert_eq!(
            display_session_of(&display("4", "/org/freedesktop/login1/session/_34")).unwrap(),
            "/org/freedesktop/login1/session/_34"
        );
    }

    #[test]
    fn a_user_with_no_graphical_session_has_no_display_session() {
        let none = display_session_of(&display("", "/")).unwrap_err();
        assert_eq!(none.kind, FaultKind::NotAvailable);
        assert!(none.message.contains("no display session"), "{none}");
    }

    #[test]
    fn a_display_property_of_another_shape_is_a_failure_and_names_what_came() {
        let odd = display_session_of(&Native::Str("4".to_owned())).unwrap_err();
        assert_eq!(odd.kind, FaultKind::Failed);
        assert!(odd.message.contains('4'), "{odd}");
    }

    #[test]
    fn how_a_session_was_found_has_a_word_of_its_own() {
        assert_eq!(FoundBy::CompositorPid.label(), "compositor_pid");
        assert_eq!(FoundBy::UserDisplay.label(), "display_session");
        assert_eq!(
            FoundBy::GraphicalOnSeat.label(),
            "graphical_session_on_seat"
        );
        assert_eq!(FoundBy::Pid.label(), "pid");
    }

    const GRAPHICAL: &str = "/org/freedesktop/login1/session/_31";
    const SSH: &str = "/org/freedesktop/login1/session/_37";

    fn text(value: &str) -> Native {
        Native::Str(value.to_owned())
    }

    /// The properties of a session as `GetAll` answers them, sorted by name:
    /// The shape `busctl introspect` shows on systemd 257.
    fn properties(id: &str, kind: &str, seat: (&str, &str), remote: bool) -> Vec<(String, Native)> {
        [
            ("Active", Native::Bool(true)),
            ("Class", text("user")),
            ("Id", text(id)),
            ("IdleHint", Native::Bool(false)),
            ("LockedHint", Native::Bool(false)),
            ("Remote", Native::Bool(remote)),
            ("Seat", Native::List(vec![text(seat.0), text(seat.1)])),
            ("State", text("active")),
            ("Type", text(kind)),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value))
        .collect()
    }

    /// The two sessions of the run of 2026-11-28: The graphical one on
    /// seat0 and the SSH login the instrument was started from.
    fn two_sessions() -> Vec<Candidate> {
        vec![
            Candidate {
                path: GRAPHICAL.to_owned(),
                named_by: vec!["User.Sessions"],
                described: Ok(Described::of(&properties(
                    "1",
                    "wayland",
                    ("seat0", "/org/freedesktop/login1/seat/seat0"),
                    false,
                ))),
            },
            Candidate {
                path: SSH.to_owned(),
                named_by: vec!["User.Sessions", BY_OWN_PID],
                described: Ok(Described::of(&properties("7", "tty", ("", "/"), true))),
            },
        ]
    }

    #[test]
    fn a_session_is_described_from_the_properties_logind_answers() {
        let sessions = two_sessions();
        let graphical = sessions[0].described.as_ref().unwrap();
        assert_eq!(graphical.id.as_deref(), Some("1"));
        assert_eq!(graphical.kind.as_deref(), Some("wayland"));
        assert_eq!(graphical.seat.as_deref(), Some("seat0"));
        assert_eq!(graphical.remote, Some(false));
        assert!(graphical.is_graphical_on_a_seat());
        let ssh = sessions[1].described.as_ref().unwrap();
        assert_eq!(ssh.seat.as_deref(), Some(""));
        assert_eq!(ssh.remote, Some(true));
        assert!(!ssh.is_graphical_on_a_seat());
        // A property that did not come is absent, never a default.
        assert_eq!(Described::of(&[]), Described::default());
    }

    #[test]
    fn a_users_sessions_are_the_paths_of_its_sessions_property_in_order() {
        let listed = Native::List(vec![
            Native::List(vec![text("7"), text(SSH)]),
            Native::List(vec![text("1"), text(GRAPHICAL)]),
        ]);
        assert_eq!(sessions_of_user(&listed).unwrap(), [SSH, GRAPHICAL]);
        assert_eq!(
            sessions_of_user(&Native::List(Vec::new())).unwrap(),
            Vec::<String>::new()
        );
        let odd = sessions_of_user(&Native::List(vec![text("7")])).unwrap_err();
        assert_eq!(odd.kind, FaultKind::Failed);
    }

    #[test]
    fn from_a_remote_shell_the_display_session_is_taken_and_never_the_shells_own() {
        let candidates = two_sessions();
        let of_user = vec![SSH.to_owned(), GRAPHICAL.to_owned()];

        // The compositor is in the session's scope: logind names it.
        let by_compositor = choose(
            &Named {
                by_compositor: Some(GRAPHICAL.to_owned()),
                user_display: Some(GRAPHICAL.to_owned()),
                of_user: of_user.clone(),
                by_own_pid: Some(SSH.to_owned()),
            },
            &candidates,
        )
        .unwrap();
        assert_eq!(by_compositor.path, GRAPHICAL);
        assert_eq!(by_compositor.found_by, FoundBy::CompositorPid);

        // The compositor was started by the user's service manager, or there
        // is no Wayland socket in the shell's environment.
        let by_display = choose(
            &Named {
                by_compositor: None,
                user_display: Some(GRAPHICAL.to_owned()),
                of_user: of_user.clone(),
                by_own_pid: Some(SSH.to_owned()),
            },
            &candidates,
        )
        .unwrap();
        assert_eq!(by_display.path, GRAPHICAL);
        assert_eq!(by_display.found_by, FoundBy::UserDisplay);

        // The user object names no display session.
        let by_seat = choose(
            &Named {
                by_compositor: None,
                user_display: None,
                of_user,
                by_own_pid: Some(SSH.to_owned()),
            },
            &candidates,
        )
        .unwrap();
        assert_eq!(by_seat.path, GRAPHICAL);
        assert_eq!(by_seat.found_by, FoundBy::GraphicalOnSeat);
        assert!(by_seat.because.contains("of 1 session(s)"), "{by_seat:?}");
    }

    #[test]
    fn the_instruments_own_session_is_the_last_resort_and_says_what_it_is() {
        let candidates = two_sessions();
        let own = choose(
            &Named {
                by_own_pid: Some(SSH.to_owned()),
                of_user: vec![SSH.to_owned()],
                ..Named::default()
            },
            &candidates,
        )
        .unwrap();
        assert_eq!((own.path.as_str(), own.found_by), (SSH, FoundBy::Pid));
        assert!(own.because.contains("need not be"), "{own:?}");
        assert_eq!(choose(&Named::default(), &candidates), None);
    }

    #[test]
    fn among_graphical_sessions_on_a_seat_the_active_one_is_taken() {
        let second = properties(
            "9",
            "x11",
            ("seat0", "/org/freedesktop/login1/seat/seat0"),
            false,
        );
        let mut candidates = two_sessions();
        if let Ok(first) = &mut candidates[0].described {
            first.active = Some(false);
        }
        let other = "/org/freedesktop/login1/session/_39";
        candidates.push(Candidate {
            path: other.to_owned(),
            named_by: vec!["User.Sessions"],
            described: Ok(Described::of(&second)),
        });
        let named = Named {
            of_user: vec![GRAPHICAL.to_owned(), SSH.to_owned(), other.to_owned()],
            ..Named::default()
        };
        let chosen = choose(&named, &candidates).unwrap();
        assert_eq!(chosen.path, other);
        assert!(chosen.because.contains("the active one of 2"), "{chosen:?}");

        // A greeter's session is on the seat and graphical, and is no user's.
        if let Ok(greeter) = &mut candidates[2].described {
            greeter.class = Some("greeter".to_owned());
        }
        assert_eq!(choose(&named, &candidates).unwrap().path, GRAPHICAL);
    }

    #[test]
    fn the_instruments_session_is_named_apart_only_when_it_is_another() {
        let candidates = two_sessions();
        let chosen = |path: &str| Chosen {
            path: path.to_owned(),
            found_by: FoundBy::UserDisplay,
            because: String::new(),
        };
        let remote = Sessions {
            display: Some(chosen(GRAPHICAL)),
            instrument: Some(SSH.to_owned()),
            candidates: candidates.clone(),
            asked: Vec::new(),
        };
        assert_eq!(
            remote.instrument_elsewhere().map(|c| c.path.as_str()),
            Some(SSH)
        );
        let local = Sessions {
            display: Some(chosen(GRAPHICAL)),
            instrument: Some(GRAPHICAL.to_owned()),
            candidates: candidates.clone(),
            asked: Vec::new(),
        };
        assert_eq!(local.instrument_elsewhere(), None);
        let in_none = Sessions {
            display: Some(chosen(GRAPHICAL)),
            instrument: None,
            candidates,
            asked: Vec::new(),
        };
        assert_eq!(in_none.instrument_elsewhere(), None);
    }
}
