//! What the three command lines have in common: the global flags, the help
//! command, and how a finished command becomes an exit code.

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::Result;
use serde::Serialize;

use crate::capture::CutShortBy;
use crate::fault::{Fault, FaultKind};
use crate::report::{self, JunitReport};
use crate::timing::{self, HumanWait};

/// Flags every tool accepts, before or after the command.
#[derive(clap::Args, Debug)]
pub(crate) struct GlobalFlags {
    /// Enable verbose output
    #[arg(global = true, short, long)]
    pub verbose: bool,

    /// Output JSON instead of human-readable text
    #[arg(global = true, long)]
    pub json: bool,

    /// Limit on the command's working time in seconds, not counting a wait for a permission dialog or a --duration window (0 = no limit)
    #[arg(global = true, long, default_value_t = 30)]
    pub timeout: u64,

    #[arg(
        global = true,
        long,
        help = "Write a JUnit XML test report after execution"
    )]
    pub junit: Option<String>,

    /// Beside the readings at the start and at the end, read the machine's state this often while a command records for a window (as 1s or 500ms; 100ms at least)
    #[arg(global = true, long, value_name = "DURATION", value_parser = parse_machine_interval)]
    pub machine_every: Option<Duration>,
}

/// The shortest interval the machine's state is read at. A reading opens
/// five files of `/proc`, which is work on the machine that is measured.
const MACHINE_INTERVAL_LEAST: Duration = Duration::from_millis(100);

fn parse_machine_interval(text: &str) -> Result<Duration, String> {
    let every = timing::parse_span(text)?;
    if every < MACHINE_INTERVAL_LEAST {
        return Err(format!(
            "`{text}` is shorter than {} ms, the shortest interval the machine's state is read at",
            MACHINE_INTERVAL_LEAST.as_millis()
        ));
    }
    Ok(every)
}

/// What a command records of the machine beside its work, as the `--help`
/// of the two tools that take captures states it.
pub(crate) const MACHINE_STATE_HELP: &str = "THE MACHINE DURING A RUN:
  A command that records for a window, makes a long run with --soak or drives
  the machine records the machine's state when it starts and when it ends, as
  machine_state records in the capture: The processors, load averages and
  memory /proc lists, each `dsido load` and idle inhibitor of this toolkit
  that was running, the first line of /proc/stat (the time all processors
  spent in each state, with the time stolen from a virtual machine), and the
  processor time in user and in system mode of the compositor's process,
  from its /proc/<pid>/stat. That process is found once when the command
  starts, and never by a name: It is the one that holds the server end of a
  Wayland connection of the instrument's own, which the kernel's socket
  diagnostics and /proc/<pid>/fd show. Where no one holder is found (the
  kernel's unix_diag is not already loaded, or no holder could be read, or
  several hold it), it is the holder of the listening Wayland socket, which
  /proc/net/unix and /proc/<pid>/fd show and which loads nothing; of a
  wrapper that made the socket and a child of it that both hold it, the
  child. Where neither is found, it is the process that made the socket
  (SO_PEERCRED), which on a desktop whose socket a wrapper makes is the
  wrapper. The record says how and why, and holds every process. The times are
  counters in the kernel's clock ticks with the tick rate beside them, and
  nothing is subtracted or converted in the capture; `dsitell timing` gives
  what was spent between the first reading and the last. --machine-every
  adds a reading at that interval. What could not be read is recorded as not
  read, with the reason. `observe` and `check`, which read once, record none.

";

/// The machine's state in one line, for the foot of `<bin> help`.
pub(crate) const MACHINE_STATE_LINE: &str = "Such a command also records the machine's state \
     when it starts and when it ends (machine_state), and with --machine-every between: The \
     load, the kernel's processor times with steal, and the processor time of the compositor's \
     process.\n";

/// The time limits, as every tool's `--help` states them.
pub(crate) const TIME_LIMITS_HELP: &str = "TIME LIMITS:
  --timeout bounds the command's working time (default 30 seconds, 0 for none).
  It does not count the window a command was asked to keep open with
  --duration, nor a wait for a permission dialog, which a command that opens
  one bounds with its own --dialog-timeout. A command that the limit, Ctrl-C
  or a termination signal ends while it records writes the capture of what it
  had, with the dissector marked cut_short_by.

";

