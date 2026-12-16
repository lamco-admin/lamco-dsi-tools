//! Screen capture the way GNOME and KDE offer it: A `ScreenCast` portal
//! session, and the `PipeWire` stream it hands out.
//!
//! The dissector opens the session as a first-time caller would, unless it
//! is told otherwise: It creates it, selects the sources, starts it, which is
//! where the desktop asks a person what to share, and takes the `PipeWire`
//! remote. Each step is an operation of the instrument with a start and an
//! end, and the step that waits for a person is marked, as in the libei
//! dissector. What was asked for (source types, cursor mode, persistence) is
//! a record, and so is each stream the portal answered with, property by
//! property as sent.
//!
//! Three things a command can ask for change what is opened, and each is in
//! the records. `--session remote-desktop` opens the one session a remote
//! desktop server opens, with devices and sources both. `--persist` and
//! `--restore-token` ask the portal for a restore token and send one, and
//! what became of the token `Start` answered with is a record that holds its
//! length and its hash and never its text. And a request that names the
//! source type `virtual` has a watch of the `wl_output` globals run beside
//! the session (`output_watch`), so that the capture holds whether a monitor
//! appeared for it and whether it was gone afterward.
//!
//! The stream is read by the `PipeWire` client of
//! `transport::screen_cast_stream`, which a build has only with the
//! `pipewire` feature, because it links libpipewire. With it, the stream's
//! negotiation, its changes of state and each buffer follow the session's
//! records, as `pipewire_stream` writes them. Without it, every stream is
//! recorded with its buffers as not read and the reason, so a capture never
//! shows a screen cast that merely looks as if it delivered nothing. The same
//! record is written when the client is there and could not read a stream.

use std::fmt::Write;

use super::outputs::CapturePlan;
use crate::capture::Gates;
use crate::dissect::protocols::portal::{self, CURSOR_MODES, SOURCE_TYPES};
use crate::dissector::{Descriptor, Dissector, FellShort};
use crate::record::{Initiative, Kind, Native, Phase, Record, ResKind, Resource};
use crate::timing::Stamp;
use crate::transport::Fault;
use crate::transport::portal_session::{self, DialogWait};
use crate::transport::restore_token::Persistence;
use crate::transport::screen_cast::{
    self, CastAnswers, CastHandle, CastRequest, CastSession, CastStream, SessionKind,
};

pub(crate) const MECHANISM_ID: &str = "portal-screencast";
pub(crate) const FINDING_PREFIX: &str = "capture.portal_screencast";

const MECHANISM: (&str, &str) = (MECHANISM_ID, FINDING_PREFIX);

/// The portal's number for the cursor mode `metadata`, in which a stream's
/// buffers carry the cursor beside the frame and its image is hashed.
#[cfg(feature = "pipewire")]
const CURSOR_AS_METADATA: u32 = 4;

/// The member that holds a stream whose buffers were not read.
const STREAM_MEMBER: &str = "pipewire_stream";

/// Why a build without the client reads no stream. It stands in the place of
/// the buffers.
const NO_CLIENT: &str = "this build has no PipeWire client, which is the `pipewire` cargo feature \
                         and links libpipewire, so the stream was not connected to and no buffer \
                         was read";

/// The member that says the portal session's `Closed` signal could not be
/// subscribed to while the stream was read.
#[cfg(any(test, feature = "pipewire"))]
const CLOSED_WATCH_MEMBER: &str = "closed_signal_watch";

/// A kind of source to offer in the dialog.
#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SourceTypeChoice {
    /// A whole monitor
    Monitor,
    /// One window
    Window,
    /// A virtual monitor the compositor creates for the cast
    Virtual,
}

impl SourceTypeChoice {
    fn bit(self) -> u32 {
        match self {
            Self::Monitor => 1,
            Self::Window => 2,
            Self::Virtual => 4,
        }
    }
}

/// How the cursor is to appear in the stream.
#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum CursorModeChoice {
    /// Not in the stream at all
    Hidden,
    /// Drawn into the frames
    #[default]
    Embedded,
    /// Sent beside the frames, as metadata
    Metadata,
}

impl CursorModeChoice {
    fn bit(self) -> u32 {
        match self {
            Self::Hidden => 1,
            Self::Embedded => 2,
            Self::Metadata => 4,
        }
    }
}

/// The kind of portal session the streams are asked for on.
#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SessionChoice {
    /// A screen cast session: Streams and nothing else
    #[default]
    ScreenCast,
    /// One remote desktop session with the keyboard and the pointer selected and the sources selected on it, as a remote desktop server opens
    RemoteDesktop,
}

/// What to ask the portal for, on the command line.
#[derive(clap::Args, Debug, Clone)]
pub(crate) struct CastArgs {
    /// Portal route: The kinds of source the dialog may offer, separated by commas; `virtual` asks the desktop for a virtual monitor
    #[arg(long, value_enum, value_delimiter = ',', default_value = "monitor")]
    pub source_types: Vec<SourceTypeChoice>,

    /// Portal route: How the cursor appears in the stream
    #[arg(long, value_enum, default_value_t)]
    pub cursor_mode: CursorModeChoice,

    /// Portal route: The kind of session the streams are asked for on
    #[arg(long, value_enum, default_value_t, value_name = "KIND")]
    pub session: SessionChoice,
}

impl CastArgs {
    pub(crate) fn request(&self) -> CastRequest {
        CastRequest {
            source_types: self
                .source_types
                .iter()
                .fold(0, |bits, kind| bits | kind.bit()),
            cursor_mode: self.cursor_mode.bit(),
            session: match self.session {
                SessionChoice::ScreenCast => SessionKind::ScreenCast,
                SessionChoice::RemoteDesktop => SessionKind::RemoteDesktop,
            },
        }
    }

    /// Whether the line named anything that only the portal route takes.
    pub(crate) fn names_a_session(&self) -> bool {
        self.session != SessionChoice::ScreenCast
    }
}

/// What the dissector asks for when `observe` runs it: A monitor, with the
/// cursor drawn into the frames.
const UNATTENDED_REQUEST: CastRequest = CastRequest {
    source_types: 1,
    cursor_mode: 2,
    session: SessionKind::ScreenCast,
};

/// The session's kind, as a record names it.
fn session_name(kind: SessionKind) -> &'static str {
    match kind {
        SessionKind::ScreenCast => "screen_cast",
        SessionKind::RemoteDesktop => "remote_desktop",
    }
}

/// One step of opening the session, as a record. The same shape as the libei
/// dissector's steps, so that one reading serves both.
fn phase_record(phase: &portal_session::Phase) -> Record {
    portal::step_record(MECHANISM, phase)
}

fn version_record(version: u32, arrival_ns: u64) -> Record {
    Record::observed_at(
        MECHANISM,
        "screen_cast_version",
        Kind::Snapshot,
        Native::Map(vec![("version".to_owned(), Native::U32(version))]),
        arrival_ns,
    )
}

/// What `SelectSources` was sent: An operation of the instrument, stamped
/// with when the request went out.
///
/// On a `ScreenCast` session the request carries the persistence that was
/// asked for. On the combined session it carries none, since the portal
/// takes it only with `SelectDevices` there, and the record of that request
/// holds it instead.
fn sources_requested_record(
    request: CastRequest,
    persistence: &Persistence,
    requested_ns: u64,
) -> Record {
    let mut fields = vec![
        (
            "types".to_owned(),
            Native::bitmask(request.source_types, SOURCE_TYPES),
        ),
        (
            "cursor_mode".to_owned(),
            Native::enumerated(request.cursor_mode, CURSOR_MODES),
        ),
        ("multiple".to_owned(), Native::Bool(false)),
    ];
    if request.session == SessionKind::ScreenCast {
        fields.extend(portal::persistence_fields(persistence));
    }
    fields.push((
        "session".to_owned(),
        Native::Str(session_name(request.session).to_owned()),
    ));
    let mut record = Record::observed_at(
        MECHANISM,
        "sources_requested",
        Kind::Op {
            initiative: Initiative::ProtocolPush,
        },
        Native::Map(fields),
        requested_ns,
    );
    "requested".clone_into(&mut record.stamps[0].role);
    record
}

/// The portal's `AvailableSourceTypes`, read when a virtual source was asked
/// for: Whether the portal offers one at all.
fn source_types_available_record(read: &Result<u32, Fault>, arrival_ns: u64) -> Record {
    Record::observed_at(
        MECHANISM,
        "source_types_available",
        Kind::Snapshot,
        Native::Map(vec![(
            "types".to_owned(),
            match read {
                Ok(types) => Native::bitmask(*types, SOURCE_TYPES),
                Err(fault) => Native::not_read(fault.to_string()),
            },
        )]),
        arrival_ns,
    )
}

