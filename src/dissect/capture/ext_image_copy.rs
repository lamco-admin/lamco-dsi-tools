//! Faithful `ext-image-copy-capture-v1` dissector.
//!
//! One record per native member: buffer constraints, each frame's transform,
//! damage, presentation time and ready or failed event. The compositor's
//! `presentation_time` clock and the instrument's arrival clock stay distinct
//! stamps, the frame is a batch, and nothing is dropped. What the instrument
//! itself asks for (the source, the buffer, each capture request) is recorded
//! too, as operations, so that the time from a request to its ready event can
//! be read from the records alone. Frame timing statistics are a lens over
//! these records (`crate::lens::frame_timing`), not something computed here.

use std::os::fd::AsFd;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use tracing::debug;
use wayland_client::globals::GlobalListContents;
use wayland_client::protocol::wl_output::{self, WlOutput};
use wayland_client::protocol::wl_pointer::WlPointer;
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_seat::{self, WlSeat};
use wayland_client::protocol::wl_shm::{self, WlShm};
use wayland_client::protocol::wl_shm_pool::WlShmPool;
use wayland_client::protocol::{wl_buffer::WlBuffer, wl_compositor::WlCompositor};
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::{
    ext_foreign_toplevel_handle_v1::{self, ExtForeignToplevelHandleV1},
    ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1},
};
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
    ext_image_capture_source_v1::ExtImageCaptureSourceV1,
    ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
};
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_cursor_session_v1::{self, ExtImageCopyCaptureCursorSessionV1},
    ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1},
    ext_image_copy_capture_manager_v1::{self, ExtImageCopyCaptureManagerV1},
    ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
};

use super::marker_read::{self, Geometry, PoolReader};
use super::outputs::{
    self, CapturePlan, OutputMember, SeenOutput, observed, output_member_record, outputs_to_capture,
};
use crate::capture::Gates;
use crate::cli::RequestedWindow;
use crate::dissector::{Descriptor, Dissector, FellShort};
use crate::record::{Correlation, Initiative, Kind, Native, Phase, Record, Resource};
use crate::timing::{self, ClockSource, Stamp};
use crate::transport::{Fault, wayland};

const MECHANISM_ID: &str = "ext-image-copy";
const FINDING_PREFIX: &str = "capture.ext_image_copy";

// ── Native members (decoupled from wayland-client types, so testable) ──────

/// A native session member, lifted out of the wire enum for pure mapping/testing.
#[derive(Debug, Clone)]
pub(crate) enum SessionMember {
    BufferSize { width: u32, height: u32 },
    ShmFormat { format: String },
    DmabufDevice { device: Vec<u8> },
    DmabufFormat { fourcc: u32, modifiers: Vec<u64> },
    Done,
    Stopped,
}

/// A native frame member, lifted out of the wire enum for pure mapping/testing.
#[derive(Debug, Clone)]
pub(crate) enum FrameMember {
    Transform {
        transform: String,
    },
    Damage {
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    },
    PresentationTime {
        tv_sec_hi: u32,
        tv_sec_lo: u32,
        tv_nsec: u32,
    },
    Ready,
    Failed {
        reason: String,
    },
}

// ── Pure dissection: native member → faithful Record ───────────────────────

/// Which of a capture's two streams of frames a record belongs to. A source
/// has a session that delivers its frames, and with `--cursor` a second one
/// that delivers the cursor's image over it. Both speak the same interface,
/// so the members of the second are the first's with `cursor.` in front, and
/// its frames are numbered on their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stream {
    Source,
    Cursor,
}

impl Stream {
    /// The session's number, which is its records' correlation.
    fn session_id(self) -> u64 {
        match self {
            Self::Source => 0,
            Self::Cursor => 1,
        }
    }

    fn member(self, member: &str) -> String {
        match self {
            Self::Source => member.to_owned(),
            Self::Cursor => format!("{CURSOR_PREFIX}{member}"),
        }
    }

    fn frame_kind(self) -> &'static str {
        match self {
            Self::Source => "frame",
            Self::Cursor => "cursor_frame",
        }
    }
}

/// What every member of the cursor's own stream of frames starts with.
pub(crate) const CURSOR_PREFIX: &str = "cursor.";

/// Map one native frame member of the source's session to a faithful record.
#[cfg(test)]
#[must_use]
pub(crate) fn frame_member_to_record(
    m: &FrameMember,
    frame_serial: u64,
    arrival_ns: u64,
) -> Record {
    frame_member_record(Stream::Source, m, frame_serial, arrival_ns)
}

/// Map one native frame member to a faithful record. `arrival_ns` is the
/// instrument's own monotonic clock at the moment of observation.
#[must_use]
pub(crate) fn frame_member_record(
    stream: Stream,
    m: &FrameMember,
    frame_serial: u64,
    arrival_ns: u64,
) -> Record {
    let resource = Some(Resource {
        kind: stream.frame_kind().to_owned(),
        id: frame_serial,
        phase: Phase::Updated,
    });
    let common = |member: &str, stamps: Vec<Stamp>, payload: Native| Record {
        mechanism_id: MECHANISM_ID.into(),
        finding_prefix: FINDING_PREFIX.into(),
        member: stream.member(member),
        kind: Kind::Event,
        stamps,
        instrument_arrival_ns: arrival_ns,
        batch_ref: Some(frame_serial),
        correlation: Some(Correlation::Id(frame_serial)),
        resource: resource.clone(),
        payload,
    };

    match m {
        FrameMember::Transform { transform } => common(
            "transform",
            vec![observed(arrival_ns)],
            Native::Map(vec![(
                "transform".to_owned(),
                Native::Str(transform.clone()),
            )]),
        ),
        FrameMember::Damage {
            x,
            y,
            width,
            height,
        } => common(
            "damage",
            vec![observed(arrival_ns)],
            Native::Map(vec![
                ("x".to_owned(), Native::I32(*x)),
                ("y".to_owned(), Native::I32(*y)),
                ("width".to_owned(), Native::I32(*width)),
                ("height".to_owned(), Native::I32(*height)),
            ]),
        ),
        FrameMember::PresentationTime {
            tv_sec_hi,
            tv_sec_lo,
            tv_nsec,
        } => {
            // The compositor's CLOCK_MONOTONIC: a DIFFERENT epoch from the
            // instrument clock, even though both are "monotonic ns". Kept as a
            // distinct stamp; never subtracted across domains.
            let secs = (u64::from(*tv_sec_hi) << 32) | u64::from(*tv_sec_lo);
            let comp_ns = secs
                .saturating_mul(1_000_000_000)
                .saturating_add(u64::from(*tv_nsec));
            common(
                "presentation_time",
                vec![Stamp {
                    clock: ClockSource::CompositorMonotonic,
                    value_ns: comp_ns,
                    role: "presentation".to_owned(),
                }],
                Native::Map(vec![
                    ("tv_sec_hi".to_owned(), Native::U32(*tv_sec_hi)),
                    ("tv_sec_lo".to_owned(), Native::U32(*tv_sec_lo)),
                    ("tv_nsec".to_owned(), Native::U32(*tv_nsec)),
                ]),
            )
        }
        // `ready` carries no native timestamp: its only time is when the
        // instrument observed it.
        FrameMember::Ready => common("ready", vec![observed(arrival_ns)], Native::Map(vec![])),
        FrameMember::Failed { reason } => common(
            "failed",
            vec![observed(arrival_ns)],
            Native::Map(vec![("reason".to_owned(), Native::Str(reason.clone()))]),
        ),
    }
}