/// What a command records of the display session beside its work, as the
/// `--help` of the two tools that take captures states it.
pub(crate) const SESSION_WATCH_HELP: &str = "THE SESSION DURING A RUN:
  A command that records for a window, makes a long run with --soak or drives
  the machine has the display session followed meanwhile: logind's
  LockedHint, IdleHint, Active and State as they were at the start and at the
  end, each change between, the Lock and Unlock signals, and the outputs'
  power where the compositor advertises wlr-output-power-management (not read
  otherwise, and the capture says so). They are session-state records in the
  capture, and `dsitell` sets a stall and a rate that fell against them. The
  display session is the one the compositor runs in, looked for in this
  order: The session logind names for the process on the other end of the
  Wayland socket (GetSessionByPID), the Display session of the user's object,
  a session of the user on a seat with the type wayland or x11 and the class
  user, and last the session of the command's own process. The capture says
  which found it, why, and every session that was a candidate. A command
  started from a remote shell is in another session than the display's: That
  session is then read at the start and at the end and recorded as
  instrument_session, and is not followed. Nothing is called that changes a
  session. `observe` and `check`, which read once, follow none.

";

/// The session watch in one line, for the foot of `<bin> help`.
pub(crate) const SESSION_WATCH_LINE: &str = "A command that records for a window, makes a long \
     run or drives the machine also records the display session meanwhile (session-state), \
     the one the compositor runs in, also when the command was started from a remote shell: \
     Locked, idle and active as logind says them, and the outputs' power where it can be read.\n";

/// The exit codes, as every tool's `--help` states them.
pub(crate) const EXIT_CODES_HELP: &str = "EXIT CODES:
  0  the command ran
  1  the command failed
  2  a time limit ran out, or the command line could not be parsed
  With --json, a failure also prints {\"error\": {\"kind\", \"message\"}} on
  standard output. The kind is not_available, refused, failed or timed_out.
  An error a D-Bus peer answered with is there too, as \"bus_error\" with its
  name and message.
  130, 143  an interrupt (Ctrl-C) or a termination signal ended a command that
     was recording. Its capture is written first, marked as cut short
  141  the reader of standard output closed the pipe, as `| head` does

";

/// The exit codes in one line, for the foot of `<bin> help`.
pub(crate) const EXIT_CODES_LINE: &str =
    "Exit codes: 0 the command ran, 1 it failed, 2 a time limit ran out or bad command line\n";

/// Tracing goes to standard error. In JSON mode only errors are logged, so
/// nothing but the document reaches a reader that captures both streams.
pub(crate) fn init_tracing(flags: &GlobalFlags) {
    let filter = if flags.json {
        "error"
    } else if flags.verbose {
        "debug"
    } else {
        "info"
    };
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();
}

/// The limit on waiting for a permission dialog, for the commands that open
/// one. It is separate from `--timeout` because it measures a person.
#[cfg(any(feature = "eis", feature = "capture"))]
#[derive(clap::Args, Debug, Clone)]
pub(crate) struct DialogArgs {
    /// Longest wait for the permission dialog to be answered, in seconds (0 = no limit)
    #[arg(long, default_value_t = 120)]
    pub dialog_timeout: u64,
}

#[cfg(any(feature = "eis", feature = "capture"))]
impl DialogArgs {
    /// `json` is whether the command prints a document: The notice about the
    /// dialog is then left out, as everything else on standard error is.
    pub(crate) fn wait(
        &self,
        person: &std::sync::Arc<HumanWait>,
        json: bool,
    ) -> crate::transport::portal_session::DialogWait {
        crate::transport::portal_session::DialogWait {
            limit: (self.dialog_timeout > 0).then(|| Duration::from_secs(self.dialog_timeout)),
            person: std::sync::Arc::clone(person),
            tell_person: !json,
        }
    }
}

/// How long a portal session's permission is asked to be kept.
#[cfg(any(feature = "eis", feature = "capture"))]
#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum PersistChoice {
    /// Not at all: The session is opened the way a first-time caller opens it
    #[default]
    None,
    /// For as long as the program that asked is running
    Transient,
    /// Until a person revokes it
    Permanent,
}

/// Persistence of a portal session, for the commands that open one: Whether
/// to ask for a restore token, and the file one is read from and kept in.
#[cfg(any(feature = "eis", feature = "capture"))]
#[derive(clap::Args, Debug, Clone, Default)]
pub(crate) struct PersistArgs {
    /// Portal session: Ask the portal to keep the permission, which has it issue a restore token (needs --restore-token)
    #[arg(long, value_enum, default_value_t, value_name = "MODE")]
    pub persist: PersistChoice,

    /// Portal session: The file a restore token is read from and sent when it holds one, and a token the portal issues is written to (mode 0600)
    #[arg(long, value_name = "FILE")]
    pub restore_token: Option<std::path::PathBuf>,
}

