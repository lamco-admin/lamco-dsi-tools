//! What every portal session the instrument opens has in common.
//!
//! A session is a sequence of steps, and one of them waits for a person: The
//! desktop shows a permission dialog, and the portal answers when somebody has
//! decided. Each step is timed with a start and an end on the instrument's
//! clock, and the step that waits is marked, so the time a person took is
//! known and is never mixed into the time the stack took.
//!
//! The `RemoteDesktop` session (`remote_desktop`) and the `ScreenCast` session
//! (`screen_cast`) are both built from these pieces.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use ashpd::PortalError;
use ashpd::desktop::ResponseError;
#[cfg(any(feature = "eis", feature = "pipewire"))]
use ashpd::desktop::{Session, SessionPortal};
#[cfg(any(feature = "eis", feature = "pipewire"))]
use futures::{Stream, StreamExt};
use serde::Serialize;

use super::{Fault, dbus};
use crate::fault::BusError;
use crate::timing::{HumanWait, MeasuredDuration, Stamp};

/// How long to wait for a person, and where to count the wait.
#[derive(Debug, Clone)]
pub(crate) struct DialogWait {
    /// The longest the permission dialog may stay unanswered. Nothing means no
    /// limit.
    pub limit: Option<Duration>,
    /// Shared with the command runner, which leaves this time out of the
    /// command's working time.
    pub person: Arc<HumanWait>,
    /// Say on standard error, once the wait has lasted [`NOTICE_AFTER`], that
    /// a dialog is waiting and where to look for it. Off in JSON mode, where
    /// standard error stays quiet.
    pub tell_person: bool,
}

/// How long a step that may show a dialog is waited for before the person is
/// told to look for one: Half a second.
///
/// A session that sent a restore token, or one the desktop decides without
/// asking, is answered in tens of milliseconds, and a notice printed when the
/// wait began told a person to answer a dialog that never opened. A dialog a
/// person has to answer is still there after half a second, so the notice
/// loses nothing by coming then.
pub(crate) const NOTICE_AFTER: Duration = Duration::from_millis(500);

/// What a person is told once the wait for an answer has lasted
/// [`NOTICE_AFTER`].
///
/// The dialog is the portal backend's window, and it has no parent this
/// program could give it. On GNOME the portal logs "Failed to associate portal
/// window with parent window" and the dialog can open behind whatever has the
/// focus, where it waits unseen until the limit runs out.
fn dialog_notice(limit: Option<Duration>) -> String {
    let how_long = limit.map_or_else(
        || "There is no time limit on the wait.".to_owned(),
        |limit| format!("The wait ends after {} seconds.", limit.as_secs()),
    );
    format!(
        "Waiting for the permission dialog: Answer it on the desktop. It may have opened behind \
         other windows, so look in the window list or the overview if it is not in front. \
         {how_long}"
    )
}

/// Wait for `deciding`, and hand `tell` the notice when it has not answered
/// after `notice_after`. An answer that comes sooner is told to nobody.
async fn telling_when_it_waits<T>(
    deciding: impl Future<Output = T>,
    notice_after: Duration,
    limit: Option<Duration>,
    tell: impl FnOnce(String),
) -> T {
    // On the heap: A session's opening future is several kilobytes, and held
    // here it would be held twice, once for each of the two waits.
    let mut deciding = Box::pin(deciding);
    tokio::select! {
        answer = &mut deciding => return answer,
        () = tokio::time::sleep(notice_after) => tell(dialog_notice(limit)),
    }
    deciding.await
}

/// One step of the sequence, with when it began and ended.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Phase {
    pub name: &'static str,
    /// The step ends when a person answers, so its length measures the person
    /// and not the stack.
    pub awaits_person: bool,
    pub span: MeasuredDuration,
}

/// A session that was not opened: Why, and what had been done by then.
///
/// A step that fails ends the session, and the steps before it were still
/// taken: How the portal was found, each call with its two stamps, and the
/// wait for a person when there was one. They go into the capture under the
/// fault, so a session that fell short is on record as far as it got.
#[derive(Debug, Clone)]
pub(crate) struct Unopened {
    pub fault: Fault,
    pub frontend: dbus::FoundService,
    /// The steps taken, the one that failed last.
    pub phases: Vec<Phase>,
    /// The `version` property of the session's interface, when the portal
    /// was reached far enough to read it.
    pub version: Option<u32>,
    /// What became of the restore token `Start` answered with, when the
    /// session got that far before it fell short. A token the portal issued
    /// is kept and on record whatever a later step came to.
    pub issued: Option<super::restore_token::Issued>,
}

