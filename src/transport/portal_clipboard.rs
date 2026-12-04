//! The portal's clipboard, which belongs to a remote desktop session.
//!
//! `org.freedesktop.portal.Clipboard` has no session of its own. A caller
//! creates a `RemoteDesktop` session, asks for the clipboard on it with
//! `RequestClipboard` before the session is started, and starts the session,
//! which is where the desktop asks a person for permission. The answer says
//! whether the clipboard was enabled. This is the only route to the clipboard
//! on a desktop that offers no data-control protocol.
//!
//! [`open`] is that sequence, each step timed. Reading and setting a
//! selection are the calls a caller then makes on the session.
//!
//! The interface's two signals are read from the bus messages themselves and
//! not through the portal library's typed streams. Those drop a signal whose
//! body is not of the one type they expect, and hand on only the keys of the
//! options they know, so a desktop that sends another shape looked like one
//! that sent nothing. GNOME Shell 48.7 does: Its `SelectionOwnerChanged`
//! carries `mime_types` as `(as)`, a structure that holds the array, where
//! the interface's description has the array itself (seen on 2026-11-27).
//! Here a signal is handed on as it was sent, with the signature of its body
//! and of every option.

use std::collections::HashMap;
use std::os::fd::OwnedFd;

use ashpd::desktop::clipboard::{Clipboard, RequestClipboardOptions, SetSelectionOptions};
use ashpd::desktop::remote_desktop::{
    DeviceType, RemoteDesktop, SelectDevicesOptions, StartOptions,
};
use ashpd::desktop::{CreateSessionOptions, Session};

use futures::{Stream, StreamExt};
use zbus::{OwnedObjectPath, OwnedVariant};

use super::Fault;
use super::dbus::{self, FoundService};
use super::portal_session::{
    DialogWait, Phase, Unopened, answered_by_person, fault_of_portal, fault_of_reaching,
    reach_frontend, timed,
};
use crate::record::Native;

const REMOTE_DESKTOP: &str = "org.freedesktop.portal.RemoteDesktop";
const CLIPBOARD: &str = "org.freedesktop.portal.Clipboard";

/// A started remote desktop session on which the clipboard was asked for.
pub(crate) struct ClipboardSession {
    pub clipboard: Clipboard,
    /// The session, which stays open until [`close`] is called or the process
    /// leaves the bus. Dropping this value closes nothing.
    pub portal_session: Session<RemoteDesktop>,
    pub clipboard_version: u32,
    pub remote_desktop_version: u32,
    /// Whether the portal's answer to `Start` says the clipboard is enabled.
    pub clipboard_enabled: bool,
    /// How the portal was found before the first call, and the start this
    /// command asked for when it was not running.
    pub frontend: FoundService,
    pub phases: Vec<Phase>,
}

/// Open a remote desktop session with the clipboard asked for.
///
/// A portal that is not running is started first, as a step of its own.
pub(crate) async fn open(dialog: &DialogWait) -> Result<ClipboardSession, Box<Unopened>> {
    let mut phases = Vec::with_capacity(7);
    let frontend = reach_frontend(&mut phases).await;
    match open_reached(dialog, &mut phases).await {
        Ok((proxy, clipboard, portal_session, clipboard_enabled)) => Ok(ClipboardSession {
            clipboard_version: clipboard.version(),
            remote_desktop_version: proxy.version(),
            clipboard,
            portal_session,
            clipboard_enabled,
            frontend,
            phases,
        }),
        // Two interfaces are reached here, so no one version stands for the
        // session.
        Err(fault) => Err(Unopened::after(frontend, phases, None, fault)),
    }
}