#[cfg(any(feature = "eis", feature = "capture"))]
impl PersistArgs {
    /// Whether the line named either flag.
    #[cfg(feature = "capture")]
    pub(crate) fn given(&self) -> bool {
        self.persist != PersistChoice::None || self.restore_token.is_some()
    }

    /// What the session is to ask, with the token read from its file. A
    /// line that could keep or send nothing is refused with why, before
    /// anything is opened.
    pub(crate) fn persistence(
        &self,
    ) -> Result<crate::transport::restore_token::Persistence, String> {
        use crate::transport::restore_token::{self, Persistence};

        let mode = match self.persist {
            PersistChoice::None => restore_token::DO_NOT_PERSIST,
            PersistChoice::Transient => restore_token::WHILE_RUNNING,
            PersistChoice::Permanent => restore_token::UNTIL_REVOKED,
        };
        let Some(file) = &self.restore_token else {
            if mode != restore_token::DO_NOT_PERSIST {
                return Err(
                    "--persist asks the portal for a restore token, and no file was named to keep \
                     it in: Give --restore-token <file>. A capture never holds a token's text"
                        .to_owned(),
                );
            }
            return Ok(Persistence::none());
        };
        let token = restore_token::read(file).map_err(|fault| fault.message)?;
        if token.is_none() && mode == restore_token::DO_NOT_PERSIST {
            return Err(format!(
                "--restore-token {} holds no token to send, and without --persist transient or \
                 --persist permanent the portal issues none to keep there",
                file.display()
            ));
        }
        Ok(Persistence {
            mode,
            token,
            file: Some(file.clone()),
        })
    }

    /// The same, for a command: A line that is refused ends the program as a
    /// usage error.
    pub(crate) fn persistence_or_exit(&self) -> crate::transport::restore_token::Persistence {
        match self.persistence() {
            Ok(persistence) => persistence,
            Err(why) => {
                clap::Error::raw(clap::error::ErrorKind::ValueValidation, format!("{why}\n")).exit()
            }
        }
    }
}

/// A command that has written its document and still ends as a failure: an
/// `observe` whose time ran out, with what finished in the capture.
///
/// In JSON mode the document is already on standard output, and a second one
/// after it would make the output unreadable as JSON, so no error object
/// follows. The fault decides the exit code and is said on standard error.
#[derive(Debug)]
pub(crate) struct ReportedShortfall(pub Fault);

impl std::fmt::Display for ReportedShortfall {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for ReportedShortfall {}

/// A command that a signal ended while it recorded. What it had is written,
/// marked as cut short, before this is returned, so no second document
/// follows. The exit code is the one a shell reports for a program the signal
/// ended: 128 plus the signal's number.
#[derive(Debug)]
pub(crate) struct Interrupted {
    pub by: CutShortBy,
    pub message: String,
}

impl Interrupted {
    fn exit_code(&self) -> i32 {
        match self.by {
            CutShortBy::Terminated => 128 + 15,
            // Only a signal makes an `Interrupted`; the others end a command
            // through its own verdict.
            CutShortBy::Interrupted
            | CutShortBy::CommandTimeLimit
            | CutShortBy::SizeCap
            | CutShortBy::WriteFailed
            | CutShortBy::UntilFile => 128 + 2,
        }
    }
}

impl std::fmt::Display for Interrupted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Interrupted {}

/// The window a command was asked to keep open, which is what `--duration`
/// names: The time a witness window records, a capture runs or a session
/// stays enabled.
///
/// Two things are kept here. The first is how long the command has spent
/// inside such a window, up to the length asked for, which is taken off its
/// working time: Recording for 75 seconds because 75 were asked for is not the
/// command being slow. The second is the request to end the window early,
/// which is how a command that the time limit or a signal ends still hands
/// back what it recorded.
#[derive(Debug, Default)]
pub(crate) struct RequestedWindow {
    /// Total of the windows that have closed.
    finished_ns: AtomicU64,
    /// When the open window began, or zero when none is open.
    began_ns: AtomicU64,
    /// The length asked for, of the open window.
    length_ns: AtomicU64,
    /// What asked for the window to end early: Zero for nothing.
    cut: AtomicU8,
    /// Where the records of a long run go while the window is open. With no
    /// stream open it takes nothing.
    spill: crate::spill::Spill,
    /// Whether the display session is followed while a
    /// dissector runs under this window. A program's command line asks for
    /// it; a window made for a test follows nothing.
    session_watched: std::sync::atomic::AtomicBool,
    /// Whether the machine's state is recorded at both ends of every capture
    /// taken under this window. A program's command line asks for it; a
    /// window made for a test records none beside its dissector.
    machine_read: std::sync::atomic::AtomicBool,
    /// How often the machine's state is read between the two ends, in
    /// nanoseconds, or zero for never.
    machine_every_ns: AtomicU64,
}

/// How often a window that is waiting looks whether it was cut short.
const CUT_RECHECK: Duration = Duration::from_millis(100);

impl RequestedWindow {
    /// Mark the start of a window of this length. It closes when the guard is
    /// dropped. Time past the length asked for is the command's own again.
    pub(crate) fn open(&self, length: Duration) -> WindowOpen<'_> {
        self.length_ns.store(limit_ns(length), Ordering::Relaxed);
        self.began_ns
            .store(timing::monotonic_now_ns().max(1), Ordering::Relaxed);
        WindowOpen { window: self }
    }

