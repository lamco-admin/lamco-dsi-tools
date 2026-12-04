//! The portal's screen cast session, up to the `PipeWire` remote.
//!
//! One sequence: Reach the `ScreenCast` portal, create a session, select the
//! sources, start it (which is where the desktop asks a person what to share),
//! and take the `PipeWire` remote from `OpenPipeWireRemote`. What `Start`
//! answers with is the list of streams, each a `PipeWire` node on that remote.
//!
//! The session is one of two kinds. A `ScreenCast` session is what a program
//! that only watches opens. A `RemoteDesktop` session with sources selected
//! on it is what a remote desktop server opens: One session that holds the
//! devices and the streams, created and started through the `RemoteDesktop`
//! interface, with `ScreenCast.SelectSources` and `OpenPipeWireRemote` called
//! on it. This module opens either and goes no further than the remote: It
//! does not call `ConnectToEIS` on the combined session.
//!
//! By default no restore token is sent and none is asked for: The session is
//! opened the way a first-time caller opens it, so the dialog is part of what
//! is measured and nothing is left behind in the portal's permission store.
//! A caller that was given `--persist` or `--restore-token` hands in what to
//! ask. On a `ScreenCast` session the options go with `SelectSources`; on the
//! combined session they go with `RemoteDesktop.SelectDevices`, which is the
//! only place the portal takes them for such a session
//! (`org.freedesktop.portal.ScreenCast`, the description of `SelectSources`).

use std::os::fd::OwnedFd;

use ashpd::desktop::remote_desktop::{RemoteDesktop, StartOptions};
use ashpd::desktop::screencast::{
    CursorMode, IsScreencastSession, OpenPipeWireRemoteOptions, Screencast, SelectSourcesOptions,
    SourceType, StartCastOptions,
};
use ashpd::desktop::{CreateSessionOptions, Session};

use super::Fault;
use super::dbus::FoundService;
use super::portal_session::{
    DialogWait, Phase, Unopened, answered_by_person, fault_of_portal, fault_of_reaching,
    reach_frontend, timed,
};
use super::restore_token::{self, Issued, Persistence};
use crate::timing::Stamp;

/// Which interface the session is created and started through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SessionKind {
    /// A `ScreenCast` session: Streams and nothing else.
    #[default]
    ScreenCast,
    /// A `RemoteDesktop` session with the keyboard and the pointer selected
    /// and sources selected on it: Devices and streams in one session.
    RemoteDesktop,
}

/// What the instrument asks `SelectSources` for, in the portal's own bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CastRequest {
    /// The `types` option: A bitmask of source types.
    pub source_types: u32,
    /// The `cursor_mode` option: One cursor mode.
    pub cursor_mode: u32,
    pub session: SessionKind,
}

/// The `virtual` source type, in the portal's bits.
pub(crate) const VIRTUAL_SOURCE: u32 = 4;

impl CastRequest {
    /// Whether the desktop is asked for a virtual monitor.
    pub(crate) fn asks_virtual(self) -> bool {
        self.source_types & VIRTUAL_SOURCE != 0
    }
}

const INTERFACE: &str = "org.freedesktop.portal.ScreenCast";
const REMOTE_DESKTOP: &str = "org.freedesktop.portal.RemoteDesktop";

/// The devices the combined session selects, in the portal's bits: The
/// keyboard and the pointer.
pub(crate) const DEVICES_SELECTED: u32 = 1 | 2;

/// One stream `Start` answered with, with each property as the portal sent it.
/// A property the portal left out is absent here too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CastStream {
    pub node_id: u32,
    pub id: Option<String>,
    pub position: Option<(i32, i32)>,
    pub size: Option<(i32, i32)>,
    pub source_type: Option<u32>,
    pub mapping_id: Option<String>,
    pub pipewire_serial: Option<u64>,
}