/// Map one native session member to a faithful record.
#[must_use]
pub(crate) fn session_member_to_record(
    m: &SessionMember,
    stream: Stream,
    arrival_ns: u64,
) -> Record {
    let session_id = stream.session_id();
    let phase = if matches!(m, SessionMember::Done) {
        Phase::Created
    } else {
        Phase::Updated
    };
    let resource = Some(Resource {
        kind: "session".to_owned(),
        id: session_id,
        phase,
    });
    let (member, payload): (&str, Native) = match m {
        SessionMember::BufferSize { width, height } => (
            "buffer_size",
            Native::Map(vec![
                ("width".to_owned(), Native::U32(*width)),
                ("height".to_owned(), Native::U32(*height)),
            ]),
        ),
        SessionMember::ShmFormat { format } => (
            "shm_format",
            Native::Map(vec![("format".to_owned(), Native::Str(format.clone()))]),
        ),
        // A dev_t, recorded verbatim.
        SessionMember::DmabufDevice { device } => (
            "dmabuf_device",
            Native::Map(vec![("device".to_owned(), Native::Bytes(device.clone()))]),
        ),
        // The fourcc and its 64-bit modifiers, recorded verbatim.
        SessionMember::DmabufFormat { fourcc, modifiers } => (
            "dmabuf_format",
            Native::Map(vec![
                ("fourcc".to_owned(), Native::U32(*fourcc)),
                (
                    "modifiers".to_owned(),
                    Native::List(modifiers.iter().copied().map(Native::U64).collect()),
                ),
            ]),
        ),
        SessionMember::Done => ("done", Native::Map(vec![])),
        SessionMember::Stopped => ("stopped", Native::Map(vec![])),
    };

    Record {
        mechanism_id: MECHANISM_ID.into(),
        finding_prefix: FINDING_PREFIX.into(),
        member: stream.member(member),
        kind: Kind::Event,
        stamps: vec![observed(arrival_ns)],
        instrument_arrival_ns: arrival_ns,
        batch_ref: None,
        correlation: Some(Correlation::Id(session_id)),
        resource,
        payload,
    }
}

fn parse_modifiers(bytes: &[u8]) -> Vec<u64> {
    bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|c| u64::from_le_bytes(*c))
        .collect()
}

// ── What the instrument did, and what wl_output said ───────────────────────

/// A toplevel as `ext_foreign_toplevel_list_v1` describes it: The three
/// strings its handle sent, each absent until it was sent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ToplevelNames {
    pub title: Option<String>,
    pub app_id: Option<String>,
    pub identifier: Option<String>,
}

impl ToplevelNames {
    fn text(&self) -> String {
        let or_none = |value: &Option<String>| value.clone().unwrap_or_else(|| "-".to_owned());
        format!(
            "app id `{}`, title `{}`, identifier `{}`",
            or_none(&self.app_id),
            or_none(&self.title),
            or_none(&self.identifier)
        )
    }

    fn is_named(&self, wanted: &str) -> bool {
        [&self.app_id, &self.title, &self.identifier]
            .into_iter()
            .any(|name| name.as_deref() == Some(wanted))
    }

    fn fields(&self) -> Vec<(String, Native)> {
        let field = |key: &str, value: &Option<String>| {
            (
                key.to_owned(),
                value.as_ref().map_or_else(
                    || Native::not_read(format!("the toplevel sent no {key} event")),
                    |value| Native::Str(value.clone()),
                ),
            )
        };
        vec![
            field("title", &self.title),
            field("app_id", &self.app_id),
            field("identifier", &self.identifier),
        ]
    }
}

/// Something the instrument asked for. These are recorded beside the
/// compositor's events because a latency is measured from one of them: the
/// time from the capture request to the ready event starts here.
#[derive(Debug, Clone)]
pub(crate) enum InstrumentOp {
    /// The capture source was created from this output.
    CreateSource {
        output_global: u32,
        output_name: Option<String>,
    },
    /// The capture source was created from this toplevel, which is a window.
    CreateWindowSource {
        /// Its place among the toplevels the list announced.
        toplevel: u64,
        names: ToplevelNames,
        /// What `--window` asked for, which one of the names equals.
        asked_for: String,
    },
    /// The session of the cursor's image over the source was asked for.
    CreateCursorSession,
    /// The shared-memory buffer the frames are copied into.
    CreateBuffer {
        width: u32,
        height: u32,
        stride: u32,
        format: String,
    },
    /// One frame's capture request.
    Capture,
}

/// Map one instrument operation of the source's session to a record.
#[must_use]
pub(crate) fn instrument_op_record(
    op: &InstrumentOp,
    frame_serial: Option<u64>,
    arrival_ns: u64,
) -> Record {
    instrument_op_record_of(Stream::Source, op, frame_serial, arrival_ns)
}

/// Map one instrument operation to a record. A capture request belongs to its
/// frame's batch; the others belong to the session.
#[must_use]
pub(crate) fn instrument_op_record_of(
    stream: Stream,
    op: &InstrumentOp,
    frame_serial: Option<u64>,
    arrival_ns: u64,
) -> Record {
    let (member, payload) = match op {
        InstrumentOp::CreateSource {
            output_global,
            output_name,
        } => (
            "create_source".to_owned(),
            Native::Map(vec![
                ("source".to_owned(), Native::Str("output".to_owned())),
                ("output_global".to_owned(), Native::U32(*output_global)),
                (
                    "output_name".to_owned(),
                    output_name.as_ref().map_or_else(
                        || Native::not_read("the output sent no name event"),
                        |name| Native::Str(name.clone()),
                    ),
                ),
            ]),
        ),
        InstrumentOp::CreateWindowSource {
            toplevel,
            names,
            asked_for,
        } => {
            let mut fields = vec![
                ("source".to_owned(), Native::Str("toplevel".to_owned())),
                ("toplevel".to_owned(), Native::U64(*toplevel)),
                ("asked_for".to_owned(), Native::Str(asked_for.clone())),
            ];
            fields.extend(names.fields());
            ("create_source".to_owned(), Native::Map(fields))
        }
        InstrumentOp::CreateCursorSession => {
            ("create_cursor_session".to_owned(), Native::Map(vec![]))
        }
        InstrumentOp::CreateBuffer {
            width,
            height,
            stride,
            format,
        } => (
            stream.member("create_buffer"),
            Native::Map(vec![
                ("width".to_owned(), Native::U32(*width)),
                ("height".to_owned(), Native::U32(*height)),
                ("stride".to_owned(), Native::U32(*stride)),
                ("format".to_owned(), Native::Str(format.clone())),
            ]),
        ),
        InstrumentOp::Capture => (stream.member("capture"), Native::Map(vec![])),
    };
    Record {
        mechanism_id: MECHANISM_ID.into(),
        finding_prefix: FINDING_PREFIX.into(),
        member,
        kind: Kind::Op {
            initiative: Initiative::ProtocolPush,
        },
        stamps: vec![Stamp {
            clock: ClockSource::InstrumentArrival,
            value_ns: arrival_ns,
            role: "requested".to_owned(),
        }],
        instrument_arrival_ns: arrival_ns,
        batch_ref: frame_serial,
        correlation: frame_serial.map(Correlation::Id),
        resource: frame_serial.map(|id| Resource {
            kind: stream.frame_kind().to_owned(),
            id,
            phase: Phase::Created,
        }),
        payload,
    }
}

/// An event of the toplevel list or of one of its handles, as a record.
/// `toplevel` is the handle's place among those the list announced.
#[must_use]
pub(crate) fn toplevel_record(
    member: &str,
    toplevel: Option<u64>,
    fields: Vec<(String, Native)>,
    arrival_ns: u64,
) -> Record {
    let mut record = Record::observed_at(
        (MECHANISM_ID, FINDING_PREFIX),
        member,
        Kind::Event,
        Native::Map(fields),
        arrival_ns,
    );
    record.resource = toplevel.map(|id| Resource {
        kind: "toplevel".to_owned(),
        id,
        phase: if member == "toplevel" {
            Phase::Created
        } else if member == "toplevel.closed" {
            Phase::Removed
        } else {
            Phase::Updated
        },
    });
    record
}