async fn open_reached(
    dialog: &DialogWait,
    phases: &mut Vec<Phase>,
) -> Result<(RemoteDesktop, Clipboard, Session<RemoteDesktop>, bool), Fault> {
    let proxy = match timed(phases, "connect_portal", RemoteDesktop::new()).await {
        Ok(proxy) => proxy,
        Err(e) => {
            return Err(
                fault_of_reaching(&e, REMOTE_DESKTOP, "reaching the RemoteDesktop portal").await,
            );
        }
    };
    let clipboard = match timed(phases, "connect_clipboard", Clipboard::new()).await {
        Ok(clipboard) => clipboard,
        Err(e) => {
            return Err(fault_of_reaching(&e, CLIPBOARD, "reaching the Clipboard portal").await);
        }
    };
    let created = timed(
        phases,
        "create_session",
        proxy.create_session(CreateSessionOptions::default()),
    )
    .await;
    let portal_session = match created {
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

    // From here on a session exists, and a step that fails would leave it
    // open, with a dialog still on the screen when the wait for a person ran
    // out. It is ended before the fault is handed on.
    match start_with_clipboard(&proxy, &clipboard, &portal_session, dialog, phases).await {
        Ok(clipboard_enabled) => Ok((proxy, clipboard, portal_session, clipboard_enabled)),
        Err(fault) => {
            if let Err(unclosed) = close(&portal_session).await {
                tracing::warn!("{unclosed}, after: {fault}");
            }
            Err(fault)
        }
    }
}

/// The steps that need a session: Ask for the clipboard, select the devices,
/// and start. The answer is whether the clipboard was enabled.
async fn start_with_clipboard(
    proxy: &RemoteDesktop,
    clipboard: &Clipboard,
    portal_session: &Session<RemoteDesktop>,
    dialog: &DialogWait,
    phases: &mut Vec<Phase>,
) -> Result<bool, Fault> {
    // The clipboard has to be asked for before the session is started.
    timed(
        phases,
        "request_clipboard",
        clipboard.request(portal_session, RequestClipboardOptions::default()),
    )
    .await
    .map_err(|e| fault_of_portal(&e, "calling RequestClipboard"))?;

    timed(
        phases,
        "select_devices",
        proxy.select_devices(
            portal_session,
            SelectDevicesOptions::default().set_devices(DeviceType::KEYBOARD | DeviceType::POINTER),
        ),
    )
    .await
    .and_then(|request| request.response())
    .map_err(|e| fault_of_portal(&e, "selecting keyboard and pointer"))?;

    let started = answered_by_person(phases, dialog, "RemoteDesktop", async {
        proxy
            .start(portal_session, None, StartOptions::default())
            .await
            .and_then(|request| request.response())
    })
    .await?;
    Ok(started.is_clipboard_enabled())
}

/// One entry of a signal's options dictionary, as sent.
#[derive(Debug, Clone)]
pub(crate) struct SentOption {
    pub key: String,
    /// The D-Bus signature of the value the entry's variant holds.
    pub signature: String,
    pub value: Native,
}

/// A `SelectionOwnerChanged` signal, as sent.
#[derive(Debug, Clone)]
pub(crate) struct OwnerChanged {
    /// The signature of the signal's body.
    pub body_signature: String,
    /// The session's object path and every entry of the options, or why a
    /// body of this signature was not read as the two.
    pub sent: Result<(String, Vec<SentOption>), String>,
}

/// A `SelectionTransfer` signal, as sent.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Transfer {
    pub body_signature: String,
    /// The session's object path, the mime type and the serial, or why a body
    /// of this signature was not read as the three.
    pub sent: Result<(String, String, u32), String>,
}

/// The entries of an options dictionary, each with the signature of its
/// value. A dictionary has no order of its own, so they are put in the order
/// of their keys and two captures of one signal read alike.
fn sent_options(entries: &HashMap<String, OwnedVariant>) -> Vec<SentOption> {
    let mut options: Vec<SentOption> = entries
        .iter()
        .map(|(key, value)| SentOption {
            key: key.clone(),
            signature: value.value_signature().to_string(),
            value: dbus::native_of(value),
        })
        .collect();
    options.sort_by(|a, b| a.key.cmp(&b.key));
    options
}

/// The signature of a body as the message's header has it: The types of the
/// arguments one after another, with no parentheses around the whole, which
/// would be the signature of one structure.
fn wire_signature(body: &zbus::message::Body) -> String {
    body.signature().to_string_no_parens()
}

