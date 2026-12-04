//! The portal's clipboard, watched and set through a `RemoteDesktop` session.
//!
//! This is the route of a desktop that offers no data-control protocol, GNOME
//! among them. Watching: The session is opened with the clipboard asked for,
//! and the portal's `SelectionOwnerChanged` signals are recorded as they
//! arrive: Every entry of the options dictionary with its D-Bus signature and
//! its value, and beside them the mime types read from it and whether the
//! session itself is the owner. The mime types are read whether they came as
//! `as`, which is what the interface describes, or as `(as)`, which is what
//! GNOME Shell 48.7 sent on 2026-11-27. Content is read only when the command
//! asked for it, with `SelectionRead`, and what is recorded of it is its
//! length, its SHA-256 and when it arrived.
//!
//! Setting, which only `dsido` does: `SetSelection` offers the content's mime
//! types, and each `SelectionTransfer` the portal then sends is answered by
//! writing the content into the pipe `SelectionWrite` hands out.
//!
//! Nothing is assumed of a pipe the portal hands out. The one `SelectionRead`
//! returned on GNOME Shell 48.7 was non-blocking and had nothing in it yet
//! when the call answered: A single read of it fails with `EAGAIN` and says
//! nothing about the content. So both pipes are made non-blocking here and
//! handed to the runtime's pipe types, which wait on them: The read goes
//! on until the source closes its end, the size limit or the time a read
//! may take, and the write until the reader has taken everything.
//!
//! The interface has no signal for the selection as it is when the session
//! starts, so a watch sees changes and not the present state, and the records
//! say only what arrived.

use std::os::fd::OwnedFd;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::unix::pipe;

use super::content::{self, ContentLimits, ContentRead, ContentSeen, Ended};
use crate::capture::Gates;
use crate::cli::RequestedWindow;
use crate::dissect::protocols::portal;
use crate::dissector::{Descriptor, Dissector, FellShort};
use crate::record::{Correlation, Initiative, Kind, Native, Record};
use crate::timing::{self, ClockSource, Stamp};
use crate::transport::Fault;
use crate::transport::portal_clipboard::{
    self, ClipboardSession, OwnerChanged, SentOption, Transfer,
};
use crate::transport::portal_session::{self, DialogWait, Phase};

/// The watching dissector's mechanism.
pub(crate) const WATCH: (&str, &str) = ("portal-clipboard", "clipboard.portal");
/// The setting driver's mechanism.
pub(crate) const SET: (&str, &str) = ("set-portal-clipboard", "clipboard.set_portal");

/// What a watch through the portal is asked to do.
#[derive(Debug, Clone)]
pub(crate) struct WatchPlan {
    pub duration: Duration,
    pub read: bool,
    pub mime_types: Vec<String>,
    pub limits: ContentLimits,
}

/// What a set through the portal is asked to do.
#[derive(Debug, Clone)]
pub(crate) struct SetPlan {
    pub content: Vec<u8>,
    pub mime_types: Vec<String>,
    pub hold: Duration,
    pub keep_bytes: usize,
}

fn instrument(role: &str, value_ns: u64) -> Stamp {
    Stamp {
        clock: ClockSource::InstrumentArrival,
        value_ns,
        role: role.to_owned(),
    }
}

/// The member that holds the interface versions. A session that was not
/// opened has none: Two interfaces are reached, and the transport names no
/// one version for the pair.
const VERSION_MEMBER: &str = "clipboard_version";

fn phase_record(mechanism: (&'static str, &'static str), phase: &Phase) -> Record {
    portal::step_record(mechanism, phase)
}

/// What opening the session showed: How the portal was found, each step, the
/// interface versions, and whether the clipboard was enabled.
fn session_records(
    mechanism: (&'static str, &'static str),
    session: &ClipboardSession,
) -> Vec<Record> {
    let now_ns = timing::monotonic_now_ns();
    let mut records = vec![portal::found_before_record(mechanism, &session.frontend)];
    records.extend(
        session
            .phases
            .iter()
            .map(|phase| phase_record(mechanism, phase)),
    );
    records.push(Record::observed_at(
        mechanism,
        VERSION_MEMBER,
        Kind::Snapshot,
        Native::Map(vec![
            ("version".to_owned(), Native::U32(session.clipboard_version)),
            (
                "remote_desktop_version".to_owned(),
                Native::U32(session.remote_desktop_version),
            ),
        ]),
        now_ns,
    ));
    records.push(enabled_record(mechanism, session.clipboard_enabled, now_ns));
    records
}

/// The portal's answer to `Start` about the clipboard.
fn enabled_record(
    mechanism: (&'static str, &'static str),
    enabled: bool,
    arrival_ns: u64,
) -> Record {
    Record::observed_at(
        mechanism,
        "clipboard_enabled",
        Kind::Snapshot,
        Native::Map(vec![("enabled".to_owned(), Native::Bool(enabled))]),
        arrival_ns,
    )
}

/// What the options of a `SelectionOwnerChanged` say of the mime types.
#[derive(Debug, Clone, PartialEq)]
enum MimeTypesSent {
    /// The list, which is empty when the selection was cleared.
    Listed(Vec<String>),
    /// The options have no `mime_types`.
    Missing,
    /// The key is there with a value that is no list of strings, and why.
    Unread(String),
}

fn strings_of(value: &Native) -> Option<Vec<String>> {
    value
        .as_list()?
        .iter()
        .map(|item| item.as_str().map(str::to_owned))
        .collect()
}