/// The devices `Start` answered the combined session with. The session's
/// libei socket is not asked for: This dissector reads the streams.
fn devices_selected_record(devices: u32, arrival_ns: u64) -> Record {
    Record::observed_at(
        MECHANISM,
        "devices_selected",
        Kind::Snapshot,
        Native::Map(vec![
            (
                "devices".to_owned(),
                Native::bitmask(devices, portal::DEVICE_TYPES),
            ),
            (
                "connect_to_eis".to_owned(),
                Native::not_read(
                    "ConnectToEIS was not called: This command reads the session's streams, and `dsisee eis probe` is what opens a libei connection",
                ),
            ),
        ]),
        arrival_ns,
    )
}

fn pair(names: (&str, &str), (first, second): (i32, i32)) -> Native {
    Native::Map(vec![
        (names.0.to_owned(), Native::I32(first)),
        (names.1.to_owned(), Native::I32(second)),
    ])
}

/// One stream of the answer to `Start`: Its node, then each property the
/// portal sent, under the portal's own name for it. A property the portal
/// left out is left out here.
fn stream_record(stream: &CastStream, arrival_ns: u64) -> Record {
    let mut fields = vec![("node_id".to_owned(), Native::U32(stream.node_id))];
    if let Some(id) = &stream.id {
        fields.push(("id".to_owned(), Native::Str(id.clone())));
    }
    if let Some(position) = stream.position {
        fields.push(("position".to_owned(), pair(("x", "y"), position)));
    }
    if let Some(size) = stream.size {
        fields.push(("size".to_owned(), pair(("width", "height"), size)));
    }
    if let Some(source_type) = stream.source_type {
        fields.push((
            "source_type".to_owned(),
            Native::bitmask(source_type, SOURCE_TYPES),
        ));
    }
    if let Some(mapping_id) = &stream.mapping_id {
        fields.push(("mapping_id".to_owned(), Native::Str(mapping_id.clone())));
    }
    if let Some(serial) = stream.pipewire_serial {
        fields.push(("pipewire_serial".to_owned(), Native::U64(serial)));
    }
    let mut record = Record::observed_at(
        MECHANISM,
        "stream",
        Kind::Snapshot,
        Native::Map(fields),
        arrival_ns,
    );
    record.resource = Some(stream_resource(stream.node_id, Phase::Created));
    record
}

fn stream_resource(node_id: u32, phase: Phase) -> Resource {
    Resource {
        kind: "stream".to_owned(),
        id: u64::from(node_id),
        phase,
    }
}

/// The remote `OpenPipeWireRemote` answered with. It is a file descriptor,
/// which is not a value, so the record says that one was received.
fn remote_record(received: &Stamp) -> Record {
    Record::observed_at(
        MECHANISM,
        "pipewire_remote",
        Kind::Snapshot,
        Native::Map(vec![(
            "fd".to_owned(),
            Native::OpaqueRes {
                kind: ResKind::LiveHandle,
                meta: vec![(
                    "from".to_owned(),
                    Native::Str("OpenPipeWireRemote".to_owned()),
                )],
            },
        )]),
        received.value_ns,
    )
}

/// A stream whose buffers were not read, with why, in the place of them.
/// The member that holds the clock the compositor names for its presentation
/// times, which a buffer's `pts` is set against the arrival with only where it
/// is the clock the instrument stamps with.
pub(crate) const PRESENTATION_CLOCK_MEMBER: &str = "presentation_clock";

/// What the compositor of the session's display says its presentation clock
/// is, as a record: Its POSIX id, or why it was not read (no display, no
/// `wp_presentation`, no answer). The portal does not say which compositor
/// produced the stream, so this is the display the instrument runs under.
fn presentation_clock_payload(read: Result<u32, Fault>) -> Native {
    let clock_id = match read {
        Ok(id) => Native::U32(id),
        Err(fault) => Native::not_read(fault.message),
    };
    Native::Map(vec![("clock_id".to_owned(), clock_id)])
}

async fn presentation_clock_record() -> Record {
    let read = tokio::task::spawn_blocking(crate::transport::presentation_clock::read)
        .await
        .unwrap_or_else(|unfinished| {
            Err(Fault::failed(format!(
                "the thread that asked for the presentation clock did not finish: {unfinished}"
            )))
        });
    Record::observed_at(
        MECHANISM,
        PRESENTATION_CLOCK_MEMBER,
        Kind::Snapshot,
        presentation_clock_payload(read),
        crate::timing::monotonic_now_ns(),
    )
}

fn stream_unread_record(node_id: u32, why: &str, arrival_ns: u64) -> Record {
    let mut record = Record::observed_at(
        MECHANISM,
        STREAM_MEMBER,
        Kind::Snapshot,
        Native::Map(vec![
            ("node_id".to_owned(), Native::U32(node_id)),
            ("buffers".to_owned(), Native::not_read(why)),
        ]),
        arrival_ns,
    );
    record.resource = Some(stream_resource(node_id, Phase::Updated));
    record
}

/// The session's `Close` going wrong. The session then ends when the
/// instrument leaves the bus, and a reader can tell it was left open until
/// then. A session that closed as asked gets no record.
fn close_failed_record(fault: &Fault, arrival_ns: u64) -> Record {
    Record::observed_at(
        MECHANISM,
        "session_close",
        Kind::Snapshot,
        Native::Map(vec![(
            "closed".to_owned(),
            Native::not_read(fault.to_string()),
        )]),
        arrival_ns,
    )
}

/// A session as far as it got: What it was asked, how the portal was found,
/// the steps taken and what the portal answered.
struct Opening<'a> {
    request: CastRequest,
    persistence: &'a Persistence,
    frontend: &'a crate::transport::dbus::FoundService,
    phases: &'a [portal_session::Phase],
    answers: &'a CastAnswers,
}

/// The records of a session as far as it got, in the order things happened:
/// Each step as it ended, what was asked when it was asked, and what `Start`
/// answered with when it answered. A version is absent when the portal was
/// not reached far enough to read it.
fn session_records(opening: &Opening<'_>) -> Vec<Record> {
    let Opening {
        request,
        persistence,
        frontend,
        phases,
        answers,
    } = opening;
    let mut records = Vec::with_capacity(phases.len() + answers.streams.len() * 2 + 8);
    // What was true before any step of this session.
    records.push(portal::found_before_record(MECHANISM, frontend));
    for phase in *phases {
        let (began_ns, ended_ns) = (phase.span.start.value_ns, phase.span.end.value_ns);
        match phase.name {
            "select_sources" => {
                records.push(sources_requested_record(*request, persistence, began_ns));
            }
            "select_devices" => records.push(portal::devices_requested_record(
                MECHANISM,
                screen_cast::DEVICES_SELECTED,
                persistence,
                began_ns,
            )),
            _ => {}
        }
        records.push(phase_record(phase));
        match phase.name {
            "connect_portal" => records.extend(
                answers
                    .screen_cast_version
                    .map(|version| version_record(version, ended_ns)),
            ),
            "read_available_source_types" => records.extend(
                answers
                    .available_source_types
                    .as_ref()
                    .map(|read| source_types_available_record(read, ended_ns)),
            ),
            "connect_remote_desktop" => {
                records.extend(answers.remote_desktop_version.map(|version| {
                    Record::observed_at(
                        MECHANISM,
                        "remote_desktop_version",
                        Kind::Snapshot,
                        Native::Map(vec![("version".to_owned(), Native::U32(version))]),
                        ended_ns,
                    )
                }));
            }
            "start" => {
                records.extend(
                    answers
                        .streams
                        .iter()
                        .map(|stream| stream_record(stream, ended_ns)),
                );
                records.extend(
                    answers
                        .devices
                        .map(|devices| devices_selected_record(devices, ended_ns)),
                );
                // A session that asked nothing about persistence says
                // nothing more than it did before the flags existed.
                if let Some(issued) = answers
                    .issued
                    .as_ref()
                    .filter(|_| persistence.asks_anything())
                {
                    records.push(portal::token_issued_record(MECHANISM, issued, ended_ns));
                }
            }
            _ => {}
        }
    }
    records
}

/// The member that says `Start` answered with no stream.
const NO_STREAM_MEMBER: &str = crate::lens::cast_timing::NO_STREAM_MEMBER;

/// Why `OpenPipeWireRemote` is not called for a session with no stream.
const REMOTE_NOT_ASKED: &str = "OpenPipeWireRemote was not called: Start answered with no stream, \
                                so a remote would have nothing on it to read";

