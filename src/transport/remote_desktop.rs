//! The portal's remote desktop session, up to a libei connection.
//!
//! One sequence: reach the `RemoteDesktop` portal, create a session, select
//! keyboard and pointer, start it (which is where the desktop asks a person
//! for permission), take the libei socket from `ConnectToEIS`, and complete
//! the libei handshake as a sender. Every caller that needs a libei connection
//! goes through [`open`].
//!
//! Each step is timed with a start and an end on the instrument's clock. The
//! step that waits for a person is marked, so the time somebody took to answer
//! the dialog is known and is never mixed into the time the stack took.
//!
//! By default the session is opened the way a first-time caller opens it: No
//! persistence is asked for and no restore token is sent, so the dialog is
//! part of what is measured and nothing is left in the portal's permission
//! store. A caller that was given `--persist` or `--restore-token` hands in
//! what to ask, and `SelectDevices` carries it: The `persist_mode`, and the
//! token of an earlier session. The token `Start` then answers with is kept
//! where the user said (`restore_token::keep`).

use std::os::unix::net::UnixStream;

use ashpd::desktop::remote_desktop::{
    ConnectToEISOptions, DeviceType, RemoteDesktop, SelectDevicesOptions, StartOptions,
};
use ashpd::desktop::{CreateSessionOptions, Session};
use reis::ei;
use reis::tokio::EiConvertEventStream;

use super::Fault;
use super::dbus::FoundService;
use super::portal_session::{
    DialogWait, Phase, Unopened, answered_by_person, fault_of_portal, fault_of_reaching,
    reach_frontend, timed,
};
use super::restore_token::{self, Issued, Persistence};

/// The devices a session selects unless it is to send touch, in the
/// portal's bits: The keyboard and the pointer.
pub(crate) const DEVICES_SELECTED: u32 = 1 | 2;

/// The portal's bit for the touchscreen.
pub(crate) const TOUCHSCREEN: u32 = 4;

/// Which devices a session selects. Every session selects the keyboard and
/// the pointer, as it always did; one that is to send a touch selects the
/// touchscreen with them, and no other does, so that the request of a
/// session that sends none is the request it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Devices {
    #[default]
    KeyboardAndPointer,
    WithTouchscreen,
}

impl Devices {
    /// The selection in the portal's bits.
    pub(crate) fn bits(self) -> u32 {
        match self {
            Self::KeyboardAndPointer => DEVICES_SELECTED,
            Self::WithTouchscreen => DEVICES_SELECTED | TOUCHSCREEN,
        }
    }
}

const INTERFACE: &str = "org.freedesktop.portal.RemoteDesktop";

/// `ConnectToEIS` arrived in version 2 of the `RemoteDesktop` interface.
const CONNECT_TO_EIS_SINCE: u32 = 2;

/// The `ei_device` version from which a client has to answer a device's
/// `done` with `ready`.
///
/// Read in libei 1.6.0 on 2026-12-03. Its `proto/protocol.xml` has the
/// request `ei_device.ready` with `since="3"` and the text "A client
/// supporting version 3 of the `ei_device` interface must issue this request
/// in response to the `ei_device.done` event", and sending it twice for one
/// device is a protocol violation. In `src/libeis-device.c` a device that
/// was added stays in `EIS_DEVICE_STATE_AWAITING_READY` for a client at
/// version 3, `eis_device_resume` returns without resuming a device in
/// that state, and only the request moves it on. libeis announces version 3
/// only when its compositor set `EIS_FLAG_DEVICE_READY`
/// (`src/libeis-client.c`), and version 2 otherwise.
///
/// The client library here announces version 3 from its release 0.7 on and
/// never sends the request itself, so the instrument does, through
/// [`answer_done`].
pub(crate) const READY_SINCE_VERSION: u32 = 3;

/// Whether a device at this `ei_device` version waits for `ready`.
pub(crate) fn waits_for_ready(ei_device_version: u32) -> bool {
    ei_device_version >= READY_SINCE_VERSION
}

/// The `ready` the instrument sent for one device, as its own act.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReadySent {
    /// The version of the device's `ei_device` object, which is what made
    /// the request due.
    pub ei_device_version: u32,
    /// Just before the request was written, on the instrument's clock.
    pub requested_ns: u64,
    /// When the write to the socket returned.
    pub sent_ns: u64,
    /// The error of the write, when the request did not reach the socket.
    pub write_error: Option<String>,
}