fn owner_changed_of(message: &zbus::Message) -> OwnerChanged {
    let body = message.body();
    OwnerChanged {
        body_signature: wire_signature(&body),
        sent: body
            .deserialize::<(OwnedObjectPath, HashMap<String, OwnedVariant>)>()
            .map(|(session, entries)| (session.as_str().to_owned(), sent_options(&entries)))
            .map_err(|error| error.to_string()),
    }
}

fn transfer_of(message: &zbus::Message) -> Transfer {
    let body = message.body();
    Transfer {
        body_signature: wire_signature(&body),
        sent: body
            .deserialize::<(OwnedObjectPath, String, u32)>()
            .map(|(session, mime_type, serial)| (session.as_str().to_owned(), mime_type, serial))
            .map_err(|error| error.to_string()),
    }
}

/// Subscribe to `SelectionOwnerChanged`. Every signal that arrives is handed
/// on, whatever its body holds.
pub(crate) async fn owner_changes(
    session: &ClipboardSession,
) -> Result<impl Stream<Item = OwnerChanged> + use<>, Fault> {
    session
        .clipboard
        .receive_signal("SelectionOwnerChanged")
        .await
        .map(|signals| signals.map(|message| owner_changed_of(&message)))
        .map_err(|e| dbus::fault_of_zbus(&e, "subscribing to SelectionOwnerChanged"))
}

/// Subscribe to `SelectionTransfer`. Every signal that arrives is handed on,
/// whatever its body holds.
pub(crate) async fn transfers(
    session: &ClipboardSession,
) -> Result<impl Stream<Item = Transfer> + use<>, Fault> {
    session
        .clipboard
        .receive_signal("SelectionTransfer")
        .await
        .map(|signals| signals.map(|message| transfer_of(&message)))
        .map_err(|e| dbus::fault_of_zbus(&e, "subscribing to SelectionTransfer"))
}

/// `SelectionRead`: The pipe the selection's content arrives through, as one
/// mime type.
pub(crate) async fn read(session: &ClipboardSession, mime_type: &str) -> Result<OwnedFd, Fault> {
    session
        .clipboard
        .selection_read(&session.portal_session, mime_type)
        .await
        .map(Into::into)
        .map_err(|e| fault_of_portal(&e, "calling SelectionRead"))
}

/// `SetSelection`: The session offers content as these mime types.
pub(crate) async fn set_selection(
    session: &ClipboardSession,
    mime_types: &[&str],
) -> Result<(), Fault> {
    session
        .clipboard
        .set_selection(
            &session.portal_session,
            SetSelectionOptions::default().set_mime_types(mime_types),
        )
        .await
        .map_err(|e| fault_of_portal(&e, "calling SetSelection"))
}

/// `SelectionWrite`: The pipe to write the content into, for the transfer
/// the portal asked for with this serial.
pub(crate) async fn write(session: &ClipboardSession, serial: u32) -> Result<OwnedFd, Fault> {
    session
        .clipboard
        .selection_write(&session.portal_session, serial)
        .await
        .map(Into::into)
        .map_err(|e| fault_of_portal(&e, "calling SelectionWrite"))
}

/// `SelectionWriteDone`: Whether the transfer with this serial succeeded.
pub(crate) async fn write_done(
    session: &ClipboardSession,
    serial: u32,
    success: bool,
) -> Result<(), Fault> {
    session
        .clipboard
        .selection_write_done(&session.portal_session, serial, success)
        .await
        .map_err(|e| fault_of_portal(&e, "calling SelectionWriteDone"))
}

/// End the session: The `Close` method of the session object.
pub(crate) async fn close(session: &Session<RemoteDesktop>) -> Result<(), Fault> {
    session
        .close()
        .await
        .map_err(|e| fault_of_portal(&e, "closing the RemoteDesktop session"))
}

#[cfg(test)]
mod tests {
    use zbus::{Structure, Variant};

    use super::*;

    const SESSION: &str = "/org/freedesktop/portal/desktop/session/1_73/dsisee_1";
    const TYPES: [&str; 3] = ["UTF8_STRING", "text/plain;charset=utf-8", "text/plain"];

    fn owned(value: &Variant<'_>) -> OwnedVariant {
        value.try_to_owned().unwrap()
    }