/// An event of the cursor session, as a record. The session reports where
/// the cursor is over the source, where its hotspot is in its image, and
/// when it comes onto the source and leaves it.
#[must_use]
pub(crate) fn cursor_record(member: &str, at: Option<(i32, i32)>, arrival_ns: u64) -> Record {
    let fields = at.map_or_else(Vec::new, |(x, y)| {
        vec![
            ("x".to_owned(), Native::I32(x)),
            ("y".to_owned(), Native::I32(y)),
        ]
    });
    let mut record = Record::observed_at(
        (MECHANISM_ID, FINDING_PREFIX),
        &Stream::Cursor.member(member),
        Kind::Event,
        Native::Map(fields),
        arrival_ns,
    );
    record.correlation = Some(Correlation::Id(Stream::Cursor.session_id()));
    record
}

/// Why no cursor session was opened, or why its frames are no longer asked
/// for, as a record. The source's capture goes on either way.
fn cursor_shortfall_record(member: &str, reason: &str) -> Record {
    Record::observed_now(
        (MECHANISM_ID, FINDING_PREFIX),
        member,
        Kind::Snapshot,
        Native::Map(vec![("reason".to_owned(), Native::Str(reason.to_owned()))]),
    )
}

/// Pick the window to capture among the toplevels the compositor listed:
/// The one whose app id, title or identifier is `wanted`. A name no toplevel
/// has, and a name several have, are answers of their own, and each lists
/// what is there.
pub(crate) fn choose_toplevel(toplevels: &[ToplevelNames], wanted: &str) -> Result<usize, Fault> {
    let listed = || {
        if toplevels.is_empty() {
            "none".to_owned()
        } else {
            toplevels
                .iter()
                .map(ToplevelNames::text)
                .collect::<Vec<_>>()
                .join("; ")
        }
    };
    let matching: Vec<usize> = toplevels
        .iter()
        .enumerate()
        .filter(|(_, names)| names.is_named(wanted))
        .map(|(index, _)| index)
        .collect();
    match matching[..] {
        [one] => Ok(one),
        [] => Err(Fault::not_available(format!(
            "no window has the app id, title or identifier `{wanted}`. Windows listed: {}",
            listed()
        ))),
        _ => Err(Fault::failed(format!(
            "{} windows have the app id, title or identifier `{wanted}`: Name one by its \
             identifier, which is its own. Windows listed: {}",
            matching.len(),
            listed()
        ))),
    }
}

// ── Live Wayland state ─────────────────────────────────────────────────────

/// How far a session is with the constraints it names for its buffers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Constraints {
    /// No `done` has arrived yet.
    #[default]
    Awaited,
    /// A `done` has arrived, so the set is whole.
    Whole,
    /// A new set is arriving after a whole one, and its `done` has not come:
    /// A window that was resized, a cursor that changed its size.
    Arriving,
}

/// One capture session: The constraints it named for its buffers, and the
/// frame that is on its way.
#[derive(Debug, Default)]
struct SessionState {
    buffer_width: u32,
    buffer_height: u32,
    shm_formats: Vec<wl_shm::Format>,
    constraints: Constraints,
    /// The constraints changed after a buffer was made for the earlier ones.
    changed: bool,
    stopped: bool,
    frame_serial: u64,
    /// How the current frame ended, once it has.
    frame_end: Option<FrameEnd>,
    /// Frames that failed one after the other.
    failed_in_a_row: u32,
}

impl SessionState {
    /// Whether a frame of the session can be asked for now: Its constraints
    /// are whole and name a size, it has not ended, and it has not refused
    /// frame after frame.
    fn can_be_asked(&self) -> bool {
        self.constraints == Constraints::Whole
            && !self.stopped
            && self.buffer_width > 0
            && self.buffer_height > 0
            && self.failed_in_a_row < CURSOR_FAILURES_BORNE
    }

    /// A constraint event arrived. One that comes after a whole set begins
    /// a new set, which replaces the one before.
    fn constraint_arrives(&mut self) {
        if self.constraints == Constraints::Whole {
            self.constraints = Constraints::Arriving;
            self.shm_formats.clear();
            self.changed = true;
        }
    }
}

/// A toplevel the list announced, with its handle.
struct SeenToplevel {
    handle: ExtForeignToplevelHandleV1,
    names: ToplevelNames,
}

struct FaithfulCaptureState {
    outputs: Vec<SeenOutput>,
    toplevels: Vec<SeenToplevel>,
    /// The seat's capabilities, once it has said them.
    seat_has_pointer: Option<bool>,
    source: SessionState,
    cursor: SessionState,
    // Emitted records.
    records: Vec<Record>,
}

impl FaithfulCaptureState {
    fn new() -> Self {
        Self {
            outputs: Vec::new(),
            toplevels: Vec::new(),
            seat_has_pointer: None,
            source: SessionState::default(),
            cursor: SessionState::default(),
            records: Vec::new(),
        }
    }

    fn session(&mut self, stream: Stream) -> &mut SessionState {
        match stream {
            Stream::Source => &mut self.source,
            Stream::Cursor => &mut self.cursor,
        }
    }
}

/// How a frame ended. Only one that ended with `ready` left its pixels in
/// the buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FrameEnd {
    Ready,
    Failed,
}

/// The output's naming events. Its geometry, modes and scale are another
/// protocol's story and are not recorded by this dissector.
impl Dispatch<WlOutput, u32> for FaithfulCaptureState {
    fn event(
        state: &mut Self,
        _proxy: &WlOutput,
        event: wl_output::Event,
        global: &u32,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let arrival = timing::monotonic_now_ns();
        let member = match event {
            wl_output::Event::Name { name } => {
                if let Some(seen) = state.outputs.iter_mut().find(|o| o.global == *global) {
                    seen.name = Some(name.clone());
                }
                OutputMember::Name { name }
            }
            wl_output::Event::Description { description } => {
                OutputMember::Description { description }
            }
            _ => return,
        };
        state.records.push(output_member_record(
            (MECHANISM_ID, FINDING_PREFIX),
            &member,
            *global,
            arrival,
        ));
    }
}

impl Dispatch<ExtForeignToplevelListV1, ()> for FaithfulCaptureState {
    fn event(
        state: &mut Self,
        _proxy: &ExtForeignToplevelListV1,
        event: ext_foreign_toplevel_list_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let arrival = timing::monotonic_now_ns();
        match event {
            ext_foreign_toplevel_list_v1::Event::Toplevel { toplevel } => {
                let index = state.toplevels.len() as u64;
                state.toplevels.push(SeenToplevel {
                    handle: toplevel,
                    names: ToplevelNames::default(),
                });
                state.records.push(toplevel_record(
                    "toplevel",
                    Some(index),
                    Vec::new(),
                    arrival,
                ));
            }
            ext_foreign_toplevel_list_v1::Event::Finished => {
                state.records.push(toplevel_record(
                    "toplevel_list.finished",
                    None,
                    Vec::new(),
                    arrival,
                ));
            }
            _ => {}
        }
    }