    fn spent_in_open_window(&self, now_ns: u64) -> u64 {
        let began = self.began_ns.load(Ordering::Relaxed);
        if began == 0 {
            return 0;
        }
        now_ns
            .saturating_sub(began)
            .min(self.length_ns.load(Ordering::Relaxed))
    }

    /// The time to leave out of a command's working time, as of `now_ns`.
    fn excluded_ns(&self, now_ns: u64) -> u64 {
        self.finished_ns.load(Ordering::Relaxed) + self.spent_in_open_window(now_ns)
    }

    /// Whether a window is open and has not yet run its length.
    fn in_progress(&self, now_ns: u64) -> bool {
        let began = self.began_ns.load(Ordering::Relaxed);
        began != 0 && now_ns.saturating_sub(began) < self.length_ns.load(Ordering::Relaxed)
    }

    /// Ask for the window to end now. The first request stands.
    pub(crate) fn cut_short(&self, by: CutShortBy) {
        let code = match by {
            CutShortBy::CommandTimeLimit => 1,
            CutShortBy::Interrupted => 2,
            CutShortBy::Terminated => 3,
            CutShortBy::SizeCap => 4,
            CutShortBy::WriteFailed => 5,
            CutShortBy::UntilFile => 6,
        };
        let _ = self
            .cut
            .compare_exchange(0, code, Ordering::Relaxed, Ordering::Relaxed);
    }

    /// What asked for the window to end early, when something did.
    pub(crate) fn cut(&self) -> Option<CutShortBy> {
        match self.cut.load(Ordering::Relaxed) {
            1 => Some(CutShortBy::CommandTimeLimit),
            2 => Some(CutShortBy::Interrupted),
            3 => Some(CutShortBy::Terminated),
            4 => Some(CutShortBy::SizeCap),
            5 => Some(CutShortBy::WriteFailed),
            6 => Some(CutShortBy::UntilFile),
            _ => None,
        }
    }

    pub(crate) fn is_cut(&self) -> bool {
        self.cut.load(Ordering::Relaxed) != 0
    }

    /// Have the display session followed beside every
    /// dissector that runs under this window.
    pub(crate) fn watch_session(&self) {
        self.session_watched.store(true, Ordering::Relaxed);
    }

    pub(crate) fn session_is_watched(&self) -> bool {
        self.session_watched.load(Ordering::Relaxed)
    }

    /// Have the machine's state recorded at the start and at the end of
    /// every capture taken under this window, and at `every` between when
    /// an interval was asked for.
    pub(crate) fn read_machine(&self, every: Option<Duration>) {
        self.machine_read.store(true, Ordering::Relaxed);
        self.machine_every_ns
            .store(every.map_or(0, limit_ns), Ordering::Relaxed);
    }

    pub(crate) fn machine_is_read(&self) -> bool {
        self.machine_read.load(Ordering::Relaxed)
    }

    /// The interval the machine's state is read at between the two ends,
    /// when one was asked for.
    pub(crate) fn machine_every(&self) -> Option<Duration> {
        match self.machine_every_ns.load(Ordering::Relaxed) {
            0 => None,
            every => Some(Duration::from_nanos(every)),
        }
    }

    /// The stream of a long run, for the command that opens and closes it.
    pub(crate) fn stream(&self) -> &crate::spill::Spill {
        &self.spill
    }

    /// Hand over what a dissector has recorded so far. A dissector that
    /// records for a window calls this at each turn of its loop, at a point
    /// where it no longer needs the records it holds. With no stream open
    /// nothing happens. With one open the records are written and leave
    /// memory, and a stream that is full or cannot be written ends the
    /// window as a signal would, so the dissector hands back and the capture
    /// is closed.
    pub(crate) fn spill(&self, records: &mut Vec<crate::record::Record>) {
        match self.spill.take(records) {
            Some(crate::spill::Full::SizeCap) => self.cut_short(CutShortBy::SizeCap),
            Some(crate::spill::Full::WriteFailed) => self.cut_short(CutShortBy::WriteFailed),
            None => {}
        }
    }