impl Unopened {
    /// What the steps of a session ended in, once the portal had been looked
    /// for: The fault says whether the portal was started for this call. It
    /// is boxed because it is the error of every session's `open`, and is
    /// several times the size of what those hand back when they succeed.
    pub(crate) fn after(
        frontend: dbus::FoundService,
        phases: Vec<Phase>,
        version: Option<u32>,
        fault: Fault,
    ) -> Box<Self> {
        Box::new(Self {
            fault: fault_after(&frontend, fault),
            frontend,
            phases,
            version,
            issued: None,
        })
    }
}

/// Run one step that waits for nobody, and record how long it took.
pub(crate) async fn timed<T>(
    phases: &mut Vec<Phase>,
    name: &'static str,
    step: impl Future<Output = T>,
) -> T {
    let begin = Stamp::instrument_now("phase_start");
    let out = step.await;
    phases.push(Phase {
        name,
        awaits_person: false,
        span: MeasuredDuration::between(begin, Stamp::instrument_now("phase_end")),
    });
    out
}

/// Run the step the portal answers only when a person has decided: `Start`.
///
/// `starting` is the request together with its response. The step is recorded
/// as the one that awaits a person, the wait is counted where the command
/// runner leaves it out of the working time, and the dialog's own limit
/// applies. `session` names the session in a fault, as `RemoteDesktop` does.
pub(crate) async fn answered_by_person<T>(
    phases: &mut Vec<Phase>,
    dialog: &DialogWait,
    session: &str,
    starting: impl Future<Output = Result<T, ashpd::Error>>,
) -> Result<T, Fault> {
    let doing = format!("starting the {session} session");
    person_decides(phases, dialog, "start", &doing, starting).await
}

/// Run a step that ends when a person has decided, under the name the portal
/// gives it. It is `Start` for most sessions, and `CreateSession` for a
/// session of an interface version that asks before the session exists.
pub(crate) async fn person_decides<T>(
    phases: &mut Vec<Phase>,
    dialog: &DialogWait,
    phase: &'static str,
    doing: &str,
    deciding: impl Future<Output = Result<T, ashpd::Error>>,
) -> Result<T, Fault> {
    let begin = Stamp::instrument_now("phase_start");
    let waiting = dialog.person.begin();
    let limit = dialog.limit;
    let tell_person = dialog.tell_person;
    let deciding = telling_when_it_waits(deciding, NOTICE_AFTER, limit, move |notice| {
        if tell_person {
            eprintln!("{notice}");
        }
    });
    let answer = match dialog.limit {
        Some(limit) => tokio::time::timeout(limit, deciding).await,
        None => Ok(deciding.await),
    };
    drop(waiting);
    let span = MeasuredDuration::between(begin, Stamp::instrument_now("phase_end"));
    let waited_s = span.elapsed_ns().unwrap_or(0) as f64 / 1e9;
    phases.push(Phase {
        name: phase,
        awaits_person: true,
        span,
    });

    let Ok(decided) = answer else {
        return Err(Fault::timed_out(format!(
            "the permission dialog was not answered within {} seconds",
            dialog.limit.map_or(0, |limit| limit.as_secs())
        )));
    };
    decided.map_err(|e| {
        let mut fault = fault_of_portal(&e, doing);
        fault.message = format!("{} (after {waited_s:.1} s)", fault.message);
        fault
    })
}

/// The step in which the instrument had D-Bus start a portal that was not
/// running.
pub(crate) const ACTIVATION_PHASE: &str = "activate_portal";

/// Look whether the portal is running before a session's first call to it,
/// and start it when it is not.
///
/// The portal is started on demand, so the first call of a command that has
/// to use it would start it without anyone seeing that, and the time D-Bus
/// took would be counted as the call's. Here the state as found is kept, the
/// start is a step of its own, and `connect_portal` after it times only the
/// call.
pub(crate) async fn reach_frontend(phases: &mut Vec<Phase>) -> dbus::FoundService {
    let found = dbus::start_unless_running(PORTAL_NAME).await;
    if let Some(start) = &found.start {
        phases.push(Phase {
            name: ACTIVATION_PHASE,
            awaits_person: false,
            span: start.took.clone(),
        });
    }
    found
}

