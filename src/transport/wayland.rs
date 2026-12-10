//! The Wayland display: connect, read the registry, bind what a caller asks
//! for.
//!
//! Every Wayland client in the toolkit starts here, so "no display", "the
//! compositor does not advertise that interface" and "the connection broke"
//! are told apart in one place.

use std::ops::RangeInclusive;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::Serialize;
use wayland_client::backend::WaylandError;
use wayland_client::globals::{BindError, GlobalList, GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_callback::{self, WlCallback};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{
    ConnectError, Connection, Dispatch, DispatchError, EventQueue, Proxy, QueueHandle,
};

use super::{Fault, connection_peer, host, listening_socket};

/// One global as the compositor advertised it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Global {
    /// The compositor's numeric name for the global.
    pub name: u32,
    pub interface: String,
    pub version: u32,
}

/// A connection with its registry read and an event queue for the caller's
/// state type.
pub(crate) struct Session<State> {
    #[cfg_attr(
        not(any(
            feature = "capture",
            feature = "input",
            feature = "clipboard",
            feature = "outputs"
        )),
        expect(
            dead_code,
            reason = "only a client of a protocol binds a global and dispatches events; reading \
                      the registry needs neither"
        )
    )]
    pub conn: Connection,
    pub globals: GlobalList,
    pub queue: EventQueue<State>,
}

/// Connect to the display named by the environment and read its registry.
/// The compositor has [`ROUND_TRIP_WAIT`] to answer a first round trip.
pub(crate) fn connect<State>() -> Result<Session<State>, Fault>
where
    State: Dispatch<WlRegistry, GlobalListContents> + 'static,
{
    let conn = open_display()?;
    first_answer(&conn)?;
    let (globals, queue) = registry_queue_init::<State>(&conn)
        .map_err(|e| Fault::failed(format!("reading the Wayland registry: {e}")))?;
    Ok(Session {
        conn,
        globals,
        queue,
    })
}

fn open_display() -> Result<Connection, Fault> {
    Connection::connect_to_env().map_err(|e| match e {
        ConnectError::NoCompositor => Fault::not_available(
            "no Wayland display: WAYLAND_DISPLAY is unset or its socket could not be opened",
        ),
        other => Fault::failed(format!("connecting to the Wayland display: {other}")),
    })
}

impl<State> Session<State> {
    /// The globals in the order the compositor announced them.
    pub(crate) fn advertised(&self) -> Vec<Global> {
        self.globals.contents().with_list(|list| {
            list.iter()
                .map(|g| Global {
                    name: g.name,
                    interface: g.interface.clone(),
                    version: g.version,
                })
                .collect()
        })
    }

    /// Bind the one global of interface `I`, at the highest version in
    /// `versions` that the compositor offers.
    #[cfg_attr(
        not(any(
            feature = "capture",
            feature = "input",
            feature = "clipboard",
            feature = "outputs"
        )),
        expect(
            dead_code,
            reason = "only a client of a protocol binds a global and dispatches events; reading \
                      the registry needs neither"
        )
    )]
    pub(crate) fn bind<I, U>(&self, versions: RangeInclusive<u32>, udata: U) -> Result<I, Fault>
    where
        I: Proxy + 'static,
        U: Send + Sync + 'static,
        State: Dispatch<I, U> + 'static,
    {
        let interface = I::interface().name;
        self.globals
            .bind(&self.queue.handle(), versions.clone(), udata)
            .map_err(|e| match e {
                BindError::NotPresent => {
                    Fault::not_available(format!("the compositor does not advertise {interface}"))
                }
                BindError::UnsupportedVersion => Fault::not_available(format!(
                    "the compositor advertises {interface} below version {}",
                    versions.start()
                )),
            })
    }

    #[cfg_attr(
        not(any(
            feature = "capture",
            feature = "input",
            feature = "clipboard",
            feature = "outputs"
        )),
        expect(
            dead_code,
            reason = "only a client of a protocol binds a global and dispatches events; reading \
                      the registry needs neither"
        )
    )]
    pub(crate) fn handle(&self) -> QueueHandle<State> {
        self.queue.handle()
    }
}