    /// Resolve when the window is cut short, and not before. A step that
    /// waits on something else, as a read of a pipe does, selects on this so
    /// that a command that is ended is not held up by it.
    #[cfg(all(feature = "clipboard", feature = "eis"))]
    pub(crate) async fn until_cut(&self) {
        while !self.is_cut() {
            tokio::time::sleep(CUT_RECHECK).await;
        }
    }

    /// Keep a window of this length open: Return when it has run its length,
    /// or as soon as it is cut short. This is what an asynchronous watch
    /// selects on in the place of a plain sleep.
    pub(crate) async fn elapse(&self, length: Duration) {
        let _open = self.open(length);
        let end = Instant::now() + length;
        while !self.is_cut() {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            tokio::time::sleep(left.min(CUT_RECHECK)).await;
        }
    }
}

/// A requested window that is open.
pub(crate) struct WindowOpen<'a> {
    window: &'a RequestedWindow,
}

impl Drop for WindowOpen<'_> {
    fn drop(&mut self) {
        let now_ns = timing::monotonic_now_ns();
        let spent = self.window.spent_in_open_window(now_ns);
        if self.window.began_ns.swap(0, Ordering::Relaxed) != 0 {
            self.window.finished_ns.fetch_add(spent, Ordering::Relaxed);
        }
    }
}

/// What holds a running command to its limits, shared between the runner and
/// the command: `--timeout`, the wait for a person and the requested window.
#[derive(Debug, Clone)]
pub(crate) struct Bounds {
    pub timeout_secs: u64,
    pub person: Arc<HumanWait>,
    pub window: Arc<RequestedWindow>,
}

impl Bounds {
    pub(crate) fn of(flags: &GlobalFlags) -> Self {
        Self {
            timeout_secs: flags.timeout,
            person: Arc::default(),
            window: Arc::default(),
        }
    }

    /// The command's working time, counted from now.
    pub(crate) fn working_time(&self) -> WorkingTime<'_> {
        WorkingTime::begin(self.timeout_secs, &self.person, &self.window)
    }
}

/// How long a dissector that was told to end has to hand back what it
/// recorded, before it is dropped where it stands.
pub(crate) const CUT_GRACE: Duration = Duration::from_secs(3);

/// How much longer than its own limit the runner lets a command go on that
/// holds itself to the limit, so that the command's own ending comes first.
const RUNNER_MARGIN: Duration = Duration::from_secs(4);

/// Who holds a command to `--timeout`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LimitedBy {
    /// The runner: When the limit runs out the command is dropped where it
    /// stands, and nothing it had is written. This is for a command that
    /// reads once and is done.
    Runner,
    /// The command itself, through a [`WorkingTime`], because it has something
    /// to write when the limit runs out: Every command that records for a
    /// window, runs several dissectors or drives the machine.
    Command,
}

/// A command's working time: what `--timeout` allows, less what it has used.
/// Time spent waiting for a person is not working time, and neither is time
/// spent inside the window the command was asked to keep open.
pub(crate) struct WorkingTime<'a> {
    /// Nothing means no limit.
    limit: Option<Duration>,
    started_ns: u64,
    person: &'a HumanWait,
    window: &'a RequestedWindow,
}

impl<'a> WorkingTime<'a> {
    /// Start counting now. `timeout_secs` is `--timeout`, where 0 is no limit.
    pub(crate) fn begin(
        timeout_secs: u64,
        person: &'a HumanWait,
        window: &'a RequestedWindow,
    ) -> Self {
        Self {
            limit: (timeout_secs > 0).then(|| Duration::from_secs(timeout_secs)),
            started_ns: timing::monotonic_now_ns(),
            person,
            window,
        }
    }

    #[cfg(test)]
    pub(crate) fn of(limit: Duration, person: &'a HumanWait, window: &'a RequestedWindow) -> Self {
        Self {
            limit: Some(limit),
            started_ns: timing::monotonic_now_ns(),
            person,
            window,
        }
    }

    /// The same working time with a longer limit, for the runner around a
    /// command that holds itself to the limit.
    fn with_margin(mut self, margin: Duration) -> Self {
        self.limit = self.limit.map(|limit| limit + margin);
        self
    }

    /// The requested window this working time leaves out, which is also where
    /// a command is told to end early.
    pub(crate) fn window(&self) -> &RequestedWindow {
        self.window
    }

    fn set_aside(&self, now_ns: u64) -> bool {
        self.person.in_progress() || self.window.in_progress(now_ns)
    }