/// The mime types of a signal's options. The interface describes the value
/// as an array of strings, `as`. GNOME Shell 48.7 sends a structure that
/// holds that array, `(as)`, and either is read. Anything else is not guessed
/// at.
fn mime_types_sent(options: &[SentOption]) -> MimeTypesSent {
    let Some(sent) = options.iter().find(|option| option.key == "mime_types") else {
        return MimeTypesSent::Missing;
    };
    let listed = match sent.signature.as_str() {
        "as" => strings_of(&sent.value),
        "(as)" => match sent.value.as_list() {
            Some([array]) => strings_of(array),
            _ => None,
        },
        _ => None,
    };
    listed.map_or_else(
        || {
            MimeTypesSent::Unread(format!(
                "`mime_types` arrived with the signature `{}`, which is neither `as` nor `(as)`",
                sent.signature
            ))
        },
        MimeTypesSent::Listed,
    )
}

/// What a `SelectionOwnerChanged` says, read from the signal as sent: The
/// mime types, and whether the session owns the selection when the signal
/// says so with a boolean.
fn announced(change: &OwnerChanged) -> (MimeTypesSent, Option<bool>) {
    match &change.sent {
        Ok((_, options)) => (
            mime_types_sent(options),
            options
                .iter()
                .find(|option| option.key == "session_is_owner")
                .and_then(|option| match option.value {
                    Native::Bool(is_owner) => Some(is_owner),
                    _ => None,
                }),
        ),
        Err(why) => (
            MimeTypesSent::Unread(format!(
                "the signal's body, of signature `{}`, was not read: {why}",
                change.body_signature
            )),
            None,
        ),
    }
}

/// `SelectionOwnerChanged`, as sent: The signature of its body, the session
/// it names, and every entry of its options with the entry's signature.
/// Beside them is what was read of the options: `mime_types` as a list, left
/// out when the options have no such key and not read when its value is of
/// another shape, and `session_is_owner` only when the portal sent it.
fn owner_changed_record(
    mechanism: (&'static str, &'static str),
    change: &OwnerChanged,
    arrival_ns: u64,
) -> Record {
    let mut fields = vec![(
        "body_signature".to_owned(),
        Native::Str(change.body_signature.clone()),
    )];
    match &change.sent {
        Ok((session_handle, options)) => {
            fields.push((
                "session_handle".to_owned(),
                Native::Str(session_handle.clone()),
            ));
            fields.push((
                "options".to_owned(),
                Native::List(
                    options
                        .iter()
                        .map(|option| {
                            Native::Map(vec![
                                ("key".to_owned(), Native::Str(option.key.clone())),
                                (
                                    "signature".to_owned(),
                                    Native::Str(option.signature.clone()),
                                ),
                                ("value".to_owned(), option.value.clone()),
                            ])
                        })
                        .collect(),
                ),
            ));
        }
        Err(why) => fields.push(("options".to_owned(), Native::not_read(why.clone()))),
    }
    let (mime_types, session_is_owner) = announced(change);
    match mime_types {
        MimeTypesSent::Listed(mime_types) => fields.push((
            "mime_types".to_owned(),
            Native::List(mime_types.into_iter().map(Native::Str).collect()),
        )),
        MimeTypesSent::Missing => {}
        MimeTypesSent::Unread(why) => fields.push(("mime_types".to_owned(), Native::not_read(why))),
    }
    if let Some(is_owner) = session_is_owner {
        fields.push(("session_is_owner".to_owned(), Native::Bool(is_owner)));
    }
    Record::observed_at(
        mechanism,
        "selection_owner_changed",
        Kind::Event,
        Native::Map(fields),
        arrival_ns,
    )
}

/// `SelectionTransfer`, as sent: The signature of its body, the session it
/// names, the mime type asked for and the serial of the transfer. A body of
/// another shape names no transfer to answer, and its record says why it was
/// not read.
fn transfer_record(transfer: &Transfer, arrival_ns: u64) -> Record {
    let mut fields = vec![(
        "body_signature".to_owned(),
        Native::Str(transfer.body_signature.clone()),
    )];
    let mut serial_sent = None;
    match &transfer.sent {
        Ok((session_handle, mime_type, serial)) => {
            fields.extend([
                (
                    "session_handle".to_owned(),
                    Native::Str(session_handle.clone()),
                ),
                ("mime_type".to_owned(), Native::Str(mime_type.clone())),
                ("serial".to_owned(), Native::U32(*serial)),
            ]);
            serial_sent = Some(*serial);
        }
        Err(why) => {
            let unread = || {
                Native::not_read(format!(
                    "the signal's body, of signature `{}`, was not read as a session, a mime \
                     type and a serial: {why}",
                    transfer.body_signature
                ))
            };
            fields.extend([
                ("mime_type".to_owned(), unread()),
                ("serial".to_owned(), unread()),
            ]);
        }
    }
    let mut record = Record::observed_at(
        SET,
        "selection_transfer",
        Kind::Event,
        Native::Map(fields),
        arrival_ns,
    );
    record.correlation = serial_sent.map(|serial| Correlation::Id(u64::from(serial)));
    record
}

/// A call the instrument made on the session, with when it asked and when
/// the portal answered, and the error when it gave one.
fn call_record(
    mechanism: (&'static str, &'static str),
    member: &str,
    mut fields: Vec<(String, Native)>,
    answer: Option<&Fault>,
    (requested_ns, answered_ns): (u64, u64),
) -> Record {
    fields.push((
        "answer".to_owned(),
        answer.map_or_else(
            || Native::Str("ok".to_owned()),
            |fault| Native::not_read(fault.to_string()),
        ),
    ));
    let mut record = Record::observed_at(
        mechanism,
        member,
        Kind::Op {
            initiative: Initiative::ProtocolPush,
        },
        Native::Map(fields),
        answered_ns,
    );
    record.stamps = vec![
        instrument("requested", requested_ns),
        instrument("answered", answered_ns),
    ];
    record
}