/// A dispatch error as the fault of a connection that broke while events
/// were waited for.
fn broke(error: &dyn std::fmt::Display) -> Fault {
    Fault::failed(format!(
        "the Wayland connection while waiting for events: {error}"
    ))
}

/// Wait up to `wait` for the display or one of `also` to become readable,
/// read what the display sent, and dispatch what of it is for `queue`. The
/// answer is which of `also` are readable, in their order.
///
/// The read is the connection's, so events for another queue of it are read
/// here too and wait in that queue.
fn read_and_dispatch<State>(
    conn: &Connection,
    queue: &mut EventQueue<State>,
    state: &mut State,
    wait: Duration,
    also: &[std::os::fd::BorrowedFd<'_>],
) -> Result<Vec<bool>, DispatchError> {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    match conn.flush() {
        Ok(()) => {}
        Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
        Err(e) => return Err(e.into()),
    }
    // Events already read are dispatched before anything is waited for.
    queue.dispatch_pending(state)?;
    let mut readable = vec![false; also.len()];
    if let Some(guard) = conn.prepare_read() {
        let display = guard.connection_fd();
        let mut fds = vec![PollFd::new(&display, PollFlags::IN)];
        fds.extend(also.iter().map(|fd| PollFd::new(fd, PollFlags::IN)));
        let timeout = Timespec {
            tv_sec: i64::try_from(wait.as_secs()).unwrap_or(i64::MAX),
            tv_nsec: wait.subsec_nanos().into(),
        };
        let _ = poll(&mut fds, Some(&timeout));
        // A pipe whose writer is gone reports a hang-up, and the read
        // that follows is what sees the end of the data.
        let ready = PollFlags::IN | PollFlags::HUP | PollFlags::ERR;
        for (is_readable, fd) in readable.iter_mut().zip(&fds[1..]) {
            *is_readable = fd.revents().intersects(ready);
        }
        drop(fds);
        match guard.read() {
            Ok(_) => {}
            Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(e.into()),
        }
    }
    queue.dispatch_pending(state)?;
    Ok(readable)
}

#[cfg(any(
    feature = "capture",
    feature = "clipboard",
    feature = "outputs",
    feature = "input"
))]
impl<State> Session<State> {
    /// Wait up to `wait` for the display or one of `also` to become
    /// readable, read what the display sent, and dispatch it. The answer is
    /// which of `also` are readable, in their order.
    ///
    /// A client that reads something besides the display, as the pipe a
    /// selection's content arrives through, waits here, so that an event of
    /// the display is stamped when it arrives and not when a read is done.
    ///
    /// This blocks. Call it from a blocking task.
    pub(crate) fn dispatch_once(
        &mut self,
        state: &mut State,
        wait: Duration,
        also: &[std::os::fd::BorrowedFd<'_>],
    ) -> Result<Vec<bool>, Fault> {
        read_and_dispatch(&self.conn, &mut self.queue, state, wait, also).map_err(|e| broke(&e))
    }
}

/// How long the compositor is given to answer one round trip.
pub(crate) const ROUND_TRIP_WAIT: Duration = Duration::from_secs(10);

/// How long one look at the socket lasts inside a bounded round trip, which
/// is also how soon the end of its wait is noticed.
const ROUND_TRIP_POLL: Duration = Duration::from_millis(100);

/// How a round trip that was given a limit ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RoundTrip {
    /// The compositor answered the sync request, so every event it had sent
    /// before the answer has been dispatched.
    Answered,
    /// The limit ran out first. Whatever arrived until then was dispatched.
    Unanswered,
}

/// What the callback of a bounded round trip sets when its `done` arrives.
type SyncFlag = Arc<AtomicBool>;

/// The state of the queue the callback of a bounded round trip is put on.
/// The queue is the round trip's own, so no client's state has to handle a
/// callback for it, and a client that has callbacks of its own, as a window
/// has for its frames, keeps them apart from this one.
struct SyncProbe;