    /// What has ended the command from outside, if anything has: A signal
    /// that already asked for the window to end, or the limit having run out.
    pub(crate) fn ended_by(&self) -> Option<CutShortBy> {
        self.window
            .cut()
            .or_else(|| self.is_spent().then_some(CutShortBy::CommandTimeLimit))
    }

    /// Resolve when the command is ended from outside: The working time runs
    /// out, or an interrupt or a termination signal arrives. A signal that
    /// cannot be listened for is one that ends the process as it always did.
    pub(crate) async fn ended_from_outside(&self) -> CutShortBy {
        use tokio::signal::unix::{SignalKind, signal};
        let mut interrupt = signal(SignalKind::interrupt()).ok();
        let mut terminate = signal(SignalKind::terminate()).ok();
        tokio::select! {
            _ = self.run(std::future::pending::<()>()) => CutShortBy::CommandTimeLimit,
            () = next_signal(&mut interrupt) => CutShortBy::Interrupted,
            () = next_signal(&mut terminate) => CutShortBy::Terminated,
        }
    }

    /// The limit in seconds, for a message. Zero when there is none.
    pub(crate) fn limit_secs(&self) -> u64 {
        self.limit.map_or(0, |limit| limit.as_secs())
    }

    /// Whether the limit has run out. Never, while a person is being waited
    /// for, inside a requested window, or when there is no limit.
    pub(crate) fn is_spent(&self) -> bool {
        let Some(limit) = self.limit else {
            return false;
        };
        let now_ns = timing::monotonic_now_ns();
        !self.set_aside(now_ns) && self.worked_ns(now_ns) >= limit_ns(limit)
    }

    fn worked_ns(&self, now_ns: u64) -> u64 {
        now_ns
            .saturating_sub(self.started_ns)
            .saturating_sub(self.person.excluded_ns(now_ns))
            .saturating_sub(self.window.excluded_ns(now_ns))
    }

    /// Drive `work` until it finishes or the working time runs out. Nothing
    /// comes back when it ran out.
    pub(crate) async fn run<T>(&self, work: impl Future<Output = T>) -> Option<T> {
        let Some(limit) = self.limit else {
            return Some(work.await);
        };
        tokio::pin!(work);
        let limit_ns = limit_ns(limit);
        loop {
            let now_ns = timing::monotonic_now_ns();
            let worked_ns = self.worked_ns(now_ns);
            let waiting = self.set_aside(now_ns);
            if worked_ns >= limit_ns && !waiting {
                return None;
            }
            let nap = if waiting {
                RECHECK_WHILE_WAITING
            } else {
                Duration::from_nanos(limit_ns - worked_ns)
            };
            tokio::select! {
                out = &mut work => return Some(out),
                () = tokio::time::sleep(nap) => {}
            }
        }
    }
}

/// The next delivery of a signal, or never when it could not be listened for.
async fn next_signal(listener: &mut Option<tokio::signal::unix::Signal>) {
    match listener {
        Some(listener) => {
            listener.recv().await;
        }
        None => std::future::pending().await,
    }
}

fn limit_ns(limit: Duration) -> u64 {
    u64::try_from(limit.as_nanos()).unwrap_or(u64::MAX)
}

/// What a failed command prints on standard output in JSON mode, so a reader
/// of the document learns of the failure without reading standard error.
#[derive(Serialize)]
struct ErrorReport {
    error: Fault,
}

/// Run one command under the working-time limit and end the process with its
/// exit code: 0 for success, 1 for a failure, 2 when a time limit ran out.
///
/// `bounds` is where the command counts time spent waiting for a permission
/// dialog and time spent inside its requested window. Neither is the
/// command's work, and neither counts against `--timeout`.
///
/// A command that holds itself to the limit is still under the runner's,
/// which is a few seconds longer: The command's own ending, which writes what
/// it has, comes first, and a command that hangs outside its dissector is
/// ended all the same.
pub(crate) async fn exit_with_outcome(
    bin: &'static str,
    flags: &GlobalFlags,
    bounds: &Bounds,
    case_name: &str,
    limited_by: LimitedBy,
    command: impl Future<Output = Result<()>>,
) -> ! {
    let reported = report_to_junit(bin, flags, case_name, command);

    let budget = bounds.working_time();
    let budget = match limited_by {
        LimitedBy::Command => budget.with_margin(RUNNER_MARGIN),
        LimitedBy::Runner => budget,
    };
    let result = budget.run(reported).await.unwrap_or_else(|| {
        Err(anyhow::Error::new(Fault::timed_out(format!(
            "the command did not finish within {} seconds of working time",
            flags.timeout
        ))))
    });

    let Err(error) = result else {
        std::process::exit(0);
    };
    if let Some(interrupted) = error.downcast_ref::<Interrupted>() {
        eprintln!("error: {error:#}");
        std::process::exit(interrupted.exit_code());
    }
    let already_reported = error.downcast_ref::<ReportedShortfall>();
    let fault = already_reported.map_or_else(|| Fault::of_error(&error), |short| short.0.clone());
    eprintln!("error: {error:#}");
    let exit_code = if fault.kind == FaultKind::TimedOut {
        2
    } else {
        1
    };
    if flags.json && already_reported.is_none() {
        // Nothing useful can be done if standard output is gone too.
        let _ = report::print_json(&ErrorReport { error: fault });
    }
    std::process::exit(exit_code);
}