/// `Start` answering as a success with an empty list of streams, which is
/// what a dialog accepted with nothing selected gets on KDE Plasma 6.8.2. It
/// is the portal's answer and is recorded as that, with the call that was
/// then left out.
fn no_stream_record(arrival_ns: u64) -> Record {
    Record::observed_at(
        MECHANISM,
        NO_STREAM_MEMBER,
        Kind::Snapshot,
        Native::Map(vec![
            ("streams".to_owned(), Native::U64(0)),
            (
                "pipewire_remote".to_owned(),
                Native::not_read(REMOTE_NOT_ASKED),
            ),
        ]),
        arrival_ns,
    )
}

/// The fault of a session that started with nothing to read.
fn no_stream_fault() -> Fault {
    Fault::failed(
        "the portal answered Start as a success with no stream, which is what a dialog accepted \
         with nothing selected gets. There is nothing to read, and OpenPipeWireRemote was not \
         called",
    )
}

/// A session that was not opened, as what the dissector hands back: Its
/// records as far as it got, and the fault as a record, under that fault.
fn fell_short_opening(
    request: CastRequest,
    persistence: &Persistence,
    unopened: screen_cast::CastUnopened,
) -> FellShort {
    let screen_cast::CastUnopened {
        session,
        mut answers,
    } = unopened;
    // The version is the session's own, read when the portal was reached.
    answers.screen_cast_version = answers.screen_cast_version.or(session.version);
    let mut records = session_records(&Opening {
        request,
        persistence,
        frontend: &session.frontend,
        phases: &session.phases,
        answers: &answers,
    });
    records.push(portal::session_fault_record(
        MECHANISM,
        &session.fault,
        crate::timing::monotonic_now_ns(),
    ));
    FellShort::after(records, session.fault)
}

/// The record for a `Closed` subscription that could not be made. The stream
/// is read without it, and a reader of the capture can tell that the portal
/// session's own signal was not listened for.
#[cfg(any(test, feature = "pipewire"))]
fn closed_watch_record(fault: &Fault, arrival_ns: u64) -> Record {
    Record::observed_at(
        MECHANISM,
        CLOSED_WATCH_MEMBER,
        Kind::Snapshot,
        Native::Map(vec![(
            "watching".to_owned(),
            Native::not_read(fault.to_string()),
        )]),
        arrival_ns,
    )
}

/// What a read's members are made records with, and where they go while a
/// long run's stream is open: The count of each stream's buffers so far,
/// which a record needs of the records before it, and the records that were
/// made and not written.
#[cfg(any(test, feature = "pipewire"))]
#[derive(Default)]
struct HandedOver {
    numbering: super::pipewire_stream::Numbering,
    /// Records made for a stream that then took none. Nothing in a run
    /// whose stream stays open for its length.
    kept: Vec<Record>,
}

/// Take what a read has seen, when a long run's stream is open: The members
/// become records and are written, and leave memory. With no stream open
/// nothing is taken, and the read hands everything back at its end, as it
/// did before a long run could go through this route.
#[cfg(any(test, feature = "pipewire"))]
fn hand_over_to_stream(
    window: &crate::cli::RequestedWindow,
    handed: &std::sync::Mutex<HandedOver>,
    seen: &mut Vec<super::pipewire_stream::Seen>,
) {
    if seen.is_empty() || !window.stream().is_open() {
        return;
    }
    let mut handed = handed
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut records = handed.numbering.records_of(seen);
    seen.clear();
    window.spill(&mut records);
    handed.kept.append(&mut records);
}

/// Read the session's streams for as long as the plan says, and add what was
/// seen to the records. A stream the client could not read is written as not
/// read, with why. The answer is whether the portal ended the session while
/// the streams were read.
///
/// In a long run the session's records are handed over before the read
/// begins, and each event's members as the event ends, so that the run
/// holds one event's records and no more.
#[cfg(feature = "pipewire")]
async fn read_streams(
    session: &CastHandle,
    (streams, hash_cursor): (&[CastStream], bool),
    remote: std::os::fd::OwnedFd,
    plan: &CapturePlan,
    records: &mut Vec<Record>,
) -> bool {
    use crate::transport::screen_cast_stream::{self, LooksAt, ReadWindow};

    let node_ids: Vec<u32> = streams.iter().map(|stream| stream.node_id).collect();
    if node_ids.is_empty() {
        return false;
    }
    let window = ReadWindow {
        duration: plan.duration,
        buffer_limit: plan.frame_limit,
        looks_at: LooksAt {
            markers: plan.read_markers,
            dmabuf_map: plan.dmabuf_map,
            cursor_image: hash_cursor,
        },
        memory_buffers: plan.memory_buffers,
        modifiers: plan.modifiers.clone(),
        pixel_formats: plan.pixel_formats.ids().to_vec(),
        hold: plan.hold,
    };
    // The subscription is awaited here, once, before the read begins.
    let mut session_closed = match closed_signal_of(session).await {
        Ok(signals) => Some(signals),
        Err(fault) => {
            records.push(closed_watch_record(
                &fault,
                crate::timing::monotonic_now_ns(),
            ));
            None
        }
    };

    // What the session recorded is whole, and nothing reads it back.
    plan.window.spill(records);
    let handed = std::sync::Arc::new(std::sync::Mutex::new(HandedOver::default()));
    let hand_over: screen_cast_stream::HandOver = Box::new({
        let requested = std::sync::Arc::clone(&plan.window);
        let handed = std::sync::Arc::clone(&handed);
        move |seen| hand_over_to_stream(&requested, &handed, seen)
    });

    // `PipeWire`'s loop blocks, and its objects stay on the thread that made
    // them, so the read has a thread of its own.
    let (stopper, stop) = screen_cast_stream::stop_channel();
    let mut reading = tokio::task::spawn_blocking({
        let node_ids = node_ids.clone();
        move || screen_cast_stream::read(remote, &node_ids, &window, stop, hand_over)
    });
    let mut ended_by_portal = false;
    // The read is the window the command was asked for. Its time is counted
    // as that, and a command that is ended from outside ends the read here,
    // with what was read until then.
    let open = plan.window.open(plan.duration);
    let mut told_to_end = false;
    let read = loop {
        tokio::select! {
            read = &mut reading => break read,
            details = portal_session::next_closed(&mut session_closed) => {
                ended_by_portal = true;
                stopper.portal_session_closed(details);
            }
            () = cut_short(&plan.window), if !told_to_end => {
                told_to_end = true;
                stopper.end_now();
            }
        }
    };
    drop(open);

    // What was made for the stream and not written comes first, then what
    // the read still held, numbered on from what it handed over.
    let mut handed = handed
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    records.append(&mut handed.kept);
    let why_unread = match read {
        Ok(Ok(seen)) => {
            records.extend(handed.numbering.records_of(&seen));
            return ended_by_portal;
        }
        Ok(Err(fault)) => format!("the PipeWire client could not read the stream: {fault}"),
        Err(unfinished) => {
            format!("the thread that read the stream did not finish: {unfinished}")
        }
    };
    let now_ns = crate::timing::monotonic_now_ns();
    records.extend(
        node_ids
            .iter()
            .map(|node_id| stream_unread_record(*node_id, &why_unread, now_ns)),
    );
    ended_by_portal
}

/// The `Closed` signal of either kind of session, as one type.
#[cfg(feature = "pipewire")]
async fn closed_signal_of(
    session: &CastHandle,
) -> Result<std::pin::Pin<Box<dyn futures::Stream<Item = String> + '_>>, Fault> {
    Ok(match session {
        CastHandle::ScreenCast(session) => Box::pin(portal_session::closed_signal(session).await?),
        CastHandle::RemoteDesktop(session) => {
            Box::pin(portal_session::closed_signal(session).await?)
        }
    })
}