/// The session as the portal knows it, by the interface it was created
/// through. It stays open, and its streams with it, until [`close`] is
/// called or the process leaves the bus. Dropping this value closes nothing.
pub(crate) enum CastHandle {
    ScreenCast(Session<Screencast>),
    RemoteDesktop(Session<RemoteDesktop>),
}

/// What the portal said beside the streams, each as it was read.
#[derive(Debug, Clone, Default)]
pub(crate) struct CastAnswers {
    /// The `version` property of the `ScreenCast` interface.
    pub screen_cast_version: Option<u32>,
    /// The `version` property of the `RemoteDesktop` interface, for the
    /// combined session.
    pub remote_desktop_version: Option<u32>,
    /// The `AvailableSourceTypes` property, read when a virtual source was
    /// asked for: Whether the portal offers one at all.
    pub available_source_types: Option<Result<u32, Fault>>,
    /// The devices `Start` answered with, for the combined session.
    pub devices: Option<u32>,
    /// What became of the restore token `Start` answered with.
    pub issued: Option<Issued>,
    pub streams: Vec<CastStream>,
}

/// A started screen cast session and the remote its streams are on.
pub(crate) struct CastSession {
    pub portal_session: CastHandle,
    pub answers: CastAnswers,
    /// The connection to `PipeWire` the portal opened for this session.
    /// Absent when `Start` answered with no stream: There is then nothing on
    /// a remote to read, and `OpenPipeWireRemote` is not called.
    pub remote: Option<CastRemote>,
    /// How the portal was found before the first call, and the start this
    /// command asked for when it was not running.
    pub frontend: FoundService,
    pub phases: Vec<Phase>,
}

/// The remote `OpenPipeWireRemote` answered with.
pub(crate) struct CastRemote {
    pub fd: OwnedFd,
    /// When the remote was in hand, on the instrument's clock.
    pub received: Stamp,
}

/// A screen cast session that was not opened, with what the portal had
/// answered by the time the fault came.
#[derive(Debug, Clone)]
pub(crate) struct CastUnopened {
    pub session: Unopened,
    pub answers: CastAnswers,
}

/// Open a screen cast session through the portal. A portal that is not
/// running is started first, as a step of its own.
pub(crate) async fn open(
    request: CastRequest,
    persistence: &Persistence,
    dialog: &DialogWait,
) -> Result<CastSession, Box<CastUnopened>> {
    let mut phases = Vec::with_capacity(8);
    let frontend = reach_frontend(&mut phases).await;
    let mut answers = CastAnswers::default();
    let asked = (request, persistence);
    match open_reached(asked, dialog, &mut phases, &mut answers).await {
        Ok((portal_session, remote)) => Ok(CastSession {
            portal_session,
            answers,
            remote,
            frontend,
            phases,
        }),
        Err(fault) => {
            let mut session =
                *Unopened::after(frontend, phases, answers.screen_cast_version, fault);
            session.issued.clone_from(&answers.issued);
            Err(Box::new(CastUnopened { session, answers }))
        }
    }
}