/// What a read through `SelectionRead` saw.
fn received_record(read: u64, mime_type: &str, requested_ns: u64, seen: &ContentSeen) -> Record {
    let mut fields = vec![
        ("read".to_owned(), Native::U64(read)),
        ("selection".to_owned(), Native::Str("selection".to_owned())),
        ("mime_type".to_owned(), Native::Str(mime_type.to_owned())),
    ];
    fields.extend(content::content_fields(seen));
    let mut record = Record::observed_at(
        WATCH,
        "received",
        Kind::Event,
        Native::Map(fields),
        seen.end_ns,
    );
    record.correlation = Some(Correlation::Positional(read));
    let mut stamps = vec![instrument("requested", requested_ns)];
    stamps.extend(seen.first_byte_ns.map(|at| instrument("first_byte", at)));
    stamps.push(instrument("ended", seen.end_ns));
    record.stamps = stamps;
    record
}

/// Put a descriptor the portal handed out into non-blocking mode, which the
/// runtime's pipe types need of it and do not do themselves for a
/// descriptor they are not to check.
fn nonblocking(handed: OwnedFd) -> Result<OwnedFd, String> {
    rustix::io::ioctl_fionbio(&handed, true)
        .map_err(|error| format!("the pipe could not be made non-blocking: {error}"))?;
    Ok(handed)
}

fn not_waited_on(error: &std::io::Error) -> String {
    format!("the pipe could not be waited on: {error}")
}

/// Read a selection's content off the pipe the portal handed out: Wait until
/// it can be read, read, and again, until the source closes its end, the
/// size limit is reached or the time a read may take is over. A pipe that
/// never becomes readable in that time ended as timed out, with no byte,
/// which is not a failure of the read. A command that is ended ends the read
/// with it, and what was read until then is what is recorded.
///
/// The portal does not say which kind of descriptor it hands out, so it is
/// not held to being a pipe (`from_owned_fd_unchecked`): Whatever it is, it
/// is made non-blocking and waited on. A blocking read would hold a thread
/// for as long as the source sends nothing, and a single read of a
/// non-blocking descriptor fails before the source has written.
async fn read_content(
    handed: OwnedFd,
    limits: ContentLimits,
    window: &RequestedWindow,
) -> ContentSeen {
    let mut content = ContentRead::begin(limits);
    let waited_on = nonblocking(handed).and_then(|handed| {
        pipe::Receiver::from_owned_fd_unchecked(handed).map_err(|error| not_waited_on(&error))
    });
    let mut source = match waited_on {
        Ok(source) => source,
        Err(why) => return content.finish(Ended::Failed(why), timing::monotonic_now_ns()),
    };
    let mut buffer = vec![0u8; 64 * 1024];
    let reading = async {
        loop {
            match source.read(&mut buffer).await {
                Ok(0) => return Ended::EndOfData,
                Ok(count) => {
                    if !content.feed(&buffer[..count], timing::monotonic_now_ns()) {
                        return Ended::LimitReached;
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) => return Ended::Failed(error.to_string()),
            }
        }
    };
    let ended = tokio::select! {
        ended = tokio::time::timeout(limits.read_timeout, reading) => {
            ended.unwrap_or(Ended::TimedOut)
        }
        () = window.until_cut() => Ended::WindowClosed,
    };
    content.finish(ended, timing::monotonic_now_ns())
}

/// Read the selection the portal just announced, as the first wanted mime
/// type it names, and record the call and what came through.
async fn read_announced(
    session: &ClipboardSession,
    plan: &WatchPlan,
    offered: &[String],
    read: u64,
    window: &RequestedWindow,
    records: &mut Vec<Record>,
) {
    let Some(mime_type) = content::mime_to_read(offered, &plan.mime_types) else {
        records.push(Record::observed_at(
            WATCH,
            "content_not_read",
            Kind::Snapshot,
            Native::Map(vec![
                ("selection".to_owned(), Native::Str("selection".to_owned())),
                (
                    "reason".to_owned(),
                    Native::Str(
                        if plan.mime_types.is_empty() {
                            "the selection names no text mime type"
                        } else {
                            "the selection names none of the mime types asked for"
                        }
                        .to_owned(),
                    ),
                ),
                (
                    "offered".to_owned(),
                    Native::List(offered.iter().cloned().map(Native::Str).collect()),
                ),
            ]),
            timing::monotonic_now_ns(),
        ));
        return;
    };
    let requested_ns = timing::monotonic_now_ns();
    let handed = portal_clipboard::read(session, mime_type).await;
    let answered_ns = timing::monotonic_now_ns();
    let fields = vec![
        ("read".to_owned(), Native::U64(read)),
        ("mime_type".to_owned(), Native::Str(mime_type.to_owned())),
    ];
    let mut call = call_record(
        WATCH,
        "selection_read",
        fields,
        handed.as_ref().err(),
        (requested_ns, answered_ns),
    );
    call.correlation = Some(Correlation::Positional(read));
    records.push(call);
    if let Ok(pipe) = handed {
        let seen = read_content(pipe, plan.limits, window).await;
        records.push(received_record(read, mime_type, requested_ns, &seen));
    }
}

/// End the session, and record a `Close` that went wrong.
async fn end_session(
    mechanism: (&'static str, &'static str),
    session: &ClipboardSession,
    ended_by_portal: bool,
    records: &mut Vec<Record>,
) {
    // A session the portal ended is gone, with nothing left to close.
    if ended_by_portal {
        return;
    }
    if let Err(fault) = portal_clipboard::close(&session.portal_session).await {
        records.push(Record::observed_at(
            mechanism,
            "session_close",
            Kind::Snapshot,
            Native::Map(vec![(
                "closed".to_owned(),
                Native::not_read(fault.to_string()),
            )]),
            timing::monotonic_now_ns(),
        ));
    }
}

fn session_closed_record(mechanism: (&'static str, &'static str), details: String) -> Record {
    Record::observed_at(
        mechanism,
        "session_closed",
        Kind::Event,
        Native::Map(vec![("details".to_owned(), Native::Str(details))]),
        timing::monotonic_now_ns(),
    )
}

/// A signal that could not be subscribed to. The watch goes on without it,
/// and a reader can tell that the signal was not listened for.
fn unwatched_record(
    mechanism: (&'static str, &'static str),
    signal: &str,
    fault: &Fault,
) -> Record {
    Record::observed_at(
        mechanism,
        "signal_watch",
        Kind::Snapshot,
        Native::Map(vec![
            ("signal".to_owned(), Native::Str(signal.to_owned())),
            ("watching".to_owned(), Native::not_read(fault.to_string())),
        ]),
        timing::monotonic_now_ns(),
    )
}

/// The mime types to choose from for a read of the selection a signal
/// announced, when the command reads content and the signal names any.
fn to_read(plan: &WatchPlan, change: &OwnerChanged) -> Option<Vec<String>> {
    if !plan.read {
        return None;
    }
    match announced(change) {
        (MimeTypesSent::Listed(offered), is_owner)
            if is_owner != Some(true) && !offered.is_empty() =>
        {
            Some(offered)
        }
        _ => None,
    }
}

async fn watch(
    plan: &WatchPlan,
    dialog: &DialogWait,
    window: &RequestedWindow,
) -> Result<Vec<Record>, FellShort> {
    let session = portal_clipboard::open(dialog)
        .await
        .map_err(|unopened| portal::fell_short_opening(WATCH, VERSION_MEMBER, unopened))?;
    let mut records = session_records(WATCH, &session);
    if !session.clipboard_enabled || plan.duration.is_zero() {
        end_session(WATCH, &session, false, &mut records).await;
        return Ok(records);
    }

    let mut changes = match portal_clipboard::owner_changes(&session).await {
        Ok(changes) => Some(Box::pin(changes)),
        Err(fault) => {
            records.push(unwatched_record(WATCH, "SelectionOwnerChanged", &fault));
            None
        }
    };
    let mut session_closed = portal_session::closed_signal(&session.portal_session)
        .await
        .ok()
        .map(Box::pin);
    let mut reads = 0u64;
    let mut ended_by_portal = false;
    let window_end = window.elapse(plan.duration);
    tokio::pin!(window_end);
    loop {
        tokio::select! {
            biased;
            () = &mut window_end => break,
            details = portal_session::next_closed(&mut session_closed) => {
                records.push(session_closed_record(WATCH, details));
                ended_by_portal = true;
                break;
            }
            change = portal_session::next_closed(&mut changes) => {
                let arrival_ns = timing::monotonic_now_ns();
                records.push(owner_changed_record(WATCH, &change, arrival_ns));
                // A selection the session itself owns is its own content, and
                // one that names no mime type has nothing to ask for.
                if let Some(offered) = to_read(plan, &change) {
                    read_announced(&session, plan, &offered, reads, window, &mut records).await;
                    reads += 1;
                }
            }
        }
    }
    end_session(WATCH, &session, ended_by_portal, &mut records).await;
    Ok(records)
}

/// Write the content into the pipe of one transfer: Wait until it can be
/// written, write what it takes, and again, until all of it is in. The pipe
/// is closed when this returns, which is what tells the reader the content
/// is whole, and is before `SelectionWriteDone` is called. A reader that
/// does not take the content holds the write up, and a command that is ended
/// does not wait for that reader. As for a read, the descriptor is made
/// non-blocking and waited on whatever kind it is: Content larger than the
/// pipe holds is otherwise cut off at what the first write took.
async fn write_content(
    handed: OwnedFd,
    content: &[u8],
    window: &RequestedWindow,
) -> Result<u64, String> {
    let mut reader = pipe::Sender::from_owned_fd_unchecked(nonblocking(handed)?)
        .map_err(|error| not_waited_on(&error))?;
    let writing = async {
        let mut written = 0;
        while written < content.len() {
            match reader.write(&content[written..]).await {
                Ok(count) => written += count,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) => {
                    return Err(format!(
                        "{error}, after {written} of {} bytes",
                        content.len()
                    ));
                }
            }
        }
        Ok(content.len() as u64)
    };
    tokio::select! {
        written = writing => written,
        () = window.until_cut() => Err(
            "the command was ended before the reader had taken the content".to_owned(),
        ),
    }
}