/// Resolve when the command's window is cut short.
#[cfg(feature = "pipewire")]
async fn cut_short(window: &crate::cli::RequestedWindow) {
    while !window.is_cut() {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

/// This build has no client: Each stream is written as not read, with why,
/// and the remote is given back unused. The portal cannot have ended the
/// session in a read that did not happen.
#[cfg(not(feature = "pipewire"))]
fn leave_streams_unread(
    streams: &[CastStream],
    remote: std::os::fd::OwnedFd,
    records: &mut Vec<Record>,
) -> bool {
    drop(remote);
    let now_ns = crate::timing::monotonic_now_ns();
    records.extend(
        streams
            .iter()
            .map(|stream| stream_unread_record(stream.node_id, NO_CLIENT, now_ns)),
    );
    false
}

/// Open the session, read its streams and close it, with the outputs
/// watched meanwhile when a virtual monitor was asked for.
async fn observe_cast(
    request: CastRequest,
    persistence: &Persistence,
    dialog: &DialogWait,
    plan: &CapturePlan,
) -> Result<Vec<Record>, FellShort> {
    // The watch begins before the session exists, so that the outputs that
    // were there first are known, and ends after the session is closed.
    let watch = request
        .asks_virtual()
        .then(|| super::output_watch::begin(MECHANISM));
    let mut closed_ns = None;
    let observed = observe_session(request, persistence, dialog, plan, &mut closed_ns).await;
    let Some(watch) = watch else {
        return observed;
    };
    let seen = watch.end(closed_ns).await;
    match observed {
        Ok(records) => Ok(super::output_watch::merge_by_arrival(records, seen)),
        Err(short) => Err(FellShort::after(
            super::output_watch::merge_by_arrival(short.records, seen),
            short.fault,
        )),
    }
}

/// The session itself. `closed_ns` is set to when its `Close` was answered,
/// for a session this closed.
async fn observe_session(
    request: CastRequest,
    persistence: &Persistence,
    dialog: &DialogWait,
    plan: &CapturePlan,
    closed_ns: &mut Option<u64>,
) -> Result<Vec<Record>, FellShort> {
    let CastSession {
        portal_session,
        answers,
        remote,
        frontend,
        phases,
    } = screen_cast::open(request, persistence, dialog)
        .await
        .map_err(|unopened| fell_short_opening(request, persistence, *unopened))?;
    let streams = &answers.streams;

    let mut records = session_records(&Opening {
        request,
        persistence,
        frontend: &frontend,
        phases: &phases,
        answers: &answers,
    });
    let Some(remote) = remote else {
        let now_ns = crate::timing::monotonic_now_ns();
        records.push(no_stream_record(now_ns));
        *closed_ns = close_session(&portal_session, &mut records).await;
        return Err(FellShort::after(records, no_stream_fault()));
    };
    records.push(remote_record(&remote.received));
    records.push(presentation_clock_record().await);
    // Said whether or not this build reads the stream: It is what the
    // command was asked for, and the streams' own records say what was read.
    if plan.read_markers {
        // A build with no client maps nothing either way, and says what it
        // said before the helper was there.
        let memory = if READS_STREAM && plan.dmabuf_map {
            super::pipewire_stream::WHERE_MAPPED_OR_HELPED
        } else {
            super::pipewire_stream::WHERE_MAPPED
        };
        records.push(super::marker_read::statement_record(
            MECHANISM,
            memory,
            crate::timing::monotonic_now_ns(),
        ));
    }
    #[cfg(feature = "pipewire")]
    let ended_by_portal = read_streams(
        &portal_session,
        (streams, request.cursor_mode == CURSOR_AS_METADATA),
        remote.fd,
        plan,
        &mut records,
    )
    .await;
    #[cfg(not(feature = "pipewire"))]
    let ended_by_portal = {
        // The plan says how long to read, and nothing is read. A session
        // that asked for a virtual monitor is still held open for that
        // long: The monitor lives as long as the session does, and the
        // watch of the outputs is what such a build records of it.
        if request.asks_virtual() {
            plan.window.elapse(plan.duration).await;
        }
        leave_streams_unread(streams, remote.fd, &mut records)
    };

    // A session the portal ended is gone, with nothing left to close.
    if !ended_by_portal {
        *closed_ns = close_session(&portal_session, &mut records).await;
    }
    Ok(records)
}

/// End the session. Dropping the session object closes nothing, and the
/// session is not left to the process leaving the bus, so that the desktop's
/// sharing indicator goes away at once, also when `observe` has more to run.
/// The answer is when `Close` was answered, for a session that closed as
/// asked.
async fn close_session(portal_session: &CastHandle, records: &mut Vec<Record>) -> Option<u64> {
    match screen_cast::close(portal_session).await {
        Ok(()) => Some(crate::timing::monotonic_now_ns()),
        Err(fault) => {
            records.push(close_failed_record(
                &fault,
                crate::timing::monotonic_now_ns(),
            ));
            None
        }
    }
}

/// Whether this build can read a stream's buffers.
pub(crate) const READS_STREAM: bool = cfg!(feature = "pipewire");

/// Why a command that needs buffers cannot go through this route in a build
/// that reads no stream.
pub(crate) fn no_stream_reason() -> &'static str {
    NO_CLIENT
}

/// Construct the dissector for `observe`. Starting the session asks a person
/// what to share, so the dissector declares that gate and the registry runs it
/// only when dialogs are allowed.
pub(crate) fn dissector(
    dialog: DialogWait,
    window: std::sync::Arc<crate::cli::RequestedWindow>,
) -> Box<dyn Dissector> {
    dissector_for(
        UNATTENDED_REQUEST,
        Persistence::none(),
        dialog,
        CapturePlan::unattended(window),
    )
}

/// `plan` says how long the stream is read and how many buffers of it are
/// recorded. Its output does not apply: The person who answers the dialog
/// chooses what is shared.
pub(crate) fn dissector_for(
    request: CastRequest,
    persistence: Persistence,
    dialog: DialogWait,
    plan: CapturePlan,
) -> Box<dyn Dissector> {
    Box::new(PortalScreencastDissector {
        descriptor: Descriptor {
            mechanism_id: MECHANISM_ID,
            function: "capture",
            transport: "pipewire",
            observability: "first-party",
            finding_prefix: FINDING_PREFIX,
            gates: Gates {
                permission_dialog: true,
                ..Gates::NONE
            },
        },
        request,
        persistence,
        dialog,
        plan,
    })
}

struct PortalScreencastDissector {
    descriptor: Descriptor,
    request: CastRequest,
    persistence: Persistence,
    dialog: DialogWait,
    plan: CapturePlan,
}

#[async_trait::async_trait(?Send)]
impl Dissector for PortalScreencastDissector {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        observe_cast(self.request, &self.persistence, &self.dialog, &self.plan).await
    }
}

fn names_of(value: Option<&Native>) -> String {
    let Some(value) = value else {
        return "not sent".to_owned();
    };
    if let Some(name) = value.get("name").and_then(Native::as_str) {
        return name.to_owned();
    }
    let names: Vec<&str> = value
        .get("names")
        .and_then(Native::as_list)
        .unwrap_or_default()
        .iter()
        .filter_map(Native::as_str)
        .collect();
    let raw = value.get("raw").map_or_else(String::new, Native::to_text);
    if names.is_empty() {
        format!("{raw} (no name)")
    } else {
        names.join(", ")
    }
}

fn stream_line(record: &Record) -> String {
    let mut line = format!(
        "  node {}",
        record
            .field("node_id")
            .map_or_else(|| "?".to_owned(), Native::to_text)
    );
    if let Some(size) = record.field("size") {
        let _ = write!(
            line,
            ": {}x{}",
            size.get("width").map_or_else(String::new, Native::to_text),
            size.get("height").map_or_else(String::new, Native::to_text)
        );
    }
    if let Some(position) = record.field("position") {
        let _ = write!(
            line,
            " at ({}, {})",
            position.get("x").map_or_else(String::new, Native::to_text),
            position.get("y").map_or_else(String::new, Native::to_text)
        );
    }
    if record.field("source_type").is_some() {
        let _ = write!(
            line,
            ", source type {}",
            names_of(record.field("source_type"))
        );
    }
    for key in ["id", "mapping_id", "pipewire_serial"] {
        if let Some(value) = record.field(key) {
            let _ = write!(line, ", {key} {}", value.to_text());
        }
    }
    line
}

/// One line for each stream the client connected to: The states it went
/// through, how many buffers were recorded, and how it ended when it did.
fn streams_read_text(records: &[Record]) -> Vec<String> {
    let of_stream = |member: &'static str, node: u64| {
        records.iter().filter(move |r| {
            r.mechanism_id == MECHANISM_ID
                && r.member == member
                && r.resource.as_ref().is_some_and(|res| res.id == node)
        })
    };
    records
        .iter()
        .filter(|r| r.mechanism_id == MECHANISM_ID && r.member == "stream_connect")
        .filter_map(|connect| Some(connect.resource.as_ref()?.id))
        .map(|node| {
            let states: Vec<&str> = of_stream("state_changed", node)
                .filter_map(|r| r.field("new").and_then(Native::as_str))
                .collect();
            let mut line = format!(
                "Stream of node {node}: {} buffer(s) recorded; states: {}",
                of_stream("buffer", node).count(),
                if states.is_empty() {
                    "none entered".to_owned()
                } else {
                    states.join(", ")
                }
            );
            for closed in of_stream("stream_closed", node) {
                let _ = write!(
                    line,
                    "; ended: {}",
                    closed
                        .field("how")
                        .map_or_else(String::new, Native::to_text)
                );
                if let Some(detail) = closed.field("detail") {
                    let _ = write!(line, " ({})", detail.to_text());
                }
            }
            line
        })
        .collect()
}