/// How often the limit is checked again while a person is being waited for.
/// Working time stands still during the wait, so there is nothing to time out;
/// the check only has to notice the wait ending.
const RECHECK_WHILE_WAITING: Duration = Duration::from_millis(250);

/// Run the command and, when `--junit` was given, write its one test case.
async fn report_to_junit(
    bin: &'static str,
    flags: &GlobalFlags,
    case_name: &str,
    command: impl Future<Output = Result<()>>,
) -> Result<()> {
    let start = Instant::now();
    let result = command.await;

    if let Some(path) = &flags.junit {
        let mut junit = JunitReport::new(bin);
        let failure = result.as_ref().err().map(|e| format!("{e:#}"));
        junit.add(case_name, start.elapsed(), failure);
        std::fs::write(path, junit.to_xml())
            .map_err(|e| anyhow::anyhow!("writing JUnit report to '{path}': {e}"))?;
        if !flags.json {
            eprintln!("junit report: {path}");
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn work_that_finishes_inside_the_limit_returns_its_value() {
        let person = HumanWait::default();
        let window = RequestedWindow::default();
        let out = WorkingTime::of(Duration::from_secs(5), &person, &window)
            .run(async { 3 })
            .await;
        assert_eq!(out, Some(3));
    }

    #[tokio::test]
    async fn work_that_outlasts_the_limit_is_cut_off() {
        let person = HumanWait::default();
        let window = RequestedWindow::default();
        let slow = tokio::time::sleep(Duration::from_secs(5));
        let out = WorkingTime::of(Duration::from_millis(40), &person, &window)
            .run(slow)
            .await;
        assert_eq!(out, None);
    }

    #[tokio::test]
    async fn a_wait_for_a_person_does_not_count_against_the_limit() {
        // The work takes four times the limit, and nearly all of it is spent
        // waiting for a person, so it has to be allowed to finish.
        let person = HumanWait::default();
        let window = RequestedWindow::default();
        let work = async {
            let waiting = person.begin();
            tokio::time::sleep(Duration::from_millis(400)).await;
            drop(waiting);
            tokio::time::sleep(Duration::from_millis(10)).await;
            "answered"
        };
        let out = WorkingTime::of(Duration::from_millis(100), &person, &window)
            .run(work)
            .await;
        assert_eq!(out, Some("answered"));
    }

    #[tokio::test]
    async fn the_limit_still_applies_after_the_wait_ends() {
        let person = HumanWait::default();
        let window = RequestedWindow::default();
        let work = async {
            let waiting = person.begin();
            tokio::time::sleep(Duration::from_millis(50)).await;
            drop(waiting);
            tokio::time::sleep(Duration::from_secs(5)).await;
        };
        let out = WorkingTime::of(Duration::from_millis(100), &person, &window)
            .run(work)
            .await;
        assert_eq!(out, None);
    }

    #[tokio::test]
    async fn a_budget_with_no_limit_is_never_spent() {
        let person = HumanWait::default();
        let window = RequestedWindow::default();
        let budget = WorkingTime::begin(0, &person, &window);
        assert_eq!(budget.limit_secs(), 0);
        assert!(!budget.is_spent());
        assert_eq!(budget.run(async { 9 }).await, Some(9));
    }

    #[tokio::test]
    async fn one_budget_is_shared_by_the_pieces_of_work_run_under_it() {
        let person = HumanWait::default();
        let window = RequestedWindow::default();
        let budget = WorkingTime::of(Duration::from_millis(80), &person, &window);
        let nap = |ms| tokio::time::sleep(Duration::from_millis(ms));
        assert_eq!(budget.run(nap(10)).await, Some(()));
        assert!(!budget.is_spent());
        // The second piece outlasts what the first left over.
        assert_eq!(budget.run(nap(5_000)).await, None);
        assert!(budget.is_spent());
        // And nothing is left for a third.
        assert_eq!(budget.run(nap(5_000)).await, None);
    }

    #[tokio::test]
    async fn a_requested_window_does_not_count_against_the_limit() {
        // The witness of the last live run: A window four times the limit.
        let person = HumanWait::default();
        let window = RequestedWindow::default();
        let work = async {
            tokio::time::sleep(Duration::from_millis(10)).await;
            window.elapse(Duration::from_millis(400)).await;
            tokio::time::sleep(Duration::from_millis(10)).await;
            "recorded"
        };
        let out = WorkingTime::of(Duration::from_millis(100), &person, &window)
            .run(work)
            .await;
        assert_eq!(out, Some("recorded"));
        assert!(!window.in_progress(timing::monotonic_now_ns()));
    }

    #[tokio::test]
    async fn only_the_length_asked_for_is_left_out() {
        // A window that is held open past its length is the command being
        // slow again, and the limit applies to the excess.
        let person = HumanWait::default();
        let window = RequestedWindow::default();
        let work = async {
            let _open = window.open(Duration::from_millis(50));
            tokio::time::sleep(Duration::from_secs(5)).await;
        };
        let budget = WorkingTime::of(Duration::from_millis(100), &person, &window);
        let began = Instant::now();
        assert_eq!(budget.run(work).await, None);
        let took = began.elapsed();
        assert!(took >= Duration::from_millis(150), "{took:?}");
        assert!(took < Duration::from_secs(3), "{took:?}");
    }

    #[tokio::test]
    async fn the_limit_still_applies_before_and_after_the_window() {
        let person = HumanWait::default();
        let window = RequestedWindow::default();
        let work = async {
            window.elapse(Duration::from_millis(60)).await;
            tokio::time::sleep(Duration::from_secs(5)).await;
        };
        let out = WorkingTime::of(Duration::from_millis(100), &person, &window)
            .run(work)
            .await;
        assert_eq!(out, None);
        // What closed windows took stays left out.
        let excluded = window.excluded_ns(timing::monotonic_now_ns());
        assert!((60_000_000..200_000_000).contains(&excluded), "{excluded}");
    }

    #[tokio::test]
    async fn a_window_that_is_cut_short_ends_at_once_and_says_by_what() {
        let window = RequestedWindow::default();
        assert_eq!(window.cut(), None);
        let began = Instant::now();
        let ((), ()) = tokio::join!(window.elapse(Duration::from_secs(30)), async {
            tokio::time::sleep(Duration::from_millis(30)).await;
            window.cut_short(CutShortBy::Interrupted);
            // The first request stands.
            window.cut_short(CutShortBy::CommandTimeLimit);
        });
        assert!(began.elapsed() < Duration::from_secs(2));
        assert_eq!(window.cut(), Some(CutShortBy::Interrupted));
        // A window opened after the cut does not wait at all.
        window.elapse(Duration::from_secs(30)).await;
        assert!(began.elapsed() < Duration::from_secs(2));
    }

    #[tokio::test]
    async fn a_spent_limit_is_reported_as_what_ended_the_command() {
        let person = HumanWait::default();
        let window = RequestedWindow::default();
        let budget = WorkingTime::of(Duration::from_millis(30), &person, &window);
        assert_eq!(budget.ended_by(), None);
        assert_eq!(
            budget.ended_from_outside().await,
            CutShortBy::CommandTimeLimit
        );
        assert_eq!(budget.ended_by(), Some(CutShortBy::CommandTimeLimit));
        // A signal that already cut the window is named first.
        window.cut_short(CutShortBy::Terminated);
        assert_eq!(budget.ended_by(), Some(CutShortBy::Terminated));
    }

    #[test]
    fn a_signal_ends_the_command_with_the_shells_code_for_it() {
        let ended = |by| Interrupted {
            by,
            message: String::new(),
        };
        assert_eq!(ended(CutShortBy::Interrupted).exit_code(), 130);
        assert_eq!(ended(CutShortBy::Terminated).exit_code(), 143);
    }

    #[test]
    fn a_shortfall_that_was_already_reported_keeps_its_kind() {
        let carried = anyhow::Error::new(ReportedShortfall(Fault::timed_out("the limit ran out")));
        let short = carried.downcast_ref::<ReportedShortfall>().unwrap();
        assert_eq!(short.0.kind, FaultKind::TimedOut);
        assert_eq!(carried.to_string(), "timed out: the limit ran out");
    }

    #[test]
    fn the_error_document_names_the_kind_and_the_message() {
        let json = serde_json::to_value(ErrorReport {
            error: Fault::not_available("no session bus"),
        })
        .unwrap();
        assert_eq!(json["error"]["kind"], "not_available");
        assert_eq!(json["error"]["message"], "no session bus");
    }
}