    fn owner_changed(options: HashMap<&str, Variant<'_>>) -> zbus::Message {
        zbus::Message::signal(
            "/org/freedesktop/portal/desktop",
            CLIPBOARD,
            "SelectionOwnerChanged",
        )
        .build(&(zbus::ObjectPath::try_from(SESSION).unwrap(), options))
        .unwrap()
    }

    fn option<'a>(options: &'a [SentOption], key: &str) -> &'a SentOption {
        options.iter().find(|option| option.key == key).unwrap()
    }

    #[test]
    fn an_option_keeps_the_signature_it_was_sent_with() {
        // As the interface describes it: The array itself.
        let bare = owned(&Variant::from(TYPES.to_vec()));
        // As GNOME Shell 48.7 sends it: A structure that holds the array.
        let wrapped = owned(&Variant::Structure(
            Structure::builder()
                .add_field(TYPES.to_vec())
                .build()
                .unwrap(),
        ));
        let entries = HashMap::from([
            ("mime_types".to_owned(), wrapped),
            ("bare".to_owned(), bare),
            ("session_is_owner".to_owned(), owned(&Variant::Bool(true))),
        ]);
        let options = sent_options(&entries);
        let keys: Vec<&str> = options.iter().map(|option| option.key.as_str()).collect();
        assert_eq!(keys, ["bare", "mime_types", "session_is_owner"]);
        assert_eq!(option(&options, "bare").signature, "as");
        assert_eq!(option(&options, "mime_types").signature, "(as)");
        assert_eq!(option(&options, "session_is_owner").signature, "b");
        assert_eq!(
            option(&options, "bare").value.to_text(),
            "[UTF8_STRING, text/plain;charset=utf-8, text/plain]"
        );
        assert_eq!(
            option(&options, "mime_types").value.to_text(),
            "[[UTF8_STRING, text/plain;charset=utf-8, text/plain]]"
        );
        assert!(matches!(
            option(&options, "session_is_owner").value,
            Native::Bool(true)
        ));
    }

    #[test]
    fn a_signal_is_read_from_its_message_whichever_way_the_types_were_sent() {
        let wrapped = Variant::Structure(
            Structure::builder()
                .add_field(TYPES.to_vec())
                .build()
                .unwrap(),
        );
        for (types, signature) in [(Variant::from(TYPES.to_vec()), "as"), (wrapped, "(as)")] {
            let message = owner_changed(HashMap::from([
                ("mime_types", types),
                ("session_is_owner", Variant::Bool(false)),
            ]));
            let read = owner_changed_of(&message);
            assert_eq!(read.body_signature, "oa{sv}");
            let (session, options) = read.sent.unwrap();
            assert_eq!(session, SESSION);
            assert_eq!(options.len(), 2);
            assert_eq!(option(&options, "mime_types").signature, signature);
        }
        // A signal with no option is read, and has none.
        let (_, options) = owner_changed_of(&owner_changed(HashMap::new()))
            .sent
            .unwrap();
        assert!(options.is_empty());
    }

    #[test]
    fn a_body_of_another_shape_is_handed_on_with_its_signature_and_never_dropped() {
        let odd = zbus::Message::signal(
            "/org/freedesktop/portal/desktop",
            CLIPBOARD,
            "SelectionOwnerChanged",
        )
        .build(&("not a session", 7u32))
        .unwrap();
        let read = owner_changed_of(&odd);
        assert_eq!(read.body_signature, "su");
        assert!(read.sent.is_err());
        let unread = transfer_of(&odd);
        assert_eq!(unread.body_signature, "su");
        assert!(unread.sent.is_err());

        let asked = zbus::Message::signal(
            "/org/freedesktop/portal/desktop",
            CLIPBOARD,
            "SelectionTransfer",
        )
        .build(&(
            zbus::ObjectPath::try_from(SESSION).unwrap(),
            "text/plain",
            12u32,
        ))
        .unwrap();
        let transfer = transfer_of(&asked);
        assert_eq!(transfer.body_signature, "osu");
        assert_eq!(
            transfer.sent,
            Ok((SESSION.to_owned(), "text/plain".to_owned(), 12))
        );
    }
}