/// Answer the `done` of a device that was just announced: Send `ready`
/// where the device's version has it, and say what was sent. Nothing is
/// sent, and nothing comes back, for a device of an earlier version, which
/// has no such request.
///
/// It is called once for a device, when the event stream hands out the
/// device's announcement, which it does once, after the device's `done`.
pub(crate) fn answer_done(
    device: &reis::event::Device,
    connection: &reis::event::Connection,
) -> Option<ReadySent> {
    let ei_device_version = device.device().version();
    if !waits_for_ready(ei_device_version) {
        return None;
    }
    let requested_ns = crate::timing::monotonic_now_ns();
    device.device().ready();
    let write_error = connection.flush().err().map(|error| error.to_string());
    Some(ReadySent {
        ei_device_version,
        requested_ns,
        sent_ns: crate::timing::monotonic_now_ns(),
        write_error,
    })
}

/// An open libei connection and the portal session it belongs to.
pub(crate) struct EisSession {
    pub connection: reis::event::Connection,
    pub events: EiConvertEventStream,
    /// The session, which stays open until [`close`] is called or the process
    /// leaves the bus. Dropping this value closes nothing, so every caller
    /// ends the session with [`close`] when it is done with the connection.
    pub portal_session: Session<RemoteDesktop>,
    /// The `version` property of the `RemoteDesktop` interface.
    pub remote_desktop_version: u32,
    /// What became of the restore token `Start` answered with.
    pub issued: Issued,
    /// The devices `Start` answered with, in the portal's bits: What the
    /// session was given, which a person or the desktop may have narrowed
    /// from what was selected.
    pub devices_granted: u32,
    /// How the portal was found before the first call, and the start this
    /// command asked for when it was not running.
    pub frontend: FoundService,
    pub phases: Vec<Phase>,
}

/// Open a libei connection through the portal. `client_name` is the name the
/// libei handshake gives the compositor.
///
/// A portal that is not running is started first, as a step of its own.
pub(crate) async fn open(
    client_name: &str,
    dialog: &DialogWait,
    persistence: &Persistence,
    devices: Devices,
) -> Result<EisSession, Box<Unopened>> {
    let mut phases = Vec::with_capacity(7);
    let frontend = reach_frontend(&mut phases).await;
    let mut version = None;
    let mut started = Started::default();
    let asked = Asked {
        client_name,
        persistence,
        devices,
    };
    let reached = open_reached(asked, dialog, &mut phases, (&mut version, &mut started)).await;
    match reached {
        Ok((connection, events, portal_session, remote_desktop_version)) => Ok(EisSession {
            connection,
            events,
            portal_session,
            remote_desktop_version,
            // `Start` was answered, or the session would not be open.
            issued: started
                .issued
                .unwrap_or_else(|| restore_token::keep(persistence, None)),
            devices_granted: started.devices_granted,
            frontend,
            phases,
        }),
        Err(fault) => {
            let mut unopened = Unopened::after(frontend, phases, version, fault);
            unopened.issued = started.issued;
            Err(unopened)
        }
    }
}

/// What a session is opened with.
#[derive(Clone, Copy)]
struct Asked<'a> {
    client_name: &'a str,
    persistence: &'a Persistence,
    devices: Devices,
}

/// What `Start` answered with, kept as soon as it is known.
#[derive(Default)]
struct Started {
    issued: Option<Issued>,
    devices_granted: u32,
}

/// What the steps of [`open`] yield: The connection, its events, the session
/// and the interface's version.
type Connected = (
    reis::event::Connection,
    EiConvertEventStream,
    Session<RemoteDesktop>,
    u32,
);

/// The steps of [`open`] once the portal has been looked for.
async fn open_reached(
    asked: Asked<'_>,
    dialog: &DialogWait,
    phases: &mut Vec<Phase>,
    (version, started): (&mut Option<u32>, &mut Started),
) -> Result<Connected, Fault> {
    let proxy = match timed(phases, "connect_portal", RemoteDesktop::new()).await {
        Ok(proxy) => proxy,
        Err(e) => {
            return Err(
                fault_of_reaching(&e, INTERFACE, "reaching the RemoteDesktop portal").await,
            );
        }
    };
    let remote_desktop_version = proxy.version();
    *version = Some(remote_desktop_version);
    if remote_desktop_version < CONNECT_TO_EIS_SINCE {
        return Err(Fault::not_available(format!(
            "the RemoteDesktop portal is version {remote_desktop_version}, and ConnectToEIS \
             needs version {CONNECT_TO_EIS_SINCE}"
        )));
    }

    let created = timed(
        phases,
        "create_session",
        proxy.create_session(CreateSessionOptions::default()),
    )
    .await;
    let portal_session = match created {
        Ok(session) => session,
        Err(e) => {
            return Err(
                fault_of_reaching(&e, INTERFACE, "creating the RemoteDesktop session").await,
            );
        }
    };

    // From here on a session exists, and a step that fails would leave it
    // open: With a dialog still on the screen, when the wait for a person ran
    // out. It is ended before the fault is handed on.
    match connect_through(&proxy, &portal_session, asked, dialog, (phases, started)).await {
        Ok((connection, events)) => {
            Ok((connection, events, portal_session, remote_desktop_version))
        }
        Err(fault) => {
            if let Err(unclosed) = close(&portal_session).await {
                tracing::warn!("{unclosed}, after: {fault}");
            }
            Err(fault)
        }
    }
}