/// The steps of [`open`] once the portal has been looked for. What each
/// step yields is written where the caller keeps it also when a later step
/// fails.
async fn open_reached(
    asked: (CastRequest, &Persistence),
    dialog: &DialogWait,
    phases: &mut Vec<Phase>,
    answers: &mut CastAnswers,
) -> Result<(CastHandle, Option<CastRemote>), Fault> {
    let (request, _) = asked;
    let proxy = match timed(phases, "connect_portal", Screencast::new()).await {
        Ok(proxy) => proxy,
        Err(e) => {
            return Err(fault_of_reaching(&e, INTERFACE, "reaching the ScreenCast portal").await);
        }
    };
    answers.screen_cast_version = Some(proxy.version());
    if request.asks_virtual() {
        let read = timed(
            phases,
            "read_available_source_types",
            proxy.available_source_types(),
        )
        .await;
        answers.available_source_types = Some(
            read.map(|types| types.bits())
                .map_err(|e| fault_of_portal(&e, "reading AvailableSourceTypes")),
        );
    }

    match request.session {
        SessionKind::ScreenCast => {
            let created = timed(
                phases,
                "create_session",
                proxy.create_session(CreateSessionOptions::default()),
            )
            .await;
            let session = match created {
                Ok(session) => session,
                Err(e) => {
                    return Err(fault_of_reaching(
                        &e,
                        INTERFACE,
                        "creating the ScreenCast session",
                    )
                    .await);
                }
            };
            // From here on a session exists, and a step that fails would
            // leave it open: With a dialog still on the screen, when the
            // wait for a person ran out. It is ended before the fault is
            // handed on.
            let started = start_cast(&proxy, &session, asked, dialog, phases, answers).await;
            let handle = CastHandle::ScreenCast(session);
            finish(&proxy, handle, started, phases, answers).await
        }
        SessionKind::RemoteDesktop => {
            let devices = match timed(phases, "connect_remote_desktop", RemoteDesktop::new()).await
            {
                Ok(devices) => devices,
                Err(e) => {
                    return Err(fault_of_reaching(
                        &e,
                        REMOTE_DESKTOP,
                        "reaching the RemoteDesktop portal",
                    )
                    .await);
                }
            };
            answers.remote_desktop_version = Some(devices.version());
            let created = timed(
                phases,
                "create_session",
                devices.create_session(CreateSessionOptions::default()),
            )
            .await;
            let session = match created {
                Ok(session) => session,
                Err(e) => {
                    return Err(fault_of_reaching(
                        &e,
                        REMOTE_DESKTOP,
                        "creating the RemoteDesktop session",
                    )
                    .await);
                }
            };
            let both = (&proxy, &devices);
            let started = start_combined(both, &session, asked, dialog, phases, answers).await;
            let handle = CastHandle::RemoteDesktop(session);
            finish(&proxy, handle, started, phases, answers).await
        }
    }
}

/// After `Start`: End a session that fell short, and otherwise take the
/// `PipeWire` remote when `Start` named a stream to read on it.
async fn finish(
    proxy: &Screencast,
    handle: CastHandle,
    started: Result<(), Fault>,
    phases: &mut Vec<Phase>,
    answers: &CastAnswers,
) -> Result<(CastHandle, Option<CastRemote>), Fault> {
    let remote = match started {
        Ok(()) => take_remote(proxy, &handle, phases, answers).await,
        Err(fault) => Err(fault),
    };
    match remote {
        Ok(remote) => Ok((handle, remote)),
        Err(fault) => {
            if let Err(unclosed) = close(&handle).await {
                tracing::warn!("{unclosed}, after: {fault}");
            }
            Err(fault)
        }
    }
}

/// The options of `SelectSources`. On a `ScreenCast` session they carry what
/// was asked about persistence, and `persist_mode` is always sent, as it was
/// before the flags existed. On the combined session neither option is sent:
/// The portal takes them only with `SelectDevices` there.
fn sources_options(
    request: CastRequest,
    persistence: Option<&Persistence>,
) -> SelectSourcesOptions {
    let options = SelectSourcesOptions::default()
        .set_sources(SourceType::from_bits_retain(request.source_types))
        .set_cursor_mode(CursorMode::from_bits_retain(request.cursor_mode))
        .set_multiple(false);
    match persistence {
        Some(persistence) => options
            .set_persist_mode(restore_token::portal_mode(persistence.mode))
            .set_restore_token(persistence.token.as_deref()),
        None => options,
    }
}