impl Dispatch<WlCallback, SyncFlag> for SyncProbe {
    fn event(
        _state: &mut Self,
        _proxy: &WlCallback,
        event: wl_callback::Event,
        done: &SyncFlag,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if matches!(event, wl_callback::Event::Done { .. }) {
            done.store(true, Ordering::Relaxed);
        }
    }
}

/// Take `step` after `step` until the flag is set or `over` says the wait
/// has ended. The flag is looked at first, so an answer that has arrived is
/// never reported as none.
fn await_sync(
    done: &AtomicBool,
    mut over: impl FnMut(Instant) -> bool,
    mut step: impl FnMut() -> Result<(), Fault>,
) -> Result<RoundTrip, Fault> {
    loop {
        if done.load(Ordering::Relaxed) {
            return Ok(RoundTrip::Answered);
        }
        if over(Instant::now()) {
            return Ok(RoundTrip::Unanswered);
        }
        step()?;
    }
}

/// The one bounded round trip every Wayland client here makes: Send
/// `wl_display.sync`, and read the display and dispatch `queue` until the
/// compositor answers or `over` says the wait has ended.
///
/// The library's own `roundtrip` blocks until the answer comes, however long
/// that is, so a compositor that stops answering holds its caller for good.
/// This one looks at the socket a tenth of a second at a time. The events
/// the compositor sent before its answer are dispatched before the answer is
/// seen, as with the library's.
fn sync_until<State>(
    conn: &Connection,
    queue: &mut EventQueue<State>,
    state: &mut State,
    over: impl FnMut(Instant) -> bool,
    broken: impl Fn(&DispatchError) -> Fault,
) -> Result<RoundTrip, Fault> {
    let mut probe = conn.new_event_queue::<SyncProbe>();
    let done = SyncFlag::default();
    let _callback = conn.display().sync(&probe.handle(), Arc::clone(&done));
    await_sync(&done, over, || {
        read_and_dispatch(conn, queue, state, ROUND_TRIP_POLL, &[]).map_err(|e| broken(&e))?;
        probe
            .dispatch_pending(&mut SyncProbe)
            .map(|_| ())
            .map_err(|e| broken(&e))
    })
}

/// One bounded round trip on a connection that has no object yet. It is made
/// ahead of the registry read, whose own round trip is inside the library
/// and cannot be given a limit: A compositor that accepts the connection and
/// answers nothing is reported here as timed out. One that answers this and
/// then stops before it has answered the registry read still holds the
/// caller, until the command's own limit ends it.
fn first_answer(conn: &Connection) -> Result<(), Fault> {
    let mut nothing = conn.new_event_queue::<SyncProbe>();
    let deadline = Instant::now() + ROUND_TRIP_WAIT;
    let trip = sync_until(
        conn,
        &mut nothing,
        &mut SyncProbe,
        |now| now >= deadline,
        |e| broke(e),
    )?;
    first_answer_outcome(trip)
}

fn first_answer_outcome(trip: RoundTrip) -> Result<(), Fault> {
    match trip {
        RoundTrip::Answered => Ok(()),
        RoundTrip::Unanswered => Err(Fault::timed_out(format!(
            "the compositor accepted the connection and did not answer a round trip within {} \
             seconds",
            ROUND_TRIP_WAIT.as_secs()
        ))),
    }
}

#[cfg(feature = "outputs")]
impl<State> Session<State> {
    /// A round trip that ends when `over` says so, for a caller that keeps a
    /// wait of its own. Every other caller uses `roundtrip_within`.
    ///
    /// This blocks. Call it from a blocking task.
    pub(crate) fn roundtrip_until(
        &mut self,
        state: &mut State,
        over: impl FnMut(Instant) -> bool,
    ) -> Result<RoundTrip, Fault> {
        sync_until(&self.conn, &mut self.queue, state, over, |e| broke(e))
    }
}

/// The round trip a client makes inside [`ROUND_TRIP_WAIT`], and what one
/// that was not answered is: A typed outcome, a timeout and a record.
#[cfg(any(
    feature = "capture",
    feature = "input",
    feature = "clipboard",
    feature = "outputs"
))]
pub(crate) mod round_trip {
    use std::time::{Duration, Instant};