    wayland_client::event_created_child!(FaithfulCaptureState, ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ExtForeignToplevelHandleV1, ()> for FaithfulCaptureState {
    fn event(
        state: &mut Self,
        proxy: &ExtForeignToplevelHandleV1,
        event: ext_foreign_toplevel_handle_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let arrival = timing::monotonic_now_ns();
        let Some(index) = state.toplevels.iter().position(|t| t.handle == *proxy) else {
            return;
        };
        let names = &mut state.toplevels[index].names;
        let said = |key: &str, value: String| vec![(key.to_owned(), Native::Str(value))];
        let (member, fields) = match event {
            ext_foreign_toplevel_handle_v1::Event::Title { title } => {
                names.title = Some(title.clone());
                ("toplevel.title", said("title", title))
            }
            ext_foreign_toplevel_handle_v1::Event::AppId { app_id } => {
                names.app_id = Some(app_id.clone());
                ("toplevel.app_id", said("app_id", app_id))
            }
            ext_foreign_toplevel_handle_v1::Event::Identifier { identifier } => {
                names.identifier = Some(identifier.clone());
                ("toplevel.identifier", said("identifier", identifier))
            }
            ext_foreign_toplevel_handle_v1::Event::Done => ("toplevel.done", Vec::new()),
            ext_foreign_toplevel_handle_v1::Event::Closed => ("toplevel.closed", Vec::new()),
            _ => return,
        };
        state
            .records
            .push(toplevel_record(member, Some(index as u64), fields, arrival));
    }
}

impl Dispatch<WlSeat, ()> for FaithfulCaptureState {
    fn event(
        state: &mut Self,
        _proxy: &WlSeat,
        event: wl_seat::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities { capabilities } = event {
            state.seat_has_pointer = Some(matches!(
                capabilities,
                WEnum::Value(held) if held.contains(wl_seat::Capability::Pointer)
            ));
        }
    }
}

impl Dispatch<ExtImageCopyCaptureCursorSessionV1, ()> for FaithfulCaptureState {
    fn event(
        state: &mut Self,
        _proxy: &ExtImageCopyCaptureCursorSessionV1,
        event: ext_image_copy_capture_cursor_session_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let arrival = timing::monotonic_now_ns();
        let record = match event {
            ext_image_copy_capture_cursor_session_v1::Event::Enter => {
                cursor_record("enter", None, arrival)
            }
            ext_image_copy_capture_cursor_session_v1::Event::Leave => {
                cursor_record("leave", None, arrival)
            }
            ext_image_copy_capture_cursor_session_v1::Event::Position { x, y } => {
                cursor_record("position", Some((x, y)), arrival)
            }
            ext_image_copy_capture_cursor_session_v1::Event::Hotspot { x, y } => {
                cursor_record("hotspot", Some((x, y)), arrival)
            }
            _ => return,
        };
        state.records.push(record);
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, Stream> for FaithfulCaptureState {
    fn event(
        state: &mut Self,
        _proxy: &ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        stream: &Stream,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let arrival = timing::monotonic_now_ns();
        let session = state.session(*stream);
        let member = match event {
            ext_image_copy_capture_session_v1::Event::BufferSize { width, height } => {
                session.constraint_arrives();
                session.buffer_width = width;
                session.buffer_height = height;
                Some(SessionMember::BufferSize { width, height })
            }
            ext_image_copy_capture_session_v1::Event::ShmFormat {
                format: WEnum::Value(fmt),
            } => {
                session.constraint_arrives();
                session.shm_formats.push(fmt);
                Some(SessionMember::ShmFormat {
                    format: format!("{fmt:?}"),
                })
            }
            ext_image_copy_capture_session_v1::Event::DmabufDevice { device } => {
                session.constraint_arrives();
                Some(SessionMember::DmabufDevice { device })
            }
            ext_image_copy_capture_session_v1::Event::DmabufFormat { format, modifiers } => {
                session.constraint_arrives();
                Some(SessionMember::DmabufFormat {
                    fourcc: format,
                    modifiers: parse_modifiers(&modifiers),
                })
            }
            ext_image_copy_capture_session_v1::Event::Done => {
                session.constraints = Constraints::Whole;
                Some(SessionMember::Done)
            }
            ext_image_copy_capture_session_v1::Event::Stopped => {
                session.stopped = true;
                Some(SessionMember::Stopped)
            }
            _ => None,
        };
        if let Some(m) = member {
            state
                .records
                .push(session_member_to_record(&m, *stream, arrival));
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, Stream> for FaithfulCaptureState {
    fn event(
        state: &mut Self,
        _proxy: &ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        stream: &Stream,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let arrival = timing::monotonic_now_ns();
        let session = state.session(*stream);
        let serial = session.frame_serial;
        let member = match event {
            ext_image_copy_capture_frame_v1::Event::Transform { transform } => {
                Some(FrameMember::Transform {
                    transform: format!("{transform:?}"),
                })
            }
            ext_image_copy_capture_frame_v1::Event::Damage {
                x,
                y,
                width,
                height,
            } => Some(FrameMember::Damage {
                x,
                y,
                width,
                height,
            }),
            ext_image_copy_capture_frame_v1::Event::PresentationTime {
                tv_sec_hi,
                tv_sec_lo,
                tv_nsec,
            } => Some(FrameMember::PresentationTime {
                tv_sec_hi,
                tv_sec_lo,
                tv_nsec,
            }),
            ext_image_copy_capture_frame_v1::Event::Ready => {
                session.frame_end = Some(FrameEnd::Ready);
                session.failed_in_a_row = 0;
                Some(FrameMember::Ready)
            }
            ext_image_copy_capture_frame_v1::Event::Failed { reason } => {
                session.frame_end = Some(FrameEnd::Failed);
                session.failed_in_a_row += 1;
                Some(FrameMember::Failed {
                    reason: format!("{reason:?}"),
                })
            }
            _ => None,
        };
        if let Some(m) = member {
            state
                .records
                .push(frame_member_record(*stream, &m, serial, arrival));
        }
    }
}

delegate_noop!(FaithfulCaptureState: ignore WlShm);
delegate_noop!(FaithfulCaptureState: ignore WlShmPool);
delegate_noop!(FaithfulCaptureState: ignore WlBuffer);
delegate_noop!(FaithfulCaptureState: ignore WlCompositor);
delegate_noop!(FaithfulCaptureState: ignore WlPointer);
delegate_noop!(FaithfulCaptureState: ignore ExtOutputImageCaptureSourceManagerV1);
delegate_noop!(FaithfulCaptureState: ignore ExtForeignToplevelImageCaptureSourceManagerV1);
delegate_noop!(FaithfulCaptureState: ignore ExtImageCaptureSourceV1);
delegate_noop!(FaithfulCaptureState: ignore ExtImageCopyCaptureManagerV1);

impl Dispatch<WlRegistry, GlobalListContents> for FaithfulCaptureState {
    fn event(
        _state: &mut Self,
        _proxy: &WlRegistry,
        _event: wayland_client::protocol::wl_registry::Event,
        _data: &GlobalListContents,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

// ── Dissector impl + entry point ───────────────────────────────────────────

struct CaptureDissector {
    descriptor: Descriptor,
    plan: CapturePlan,
}

#[async_trait::async_trait(?Send)]
impl Dissector for CaptureDissector {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    /// Capture's event loop is blocking, so it runs on a blocking task to keep
    /// it off the async executor that drives the registry.
    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        let plan = self.plan.clone();
        tokio::task::spawn_blocking(move || run_observe(&plan))
            .await
            .map_err(|e| Fault::failed(format!("the capture task did not finish: {e}")))?
    }
}

pub(crate) fn dissector_for(plan: CapturePlan) -> Box<dyn Dissector> {
    Box::new(CaptureDissector {
        descriptor: Descriptor {
            mechanism_id: MECHANISM_ID,
            function: "capture",
            transport: "wayland",
            observability: "first-party",
            finding_prefix: FINDING_PREFIX,
            gates: Gates::NONE,
        },
        plan,
    })
}

/// The capture dissector as `observe` runs it: three frames of the first
/// output, two seconds at most.
pub(crate) fn dissector(window: Arc<RequestedWindow>) -> Box<dyn Dissector> {
    dissector_for(CapturePlan::unattended(window))
}

fn run_observe(plan: &CapturePlan) -> Result<Vec<Record>, FellShort> {
    let mut state = FaithfulCaptureState::new();
    // A session that ends in a fault after frames were recorded hands those
    // frames back with the fault: What was captured until then was captured.
    match capture_frames(plan, &mut state) {
        Ok(()) => Ok(state.records),
        Err(error) => Err(FellShort::after(state.records, Fault::of_error(&error))),
    }
}

/// One round trip of the setup. One the compositor did not answer is a
/// record and a timeout.
fn bounded_roundtrip(
    display: &mut wayland::Session<FaithfulCaptureState>,
    state: &mut FaithfulCaptureState,
    plan: &CapturePlan,
    purpose: &'static str,
) -> Result<()> {
    let unanswered = display.roundtrip_within(state, purpose, || plan.window.is_cut())?;
    if let Some(unanswered) = unanswered {
        state
            .records
            .push(unanswered.record((MECHANISM_ID, FINDING_PREFIX), timing::monotonic_now_ns()));
        return Err(unanswered.fault().into());
    }
    Ok(())
}

/// The reader of the frames' pixels, when the plan asks for one, with the
/// record that says pixel reading is on.
fn marker_reader(plan: &CapturePlan, state: &mut FaithfulCaptureState) -> Option<PoolReader> {
    let reader = plan.read_markers.then(PoolReader::default)?;
    state.records.push(marker_read::statement_record(
        (MECHANISM_ID, FINDING_PREFIX),
        marker_read::OWN_POOL,
        timing::monotonic_now_ns(),
    ));
    Some(reader)
}

/// Look for a marker in the frame that just ended, when it ended with its
/// pixels in the buffer. The frame's ready event was stamped before this,
/// and the next request waits for it: What it costs is in the record.
fn look_at_frame(reader: &mut PoolReader, held: &Held, state: &mut FaithfulCaptureState) {
    if state.source.frame_end != Some(FrameEnd::Ready) {
        return;
    }
    let looked = reader.look(&held.backing, &held.geometry);
    let serial = state.source.frame_serial;
    state.records.push(marker_read::record(
        (MECHANISM_ID, FINDING_PREFIX),
        &looked,
        marker_read::OWN_POOL,
        serial,
        Some(Resource {
            kind: "frame".to_owned(),
            id: serial,
            phase: Phase::Updated,
        }),
    ));
}

/// The most bytes of a cursor's image that are hashed: 1024 by 1024 pixels
/// of four bytes, which is also the most the portal route asks a producer
/// for. A larger buffer is not read, and its record says so.
const CURSOR_IMAGE_MOST: u64 = 1024 * 1024 * 4;

/// FNV-1a over 64 bits (Fowler, Noll and Vo): The offset basis
/// 0xcbf29ce484222325 and the prime 0x100000001b3. It tells two buffers of a
/// cursor's image apart cheaply, a byte at a time with one multiplication,
/// and is no digest: It is used to see whether a frame holds the bytes of
/// the frame before, and for nothing else.
fn fnv1a_64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// What was made of the bytes of one frame of the cursor's image: Their
/// length and their hash, or why they were not read. No pixel is kept.
pub(crate) fn cursor_image_record(
    serial: u64,
    image: &Result<(u64, u64), String>,
    started_ns: u64,
    arrival_ns: u64,
) -> Record {
    let fields = match image {
        Ok((length, hash)) => vec![
            ("length".to_owned(), Native::U64(*length)),
            ("fnv1a_64".to_owned(), Native::Str(format!("{hash:016x}"))),
        ],
        Err(reason) => vec![
            ("length".to_owned(), Native::not_read(reason.clone())),
            ("fnv1a_64".to_owned(), Native::not_read(reason.clone())),
        ],
    };
    let mut record = Record::observed_at(
        (MECHANISM_ID, FINDING_PREFIX),
        &Stream::Cursor.member("image"),
        Kind::Derived,
        Native::Map(fields),
        arrival_ns,
    );
    record.stamps.insert(
        0,
        Stamp {
            clock: ClockSource::InstrumentArrival,
            value_ns: started_ns,
            role: "read_started".to_owned(),
        },
    );
    record.batch_ref = Some(serial);
    record.resource = Some(Resource {
        kind: Stream::Cursor.frame_kind().to_owned(),
        id: serial,
        phase: Phase::Updated,
    });
    record
}

/// Hash the cursor frame that just became ready, from the instrument's own
/// pool through the file behind it. The frame's ready event was stamped
/// before this, and the next request of the cursor's session waits for it:
/// What it costs is between the record's two stamps.
fn hash_cursor_frame(held: &Held, state: &mut FaithfulCaptureState) {
    use std::os::unix::fs::FileExt;

    if state.cursor.frame_end != Some(FrameEnd::Ready) {
        return;
    }
    let started_ns = timing::monotonic_now_ns();
    let size = u64::from(held.geometry.stride) * u64::from(held.geometry.height);
    let image = if size > CURSOR_IMAGE_MOST {
        Err(format!(
            "the buffer is {size} bytes, and no more than {CURSOR_IMAGE_MOST} of a cursor's image \
             are hashed"
        ))
    } else {
        let mut bytes = vec![0u8; usize::try_from(size).unwrap_or(0)];
        held.backing
            .read_exact_at(&mut bytes, 0)
            .map(|()| (size, fnv1a_64(&bytes)))
            .map_err(|error| format!("reading the file behind the buffer: {error}"))
    };
    state.records.push(cursor_image_record(
        state.cursor.frame_serial,
        &image,
        started_ns,
        timing::monotonic_now_ns(),
    ));
}

/// A buffer the instrument made for a session, with the file behind it. The
/// buffer is the instrument's own pool, so its pixels can be read back
/// through that file, and the geometry is what a reader needs for that.
struct Held {
    backing: std::fs::File,
    buffer: WlBuffer,
    geometry: Geometry,
}

/// The shared-memory buffer a session's frames are copied into, of the size
/// and in a format the session named. `preferred` is the format taken when
/// the session offers it; otherwise the first it offered is.
#[expect(
    clippy::cast_possible_wrap,
    reason = "Wayland takes buffer sizes as i32, and these are screen dimensions"
)]
fn allocate_buffer(
    shm: &WlShm,
    stream: Stream,
    preferred: wl_shm::Format,
    state: &mut FaithfulCaptureState,
    qh: &QueueHandle<FaithfulCaptureState>,
) -> Result<Held> {
    let session = state.session(stream);
    let width = session.buffer_width;
    let height = session.buffer_height;
    let format = if session.shm_formats.contains(&preferred) {
        preferred
    } else if let Some(&fmt) = session.shm_formats.first() {
        fmt
    } else {
        bail!("no SHM formats offered by compositor");
    };
    session.changed = false;

    let stride = width * 4;
    let size = (stride * height) as usize;
    let file = tempfile::tempfile().context("failed to create tempfile for SHM buffer")?;
    file.set_len(size as u64)?;
    let pool = shm.create_pool(file.as_fd(), size as i32, qh, ());
    let buffer = pool.create_buffer(
        0,
        width as i32,
        height as i32,
        stride as i32,
        format,
        qh,
        (),
    );
    state.records.push(instrument_op_record_of(
        stream,
        &InstrumentOp::CreateBuffer {
            width,
            height,
            stride,
            format: format!("{format:?}"),
        },
        None,
        timing::monotonic_now_ns(),
    ));
    Ok(Held {
        backing: file,
        buffer,
        geometry: Geometry {
            width,
            height,
            stride,
            format: format!("{format:?}"),
        },
    })
}

/// The capture sources of the outputs a plan names: Every output is bound,
/// because an output tells its name only to a client that has bound it, and
/// each one the plan captures comes back with the object a source is made
/// from.
fn outputs_bound(
    display: &mut wayland::Session<FaithfulCaptureState>,
    state: &mut FaithfulCaptureState,
    plan: &CapturePlan,
) -> Result<Vec<(SeenOutput, WlOutput)>> {
    let outputs = outputs::bind_every_output(display);
    state.outputs = outputs
        .iter()
        .map(|(global, _)| SeenOutput {
            global: *global,
            name: None,
        })
        .collect();
    bounded_roundtrip(display, state, plan, "the names of the outputs")?;
    outputs_to_capture(&state.outputs, plan)?
        .into_iter()
        .map(|chosen| {
            let proxy = outputs
                .iter()
                .find(|(global, _)| *global == chosen.global)
                .map(|(_, proxy)| proxy.clone())
                .context("the chosen output is not among the bound ones")?;
            Ok((chosen.clone(), proxy))
        })
        .collect()
}

/// The capture source of a window: The toplevels the compositor lists are
/// read, each with its title, app id and identifier, and the one `wanted`
/// names is taken.
fn window_source(
    display: &mut wayland::Session<FaithfulCaptureState>,
    state: &mut FaithfulCaptureState,
    plan: &CapturePlan,
    wanted: &str,
) -> Result<ExtImageCaptureSourceV1> {
    let qh = display.handle();
    let _list: ExtForeignToplevelListV1 = display.bind(1..=1, ())?;
    let source_mgr: ExtForeignToplevelImageCaptureSourceManagerV1 = display.bind(1..=1, ())?;
    // The first round trip brings the handles, and the second what each
    // handle says of its toplevel.
    bounded_roundtrip(display, state, plan, "the list of toplevels")?;
    bounded_roundtrip(display, state, plan, "the names of the toplevels")?;

    let names: Vec<ToplevelNames> = state.toplevels.iter().map(|t| t.names.clone()).collect();
    let chosen = choose_toplevel(&names, wanted)?;
    state.records.push(instrument_op_record(
        &InstrumentOp::CreateWindowSource {
            toplevel: chosen as u64,
            names: names[chosen].clone(),
            asked_for: wanted.to_owned(),
        },
        None,
        timing::monotonic_now_ns(),
    ));
    Ok(source_mgr.create_source(&state.toplevels[chosen].handle, &qh, ()))
}

/// The cursor's own session over a source, and the frame of it that is on
/// its way.
struct CursorCapture {
    frames: ExtImageCopyCaptureSessionV1,
    held: Option<Held>,
    frame: Option<ExtImageCopyCaptureFrameV1>,
    /// Said once: Why no frame of the cursor is asked for.
    idle_said: bool,
}

/// How many frames of the cursor may fail one after the other before no
/// more are asked for. A session that refuses every frame would otherwise
/// be asked as fast as it can refuse.
const CURSOR_FAILURES_BORNE: u32 = 3;

/// Open the session of the cursor's image over `source`. A seat with no
/// pointer has no cursor to capture, which is recorded and ends nothing.
fn open_cursor(
    display: &mut wayland::Session<FaithfulCaptureState>,
    state: &mut FaithfulCaptureState,
    plan: &CapturePlan,
    manager: &ExtImageCopyCaptureManagerV1,
    source: &ExtImageCaptureSourceV1,
) -> Result<Option<CursorCapture>> {
    let qh = display.handle();
    let not_opened = |state: &mut FaithfulCaptureState, reason: &str| {
        state
            .records
            .push(cursor_shortfall_record("cursor_session_not_opened", reason));
    };
    let seat: WlSeat = match display.bind(1..=7, ()) {
        Ok(seat) => seat,
        Err(fault) => {
            not_opened(state, &fault.message);
            return Ok(None);
        }
    };
    bounded_roundtrip(display, state, plan, "the capabilities of the seat")?;
    if state.seat_has_pointer != Some(true) {
        not_opened(
            state,
            "the seat has no pointer, and a cursor session is made for a pointer",
        );
        return Ok(None);
    }
    let pointer = seat.get_pointer(&qh, ());
    state.records.push(instrument_op_record(
        &InstrumentOp::CreateCursorSession,
        None,
        timing::monotonic_now_ns(),
    ));
    let cursor = manager.create_pointer_cursor_session(source, &pointer, &qh, ());
    let frames = cursor.get_capture_session(&qh, Stream::Cursor);
    display.conn.flush()?;
    bounded_roundtrip(
        display,
        state,
        plan,
        "the buffer constraints of the cursor session",
    )?;
    Ok(Some(CursorCapture {
        frames,
        held: None,
        frame: None,
        idle_said: false,
    }))
}

/// Ask for the next frame of a session into `held`, which is made anew when
/// the session's constraints changed. Nothing is asked for, and `false`
/// comes back, while the session has named no size to make a buffer of.
#[expect(
    clippy::cast_possible_wrap,
    reason = "Wayland takes buffer sizes as i32, and these are screen dimensions"
)]
fn request_frame(
    stream: Stream,
    session: &ExtImageCopyCaptureSessionV1,
    held: &mut Option<Held>,
    shm: &WlShm,
    state: &mut FaithfulCaptureState,
    qh: &QueueHandle<FaithfulCaptureState>,
) -> Result<Option<ExtImageCopyCaptureFrameV1>> {
    let constraints = state.session(stream);
    if constraints.buffer_width == 0 || constraints.buffer_height == 0 {
        return Ok(None);
    }
    if held.is_none() || constraints.changed {
        let preferred = match stream {
            Stream::Source => wl_shm::Format::Xrgb8888,
            // A cursor's image has transparent pixels.
            Stream::Cursor => wl_shm::Format::Argb8888,
        };
        *held = Some(allocate_buffer(shm, stream, preferred, state, qh)?);
    }
    let Some(into) = held.as_ref() else {
        return Ok(None);
    };
    let constraints = state.session(stream);
    constraints.frame_end = None;
    let serial = constraints.frame_serial;
    let frame = session.create_frame(qh, stream);
    frame.attach_buffer(&into.buffer);
    frame.damage_buffer(
        0,
        0,
        into.geometry.width as i32,
        into.geometry.height as i32,
    );
    // Stamped before the request leaves, so the request-to-ready time
    // includes the instrument's own flush.
    state.records.push(instrument_op_record_of(
        stream,
        &InstrumentOp::Capture,
        Some(serial),
        timing::monotonic_now_ns(),
    ));
    frame.capture();
    Ok(Some(frame))
}

/// Ask for the cursor's next frame, unless its session has ended, named no
/// size, or refused too many frames in a row, each of which is said once.
fn request_cursor_frame(
    cursor: &mut CursorCapture,
    shm: &WlShm,
    state: &mut FaithfulCaptureState,
    qh: &QueueHandle<FaithfulCaptureState>,
) -> Result<()> {
    let session = &state.cursor;
    let idle = if session.stopped {
        Some("the cursor session was stopped")
    } else if session.constraints == Constraints::Awaited {
        Some("the cursor session has named no buffer constraints yet")
    } else if session.failed_in_a_row >= CURSOR_FAILURES_BORNE {
        Some("the cursor session failed several frames one after the other")
    } else if session.buffer_width == 0 || session.buffer_height == 0 {
        Some("the cursor session named a buffer of no size, which is a cursor with no image")
    } else if session.constraints == Constraints::Arriving {
        // New constraints are arriving: The frame is asked for at their end.
        return Ok(());
    } else {
        None
    };
    if let Some(reason) = idle {
        if !cursor.idle_said {
            cursor.idle_said = true;
            state.records.push(cursor_shortfall_record(
                "cursor_frames_not_requested",
                reason,
            ));
        }
        return Ok(());
    }
    cursor.frame = request_frame(
        Stream::Cursor,
        &cursor.frames,
        &mut cursor.held,
        shm,
        state,
        qh,
    )?;
    Ok(())
}

/// The capture, recording into `state`: One source after the other, each
/// with a session of its own.
fn capture_frames(plan: &CapturePlan, state: &mut FaithfulCaptureState) -> Result<()> {
    let mut display = wayland::connect::<FaithfulCaptureState>()?;
    let qh = display.handle();

    let shm: WlShm = display.bind(1..=1, ())?;
    let capture_mgr: ExtImageCopyCaptureManagerV1 = display.bind(1..=1, ())?;
    let mut reader = marker_reader(plan, state);
    let with = Bound {
        shm: &shm,
        manager: &capture_mgr,
    };

    if let Some(wanted) = &plan.capture_window {
        let source = window_source(&mut display, state, plan, wanted)?;
        capture_source(&mut display, state, plan, &with, &source, &mut reader)?;
    } else {
        let source_mgr: ExtOutputImageCaptureSourceManagerV1 = display.bind(1..=1, ())?;
        for (chosen, output) in outputs_bound(&mut display, state, plan)? {
            if plan.window.is_cut() {
                break;
            }
            // Recorded just before the source's frames, which is how a
            // reader tells which output each frame is of.
            state.records.push(instrument_op_record(
                &InstrumentOp::CreateSource {
                    output_global: chosen.global,
                    output_name: chosen.name.clone(),
                },
                None,
                timing::monotonic_now_ns(),
            ));
            let source = source_mgr.create_source(&output, &qh, ());
            capture_source(&mut display, state, plan, &with, &source, &mut reader)?;
            source.destroy();
        }
    }

    debug!(records = state.records.len(), "Capture complete");
    Ok(())
}

/// The globals every source's capture goes through.
struct Bound<'a> {
    shm: &'a WlShm,
    manager: &'a ExtImageCopyCaptureManagerV1,
}

/// The session of one source and its frame loop, for the plan's duration
/// and up to its frame limit. A frame's number goes on counting from one
/// source to the next, so that no two frames of a capture share one.
fn capture_source(
    display: &mut wayland::Session<FaithfulCaptureState>,
    state: &mut FaithfulCaptureState,
    plan: &CapturePlan,
    with: &Bound<'_>,
    source: &ExtImageCaptureSourceV1,
    reader: &mut Option<PoolReader>,
) -> Result<()> {
    let qh = display.handle();
    let first = state.source.frame_serial;
    state.source = SessionState {
        frame_serial: first,
        ..SessionState::default()
    };
    state.cursor = SessionState {
        frame_serial: state.cursor.frame_serial,
        ..SessionState::default()
    };
    let session = with.manager.create_session(
        source,
        ext_image_copy_capture_manager_v1::Options::empty(),
        &qh,
        Stream::Source,
    );
    display.conn.flush()?;
    let constraints = "the buffer constraints of the session";
    bounded_roundtrip(display, state, plan, constraints)?;
    if state.source.constraints == Constraints::Awaited {
        bounded_roundtrip(display, state, plan, constraints)?;
    }
    if state.source.constraints == Constraints::Awaited {
        bail!("session did not send buffer constraints (no done event)");
    }
    let mut cursor = if plan.capture_cursor {
        open_cursor(display, state, plan, with.manager, source)?
    } else {
        None
    };

    let mut held: Option<Held> = None;
    let _open = plan.window.open(plan.duration);
    let deadline = Instant::now() + plan.duration;

    let mut frame = None;
    while plan.goes_on(deadline, state.source.frame_serial - first) && !state.source.stopped {
        // The cursor's session may name its constraints only once the cursor
        // is over the source, so a frame of it is asked for whenever none is
        // on its way and one can be.
        if let Some(cursor) = cursor.as_mut()
            && cursor.frame.is_none()
        {
            request_cursor_frame(cursor, with.shm, state, &qh)?;
        }
        let cursor_idle = cursor.as_ref().is_some_and(|c| c.frame.is_none());
        if frame.is_none() {
            // A window that was resized names new constraints, and a frame
            // asked for before their `done` would be refused.
            if state.source.constraints == Constraints::Arriving {
                bounded_roundtrip(display, state, plan, constraints)?;
            }
            frame = request_frame(Stream::Source, &session, &mut held, with.shm, state, &qh)?;
            if frame.is_none() {
                bail!("the session named a buffer of no size, so no frame can be asked for");
            }
        }
        display.conn.flush()?;
        display.dispatch_until(state, deadline, |s| {
            s.source.frame_end.is_some()
                || s.cursor.frame_end.is_some()
                || (cursor_idle && s.cursor.can_be_asked())
                || plan.window.is_cut()
        })?;

        if state.source.frame_end.is_some() {
            if let (Some(reader), Some(held)) = (reader.as_mut(), held.as_ref()) {
                look_at_frame(reader, held, state);
            }
            if let Some(done) = frame.take() {
                done.destroy();
            }
            state.source.frame_end = None;
            state.source.frame_serial += 1;
        }
        if let Some(cursor) = cursor.as_mut()
            && state.cursor.frame_end.is_some()
        {
            if let Some(held) = cursor.held.as_ref() {
                hash_cursor_frame(held, state);
            }
            if let Some(done) = cursor.frame.take() {
                done.destroy();
            }
            state.cursor.frame_end = None;
            state.cursor.frame_serial += 1;
        }
        // Both streams are at a whole frame: A long run writes them out.
        plan.window.spill(&mut state.records);
    }
    // The session is the source's, and the next source gets its own. A frame
    // that was still on its way goes with it.
    if let Some(pending) = frame.take() {
        pending.destroy();
    }
    if let Some(cursor) = cursor {
        if let Some(pending) = cursor.frame {
            pending.destroy();
        }
        cursor.frames.destroy();
    }
    session.destroy();
    display.conn.flush()?;
    Ok(())
}

// ── Tests ──────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presentation_and_ready_keep_distinct_clocks() {
        let serial = 7;
        // 5 seconds + 123 ns, expressed in the split-32 form the protocol uses.
        let pres = frame_member_to_record(
            &FrameMember::PresentationTime {
                tv_sec_hi: 0,
                tv_sec_lo: 5,
                tv_nsec: 123,
            },
            serial,
            1_000,
        );
        let ready = frame_member_to_record(&FrameMember::Ready, serial, 2_000);

        // The whole point: the two clocks are kept as DISTINCT domains.
        assert_eq!(pres.stamps[0].clock, ClockSource::CompositorMonotonic);
        assert_eq!(ready.stamps[0].clock, ClockSource::InstrumentArrival);
        assert_ne!(
            pres.stamps[0].clock, ready.stamps[0].clock,
            "compositor and instrument clocks must never be fused"
        );

        // Native value preserved verbatim (5s + 123ns).
        assert_eq!(pres.stamps[0].value_ns, 5_000_000_123);

        // Both members belong to the same frame batch.
        assert_eq!(pres.batch_ref, Some(serial));
        assert_eq!(ready.batch_ref, Some(serial));

        // The payload preserves the native tv_* fields (nothing collapsed away).
        match &pres.payload {
            Native::Map(kv) => {
                assert!(kv.iter().any(|(k, _)| k == "tv_sec_hi"));
                assert!(kv.iter().any(|(k, _)| k == "tv_sec_lo"));
                assert!(kv.iter().any(|(k, _)| k == "tv_nsec"));
            }
            _ => panic!("expected a map payload"),
        }
    }

    #[test]
    fn dmabuf_format_is_preserved_not_dropped() {
        // The format and its modifiers have to survive into the record.
        let rec = session_member_to_record(
            &SessionMember::DmabufFormat {
                fourcc: 0x3432_5258,
                modifiers: vec![0, 0x0100_0000_0000_00ff],
            },
            Stream::Source,
            500,
        );
        match &rec.payload {
            Native::Map(kv) => {
                assert!(kv.iter().any(|(k, _)| k == "fourcc"));
                assert!(kv.iter().any(|(k, _)| k == "modifiers"));
            }
            _ => panic!("expected a map payload"),
        }
    }

    #[test]
    fn a_capture_request_is_an_operation_in_its_frames_batch() {
        let request = instrument_op_record(&InstrumentOp::Capture, Some(4), 1_500);
        assert_eq!(request.member, "capture");
        assert!(matches!(request.kind, Kind::Op { .. }));
        assert_eq!(request.batch_ref, Some(4));
        assert_eq!(request.stamp("requested").map(|s| s.value_ns), Some(1_500));
        assert_eq!(
            request.stamps[0].clock,
            ClockSource::InstrumentArrival,
            "a request is timed on the same clock as the ready event it is measured against"
        );

        let source = instrument_op_record(
            &InstrumentOp::CreateSource {
                output_global: 61,
                output_name: None,
            },
            None,
            10,
        );
        assert_eq!(source.batch_ref, None);
        assert!(matches!(
            source.field("output_global"),
            Some(Native::U32(61))
        ));
        // An output that gave no name is recorded as not read, not as empty.
        assert!(
            source
                .field("output_name")
                .and_then(Native::why_not_read)
                .is_some()
        );
    }

    #[test]
    fn modifier_bytes_parse_to_u64s() {
        let bytes = [1u8, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(parse_modifiers(&bytes), vec![1u64, 2u64]);
    }

    fn names(app_id: &str, title: &str, identifier: &str) -> ToplevelNames {
        ToplevelNames {
            title: Some(title.to_owned()),
            app_id: Some(app_id.to_owned()),
            identifier: Some(identifier.to_owned()),
        }
    }

    #[test]
    fn a_window_is_chosen_by_its_app_id_its_title_or_its_identifier() {
        let listed = [
            names("org.example.Editor", "notes.txt", "a1"),
            names("dsido-screen-animate", "dsido screen animate", "b2"),
            names("org.example.Editor", "plan.md", "c3"),
        ];
        assert_eq!(choose_toplevel(&listed, "dsido-screen-animate").unwrap(), 1);
        assert_eq!(choose_toplevel(&listed, "plan.md").unwrap(), 2);
        assert_eq!(choose_toplevel(&listed, "a1").unwrap(), 0);
    }

    #[test]
    fn a_name_no_window_has_and_a_name_two_have_each_list_what_is_there() {
        use crate::transport::FaultKind;

        let listed = [
            names("org.example.Editor", "notes.txt", "a1"),
            names("org.example.Editor", "plan.md", "c3"),
        ];
        let none = choose_toplevel(&listed, "org.example.Browser").unwrap_err();
        assert_eq!(none.kind, FaultKind::NotAvailable);
        assert!(none.message.contains("`org.example.Browser`"), "{none}");
        assert!(none.message.contains("title `plan.md`"), "{none}");

        let two = choose_toplevel(&listed, "org.example.Editor").unwrap_err();
        assert_eq!(two.kind, FaultKind::Failed);
        assert!(two.message.contains("2 windows"), "{two}");
        assert!(two.message.contains("identifier `a1`"), "{two}");

        let empty = choose_toplevel(&[], "anything").unwrap_err();
        assert!(empty.message.contains("Windows listed: none"), "{empty}");

        // A toplevel that sent no title is not matched by an empty name.
        let silent = [ToplevelNames::default()];
        assert!(choose_toplevel(&silent, "").is_err());
    }

    #[test]
    fn a_source_made_from_a_window_names_it_and_says_what_was_asked_for() {
        let source = instrument_op_record(
            &InstrumentOp::CreateWindowSource {
                toplevel: 1,
                names: ToplevelNames {
                    title: Some("dsido screen animate".to_owned()),
                    app_id: Some("dsido-screen-animate".to_owned()),
                    identifier: None,
                },
                asked_for: "dsido-screen-animate".to_owned(),
            },
            None,
            7,
        );
        assert_eq!(source.member, "create_source");
        assert_eq!(
            source.field("source").and_then(Native::as_str),
            Some("toplevel")
        );
        assert_eq!(source.field("toplevel").and_then(Native::as_u64), Some(1));
        assert_eq!(
            source.field("app_id").and_then(Native::as_str),
            Some("dsido-screen-animate")
        );
        assert!(
            source
                .field("identifier")
                .and_then(Native::why_not_read)
                .is_some()
        );
        // An output's source says that it is one.
        let output = instrument_op_record(
            &InstrumentOp::CreateSource {
                output_global: 61,
                output_name: Some("DP-1".to_owned()),
            },
            None,
            7,
        );
        assert_eq!(
            output.field("source").and_then(Native::as_str),
            Some("output")
        );
    }

    #[test]
    fn the_cursors_stream_has_its_own_members_and_its_own_frames() {
        let request = instrument_op_record_of(Stream::Cursor, &InstrumentOp::Capture, Some(2), 10);
        assert_eq!(request.member, "cursor.capture");
        assert_eq!(request.batch_ref, Some(2));
        assert_eq!(request.resource.as_ref().unwrap().kind, "cursor_frame");

        let ready = frame_member_record(Stream::Cursor, &FrameMember::Ready, 2, 25);
        assert_eq!(ready.member, "cursor.ready");
        assert_eq!(ready.resource.as_ref().unwrap().kind, "cursor_frame");

        let size = session_member_to_record(
            &SessionMember::BufferSize {
                width: 24,
                height: 24,
            },
            Stream::Cursor,
            5,
        );
        assert_eq!(size.member, "cursor.buffer_size");
        assert!(matches!(size.correlation, Some(Correlation::Id(1))));

        let at = cursor_record("position", Some((640, -3)), 30);
        assert_eq!(at.member, "cursor.position");
        assert!(matches!(at.field("x"), Some(Native::I32(640))));
        assert!(matches!(at.field("y"), Some(Native::I32(-3))));
        let left = cursor_record("leave", None, 31);
        assert_eq!(left.member, "cursor.leave");

        // The source's own stream keeps the names it always had.
        let own = frame_member_record(Stream::Source, &FrameMember::Ready, 2, 25);
        assert_eq!(own.member, "ready");
        assert_eq!(own.resource.as_ref().unwrap().kind, "frame");
    }

    #[test]
    fn the_hash_of_a_cursors_image_is_fnv_1a_and_its_record_holds_no_pixel() {
        // The published vectors of the 64-bit FNV-1a.
        assert_eq!(fnv1a_64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a_64(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a_64(b"foobar"), 0x8594_4171_f739_67e8);

        let image = Ok((2304, fnv1a_64(&[0u8; 2304])));
        let record = cursor_image_record(7, &image, 100, 180);
        assert_eq!(record.member, "cursor.image");
        assert!(matches!(record.kind, Kind::Derived));
        assert_eq!(record.batch_ref, Some(7));
        assert_eq!(record.resource.as_ref().unwrap().kind, "cursor_frame");
        assert_eq!(record.field("length").and_then(Native::as_u64), Some(2304));
        let hash = record.field("fnv1a_64").and_then(Native::as_str).unwrap();
        assert_eq!(hash.len(), 16);
        assert_eq!(record.stamp("read_started").unwrap().value_ns, 100);
        assert_eq!(record.stamp("observed").unwrap().value_ns, 180);

        let unread = cursor_image_record(8, &Err("too large".to_owned()), 1, 2);
        assert_eq!(
            unread.field("fnv1a_64").and_then(Native::why_not_read),
            Some("too large")
        );
    }

    #[test]
    fn a_toplevels_events_are_records_of_one_resource() {
        let announced = toplevel_record("toplevel", Some(3), Vec::new(), 1);
        let resource = announced.resource.as_ref().unwrap();
        assert_eq!((resource.kind.as_str(), resource.id), ("toplevel", 3));
        assert!(matches!(resource.phase, Phase::Created));
        let closed = toplevel_record("toplevel.closed", Some(3), Vec::new(), 2);
        assert!(matches!(
            closed.resource.as_ref().unwrap().phase,
            Phase::Removed
        ));
        let finished = toplevel_record("toplevel_list.finished", None, Vec::new(), 3);
        assert!(finished.resource.is_none());
    }

    #[test]
    fn new_constraints_after_a_done_are_a_new_set_and_ask_for_a_new_buffer() {
        let mut session = SessionState::default();
        assert!(!session.can_be_asked());
        // The first set: Nothing is replaced by it.
        session.constraint_arrives();
        session.buffer_width = 640;
        session.buffer_height = 360;
        session.shm_formats.push(wl_shm::Format::Xrgb8888);
        assert!(!session.changed);
        session.constraints = Constraints::Whole;
        assert!(session.can_be_asked());

        // A window that was resized: The set is not whole until its done,
        // and the buffer made for the earlier one is no longer the one.
        session.constraint_arrives();
        assert_eq!(session.constraints, Constraints::Arriving);
        assert!(session.changed && session.shm_formats.is_empty());
        assert!(!session.can_be_asked(), "the set is not whole yet");
        session.constraints = Constraints::Whole;
        assert!(session.can_be_asked());

        session.failed_in_a_row = CURSOR_FAILURES_BORNE;
        assert!(!session.can_be_asked());
        session.failed_in_a_row = 0;
        session.buffer_height = 0;
        assert!(!session.can_be_asked(), "a buffer of no size");
    }
}