/// The steps of a `ScreenCast` session that need the session: Select the
/// sources and start.
async fn start_cast(
    proxy: &Screencast,
    session: &Session<Screencast>,
    (request, persistence): (CastRequest, &Persistence),
    dialog: &DialogWait,
    phases: &mut Vec<Phase>,
    answers: &mut CastAnswers,
) -> Result<(), Fault> {
    timed(
        phases,
        "select_sources",
        proxy.select_sources(session, sources_options(request, Some(persistence))),
    )
    .await
    .and_then(|request| request.response())
    .map_err(|e| fault_of_portal(&e, "selecting the sources"))?;

    // The portal answers when a person has chosen what to share, so this is
    // the one step whose length is theirs. With a restore token the portal
    // may answer without asking anybody; the step is the same step either
    // way, and how long it took is what a reader judges that by.
    let started = answered_by_person(phases, dialog, "ScreenCast", async {
        proxy
            .start(session, None, StartCastOptions::default())
            .await
            .and_then(|request| request.response())
    })
    .await?;
    // Kept at once: A step after this one that fails must not lose a token
    // the portal has already used the old one up for.
    answers.issued = Some(restore_token::keep(persistence, started.restore_token()));
    answers
        .streams
        .extend(started.streams().iter().map(stream_as_sent));
    Ok(())
}

/// The steps of the combined session that need the session: Select the
/// devices, select the sources on the same session, and start it through
/// `RemoteDesktop`, whose answer holds the devices and the streams.
async fn start_combined(
    (proxy, devices): (&Screencast, &RemoteDesktop),
    session: &Session<RemoteDesktop>,
    (request, persistence): (CastRequest, &Persistence),
    dialog: &DialogWait,
    phases: &mut Vec<Phase>,
    answers: &mut CastAnswers,
) -> Result<(), Fault> {
    timed(
        phases,
        "select_devices",
        devices.select_devices(session, devices_options(persistence)),
    )
    .await
    .and_then(|request| request.response())
    .map_err(|e| fault_of_portal(&e, "selecting keyboard and pointer"))?;

    timed(
        phases,
        "select_sources",
        proxy.select_sources(session, sources_options(request, None)),
    )
    .await
    .and_then(|request| request.response())
    .map_err(|e| fault_of_portal(&e, "selecting the sources"))?;

    let started = answered_by_person(phases, dialog, "RemoteDesktop", async {
        devices
            .start(session, None, StartOptions::default())
            .await
            .and_then(|request| request.response())
    })
    .await?;
    answers.issued = Some(restore_token::keep(persistence, started.restore_token()));
    answers.devices = Some(started.devices().bits());
    answers
        .streams
        .extend(started.streams().iter().map(stream_as_sent));
    Ok(())
}

/// The options of `SelectDevices` on the combined session: The keyboard and
/// the pointer, and what the caller asked about persistence. Nothing about
/// persistence is sent unless the caller asked.
fn devices_options(
    persistence: &Persistence,
) -> ashpd::desktop::remote_desktop::SelectDevicesOptions {
    use ashpd::desktop::remote_desktop::{DeviceType, SelectDevicesOptions};

    let options =
        SelectDevicesOptions::default().set_devices(DeviceType::KEYBOARD | DeviceType::POINTER);
    if !persistence.asks_anything() {
        return options;
    }
    options
        .set_persist_mode(restore_token::portal_mode(persistence.mode))
        .set_restore_token(persistence.token.as_deref())
}

/// `OpenPipeWireRemote`, on either kind of session.
///
/// A dialog accepted with nothing selected is answered as a success with an
/// empty list (KDE Plasma 6.8.2 does this). A remote would have nothing on
/// it, and the portal refuses the call for one, so the answer is kept as
/// what it is and the call is not made.
async fn take_remote(
    proxy: &Screencast,
    handle: &CastHandle,
    phases: &mut Vec<Phase>,
    answers: &CastAnswers,
) -> Result<Option<CastRemote>, Fault> {
    if answers.streams.is_empty() {
        return Ok(None);
    }
    let fd = match handle {
        CastHandle::ScreenCast(session) => remote_of(proxy, session, phases).await,
        CastHandle::RemoteDesktop(session) => remote_of(proxy, session, phases).await,
    }?;
    Ok(Some(CastRemote {
        fd,
        received: Stamp::instrument_now("observed"),
    }))
}