    use wayland_client::DispatchError;

    use super::{ROUND_TRIP_WAIT, RoundTrip, Session, sync_until};
    use crate::fault::Fault;
    use crate::record::{Kind, Native, Record};

    /// The member under which a round trip the compositor did not answer is
    /// recorded, by every mechanism that makes one.
    pub(crate) const ROUND_TRIP_UNANSWERED: &str = "round_trip_unanswered";

    /// Why the wait for a round trip's answer ended without one.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum EndedBy {
        /// The time the compositor has for an answer ran out.
        OutOfTime,
        /// The command was ended from outside while the answer was awaited.
        CommandEnded,
    }

    impl EndedBy {
        fn label(self) -> &'static str {
            match self {
                Self::OutOfTime => "out_of_time",
                Self::CommandEnded => "command_ended",
            }
        }
    }

    /// A round trip the compositor did not answer: What it was made for, why
    /// the wait ended and how long the wait was. Whatever the compositor had
    /// sent until then was dispatched, and nothing says it sent all of it.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Unanswered {
        /// What the round trip was to bring, as a phrase that follows "the
        /// round trip for".
        pub purpose: &'static str,
        pub ended_by: EndedBy,
        pub wait: Duration,
    }

    impl Unanswered {
        /// Either way it is a time that ran out, and nothing the compositor
        /// said.
        pub(crate) fn fault(&self) -> Fault {
            Fault::timed_out(match self.ended_by {
                EndedBy::OutOfTime => format!(
                    "the compositor did not answer the round trip for {} within {} seconds",
                    self.purpose,
                    self.wait.as_secs()
                ),
                EndedBy::CommandEnded => format!(
                    "the compositor had not answered the round trip for {} when the command \
                     was ended",
                    self.purpose
                ),
            })
        }

        /// The record of it, in the mechanism of the client that made the
        /// round trip.
        pub(crate) fn record(
            &self,
            mechanism: (&'static str, &'static str),
            arrival_ns: u64,
        ) -> Record {
            Record::observed_at(
                mechanism,
                ROUND_TRIP_UNANSWERED,
                Kind::Event,
                Native::Map(vec![
                    ("purpose".to_owned(), Native::Str(self.purpose.to_owned())),
                    (
                        "ended_by".to_owned(),
                        Native::Str(self.ended_by.label().to_owned()),
                    ),
                    (
                        "wait_ms".to_owned(),
                        Native::U64(u64::try_from(self.wait.as_millis()).unwrap_or(u64::MAX)),
                    ),
                ]),
                arrival_ns,
            )
        }
    }

    /// Whether a wait of `wait` that began at `began` is over at `now`, and
    /// why. A command that was ended ends the wait at once: It has only a
    /// short time left in which to hand back what it recorded.
    fn wait_over(
        began: Instant,
        now: Instant,
        wait: Duration,
        command_ended: bool,
    ) -> Option<EndedBy> {
        if command_ended {
            Some(EndedBy::CommandEnded)
        } else if now.saturating_duration_since(began) >= wait {
            Some(EndedBy::OutOfTime)
        } else {
            None
        }
    }

    /// A round trip is unanswered only when the wait ended with no answer.
    /// An answer that arrived as the wait ended is an answer.
    fn unanswered(
        trip: RoundTrip,
        ended: Option<EndedBy>,
        purpose: &'static str,
        wait: Duration,
    ) -> Option<Unanswered> {
        match (trip, ended) {
            (RoundTrip::Unanswered, Some(ended_by)) => Some(Unanswered {
                purpose,
                ended_by,
                wait,
            }),
            _ => None,
        }
    }

    impl<State> Session<State> {
        /// A round trip inside [`ROUND_TRIP_WAIT`], which also ends when
        /// `command_ended` says the command was ended from outside. `None`
        /// is an answer; `Some` is the round trip nobody answered, for the
        /// caller to record and to report as a timeout.
        ///
        /// This blocks. Call it from a blocking task.
        pub(crate) fn roundtrip_within(
            &mut self,
            state: &mut State,
            purpose: &'static str,
            command_ended: impl Fn() -> bool,
        ) -> Result<Option<Unanswered>, Fault> {
            self.roundtrip_within_or(state, purpose, command_ended, |e| {
                Fault::failed(format!("the Wayland display: {e}"))
            })
        }

        /// The same, for a caller that reads a refusal out of the error a
        /// broken round trip ends with.
        pub(crate) fn roundtrip_within_or(
            &mut self,
            state: &mut State,
            purpose: &'static str,
            command_ended: impl Fn() -> bool,
            broken: impl Fn(&DispatchError) -> Fault,
        ) -> Result<Option<Unanswered>, Fault> {
            let began = Instant::now();
            let mut ended = None;
            let trip = sync_until(
                &self.conn,
                &mut self.queue,
                state,
                |now| {
                    ended = wait_over(began, now, ROUND_TRIP_WAIT, command_ended());
                    ended.is_some()
                },
                broken,
            )?;
            Ok(unanswered(trip, ended, purpose, ROUND_TRIP_WAIT))
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::fault::FaultKind;

        const WAIT: Duration = Duration::from_secs(10);

        #[test]
        fn a_wait_ends_when_its_time_is_up_or_the_command_is_ended() {
            let began = Instant::now();
            assert_eq!(wait_over(began, began, WAIT, false), None);
            assert_eq!(
                wait_over(began, began + Duration::from_millis(9_999), WAIT, false),
                None
            );
            assert_eq!(
                wait_over(began, began + WAIT, WAIT, false),
                Some(EndedBy::OutOfTime)
            );
            // A command that was ended ends the wait at once, and is named
            // as the reason also when the time is up as well.
            assert_eq!(
                wait_over(began, began, WAIT, true),
                Some(EndedBy::CommandEnded)
            );
            assert_eq!(
                wait_over(began, began + WAIT * 2, WAIT, true),
                Some(EndedBy::CommandEnded)
            );
        }

        #[test]
        fn an_answer_that_came_as_the_wait_ended_is_an_answer() {
            assert_eq!(
                unanswered(
                    RoundTrip::Answered,
                    Some(EndedBy::OutOfTime),
                    "the names",
                    WAIT
                ),
                None
            );
            assert_eq!(
                unanswered(RoundTrip::Answered, None, "the names", WAIT),
                None
            );
            assert_eq!(
                unanswered(
                    RoundTrip::Unanswered,
                    Some(EndedBy::CommandEnded),
                    "the names",
                    WAIT
                ),
                Some(Unanswered {
                    purpose: "the names",
                    ended_by: EndedBy::CommandEnded,
                    wait: WAIT,
                })
            );
        }

        #[test]
        fn a_round_trip_nobody_answered_is_a_timeout_that_names_what_it_was_for() {
            let out_of_time = Unanswered {
                purpose: "the state of each output",
                ended_by: EndedBy::OutOfTime,
                wait: WAIT,
            };
            let fault = out_of_time.fault();
            assert_eq!(fault.kind, FaultKind::TimedOut);
            assert_eq!(
                fault.message,
                "the compositor did not answer the round trip for the state of each output \
                 within 10 seconds"
            );
            let ended = Unanswered {
                ended_by: EndedBy::CommandEnded,
                ..out_of_time
            }
            .fault();
            assert_eq!(ended.kind, FaultKind::TimedOut);
            assert_eq!(
                ended.message,
                "the compositor had not answered the round trip for the state of each output \
                 when the command was ended"
            );
        }

        #[test]
        fn a_round_trip_nobody_answered_is_a_record_of_the_client_that_made_it() {
            let record = Unanswered {
                purpose: "the window's first configure",
                ended_by: EndedBy::CommandEnded,
                wait: WAIT,
            }
            .record(("input-witness", "input.witness"), 42);
            assert_eq!(record.member, "round_trip_unanswered");
            assert_eq!(record.mechanism_id, "input-witness");
            assert!(matches!(record.kind, Kind::Event));
            assert_eq!(record.instrument_arrival_ns, 42);
            assert_eq!(
                record.field("purpose").and_then(Native::as_str),
                Some("the window's first configure")
            );
            assert_eq!(
                record.field("ended_by").and_then(Native::as_str),
                Some("command_ended")
            );
            assert_eq!(
                record.field("wait_ms").and_then(Native::as_u64),
                Some(10_000)
            );
        }
    }
}