/// Answer one `SelectionTransfer`: Take the pipe, write the content, and say
/// whether that worked. Each of the three is recorded after the signal.
async fn answer_transfer(
    session: &ClipboardSession,
    (content, window): (&[u8], &RequestedWindow),
    serial: u32,
    records: &mut Vec<Record>,
) {
    let serial_field = || vec![("serial".to_owned(), Native::U32(serial))];
    let requested_ns = timing::monotonic_now_ns();
    let handed = portal_clipboard::write(session, serial).await;
    let answered_ns = timing::monotonic_now_ns();
    records.push(call_record(
        SET,
        "selection_write",
        serial_field(),
        handed.as_ref().err(),
        (requested_ns, answered_ns),
    ));
    let written = match handed {
        Ok(pipe) => write_content(pipe, content, window).await,
        Err(fault) => Err(fault.to_string()),
    };
    let written_ns = timing::monotonic_now_ns();
    let mut fields = serial_field();
    match &written {
        Ok(bytes) => fields.push(("bytes_written".to_owned(), Native::U64(*bytes))),
        Err(why) => fields.push(("bytes_written".to_owned(), Native::not_read(why.clone()))),
    }
    fields.push(("success".to_owned(), Native::Bool(written.is_ok())));
    let done = portal_clipboard::write_done(session, serial, written.is_ok()).await;
    let mut record = call_record(
        SET,
        "selection_write_done",
        fields,
        done.as_ref().err(),
        (written_ns, timing::monotonic_now_ns()),
    );
    record.stamps.insert(0, instrument("written", written_ns));
    records.push(record);
}