async fn remote_of(
    proxy: &Screencast,
    session: &Session<impl IsScreencastSession>,
    phases: &mut Vec<Phase>,
) -> Result<OwnedFd, Fault> {
    timed(
        phases,
        "open_pipewire_remote",
        proxy.open_pipe_wire_remote(session, OpenPipeWireRemoteOptions::default()),
    )
    .await
    .map_err(|e| fault_of_portal(&e, "calling OpenPipeWireRemote"))
}

/// End a screen cast session: The `Close` method of the session object. The
/// desktop's sharing indicator goes away when the session does, and so does
/// a virtual monitor the desktop made for it.
pub(crate) async fn close(handle: &CastHandle) -> Result<(), Fault> {
    match handle {
        CastHandle::ScreenCast(session) => session
            .close()
            .await
            .map_err(|e| fault_of_portal(&e, "closing the ScreenCast session")),
        CastHandle::RemoteDesktop(session) => session
            .close()
            .await
            .map_err(|e| fault_of_portal(&e, "closing the RemoteDesktop session")),
    }
}

fn stream_as_sent(stream: &ashpd::desktop::screencast::Stream) -> CastStream {
    CastStream {
        node_id: stream.pipe_wire_node_id(),
        id: stream.id().map(str::to_owned),
        position: stream.position(),
        size: stream.size(),
        source_type: stream.source_type().map(|kind| kind.bits()),
        mapping_id: stream.mapping_id().map(str::to_owned),
        pipewire_serial: stream.pipewire_serial(),
    }
}

#[cfg(test)]
mod tests {
    use ashpd::desktop::PersistMode;

    use super::*;

    fn monitor(session: SessionKind) -> CastRequest {
        CastRequest {
            source_types: 1,
            cursor_mode: 2,
            session,
        }
    }

    /// What the options hold of persistence, as their own debug form says
    /// it: The library gives a client no reader for them.
    fn persistence_in(options: &SelectSourcesOptions) -> String {
        let said = format!("{options:?}");
        let field = |name: &str| {
            let from = said.find(name).unwrap_or(said.len());
            let end = said[from..]
                .find([',', '}'])
                .map_or(said.len(), |at| from + at);
            said[from..end].trim().to_owned()
        };
        format!("{}; {}", field("restore_token:"), field("persist_mode:"))
    }

    #[test]
    fn no_persistence_is_asked_for_unless_a_caller_asks() {
        // XDP_PERSIST_MODE_NONE. A restore token would skip the dialog the
        // capture is meant to time, and would outlive the capture.
        assert_eq!(restore_token::DO_NOT_PERSIST, 0);
        let plain = sources_options(monitor(SessionKind::ScreenCast), Some(&Persistence::none()));
        assert_eq!(
            persistence_in(&plain),
            "restore_token: None; persist_mode: Some(DoNot)"
        );

        let asked = Persistence {
            mode: restore_token::UNTIL_REVOKED,
            token: Some("t".to_owned()),
            file: None,
        };
        let persistent = sources_options(monitor(SessionKind::ScreenCast), Some(&asked));
        assert_eq!(
            persistence_in(&persistent),
            "restore_token: Some(\"t\"); persist_mode: Some(ExplicitlyRevoked)"
        );
    }

    #[test]
    fn the_combined_session_sends_persistence_with_the_devices_and_never_the_sources() {
        // The portal takes neither option with SelectSources on a remote
        // desktop session.
        let sources = sources_options(monitor(SessionKind::RemoteDesktop), None);
        assert_eq!(
            persistence_in(&sources),
            "restore_token: None; persist_mode: None"
        );
        assert_eq!(DEVICES_SELECTED, 3);
        assert_eq!(restore_token::portal_mode(1), PersistMode::Application);
        assert_eq!(restore_token::portal_mode(9), PersistMode::DoNot);
    }

    #[test]
    fn a_virtual_source_is_asked_for_by_its_bit() {
        let mut request = monitor(SessionKind::ScreenCast);
        assert!(!request.asks_virtual());
        request.source_types = 1 | VIRTUAL_SOURCE;
        assert!(request.asks_virtual());
    }
}