/// What the session asked the portal for, as text: The sources, the kind of
/// session, and what it asked about persistence.
fn asked_text(records: &[Record]) -> String {
    let own = |r: &&Record| r.mechanism_id == MECHANISM_ID;
    let mut out = String::new();
    if let Some(asked) = records
        .iter()
        .filter(own)
        .find(|r| r.member == "sources_requested")
    {
        let session = match asked.field("session").and_then(Native::as_str) {
            Some("remote_desktop") => {
                "; on one RemoteDesktop session with the keyboard and the pointer selected"
            }
            _ => "",
        };
        let _ = writeln!(
            out,
            "Asked for: Source types {}; cursor mode {}{session}",
            names_of(asked.field("types")),
            names_of(asked.field("cursor_mode"))
        );
    }
    let tokens = crate::lens::restore_token::sessions_text(records);
    if tokens.is_empty() {
        out.push_str("No restore token was sent or asked for, so the dialog is shown.\n");
    } else {
        out.push_str(&tokens);
    }
    out
}

/// The portal session as text: What was asked, each step with its length and
/// the wait for a person kept apart, the streams, and what became of each.
pub(crate) fn session_text(records: &[Record]) -> String {
    let own = |r: &&Record| r.mechanism_id == MECHANISM_ID;
    let mut out = String::new();
    if let Some(found) = portal::found_before_text(records, MECHANISM_ID) {
        let _ = writeln!(out, "{found}");
    }
    if let Some(version) = records
        .iter()
        .filter(own)
        .find(|r| r.member == "screen_cast_version")
        .and_then(|r| r.field("version"))
    {
        let _ = writeln!(out, "ScreenCast portal: version {}", version.to_text());
    }
    out.push_str(&asked_text(records));

    out.push_str("Steps:\n");
    for step in records
        .iter()
        .filter(own)
        .filter(|r| r.member.starts_with("portal_"))
    {
        let length_ms = step
            .stamp("phase_end")
            .zip(step.stamp("phase_start"))
            .and_then(|(end, start)| end.value_ns.checked_sub(start.value_ns))
            .map_or_else(|| "?".to_owned(), |ns| format!("{:.1}", ns as f64 / 1e6));
        let person = if matches!(step.field("awaits_person"), Some(Native::Bool(true))) {
            format!(
                "  ({})",
                crate::lens::restore_token::person_step_note(records, step)
            )
        } else {
            String::new()
        };
        let name = step
            .field("phase")
            .and_then(Native::as_str)
            .unwrap_or(&step.member);
        let _ = writeln!(out, "  {name:<22} {length_ms:>10} ms{person}");
    }

    let streams: Vec<&Record> = records
        .iter()
        .filter(own)
        .filter(|r| r.member == "stream")
        .collect();
    let _ = writeln!(out, "Streams the portal answered with: {}", streams.len());
    for stream in streams {
        let _ = writeln!(out, "{}", stream_line(stream));
    }
    if records
        .iter()
        .filter(own)
        .any(|r| r.member == "pipewire_remote")
    {
        out.push_str("PipeWire remote: Received from OpenPipeWireRemote\n");
    }
    for line in streams_read_text(records) {
        let _ = writeln!(out, "{line}");
    }
    for unread in records
        .iter()
        .filter(own)
        .filter(|r| r.member == STREAM_MEMBER)
    {
        let _ = writeln!(
            out,
            "Stream of node {}: {}",
            unread
                .field("node_id")
                .map_or_else(|| "?".to_owned(), Native::to_text),
            unread
                .field("buffers")
                .map_or_else(String::new, Native::to_text)
        );
    }
    if let Some(devices) = records
        .iter()
        .filter(own)
        .find(|r| r.member == "devices_selected")
    {
        let _ = writeln!(
            out,
            "Devices the portal answered with: {} (ConnectToEIS was not called)",
            names_of(devices.field("devices"))
        );
    }
    if let Some(seen) = crate::lens::virtual_monitor::read(records) {
        out.push_str(&crate::lens::virtual_monitor::to_text(&seen));
    }
    out
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;
    use crate::timing::{ClockSource, MeasuredDuration};

    fn stamp(role: &str, value_ns: u64) -> Stamp {
        Stamp {
            clock: ClockSource::InstrumentArrival,
            value_ns,
            role: role.to_owned(),
        }
    }

    /// The portal as a session finds it when something already runs it.
    fn found_running_at(looked_ns: u64) -> crate::transport::dbus::FoundService {
        crate::transport::dbus::FoundService {
            bus_name: portal::PORTAL_NAME,
            had_owner: Ok(true),
            looked: stamp("observed", looked_ns),
            start: None,
        }
    }

    fn found_running() -> crate::transport::dbus::FoundService {
        found_running_at(500)
    }

    /// A request on a `ScreenCast` session, which is what every command
    /// opens unless it is told otherwise.
    fn cast_request(source_types: u32, cursor_mode: u32) -> CastRequest {
        CastRequest {
            source_types,
            cursor_mode,
            session: SessionKind::ScreenCast,
        }
    }

    fn answers_of(version: Option<u32>, streams: &[CastStream]) -> CastAnswers {
        CastAnswers {
            screen_cast_version: version,
            streams: streams.to_vec(),
            ..CastAnswers::default()
        }
    }

    /// The records of a session that asked nothing about persistence.
    fn records_of(
        request: CastRequest,
        version: Option<u32>,
        frontend: &crate::transport::dbus::FoundService,
        phases: &[portal_session::Phase],
        streams: &[CastStream],
    ) -> Vec<Record> {
        session_records(&Opening {
            request,
            persistence: &Persistence::none(),
            frontend,
            phases,
            answers: &answers_of(version, streams),
        })
    }

    fn phase(
        name: &'static str,
        awaits_person: bool,
        start: u64,
        end: u64,
    ) -> portal_session::Phase {
        portal_session::Phase {
            name,
            awaits_person,
            span: MeasuredDuration::between(stamp("phase_start", start), stamp("phase_end", end)),
        }
    }

    fn opened() -> Vec<Record> {
        let phases = [
            phase("connect_portal", false, 1_000, 3_000),
            phase("create_session", false, 3_100, 7_000),
            phase("select_sources", false, 7_100, 9_000),
            phase("start", true, 9_100, 4_000_009_100),
            phase("open_pipewire_remote", false, 4_000_009_200, 4_000_011_000),
        ];
        let streams = [
            CastStream {
                node_id: 87,
                id: Some("0".to_owned()),
                position: Some((1920, 0)),
                size: Some((2560, 1440)),
                source_type: Some(1),
                mapping_id: Some("f3a9".to_owned()),
                pipewire_serial: Some(4412),
            },
            CastStream {
                node_id: 91,
                id: None,
                position: None,
                size: None,
                source_type: None,
                mapping_id: None,
                pipewire_serial: None,
            },
        ];
        let mut records = records_of(
            cast_request(3, 4),
            Some(5),
            &found_running(),
            &phases,
            &streams,
        );
        records.push(remote_record(&stamp("observed", 4_000_011_050)));
        records.push(stream_unread_record(87, NO_CLIENT, 4_000_011_100));
        records
    }

    /// A session whose dialog was accepted with nothing selected, as KDE
    /// Plasma 6.8.2 answers it: `Start` succeeds and lists no stream.
    fn started_with_no_stream() -> Vec<Record> {
        let phases = [
            phase("connect_portal", false, 1_000, 3_000),
            phase("create_session", false, 3_100, 7_000),
            phase("select_sources", false, 7_100, 9_000),
            phase("start", true, 9_100, 4_000_009_100),
        ];
        let mut records = records_of(cast_request(1, 2), Some(5), &found_running(), &phases, &[]);
        records.push(no_stream_record(4_000_009_200));
        records
    }

    #[test]
    fn a_start_that_lists_no_stream_is_recorded_as_that_and_no_remote_is_asked_for() {
        let records = started_with_no_stream();
        let members: Vec<&str> = records.iter().map(|r| r.member.as_str()).collect();
        assert_eq!(
            members,
            [
                "frontend_before",
                "portal_connect_portal",
                "screen_cast_version",
                "portal_create_session",
                "sources_requested",
                "portal_select_sources",
                "portal_start",
                "start_listed_no_stream",
            ]
        );
        let answer = records.last().unwrap();
        assert!(matches!(answer.field("streams"), Some(Native::U64(0))));
        let why = answer
            .field("pipewire_remote")
            .and_then(Native::why_not_read)
            .expect("the remote is not read, with why");
        assert!(why.contains("OpenPipeWireRemote was not called"), "{why}");

        // The lens that counts streams sees a started session with none,
        // which is what the finding for it is raised from.
        let cast = crate::lens::cast_timing::summarize(&records);
        assert_eq!(cast.streams_returned, 0);
        let fault = no_stream_fault();
        assert_eq!(fault.kind, crate::transport::FaultKind::Failed);
        assert!(fault.message.contains("no stream"));
    }

    #[test]
    fn a_session_that_fails_at_a_step_keeps_the_steps_before_it_and_the_fault() {
        // OpenPipeWireRemote refused after Start had named a stream.
        let refused = Fault::failed(
            "calling OpenPipeWireRemote: org.freedesktop.DBus.Error.Failed: No streams available",
        )
        .raised_as(crate::fault::BusError {
            name: "org.freedesktop.DBus.Error.Failed".to_owned(),
            message: Some("No streams available".to_owned()),
        });
        let unopened = screen_cast::CastUnopened {
            session: portal_session::Unopened {
                fault: refused.clone(),
                frontend: found_running(),
                phases: vec![
                    phase("connect_portal", false, 1_000, 3_000),
                    phase("create_session", false, 3_100, 7_000),
                    phase("select_sources", false, 7_100, 9_000),
                    phase("start", true, 9_100, 4_000_009_100),
                    phase("open_pipewire_remote", false, 4_000_009_200, 4_000_011_000),
                ],
                version: Some(5),
                issued: None,
            },
            answers: answers_of(
                Some(5),
                &[CastStream {
                    node_id: 87,
                    id: None,
                    position: None,
                    size: None,
                    source_type: None,
                    mapping_id: None,
                    pipewire_serial: None,
                }],
            ),
        };
        let short = fell_short_opening(cast_request(1, 2), &Persistence::none(), unopened);
        assert_eq!(short.fault, refused);
        let members: Vec<&str> = short.records.iter().map(|r| r.member.as_str()).collect();
        assert_eq!(
            members,
            [
                "frontend_before",
                "portal_connect_portal",
                "screen_cast_version",
                "portal_create_session",
                "sources_requested",
                "portal_select_sources",
                "portal_start",
                "stream",
                "portal_open_pipewire_remote",
                "session_fault",
            ]
        );
        let recorded = short.records.last().unwrap();
        assert_eq!(
            recorded.field("kind").and_then(Native::as_str),
            Some("failed")
        );
        let answered = recorded.field("bus_error").expect("the bus error");
        assert_eq!(
            answered.get("name").and_then(Native::as_str),
            Some("org.freedesktop.DBus.Error.Failed")
        );
        assert_eq!(
            answered.get("message").and_then(Native::as_str),
            Some("No streams available")
        );
    }

    #[test]
    fn a_session_that_fails_before_the_portal_is_reached_has_no_version() {
        let unopened = screen_cast::CastUnopened {
            session: portal_session::Unopened {
                fault: Fault::not_available("reaching the ScreenCast portal: no such interface"),
                frontend: found_running(),
                phases: vec![phase("connect_portal", false, 1_000, 3_000)],
                version: None,
                issued: None,
            },
            answers: answers_of(None, &[]),
        };
        let short = fell_short_opening(cast_request(1, 2), &Persistence::none(), unopened);
        let members: Vec<&str> = short.records.iter().map(|r| r.member.as_str()).collect();
        assert_eq!(
            members,
            ["frontend_before", "portal_connect_portal", "session_fault"]
        );
        assert!(short.records[2].field("bus_error").is_none());
    }

    #[test]
    fn the_session_is_recorded_in_the_order_it_happened() {
        let records = opened();
        let members: Vec<&str> = records.iter().map(|r| r.member.as_str()).collect();
        assert_eq!(
            members,
            [
                "frontend_before",
                "portal_connect_portal",
                "screen_cast_version",
                "portal_create_session",
                "sources_requested",
                "portal_select_sources",
                "portal_start",
                "stream",
                "stream",
                "portal_open_pipewire_remote",
                "pipewire_remote",
                "pipewire_stream",
            ]
        );
        let arrivals: Vec<u64> = records.iter().map(|r| r.instrument_arrival_ns).collect();
        assert!(arrivals.windows(2).all(|pair| pair[0] <= pair[1]));
        assert!(
            records
                .iter()
                .all(|r| r.mechanism_id == "portal-screencast")
        );
    }

    #[test]
    fn a_portal_the_dissector_started_has_the_start_as_a_step_before_connect_portal() {
        let begun = stamp("phase_start", 600);
        let ended = stamp("phase_end", 400_000_600);
        let found = crate::transport::dbus::FoundService {
            bus_name: portal::PORTAL_NAME,
            had_owner: Ok(false),
            looked: stamp("observed", 500),
            start: Some(crate::transport::dbus::ServiceStart {
                result: Ok(crate::transport::dbus::Started::Started),
                took: MeasuredDuration::between(begun.clone(), ended.clone()),
            }),
        };
        // What `reach_frontend` puts in front of the session's own steps.
        let phases = [
            portal_session::Phase {
                name: portal_session::ACTIVATION_PHASE,
                awaits_person: false,
                span: MeasuredDuration::between(begun, ended),
            },
            phase("connect_portal", false, 400_000_700, 400_002_000),
        ];
        let records = records_of(cast_request(1, 2), Some(5), &found, &phases, &[]);
        let members: Vec<&str> = records.iter().map(|r| r.member.as_str()).collect();
        assert_eq!(
            members[..3],
            [
                "frontend_before",
                "portal_activate_portal",
                "portal_connect_portal"
            ]
        );
        assert!(matches!(
            records[0].field("had_owner"),
            Some(Native::Bool(false))
        ));
        // The start has its own length, and connect_portal does not hold it.
        let length = |record: &Record| {
            record.stamp("phase_end").unwrap().value_ns
                - record.stamp("phase_start").unwrap().value_ns
        };
        assert_eq!(length(&records[1]), 400_000_000);
        assert_eq!(length(&records[2]), 1_300);

        let said = session_text(&records);
        assert!(
            said.contains("was not running before this command"),
            "{said}"
        );
        assert!(said.contains("activate_portal"), "{said}");
    }

    #[test]
    fn the_step_that_waits_for_a_person_is_the_only_one_marked() {
        let records = opened();
        let waited: Vec<&str> = records
            .iter()
            .filter(|r| matches!(r.field("awaits_person"), Some(Native::Bool(true))))
            .map(|r| r.member.as_str())
            .collect();
        assert_eq!(waited, ["portal_start"]);

        let start = records.iter().find(|r| r.member == "portal_start").unwrap();
        assert!(matches!(start.kind, Kind::Op { .. }));
        assert_eq!(start.stamp("phase_start").unwrap().value_ns, 9_100);
        assert_eq!(start.stamp("phase_end").unwrap().value_ns, 4_000_009_100);
    }

    #[test]
    fn what_was_asked_for_is_recorded_as_bits_with_the_portals_names() {
        let records = opened();
        let asked = records
            .iter()
            .find(|r| r.member == "sources_requested")
            .unwrap();
        assert!(matches!(asked.kind, Kind::Op { .. }));
        // Stamped with when the request went out, not when it was answered.
        assert_eq!(asked.stamp("requested").unwrap().value_ns, 7_100);
        assert_eq!(
            asked.payload.at(&["types", "raw"]).and_then(Native::as_u64),
            Some(3)
        );
        assert_eq!(
            asked.payload.at(&["types", "names"]).unwrap().to_text(),
            "[monitor, window]"
        );
        assert_eq!(
            asked
                .payload
                .at(&["cursor_mode", "name"])
                .and_then(Native::as_str),
            Some("metadata")
        );
        assert_eq!(
            asked
                .payload
                .at(&["persist_mode", "name"])
                .and_then(Native::as_str),
            Some("do_not_persist")
        );
        assert!(matches!(
            asked.field("restore_token_sent"),
            Some(Native::Bool(false))
        ));
        assert!(matches!(asked.field("multiple"), Some(Native::Bool(false))));
    }

    #[test]
    fn a_stream_keeps_each_property_as_sent_and_invents_none() {
        let records = opened();
        let streams: Vec<&Record> = records.iter().filter(|r| r.member == "stream").collect();

        let full = streams[0];
        assert_eq!(full.field("node_id").and_then(Native::as_u64), Some(87));
        assert!(matches!(
            full.payload.at(&["position", "x"]),
            Some(Native::I32(1920))
        ));
        assert!(matches!(
            full.payload.at(&["size", "height"]),
            Some(Native::I32(1440))
        ));
        assert_eq!(
            full.payload
                .at(&["source_type", "raw"])
                .and_then(Native::as_u64),
            Some(1)
        );
        assert_eq!(
            full.payload
                .at(&["source_type", "names"])
                .unwrap()
                .to_text(),
            "[monitor]"
        );
        assert_eq!(full.field("id").and_then(Native::as_str), Some("0"));
        assert_eq!(
            full.field("pipewire_serial").and_then(Native::as_u64),
            Some(4412)
        );
        // When Start answered, which is when the stream became known.
        assert_eq!(full.instrument_arrival_ns, 4_000_009_100);
        assert!(matches!(
            &full.resource,
            Some(Resource { kind, id: 87, phase: Phase::Created }) if kind == "stream"
        ));

        let bare = streams[1];
        let Native::Map(fields) = &bare.payload else {
            panic!("a stream's payload is a map");
        };
        assert_eq!(fields.len(), 1, "only the node id was sent");
    }

    #[test]
    fn a_stream_this_build_did_not_read_says_so_in_the_place_of_its_buffers() {
        let records = opened();
        let unread = records
            .iter()
            .find(|r| r.member == "pipewire_stream")
            .unwrap();
        assert_eq!(unread.field("node_id").and_then(Native::as_u64), Some(87));
        let why = unread
            .field("buffers")
            .and_then(Native::why_not_read)
            .unwrap();
        assert!(why.contains("no PipeWire client"));
        assert!(why.contains("`pipewire` cargo feature"));
        assert!(why.contains("libpipewire"));
        assert_eq!(why, no_stream_reason());

        let remote = records
            .iter()
            .find(|r| r.member == "pipewire_remote")
            .unwrap();
        assert!(matches!(
            remote.field("fd"),
            Some(Native::OpaqueRes {
                kind: ResKind::LiveHandle,
                ..
            })
        ));
    }

    #[test]
    fn a_session_that_would_not_close_is_recorded_as_left_open() {
        let record = close_failed_record(&Fault::failed("closing the ScreenCast session: gone"), 7);
        assert_eq!(record.member, "session_close");
        assert!(!record.member.starts_with("portal_"), "it is not a step");
        let why = record
            .field("closed")
            .and_then(Native::why_not_read)
            .unwrap();
        assert!(why.contains("closing the ScreenCast session: gone"));
    }

    #[test]
    fn the_text_keeps_the_dialog_wait_apart_and_says_the_stream_was_not_read() {
        let text = session_text(&opened());
        assert!(text.contains("ScreenCast portal: version 5"));
        assert!(text.contains("Source types monitor, window; cursor mode metadata"));
        assert!(text.contains("No restore token was sent or asked for"));
        let waited = text.lines().find(|l| l.contains("start ")).unwrap();
        assert!(waited.contains("4000.0 ms"));
        assert!(waited.contains("waited for a person"));
        let worked = text.lines().find(|l| l.contains("create_session")).unwrap();
        assert!(!worked.contains("waited for a person"));
        assert!(text.contains("Streams the portal answered with: 2"));
        assert!(text.contains("node 87: 2560x1440 at (1920, 0), source type monitor, id 0"));
        assert!(text.contains("Stream of node 87: not read (this build has no PipeWire client"));
    }

    #[test]
    fn a_stream_that_was_read_is_one_line_of_states_buffers_and_its_ending() {
        use crate::dissect::capture::pipewire_stream::{Seen, StreamMember, records_of, sample};

        let state = |arrival_ns, old: &str, new: &str| Seen {
            node_id: 87,
            arrival_ns,
            member: StreamMember::StateChanged {
                old: old.to_owned(),
                new: new.to_owned(),
                error: None,
            },
        };
        let mut records = opened();
        records.pop();
        records.extend(records_of(&[
            Seen {
                node_id: 87,
                arrival_ns: 4_000_012_000,
                member: StreamMember::Connect {
                    accepted: Vec::new(),
                    modifiers: crate::dissect::capture::drm_modifier::ModifiersOffered::default(),
                },
            },
            state(4_000_013_000, "unconnected", "connecting"),
            state(4_000_014_000, "connecting", "paused"),
            state(4_000_015_000, "paused", "streaming"),
            Seen {
                node_id: 87,
                arrival_ns: 4_000_016_000,
                member: StreamMember::Buffer(sample::buffer(3, 1, 5, 10)),
            },
            Seen {
                node_id: 87,
                arrival_ns: 4_000_017_000,
                member: StreamMember::Closed {
                    how: "portal_session_closed",
                    detail: Some("{}".to_owned()),
                },
            },
        ]));
        let text = session_text(&records);
        assert!(text.contains(
            "Stream of node 87: 1 buffer(s) recorded; states: connecting, paused, streaming; \
             ended: portal_session_closed ({})"
        ));
        assert!(!text.contains("not read"));

        // A stream that was connected to and entered no state says so.
        let silent = records_of(&[Seen {
            node_id: 91,
            arrival_ns: 1,
            member: StreamMember::Connect {
                accepted: Vec::new(),
                modifiers: crate::dissect::capture::drm_modifier::ModifiersOffered::default(),
            },
        }]);
        assert_eq!(
            streams_read_text(&silent),
            ["Stream of node 91: 0 buffer(s) recorded; states: none entered"]
        );
    }

    #[test]
    fn a_closed_signal_that_is_not_watched_is_recorded_and_is_not_a_step() {
        let record = closed_watch_record(&Fault::failed("no reply"), 5);
        assert_eq!(record.member, "closed_signal_watch");
        assert!(!record.member.starts_with("portal_"));
        assert!(
            record
                .field("watching")
                .and_then(Native::why_not_read)
                .unwrap()
                .contains("no reply")
        );
    }

    #[test]
    fn the_unattended_read_is_three_buffers_in_two_seconds() {
        let plan = CapturePlan::unattended(std::sync::Arc::default());
        assert_eq!(plan.duration, std::time::Duration::from_secs(2));
        assert_eq!(plan.frame_limit, Some(3));
    }

    #[test]
    fn the_fixture_capture_is_what_this_dissector_writes() {
        // The fixtures are written by a script, and the lenses are tested on
        // them. This holds the script to the dissector: Built from the same
        // facts, the records are the same, field for field.
        let fixture = crate::capture::parse(
            include_str!("../../../tests/fixtures/captures/screencast-stream-unread.json"),
            "fixture",
        )
        .unwrap();
        let phases: Vec<portal_session::Phase> = fixture
            .records
            .iter()
            .filter(|r| r.member.starts_with("portal_"))
            .map(|r| {
                let name = [
                    "connect_portal",
                    "create_session",
                    "select_sources",
                    "start",
                ]
                .into_iter()
                .find(|name| r.member == format!("portal_{name}"))
                .unwrap_or("open_pipewire_remote");
                phase(
                    name,
                    name == "start",
                    r.stamp("phase_start").unwrap().value_ns,
                    r.stamp("phase_end").unwrap().value_ns,
                )
            })
            .collect();
        assert_eq!(phases.len(), 5);
        let arrival_of = |member: &str| {
            fixture
                .records
                .iter()
                .find(|r| r.member == member)
                .unwrap()
                .instrument_arrival_ns
        };

        let mut written = records_of(
            cast_request(3, 2),
            Some(5),
            &found_running_at(arrival_of("frontend_before")),
            &phases,
            &[CastStream {
                node_id: 93,
                id: Some("0".to_owned()),
                position: Some((1920, 0)),
                size: Some((2560, 1440)),
                source_type: Some(1),
                mapping_id: Some("c41a".to_owned()),
                pipewire_serial: Some(5120),
            }],
        );
        written.push(remote_record(&stamp(
            "observed",
            arrival_of("pipewire_remote"),
        )));
        written.push(stream_unread_record(
            93,
            NO_CLIENT,
            arrival_of("pipewire_stream"),
        ));

        assert_eq!(written.len(), fixture.records.len());
        for (ours, theirs) in written.iter().zip(&fixture.records) {
            assert_eq!(
                serde_json::to_value(ours).unwrap(),
                serde_json::to_value(theirs).unwrap(),
                "{}",
                theirs.member
            );
        }
        // And the fixture's outcome is this dissector's descriptor.
        let outcome = fixture.dissector(MECHANISM_ID).unwrap();
        assert_eq!(outcome.finding_prefix, FINDING_PREFIX);
        assert_eq!(outcome.transport, "pipewire");
        assert!(outcome.gates.permission_dialog);
    }

    #[derive(Parser)]
    struct Line {
        #[command(flatten)]
        cast: CastArgs,
    }

    #[test]
    fn the_defaults_are_a_monitor_with_the_cursor_embedded() {
        let default = Line::try_parse_from(["x"]).unwrap().cast.request();
        assert_eq!(default, UNATTENDED_REQUEST);
        assert_eq!((default.source_types, default.cursor_mode), (1, 2));

        let chosen = Line::try_parse_from([
            "x",
            "--source-types",
            "monitor,window,virtual",
            "--cursor-mode",
            "metadata",
        ])
        .unwrap()
        .cast
        .request();
        assert_eq!((chosen.source_types, chosen.cursor_mode), (7, 4));

        let hidden =
            Line::try_parse_from(["x", "--source-types", "window", "--cursor-mode", "hidden"])
                .unwrap()
                .cast
                .request();
        assert_eq!((hidden.source_types, hidden.cursor_mode), (2, 1));
        assert!(Line::try_parse_from(["x", "--cursor-mode", "both"]).is_err());
        assert!(Line::try_parse_from(["x", "--source-types", "screen"]).is_err());
    }

    /// A dissector that does with a scripted stream what the real one does
    /// with a read: It hands the session's records over, offers each event's
    /// members to the stream as the reader's loop does, and converts what is
    /// left at the end.
    struct ScriptedRead {
        descriptor: Descriptor,
        window: std::sync::Arc<crate::cli::RequestedWindow>,
        buffers: u64,
        /// The most members held at the end of an event.
        most_held: usize,
    }

    /// One event of the scripted stream: A buffer and what was read of it.
    fn buffer_event(index: u64) -> Vec<crate::dissect::capture::pipewire_stream::Seen> {
        use crate::dissect::capture::marker_read::{HELPER_PATH, Looked, Outcome};
        use crate::dissect::capture::pipewire_stream::{Seen, StreamMember, sample};

        let arrival_ns = 5_000_000_000 + index * 16_000_000;
        vec![
            Seen {
                node_id: 87,
                arrival_ns,
                member: StreamMember::Buffer(sample::buffer(3, index, 5, 10)),
            },
            Seen {
                node_id: 87,
                arrival_ns: arrival_ns + 400_000,
                member: StreamMember::MarkerRead {
                    looked: Looked {
                        outcome: Outcome::Read(crate::screen_marker::Reading::NotFound),
                        pixel_format: Some("BGRx".to_owned()),
                        bytes_copied: 1_720_320,
                        started_ns: arrival_ns + 20_000,
                        ended_ns: arrival_ns + 400_000,
                        read_path: Some(HELPER_PATH),
                        map_stride: None,
                        rows_held: None,
                    },
                    memory: "DmaBuf".to_owned(),
                },
            },
        ]
    }

    #[async_trait::async_trait(?Send)]
    impl Dissector for ScriptedRead {
        fn descriptor(&self) -> &Descriptor {
            &self.descriptor
        }

        async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
            use crate::dissect::capture::pipewire_stream::{Seen, StreamMember};

            let mut records = vec![remote_record(&stamp("observed", 4_900_000_000))];
            self.window.spill(&mut records);
            let handed = std::sync::Mutex::new(HandedOver::default());
            let mut seen = Vec::new();
            for index in 0..self.buffers {
                seen.extend(buffer_event(index));
                hand_over_to_stream(&self.window, &handed, &mut seen);
                self.most_held = self.most_held.max(seen.len());
            }
            // The stream ending is still with the reader when it returns.
            seen.push(Seen {
                node_id: 87,
                arrival_ns: 9_000_000_000,
                member: StreamMember::Closed {
                    how: "stream_unconnected",
                    detail: None,
                },
            });
            let mut handed = handed.into_inner().unwrap();
            records.append(&mut handed.kept);
            records.extend(handed.numbering.records_of(&seen));
            Ok(records)
        }
    }

    fn scripted_read(bounds: &crate::cli::Bounds, buffers: u64) -> ScriptedRead {
        ScriptedRead {
            descriptor: dissector(
                DialogWait {
                    limit: None,
                    person: std::sync::Arc::default(),
                    tell_person: false,
                },
                std::sync::Arc::default(),
            )
            .descriptor()
            .clone(),
            window: std::sync::Arc::clone(&bounds.window),
            buffers,
            most_held: 0,
        }
    }

    #[tokio::test]
    async fn a_long_run_through_the_portal_is_written_buffer_by_buffer_and_reads_back_the_same() {
        use crate::dissector::{capture_within, stream_within};

        let bounds = || crate::cli::Bounds {
            timeout_secs: 0,
            person: std::sync::Arc::default(),
            window: std::sync::Arc::default(),
        };

        // With no stream open nothing is taken: The read holds what it saw
        // and it is converted at the end, as before a long run could go
        // through this route.
        let plain_bounds = bounds();
        let mut unstreamed = scripted_read(&plain_bounds, 300);
        let taken = capture_within("dsisee", &mut unstreamed, &plain_bounds.working_time()).await;
        let whole = &taken.capture.records;
        assert_eq!(unstreamed.most_held, 600);
        assert_eq!(whole.len(), 602);

        // With one open, the members of one event are all that is held.
        let stream_bounds = bounds();
        let mut streamed = scripted_read(&stream_bounds, 300);
        let plan = crate::soak::StreamPlan {
            path: std::env::current_exe()
                .unwrap()
                .with_file_name(format!("portal-soak-{}.jsonl", std::process::id())),
            asked: crate::capture_stream::Asked {
                command: "capture observe".to_owned(),
                duration_ms: 60_000,
                size_cap_bytes: 0,
            },
            duration: std::time::Duration::from_secs(60),
            progress_every: None,
        };
        let run = stream_within(
            "dsisee",
            &mut streamed,
            &stream_bounds.working_time(),
            &plan,
        )
        .await
        .unwrap();
        assert_eq!(streamed.most_held, 0);
        assert!(run.taken.capture.records.is_empty());
        // The 602 of the dissector, and the machine's state twice.
        assert_eq!(run.report.records_written, 604);

        let text = std::fs::read_to_string(&plan.path).unwrap();
        std::fs::remove_file(&plan.path).unwrap();
        let read = crate::capture::parse(&text, "stream").unwrap();
        assert!(read.stream.as_ref().unwrap().closed);
        let own: Vec<&Record> = read
            .records
            .iter()
            .filter(|r| r.mechanism_id == MECHANISM_ID)
            .collect();
        // Record for record what the run without a stream holds: The same
        // members, in the same order, with the same buffer numbers.
        assert_eq!(
            serde_json::to_value(&own).unwrap(),
            serde_json::to_value(whole).unwrap()
        );
        assert_eq!(own[600].batch_ref, Some(299));
        assert_eq!(own[601].member, "stream_closed");
        // The header's sums are counted as the records pass.
        let cost = read
            .instrument
            .as_ref()
            .and_then(|instrument| instrument.pixel_reading.as_ref())
            .unwrap();
        assert_eq!(cost.buffers_searched, 300);
        assert_eq!(cost.bytes_copied, 300 * 1_720_320);
        assert_eq!(read.dissector(MECHANISM_ID).unwrap().record_count, 602);
    }

    #[test]
    fn records_made_for_a_stream_that_took_none_are_kept_and_not_lost() {
        let window = crate::cli::RequestedWindow::default();
        let handed = std::sync::Mutex::new(HandedOver::default());
        // No stream: Nothing is taken and nothing is made.
        let mut seen = buffer_event(0);
        hand_over_to_stream(&window, &handed, &mut seen);
        assert_eq!(seen.len(), 2);
        assert!(handed.lock().unwrap().kept.is_empty());
        // An event that added nothing asks for no lock and makes nothing.
        hand_over_to_stream(&window, &handed, &mut Vec::new());
    }

    #[test]
    fn the_dissector_declares_its_dialog() {
        let dissector = dissector(
            DialogWait {
                limit: None,
                person: std::sync::Arc::default(),
                tell_person: false,
            },
            std::sync::Arc::default(),
        );
        let descriptor = dissector.descriptor();
        assert_eq!(descriptor.mechanism_id, "portal-screencast");
        assert_eq!(descriptor.function, "capture");
        assert!(descriptor.gates.permission_dialog);
        assert!(!descriptor.gates.side_effects);
        assert!(!descriptor.gates.needs_privilege);
    }
}