#[cfg(any(feature = "capture", feature = "input"))]
impl<State> Session<State> {
    /// Dispatch events until `done` says so or the deadline passes. The
    /// socket is polled a second at a time, so that a compositor that sends
    /// nothing cannot hold the caller past the deadline.
    ///
    /// This blocks. Call it from a blocking task.
    pub(crate) fn dispatch_until(
        &mut self,
        state: &mut State,
        deadline: Instant,
        done: impl Fn(&State) -> bool,
    ) -> Result<(), Fault> {
        while !done(state) && Instant::now() < deadline {
            // A handler may have answered an event with a request (a pong, an
            // acknowledged configure, a commit), and the compositor acts on
            // it only once it is written.
            match self.conn.flush() {
                Ok(()) => {}
                Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(broke(&e)),
            }
            if let Some(guard) = self.queue.prepare_read() {
                let fd = guard.connection_fd();
                let mut poll_fd = [rustix::event::PollFd::new(
                    &fd,
                    rustix::event::PollFlags::IN,
                )];
                let timeout = rustix::event::Timespec {
                    tv_sec: 1,
                    tv_nsec: 0,
                };
                let _ = rustix::event::poll(&mut poll_fd, Some(&timeout));
                match guard.read() {
                    Ok(_) => {}
                    Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(e) => return Err(broke(&e)),
                }
            }
            self.queue.dispatch_pending(state).map_err(|e| broke(&e))?;
        }
        Ok(())
    }
}