/// A fault of opening a session, saying that the portal was not running
/// beforehand when that is so. A reader of the fault alone can then tell a
/// portal that was started for this call from one that was found running.
pub(crate) fn fault_after(found: &dbus::FoundService, mut fault: Fault) -> Fault {
    let Some(start) = &found.start else {
        return fault;
    };
    let how = match &start.result {
        Ok(started) => format!("D-Bus answered `{}`", started.label()),
        Err(why) => format!("that failed: {}", why.message),
    };
    fault.message = format!(
        "{} (the portal was not running before this command; it asked D-Bus to start it, and \
         {how})",
        fault.message
    );
    fault
}

/// The portal object, whose introspection document says which interfaces the
/// portal exports.
const PORTAL_NAME: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";

/// A portal error from a step that needs `interface` to be there: Making its
/// proxy, which reads the `version` property, and creating its session.
///
/// A portal without the interface answers such a call with `InvalidArgs`,
/// which by itself reads as a call that went wrong. Where the portal object
/// does not list the interface, the fault says that it is not available.
pub(crate) async fn fault_of_reaching(error: &ashpd::Error, interface: &str, doing: &str) -> Fault {
    let fault = fault_of_portal(error, doing);
    let (ashpd::Error::Zbus(inner) | ashpd::Error::Portal(PortalError::ZBus(inner))) = error else {
        return fault;
    };
    if !dbus::is_invalid_args(inner) {
        return fault;
    }
    let Ok(conn) = dbus::connect(dbus::Bus::Session).await else {
        return fault;
    };
    let at = dbus::Interface {
        destination: PORTAL_NAME,
        path: PORTAL_PATH,
        name: interface,
    };
    dbus::absent_or(&conn, at, fault).await
}

/// Subscribe to a portal session's `Closed` signal. Each item is the
/// signal's details, as text. Only a session that is then watched is
/// subscribed to: The libei connection, and a screen cast whose stream is
/// read.
///
/// `Session::receive_closed` is an `async fn` that returns the stream: Its
/// future completes when the subscription exists, not when the signal arrives.
/// A caller that selects on that future sees "closed" about a millisecond after
/// subscribing and ends a session nobody closed. The subscription is therefore
/// awaited here, once, and what callers select on is the stream's next item,
/// through [`next_closed`].
#[cfg(any(feature = "eis", feature = "pipewire"))]
pub(crate) async fn closed_signal<T: SessionPortal>(
    session: &Session<T>,
) -> Result<impl Stream<Item = String> + '_, Fault> {
    session
        .receive_closed()
        .await
        .map(|signals| signals.map(|details| format!("{details:?}")))
        .map_err(|e| fault_of_portal(&e, "subscribing to the session's Closed signal"))
}

/// The next `Closed` signal on a subscription.
///
/// With no subscription, or with one that has ended, nothing can arrive and
/// this never completes, so it can sit in a `select!` beside the things that
/// can still happen.
#[cfg(any(feature = "eis", feature = "pipewire"))]
pub(crate) async fn next_closed<S>(subscription: &mut Option<S>) -> S::Item
where
    S: Stream + Unpin,
{
    if let Some(signals) = subscription
        && let Some(signal) = signals.next().await
    {
        return signal;
    }
    *subscription = None;
    std::future::pending().await
}