/// An operation of the driver, stamped when it was asked for.
fn driver_op(member: &str, fields: Vec<(String, Native)>, requested_ns: u64) -> Record {
    let mut record = Record::observed_at(
        SET,
        member,
        Kind::Op {
            initiative: Initiative::ProtocolPush,
        },
        Native::Map(fields),
        requested_ns,
    );
    "requested".clone_into(&mut record.stamps[0].role);
    record
}

/// What `dsido` was asked to put on the clipboard, before it does.
fn action_record(plan: &SetPlan, requested_ns: u64) -> Record {
    let mut fields = vec![
        ("action".to_owned(), Native::Str("set_selection".to_owned())),
        ("selection".to_owned(), Native::Str("selection".to_owned())),
        (
            "mime_types".to_owned(),
            Native::List(plan.mime_types.iter().cloned().map(Native::Str).collect()),
        ),
    ];
    fields.extend(content::own_content_fields(&plan.content, plan.keep_bytes));
    fields.push((
        "hold_ms".to_owned(),
        Native::U64(plan.hold.as_millis() as u64),
    ));
    driver_op("action", fields, requested_ns)
}

/// The driver giving the selection up, which ending the session does.
fn released_record(how: &str, sends: u64, requested_ns: u64) -> Record {
    driver_op(
        "selection_released",
        vec![
            ("how".to_owned(), Native::Str(how.to_owned())),
            ("sends".to_owned(), Native::U64(sends)),
        ],
        requested_ns,
    )
}

async fn set(
    plan: &SetPlan,
    dialog: &DialogWait,
    window: &RequestedWindow,
) -> Result<Vec<Record>, FellShort> {
    let session = portal_clipboard::open(dialog)
        .await
        .map_err(|unopened| portal::fell_short_opening(SET, VERSION_MEMBER, unopened))?;
    let mut records = session_records(SET, &session);
    records.push(action_record(plan, timing::monotonic_now_ns()));
    if !session.clipboard_enabled {
        end_session(SET, &session, false, &mut records).await;
        return Err(FellShort::after(
            records,
            Fault::refused(
                "the portal started the session with the clipboard not enabled, so nothing can \
                 be set through it",
            ),
        ));
    }

    // Subscribed before the selection is set, so that a transfer asked for at
    // once is not missed.
    let mut transfers = match portal_clipboard::transfers(&session).await {
        Ok(transfers) => Some(Box::pin(transfers)),
        Err(fault) => {
            records.push(unwatched_record(SET, "SelectionTransfer", &fault));
            None
        }
    };
    let mime_types: Vec<&str> = plan.mime_types.iter().map(String::as_str).collect();
    let requested_ns = timing::monotonic_now_ns();
    let answered = portal_clipboard::set_selection(&session, &mime_types).await;
    records.push(call_record(
        SET,
        "set_selection",
        Vec::new(),
        answered.as_ref().err(),
        (requested_ns, timing::monotonic_now_ns()),
    ));
    if let Err(fault) = answered {
        end_session(SET, &session, false, &mut records).await;
        return Err(FellShort::after(records, fault));
    }

    let mut session_closed = portal_session::closed_signal(&session.portal_session)
        .await
        .ok()
        .map(Box::pin);
    let mut sends = 0u64;
    let mut ended_by_portal = false;
    let window_end = window.elapse(plan.hold);
    tokio::pin!(window_end);
    loop {
        tokio::select! {
            biased;
            () = &mut window_end => break,
            details = portal_session::next_closed(&mut session_closed) => {
                records.push(session_closed_record(SET, details));
                ended_by_portal = true;
                break;
            }
            transfer = portal_session::next_closed(&mut transfers) => {
                records.push(transfer_record(&transfer, timing::monotonic_now_ns()));
                // A signal that names no serial cannot be answered.
                if let Ok((_, _, serial)) = transfer.sent {
                    sends += 1;
                    answer_transfer(&session, (&plan.content, window), serial, &mut records)
                        .await;
                }
            }
        }
    }
    let how = if ended_by_portal {
        "session_closed"
    } else if window.is_cut() {
        "cut_short"
    } else {
        "hold_elapsed"
    };
    records.push(released_record(how, sends, timing::monotonic_now_ns()));
    // The selection belongs to the session, and ends with it.
    end_session(SET, &session, ended_by_portal, &mut records).await;
    Ok(records)
}

struct PortalClipboardDissector {
    descriptor: Descriptor,
    plan: WatchPlan,
    dialog: DialogWait,
    window: std::sync::Arc<RequestedWindow>,
}

#[async_trait::async_trait(?Send)]
impl Dissector for PortalClipboardDissector {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        watch(&self.plan, &self.dialog, &self.window).await
    }
}

/// The dissector that watches the clipboard through the portal. Starting the
/// session asks a person for permission, so it declares that gate.
pub(crate) fn dissector_for(
    plan: WatchPlan,
    dialog: DialogWait,
    window: std::sync::Arc<RequestedWindow>,
) -> Box<dyn Dissector> {
    Box::new(PortalClipboardDissector {
        descriptor: Descriptor {
            mechanism_id: WATCH.0,
            function: "clipboard",
            transport: "dbus",
            observability: "first-party",
            finding_prefix: WATCH.1,
            gates: Gates {
                permission_dialog: true,
                ..Gates::NONE
            },
        },
        plan,
        dialog,
        window,
    })
}

struct PortalClipboardSetter {
    descriptor: Descriptor,
    plan: SetPlan,
    dialog: DialogWait,
    window: std::sync::Arc<RequestedWindow>,
}

#[async_trait::async_trait(?Send)]
impl Dissector for PortalClipboardSetter {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        set(&self.plan, &self.dialog, &self.window).await
    }
}