/// Read the registry and nothing else.
///
/// This blocks on the display socket. Call it from a blocking task.
pub(crate) fn enumerate_globals() -> Result<Vec<Global>, Fault> {
    let session = connect::<RegistryOnly>()?;
    Ok(session.advertised())
}

/// The state of a client that only wants the registry: it has no objects of
/// its own, so no event needs handling beyond what the global list does.
struct RegistryOnly;

impl Dispatch<WlRegistry, GlobalListContents> for RegistryOnly {
    fn event(
        _state: &mut Self,
        _proxy: &WlRegistry,
        _event: wl_registry::Event,
        _data: &GlobalListContents,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

/// The display socket the environment names, whether or not it exists.
///
/// `WAYLAND_DISPLAY` is a name under `XDG_RUNTIME_DIR` or an absolute path;
/// joining handles both, because joining an absolute path replaces the base.
pub(crate) fn socket_path() -> Option<PathBuf> {
    let display = std::env::var_os("WAYLAND_DISPLAY")?;
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default();
    Some(PathBuf::from(runtime_dir).join(display))
}

/// The process on the other end of the display socket, from the kernel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SocketPeer {
    pub pid: i32,
    pub uid: u32,
}

/// Ask the kernel which process listens on the display socket.
///
/// `SO_PEERCRED` on a connected Unix socket gives the credentials of the
/// process that set the socket listening. For a Wayland display that is the
/// compositor, or the wrapper that made the socket for it (`KWin`'s
/// `kwin_wayland_wrapper`). That is an observation, where a desktop name in
/// an environment variable is only what the session was told to call itself.
/// [`compositor_by_connection`] finds the process that answers.
pub(crate) fn socket_peer() -> Result<SocketPeer, Fault> {
    let path = socket_path()
        .ok_or_else(|| Fault::not_available("no Wayland display: WAYLAND_DISPLAY is not set"))?;
    let stream = UnixStream::connect(&path).map_err(|e| {
        Fault::not_available(format!(
            "the Wayland socket {} could not be opened: {e}",
            path.display()
        ))
    })?;
    let credentials = rustix::net::sockopt::socket_peercred(&stream)
        .map_err(|e| Fault::failed(format!("reading SO_PEERCRED of {}: {e}", path.display())))?;
    Ok(SocketPeer {
        pid: credentials.pid.as_raw_nonzero().get(),
        uid: credentials.uid.as_raw(),
    })
}

/// The process that made the display socket and the one that holds the
/// server end of a connection of the instrument's own, both from the kernel
/// (see [`connection_peer`]), and the holders of the listening socket bound
/// to the path [`socket_path`] gives (see [`listening_socket`]). The server
/// end exists once the compositor has
/// accepted the connection, so the lookup is made after the compositor has
/// answered a first round trip, and while the connection is open. A
/// compositor that did not answer still has the socket's creator read.
///
/// This blocks on the display socket and reads `/proc`. Call it once.
pub(crate) fn compositor_by_connection() -> Result<connection_peer::Found, Fault> {
    // The library connects on a descriptor this variable names before it
    // looks at a path, and then takes the variable away.
    let handed_over = std::env::var_os("WAYLAND_SOCKET").is_some();
    let conn = open_display()?;
    let answered = first_answer(&conn);
    let backend = conn.backend();
    let fd = backend.poll_fd();
    let creator = rustix::net::sockopt::socket_peercred(fd)
        .map_err(|e| {
            Fault::failed(format!(
                "reading SO_PEERCRED of the Wayland connection: {e}"
            ))
        })
        .map(|credentials| {
            let pid = credentials.pid.as_raw_nonzero().get();
            connection_peer::Creator {
                pid,
                uid: credentials.uid.as_raw(),
                comm: host::process_name(pid),
            }
        });
    let peer = match answered {
        Ok(()) => connection_peer::search(fd),
        Err(fault) => Err(Fault {
            message: format!(
                "the server end of the connection was not looked for: {}",
                fault.message
            ),
            ..fault
        }),
    };
    let listening = if handed_over {
        Err(Fault::not_available(
            "the connection was made on the descriptor WAYLAND_SOCKET named, which says nothing \
             of the path the listening socket is bound to",
        ))
    } else {
        socket_path()
            .ok_or_else(|| Fault::not_available("no Wayland display: WAYLAND_DISPLAY is not set"))
            .and_then(|path| listening_socket::search(&path))
    };
    Ok(connection_peer::Found {
        creator,
        peer,
        listening,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fault::FaultKind;

    #[test]
    fn a_round_trip_nobody_answers_ends_when_its_wait_does() {
        // A compositor that never answers: Every step returns with nothing.
        let done = AtomicBool::new(false);
        let deadline = Instant::now() + Duration::from_millis(30);
        let mut steps = 0;
        let ended = await_sync(
            &done,
            |now| now >= deadline,
            || {
                steps += 1;
                std::thread::sleep(Duration::from_millis(5));
                Ok(())
            },
        );
        assert_eq!(ended.unwrap(), RoundTrip::Unanswered);
        assert!(steps >= 1, "{steps}");
        assert!(Instant::now() < deadline + Duration::from_secs(2));
    }

    #[test]
    fn an_answer_ends_the_round_trip_and_is_seen_before_the_wait_is_asked() {
        let done = AtomicBool::new(false);
        let mut steps = 0;
        let ended = await_sync(
            &done,
            |_| false,
            || {
                steps += 1;
                if steps == 3 {
                    done.store(true, Ordering::Relaxed);
                }
                Ok(())
            },
        );
        assert_eq!(ended.unwrap(), RoundTrip::Answered);
        assert_eq!(steps, 3);

        // An answer that is already there counts, also when the wait is over.
        let ended = await_sync(&done, |_| true, || panic!("no step is taken"));
        assert_eq!(ended.unwrap(), RoundTrip::Answered);
    }

    #[test]
    fn a_connection_that_breaks_during_a_round_trip_is_its_own_fault() {
        let done = AtomicBool::new(false);
        let ended = await_sync(
            &done,
            |_| false,
            || {
                Err(Fault::failed(
                    "the Wayland connection while waiting for events: gone",
                ))
            },
        );
        assert_eq!(ended.unwrap_err().kind, FaultKind::Failed);
    }

    /// A client connection whose other end the test holds, standing in for
    /// a compositor.
    fn connection_and_far_end() -> (Connection, UnixStream) {
        let (near, far) = UnixStream::pair().unwrap();
        (Connection::from_socket(near).unwrap(), far)
    }

    /// The state of a queue with one callback of its own on it.
    struct OwnCallback {
        done: bool,
    }

    impl Dispatch<WlCallback, ()> for OwnCallback {
        fn event(
            state: &mut Self,
            _proxy: &WlCallback,
            _event: wl_callback::Event,
            _data: &(),
            _conn: &Connection,
            _qh: &QueueHandle<Self>,
        ) {
            state.done = true;
        }
    }

    /// `wl_callback.done` for the object `id`, as it is on the wire.
    fn done_event(id: u32) -> Vec<u8> {
        [id, 12 << 16, 0]
            .iter()
            .flat_map(|word| word.to_ne_bytes())
            .collect()
    }

    #[test]
    fn a_round_trip_on_a_socket_ends_with_the_answer_and_what_came_before_it_dispatched() {
        use std::io::{Read, Write};

        let (conn, mut far) = connection_and_far_end();
        let mut queue = conn.new_event_queue::<OwnCallback>();
        let mut state = OwnCallback { done: false };
        // The client's own callback is object 2, and the round trip's is 3.
        let _own = conn.display().sync(&queue.handle(), ());
        let compositor = std::thread::spawn(move || {
            // Two sync requests of twelve bytes each, answered in order.
            let mut requests = [0u8; 24];
            far.read_exact(&mut requests).unwrap();
            far.write_all(&done_event(2)).unwrap();
            far.write_all(&done_event(3)).unwrap();
            far
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        let trip = sync_until(
            &conn,
            &mut queue,
            &mut state,
            |now| now >= deadline,
            |e| broke(e),
        );
        assert_eq!(trip.unwrap(), RoundTrip::Answered);
        assert!(
            state.done,
            "the event sent before the answer was dispatched"
        );
        drop(compositor.join().unwrap());
    }

    #[test]
    fn a_round_trip_on_a_socket_nobody_answers_ends_at_its_limit() {
        let (conn, far) = connection_and_far_end();
        let mut queue = conn.new_event_queue::<SyncProbe>();
        let began = Instant::now();
        let deadline = began + Duration::from_millis(250);
        let trip = sync_until(
            &conn,
            &mut queue,
            &mut SyncProbe,
            |now| now >= deadline,
            |e| broke(e),
        );
        assert_eq!(trip.unwrap(), RoundTrip::Unanswered);
        assert!(began.elapsed() < Duration::from_secs(5));
        drop(far);
    }

    #[test]
    fn a_compositor_that_went_away_ends_the_round_trip_as_a_failure_and_not_at_the_limit() {
        let (conn, far) = connection_and_far_end();
        drop(far);
        let mut queue = conn.new_event_queue::<SyncProbe>();
        let began = Instant::now();
        let deadline = began + Duration::from_secs(5);
        let trip = sync_until(
            &conn,
            &mut queue,
            &mut SyncProbe,
            |now| now >= deadline,
            |e| broke(e),
        );
        assert_eq!(trip.unwrap_err().kind, FaultKind::Failed);
        assert!(began.elapsed() < Duration::from_secs(4));
    }

    #[test]
    fn a_compositor_that_answers_nothing_after_the_connection_is_a_timeout() {
        assert!(first_answer_outcome(RoundTrip::Answered).is_ok());
        let fault = first_answer_outcome(RoundTrip::Unanswered).unwrap_err();
        assert_eq!(fault.kind, FaultKind::TimedOut);
        assert_eq!(
            fault.message,
            "the compositor accepted the connection and did not answer a round trip within 10 \
             seconds"
        );
    }
}