/// A portal error as a fault. A cancelled request is the portal's word for a
/// person declining or closing the dialog.
///
/// An error the bus or the portal answered a call with goes through the one
/// conversion of `dbus`, whichever of the library's wrappers it arrived in, so
/// its name and its message are in the fault. The library's own text for such
/// an error names neither.
pub(crate) fn fault_of_portal(error: &ashpd::Error, doing: &str) -> Fault {
    use zbus::DBusError;

    match error {
        ashpd::Error::Response(ResponseError::Cancelled) => Fault::refused(format!(
            "{doing}: the request was cancelled, which is what the portal reports when the \
             permission dialog is declined or closed"
        )),
        ashpd::Error::PortalNotFound(_) | ashpd::Error::RequiresVersion(_, _) => {
            Fault::not_available(format!("{doing}: {error}"))
        }
        ashpd::Error::Zbus(inner) | ashpd::Error::Portal(PortalError::ZBus(inner)) => {
            dbus::fault_of_zbus(inner, doing)
        }
        ashpd::Error::Portal(named) => dbus::fault_of_bus_error(
            BusError {
                name: named.name().to_string(),
                message: named.description().map(str::to_owned),
            },
            doing,
        ),
        _ => Fault::failed(format!("{doing}: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use super::super::FaultKind;
    use super::*;

    fn nobody_waits(limit: Option<Duration>) -> DialogWait {
        DialogWait {
            limit,
            person: Arc::default(),
            tell_person: false,
        }
    }

    #[test]
    fn a_cancelled_request_is_a_refusal_and_a_missing_portal_is_not_available() {
        let cancelled = ashpd::Error::Response(ResponseError::Cancelled);
        assert_eq!(
            fault_of_portal(&cancelled, "starting").kind,
            FaultKind::Refused
        );

        let other = ashpd::Error::Response(ResponseError::Other);
        assert_eq!(fault_of_portal(&other, "starting").kind, FaultKind::Failed);

        let too_old = ashpd::Error::RequiresVersion(2, 1);
        assert_eq!(
            fault_of_portal(&too_old, "calling").kind,
            FaultKind::NotAvailable
        );

        let no_service = ashpd::Error::Zbus(zbus::Error::FDO(Box::new(
            zbus::fdo::Error::ServiceUnknown("no portal".to_owned()),
        )));
        assert_eq!(
            fault_of_portal(&no_service, "reaching").kind,
            FaultKind::NotAvailable
        );
    }

    #[test]
    fn an_error_the_portal_answered_with_keeps_its_name_and_its_message() {
        // What a ScreenCast session with no stream gets from KWin's portal
        // for OpenPipeWireRemote, in the wrapper the library hands it over in.
        let refused = ashpd::Error::Portal(PortalError::ZBus(zbus::Error::FDO(Box::new(
            zbus::fdo::Error::Failed("No streams available".to_owned()),
        ))));
        // The library's own text names neither the error nor its message.
        assert!(!refused.to_string().contains("No streams available"));
        let fault = fault_of_portal(&refused, "calling OpenPipeWireRemote");
        assert_eq!(fault.kind, FaultKind::Failed);
        assert_eq!(
            fault.message,
            "calling OpenPipeWireRemote: org.freedesktop.DBus.Error.Failed: No streams available"
        );
        let answered = fault.bus_error.expect("the bus error");
        assert_eq!(answered.name, "org.freedesktop.DBus.Error.Failed");
        assert_eq!(answered.message.as_deref(), Some("No streams available"));

        let by_portal = fault_of_portal(
            &ashpd::Error::Portal(PortalError::NotAllowed("not for this app".to_owned())),
            "calling Start",
        );
        assert_eq!(by_portal.kind, FaultKind::Refused);
        assert_eq!(
            by_portal.message,
            "calling Start: org.freedesktop.portal.Error.NotAllowed: not for this app"
        );
        assert_eq!(
            by_portal.bus_error.map(|e| e.name).as_deref(),
            Some("org.freedesktop.portal.Error.NotAllowed")
        );

        let plain = fault_of_portal(&ashpd::Error::Zbus(zbus::Error::InvalidReply), "calling");
        assert_eq!(plain.bus_error, None);
    }

    #[test]
    fn the_notice_says_the_dialog_may_be_behind_other_windows_and_how_long_it_waits() {
        let limited = dialog_notice(Some(Duration::from_secs(120)));
        assert!(limited.contains("may have opened behind other windows"));
        assert!(limited.contains("window list or the overview"));
        assert!(limited.contains("after 120 seconds"));

        let unlimited = dialog_notice(None);
        assert!(unlimited.contains("may have opened behind other windows"));
        assert!(unlimited.contains("no time limit"));
    }

    #[tokio::test]
    async fn the_notice_is_given_only_when_the_answer_has_not_come_after_the_threshold() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        // A Start a restore token answers at once: Nobody is told anything.
        let told = AtomicUsize::new(0);
        let quick = telling_when_it_waits(async { 7 }, Duration::from_millis(40), None, |_| {
            told.fetch_add(1, Ordering::Relaxed);
        })
        .await;
        assert_eq!(quick, 7);
        assert_eq!(told.load(Ordering::Relaxed), 0);

        // A dialog that is still open after the threshold: Told once, and
        // the answer is still the step's.
        let mut said = String::new();
        let slow = telling_when_it_waits(
            async {
                tokio::time::sleep(Duration::from_millis(60)).await;
                9
            },
            Duration::from_millis(10),
            Some(Duration::from_secs(120)),
            |notice| said = notice,
        )
        .await;
        assert_eq!(slow, 9);
        assert!(said.contains("Waiting for the permission dialog"), "{said}");
        assert!(said.contains("after 120 seconds"), "{said}");
    }

    #[tokio::test]
    async fn a_timed_step_records_a_start_and_an_end_on_one_clock() {
        let mut phases = Vec::new();
        let out = timed(&mut phases, "create_session", async { 7 }).await;
        assert_eq!(out, 7);
        assert_eq!(phases.len(), 1);
        assert_eq!(phases[0].name, "create_session");
        assert!(!phases[0].awaits_person);
        assert!(!phases[0].span.spans_two_clocks);
        assert!(phases[0].span.elapsed_ns().is_some());
    }

    #[tokio::test]
    async fn the_step_a_person_answers_is_marked_and_counted_as_their_time() {
        let dialog = nobody_waits(None);
        let mut phases = Vec::new();
        let answered = answered_by_person(&mut phases, &dialog, "ScreenCast", async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            Ok::<_, ashpd::Error>(5)
        })
        .await;
        assert_eq!(answered.unwrap(), 5);
        assert_eq!(phases.len(), 1);
        assert_eq!(phases[0].name, "start");
        assert!(phases[0].awaits_person);
        // The wait is over, and what it took is left out of working time.
        assert!(!dialog.person.in_progress());
        let now_ns = crate::timing::monotonic_now_ns();
        assert!(dialog.person.excluded_ns(now_ns) >= 20_000_000);
    }

    #[tokio::test]
    async fn an_unanswered_dialog_times_out_and_a_declined_one_is_refused() {
        let mut phases = Vec::new();
        let unanswered = answered_by_person(
            &mut phases,
            &nobody_waits(Some(Duration::from_millis(20))),
            "ScreenCast",
            std::future::pending::<Result<(), ashpd::Error>>(),
        )
        .await
        .unwrap_err();
        assert_eq!(unanswered.kind, FaultKind::TimedOut);
        assert!(unanswered.message.contains("was not answered"));
        // The step is recorded even though it ended in a fault.
        assert_eq!(phases.len(), 1);

        let declined = answered_by_person(&mut phases, &nobody_waits(None), "ScreenCast", async {
            Err::<(), _>(ashpd::Error::Response(ResponseError::Cancelled))
        })
        .await
        .unwrap_err();
        assert_eq!(declined.kind, FaultKind::Refused);
        assert!(declined.message.contains("starting the ScreenCast session"));
        assert!(declined.message.contains("(after "));
    }

    #[cfg(any(feature = "eis", feature = "pipewire"))]
    #[tokio::test]
    async fn a_subscription_that_has_delivered_nothing_is_not_a_closed_session() {
        // The subscription existing is not the signal. Before 2026-11-26 the
        // two were confused, and every libei connection was dropped as closed.
        let mut quiet = Some(futures::stream::pending::<String>());
        let waited = tokio::time::timeout(Duration::from_millis(30), next_closed(&mut quiet)).await;
        assert!(
            waited.is_err(),
            "nothing was signaled, so nothing is closed"
        );
        assert!(quiet.is_some());
    }

    #[cfg(any(feature = "eis", feature = "pipewire"))]
    #[tokio::test]
    async fn a_closed_signal_is_delivered_and_a_missing_subscription_never_fires() {
        let mut signaled = Some(futures::stream::iter(["{}".to_owned()]));
        assert_eq!(next_closed(&mut signaled).await, "{}");

        // The stream has ended: Nothing more can arrive, and nothing does.
        let waited =
            tokio::time::timeout(Duration::from_millis(30), next_closed(&mut signaled)).await;
        assert!(waited.is_err());
        assert!(signaled.is_none());

        let mut absent = None::<futures::stream::Pending<String>>;
        let waited =
            tokio::time::timeout(Duration::from_millis(30), next_closed(&mut absent)).await;
        assert!(waited.is_err());
    }
}