/// The options of `SelectDevices`: The keyboard and the pointer, the
/// touchscreen for a session that is to send a touch, and what the caller
/// asked about persistence. Nothing about persistence is sent unless the
/// caller asked, so a session without the flags is the request it always
/// was.
pub(crate) fn devices_options(persistence: &Persistence, devices: Devices) -> SelectDevicesOptions {
    let selected = match devices {
        Devices::KeyboardAndPointer => DeviceType::KEYBOARD | DeviceType::POINTER,
        Devices::WithTouchscreen => {
            DeviceType::KEYBOARD | DeviceType::POINTER | DeviceType::TOUCHSCREEN
        }
    };
    let options = SelectDevicesOptions::default().set_devices(selected);
    if !persistence.asks_anything() {
        return options;
    }
    options
        .set_persist_mode(restore_token::portal_mode(persistence.mode))
        .set_restore_token(persistence.token.as_deref())
}

/// The steps of [`open`] that need a session: Select the devices, start, take
/// the libei socket and complete the handshake.
async fn connect_through(
    proxy: &RemoteDesktop,
    portal_session: &Session<RemoteDesktop>,
    Asked {
        client_name,
        persistence,
        devices,
    }: Asked<'_>,
    dialog: &DialogWait,
    (phases, kept): (&mut Vec<Phase>, &mut Started),
) -> Result<(reis::event::Connection, EiConvertEventStream), Fault> {
    timed(
        phases,
        "select_devices",
        proxy.select_devices(portal_session, devices_options(persistence, devices)),
    )
    .await
    .and_then(|request| request.response())
    .map_err(|e| {
        let selecting = match devices {
            Devices::KeyboardAndPointer => "selecting keyboard and pointer",
            Devices::WithTouchscreen => "selecting keyboard, pointer and touchscreen",
        };
        fault_of_portal(&e, selecting)
    })?;

    // The portal answers when a person has decided, so this is the one step
    // whose length is theirs. With a restore token the portal may answer
    // without asking anybody; the step is the same step either way, and how
    // long it took is what a reader judges that by.
    let started = answered_by_person(phases, dialog, "RemoteDesktop", async {
        proxy
            .start(portal_session, None, StartOptions::default())
            .await
            .and_then(|request| request.response())
    })
    .await?;
    // Kept at once, and handed to the caller at once: A step after this one
    // that fails must not lose a token the portal has already used the old
    // one up for, or the record that one was issued.
    kept.issued = Some(restore_token::keep(persistence, started.restore_token()));
    kept.devices_granted = started.devices().bits();

    let eis_fd = timed(
        phases,
        "connect_to_eis",
        proxy.connect_to_eis(portal_session, ConnectToEISOptions::default()),
    )
    .await
    .map_err(|e| fault_of_portal(&e, "calling ConnectToEIS"))?;

    let stream = UnixStream::from(eis_fd);
    stream
        .set_nonblocking(true)
        .map_err(|e| Fault::failed(format!("preparing the libei socket: {e}")))?;
    let context = ei::Context::new(stream)
        .map_err(|e| Fault::failed(format!("wrapping the libei socket: {e}")))?;
    timed(
        phases,
        "handshake",
        context.handshake_tokio(client_name, ei::handshake::ContextType::Sender),
    )
    .await
    .map_err(|e| Fault::failed(format!("the libei handshake: {e}")))
}

/// End a remote desktop session: The `Close` method of the session object.
/// The compositor takes the libei devices away when the session ends.
pub(crate) async fn close(session: &Session<RemoteDesktop>) -> Result<(), Fault> {
    session
        .close()
        .await
        .map_err(|e| fault_of_portal(&e, "closing the RemoteDesktop session"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_is_due_from_version_three_of_the_device_interface_on() {
        assert!(!waits_for_ready(1));
        assert!(!waits_for_ready(2));
        assert!(waits_for_ready(3));
        assert!(waits_for_ready(4));
    }

    #[test]
    fn a_session_selects_the_touchscreen_only_when_it_is_to_send_a_touch() {
        // What every session selected before touch, and still does.
        assert_eq!(Devices::default(), Devices::KeyboardAndPointer);
        assert_eq!(Devices::KeyboardAndPointer.bits(), DEVICES_SELECTED);
        assert_eq!(DEVICES_SELECTED, 3);
        assert_eq!(Devices::WithTouchscreen.bits(), 7);
        assert_eq!(
            Devices::WithTouchscreen.bits(),
            (DeviceType::KEYBOARD | DeviceType::POINTER | DeviceType::TOUCHSCREEN).bits()
        );
    }
}