/// The driver that sets the clipboard through the portal. It shows a dialog
/// and changes what the desktop's clipboard holds.
pub(crate) fn setter_for(
    plan: SetPlan,
    dialog: DialogWait,
    window: std::sync::Arc<RequestedWindow>,
) -> Box<dyn Dissector> {
    Box::new(PortalClipboardSetter {
        descriptor: Descriptor {
            mechanism_id: SET.0,
            function: "clipboard",
            transport: "dbus",
            observability: "first-party",
            finding_prefix: SET.1,
            gates: Gates {
                permission_dialog: true,
                needs_privilege: false,
                side_effects: true,
            },
        },
        plan,
        dialog,
        window,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SESSION: &str = "/org/freedesktop/portal/desktop/session/1_73/dsisee_1";

    fn sent(key: &str, signature: &str, value: Native) -> SentOption {
        SentOption {
            key: key.to_owned(),
            signature: signature.to_owned(),
            value,
        }
    }

    fn strings(items: &[&str]) -> Native {
        Native::List(
            items
                .iter()
                .map(|item| Native::Str((*item).to_owned()))
                .collect(),
        )
    }

    fn change(options: Vec<SentOption>) -> OwnerChanged {
        OwnerChanged {
            body_signature: "oa{sv}".to_owned(),
            sent: Ok((SESSION.to_owned(), options)),
        }
    }

    fn reading() -> WatchPlan {
        WatchPlan {
            duration: Duration::from_secs(1),
            read: true,
            mime_types: Vec::new(),
            limits: ContentLimits {
                max_bytes: 1,
                keep_bytes: 0,
                read_timeout: Duration::from_secs(1),
            },
        }
    }

    #[test]
    fn the_mime_types_are_read_as_an_array_and_as_a_structure_that_holds_one() {
        let types = ["UTF8_STRING", "text/plain;charset=utf-8", "text/plain"];
        // As the interface describes the option, and as GNOME Shell 48.7
        // sends it.
        for (signature, value) in [
            ("as", strings(&types)),
            ("(as)", Native::List(vec![strings(&types)])),
        ] {
            let change = change(vec![
                sent("mime_types", signature, value),
                sent("session_is_owner", "b", Native::Bool(false)),
            ]);
            assert_eq!(
                announced(&change),
                (
                    MimeTypesSent::Listed(types.iter().map(|t| (*t).to_owned()).collect()),
                    Some(false)
                ),
                "{signature}"
            );
            let record = owner_changed_record(WATCH, &change, 700);
            assert_eq!(record.member, "selection_owner_changed");
            assert_eq!(record.mechanism_id, "portal-clipboard");
            assert_eq!(
                record.field("mime_types").unwrap().to_text(),
                "[UTF8_STRING, text/plain;charset=utf-8, text/plain]"
            );
            // The signal itself is in the record, with each signature.
            assert_eq!(
                record.field("body_signature").and_then(Native::as_str),
                Some("oa{sv}")
            );
            assert_eq!(
                record.field("session_handle").and_then(Native::as_str),
                Some(SESSION)
            );
            let options = record.field("options").and_then(Native::as_list).unwrap();
            assert_eq!(options.len(), 2);
            assert_eq!(
                options[0].get("key").and_then(Native::as_str),
                Some("mime_types")
            );
            assert_eq!(
                options[0].get("signature").and_then(Native::as_str),
                Some(signature)
            );
            assert_eq!(
                options[1].get("key").and_then(Native::as_str),
                Some("session_is_owner")
            );
            assert!(matches!(options[1].get("value"), Some(Native::Bool(false))));
            // A selection that names types and is another client's is read.
            assert_eq!(
                to_read(&reading(), &change).map(|types| types.len()),
                Some(3)
            );
        }
    }

    #[test]
    fn only_an_empty_or_missing_list_is_recorded_as_no_mime_type() {
        // Sent and empty, either way: The list is there and holds nothing.
        for (signature, value) in [
            ("as", Native::List(Vec::new())),
            ("(as)", Native::List(vec![Native::List(Vec::new())])),
        ] {
            let empty = change(vec![sent("mime_types", signature, value)]);
            assert_eq!(announced(&empty).0, MimeTypesSent::Listed(Vec::new()));
            let record = owner_changed_record(WATCH, &empty, 800);
            assert_eq!(record.field("mime_types").unwrap().to_text(), "[]");
            assert_eq!(to_read(&reading(), &empty), None);
        }

        // Not sent: The member is left out, and the options show there was
        // no such key. A portal that does not say whose the selection is has
        // said nothing.
        let unsaid = change(vec![sent("session_is_owner", "b", Native::Bool(true))]);
        assert_eq!(announced(&unsaid), (MimeTypesSent::Missing, Some(true)));
        let record = owner_changed_record(WATCH, &unsaid, 800);
        assert!(record.field("mime_types").is_none());
        assert!(matches!(
            record.field("session_is_owner"),
            Some(Native::Bool(true))
        ));
        let bare = owner_changed_record(WATCH, &change(Vec::new()), 800);
        assert!(bare.field("session_is_owner").is_none());
        assert_eq!(bare.field("options").unwrap().to_text(), "[]");
    }

    #[test]
    fn mime_types_of_another_shape_are_not_read_and_never_taken_for_none() {
        for odd in [
            sent("mime_types", "s", Native::Str("text/plain".to_owned())),
            sent("mime_types", "(as)", Native::List(Vec::new())),
            sent("mime_types", "au", Native::List(vec![Native::U32(1)])),
            sent(
                "mime_types",
                "(asb)",
                Native::List(vec![strings(&["text/plain"]), Native::Bool(true)]),
            ),
        ] {
            let signature = odd.signature.clone();
            let change = change(vec![odd]);
            let (types, _) = announced(&change);
            assert!(matches!(types, MimeTypesSent::Unread(_)), "{signature}");
            let record = owner_changed_record(WATCH, &change, 900);
            let why = record
                .field("mime_types")
                .and_then(Native::why_not_read)
                .expect("the value is not read, with the reason");
            if signature != "(as)" {
                assert!(why.contains(&format!("`{signature}`")), "{why}");
            }
            // What arrived is still in the record.
            let options = record.field("options").and_then(Native::as_list).unwrap();
            assert_eq!(
                options[0].get("signature").and_then(Native::as_str),
                Some(signature.as_str())
            );
            assert_eq!(to_read(&reading(), &change), None);
        }

        // A body that is no session and options is recorded with its
        // signature, and names no type.
        let unread = OwnerChanged {
            body_signature: "su".to_owned(),
            sent: Err("signature mismatch".to_owned()),
        };
        let record = owner_changed_record(WATCH, &unread, 900);
        assert_eq!(
            record.field("body_signature").and_then(Native::as_str),
            Some("su")
        );
        assert!(
            record
                .field("options")
                .and_then(Native::why_not_read)
                .is_some()
        );
        assert!(
            record
                .field("mime_types")
                .and_then(Native::why_not_read)
                .is_some_and(|why| why.contains("`su`"))
        );
        assert_eq!(to_read(&reading(), &unread), None);
    }

    #[test]
    fn a_selection_is_read_only_when_asked_and_never_when_the_session_owns_it() {
        let named = |is_owner: Option<bool>| {
            let mut options = vec![sent(
                "mime_types",
                "(as)",
                Native::List(vec![strings(&["text/plain"])]),
            )];
            options.extend(is_owner.map(|own| sent("session_is_owner", "b", Native::Bool(own))));
            change(options)
        };
        assert!(to_read(&reading(), &named(None)).is_some());
        assert!(to_read(&reading(), &named(Some(false))).is_some());
        assert_eq!(to_read(&reading(), &named(Some(true))), None);
        let watching_only = WatchPlan {
            read: false,
            ..reading()
        };
        assert_eq!(to_read(&watching_only, &named(Some(false))), None);
    }

    #[test]
    fn a_transfer_is_recorded_as_sent_and_one_of_another_shape_names_no_serial() {
        let asked = Transfer {
            body_signature: "osu".to_owned(),
            sent: Ok((SESSION.to_owned(), "text/plain".to_owned(), 12)),
        };
        let record = transfer_record(&asked, 500);
        assert_eq!(record.member, "selection_transfer");
        assert_eq!(record.mechanism_id, "set-portal-clipboard");
        assert_eq!(
            record.field("mime_type").and_then(Native::as_str),
            Some("text/plain")
        );
        assert_eq!(record.field("serial").and_then(Native::as_u64), Some(12));
        assert_eq!(
            record.field("body_signature").and_then(Native::as_str),
            Some("osu")
        );
        assert!(matches!(record.correlation, Some(Correlation::Id(12))));

        let odd = Transfer {
            body_signature: "su".to_owned(),
            sent: Err("signature mismatch".to_owned()),
        };
        let record = transfer_record(&odd, 600);
        assert!(record.correlation.is_none());
        for member in ["mime_type", "serial"] {
            assert!(
                record
                    .field(member)
                    .and_then(Native::why_not_read)
                    .is_some_and(|why| why.contains("`su`")),
                "{member}"
            );
        }
    }

    #[test]
    fn a_call_has_both_of_its_times_and_keeps_the_portals_error() {
        let ok = call_record(SET, "set_selection", Vec::new(), None, (100, 250));
        assert!(matches!(ok.kind, Kind::Op { .. }));
        assert_eq!(ok.field("answer").and_then(Native::as_str), Some("ok"));
        assert_eq!(ok.stamp("requested").unwrap().value_ns, 100);
        assert_eq!(ok.stamp("answered").unwrap().value_ns, 250);

        let fault = Fault::failed("calling SelectionWrite: no such transfer");
        let failed = call_record(
            SET,
            "selection_write",
            vec![("serial".to_owned(), Native::U32(4))],
            Some(&fault),
            (1, 2),
        );
        assert!(
            failed
                .field("answer")
                .and_then(Native::why_not_read)
                .is_some_and(|why| why.contains("no such transfer"))
        );
        assert_eq!(failed.field("serial").and_then(Native::as_u64), Some(4));
    }

    /// A pipe as the portal hands one out on GNOME: Both ends, the one the
    /// instrument is given set non-blocking by the test or not.
    fn pipe(nonblocking_reader: bool, nonblocking_writer: bool) -> (OwnedFd, OwnedFd) {
        let (reader, writer) = std::io::pipe().unwrap();
        let (reader, writer) = (OwnedFd::from(reader), OwnedFd::from(writer));
        rustix::io::ioctl_fionbio(&reader, nonblocking_reader).unwrap();
        rustix::io::ioctl_fionbio(&writer, nonblocking_writer).unwrap();
        (reader, writer)
    }

    fn limits(max_bytes: u64, read_timeout: Duration) -> ContentLimits {
        ContentLimits {
            max_bytes,
            keep_bytes: 0,
            read_timeout,
        }
    }

    #[tokio::test]
    async fn a_pipe_with_nothing_in_it_yet_is_waited_on_and_read_to_its_end() {
        // The case of GNOME Shell 48.7: A non-blocking pipe that is empty
        // when the call answers. A blocking one is read the same way.
        for nonblocking in [true, false] {
            let (reader, writer) = pipe(nonblocking, false);
            let source = std::thread::spawn(move || {
                let mut writer = std::fs::File::from(writer);
                std::thread::sleep(Duration::from_millis(40));
                std::io::Write::write_all(&mut writer, b"copied ").unwrap();
                std::thread::sleep(Duration::from_millis(40));
                std::io::Write::write_all(&mut writer, b"text").unwrap();
            });
            let asked_ns = timing::monotonic_now_ns();
            let window = RequestedWindow::default();
            let seen = read_content(reader, limits(1024, Duration::from_secs(5)), &window).await;
            source.join().unwrap();
            assert_eq!(seen.ended, Ended::EndOfData, "{nonblocking}");
            assert_eq!(seen.bytes, 11);
            assert_eq!(seen.sha256, crate::fingerprint::sha256_hex(b"copied text"));
            // The first byte came after the source's first pause, and the
            // end after its second. The first byte is stamped when the
            // reader is next run, which on a busy machine is some
            // milliseconds after it was written, so the second gap is held
            // to half the pause and not to all of it.
            let first_byte_ns = seen.first_byte_ns.unwrap();
            assert!(first_byte_ns - asked_ns >= 40_000_000);
            assert!(seen.end_ns - first_byte_ns >= 20_000_000);
            assert!(seen.end_ns - asked_ns >= 80_000_000);
        }
    }

    #[tokio::test]
    async fn a_pipe_that_never_becomes_readable_ends_as_timed_out_and_not_as_failed() {
        let (reader, writer) = pipe(true, false);
        let window = RequestedWindow::default();
        let seen = read_content(reader, limits(1024, Duration::from_millis(60)), &window).await;
        assert_eq!(seen.ended, Ended::TimedOut);
        assert_eq!((seen.bytes, seen.first_byte_ns), (0, None));
        drop(writer);

        // A source that sent some and then stalled: What came is kept.
        let (reader, writer) = pipe(true, false);
        let mut writer = std::fs::File::from(writer);
        std::io::Write::write_all(&mut writer, b"half").unwrap();
        let seen = read_content(reader, limits(1024, Duration::from_millis(60)), &window).await;
        assert_eq!(seen.ended, Ended::TimedOut);
        assert_eq!(seen.bytes, 4);
        assert!(seen.first_byte_ns.is_some());
    }

    #[tokio::test]
    async fn a_read_stops_at_the_size_limit_with_the_source_still_writing() {
        let (reader, writer) = pipe(true, false);
        let mut writer = std::fs::File::from(writer);
        std::io::Write::write_all(&mut writer, &[7u8; 4096]).unwrap();
        let window = RequestedWindow::default();
        let seen = read_content(reader, limits(1000, Duration::from_secs(5)), &window).await;
        assert_eq!(seen.ended, Ended::LimitReached);
        assert_eq!(seen.bytes, 1000);
    }

    #[tokio::test]
    async fn content_larger_than_the_pipe_is_written_whole_as_the_reader_takes_it() {
        // A megabyte, which no pipe holds at once: A single write of a
        // non-blocking pipe takes part of it and the next fails with EAGAIN.
        let content: Vec<u8> = (0..1_048_576u32).map(|i| (i % 251) as u8).collect();
        for nonblocking in [true, false] {
            let (reader, writer) = pipe(false, nonblocking);
            let reader = std::thread::spawn(move || {
                let mut reader = std::fs::File::from(reader);
                std::thread::sleep(Duration::from_millis(40));
                let mut taken = Vec::new();
                std::io::Read::read_to_end(&mut reader, &mut taken).unwrap();
                taken
            });
            let window = RequestedWindow::default();
            let written = write_content(writer, &content, &window).await;
            assert_eq!(written, Ok(content.len() as u64), "{nonblocking}");
            // The reader saw the end of the data, so the pipe was closed.
            assert!(reader.join().unwrap() == content);
        }
    }

    #[tokio::test]
    async fn a_write_nobody_reads_ends_with_the_command_and_one_with_no_reader_fails() {
        let content = vec![1u8; 1_048_576];
        let (reader, writer) = pipe(false, true);
        let window = RequestedWindow::default();
        window.cut_short(crate::capture::CutShortBy::Interrupted);
        let written = write_content(writer, &content, &window).await;
        assert!(written.unwrap_err().contains("the command was ended"));
        drop(reader);

        let (reader, writer) = pipe(false, true);
        drop(reader);
        let written = write_content(writer, &content, &RequestedWindow::default()).await;
        assert!(written.unwrap_err().contains("of 1048576 bytes"));
    }

    #[test]
    fn what_was_read_is_a_length_and_a_fingerprint_with_three_times() {
        let mut content = ContentRead::begin(ContentLimits {
            max_bytes: 100,
            keep_bytes: 0,
            read_timeout: Duration::from_secs(1),
        });
        content.feed(b"secret", 40);
        let seen = content.finish(Ended::EndOfData, 55);
        let record = received_record(2, "text/plain", 30, &seen);
        assert_eq!(record.member, "received");
        assert_eq!(record.field("bytes").and_then(Native::as_u64), Some(6));
        assert!(!record.payload.to_text().contains("secret"));
        let roles: Vec<&str> = record.stamps.iter().map(|s| s.role.as_str()).collect();
        assert_eq!(roles, ["requested", "first_byte", "ended"]);
        assert_eq!(record.instrument_arrival_ns, 55);
        assert!(matches!(
            record.correlation,
            Some(Correlation::Positional(2))
        ));
    }

    #[test]
    fn the_watcher_shows_a_dialog_and_changes_nothing_and_the_setter_changes_the_clipboard() {
        let dialog = DialogWait {
            limit: None,
            person: std::sync::Arc::default(),
            tell_person: false,
        };
        let watching = dissector_for(
            WatchPlan {
                duration: Duration::ZERO,
                read: false,
                mime_types: Vec::new(),
                limits: ContentLimits {
                    max_bytes: 1,
                    keep_bytes: 0,
                    read_timeout: Duration::from_secs(1),
                },
            },
            dialog.clone(),
            std::sync::Arc::default(),
        );
        assert!(watching.descriptor().gates.permission_dialog);
        assert!(!watching.descriptor().gates.side_effects);
        let setting = setter_for(
            SetPlan {
                content: Vec::new(),
                mime_types: Vec::new(),
                hold: Duration::ZERO,
                keep_bytes: 0,
            },
            dialog,
            std::sync::Arc::default(),
        );
        assert!(setting.descriptor().gates.side_effects);
        assert_eq!(setting.descriptor().function, "clipboard");
    }
}
