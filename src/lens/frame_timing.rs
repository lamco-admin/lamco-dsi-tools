//! Frame timing of a capture, worked out from a capture dissector's records.
//!
//! Two capture protocols are read, and their records have one shape: a request
//! the instrument made, the events of that frame under the frame's serial, and
//! a ready or failed event. [`FrameProtocol`] says which members those are for
//! each. The two are summarized apart and never pooled, since they are
//! different exchanges with the compositor.
//!
//! Three series are read, and each stays on one clock:
//!
//! - Request to ready: from the instrument's capture request to the frame's
//!   ready event, both on the instrument's clock.
//! - Ready to ready: the interval between successive ready events, on the
//!   instrument's clock. Gaps are found in this series.
//! - Presentation to presentation: the interval between successive
//!   `presentation_time` values, on the compositor's clock.
//!
//! No figure mixes the two clocks. A figure that is derived from another, and
//! not measured, has "estimated" in its name.

use std::collections::BTreeMap;

use serde::Serialize;

use super::intervals::{self, IntervalSeries};
use crate::record::{Native, Record};
use crate::timing::{Distribution, MeasuredDuration, OneClock, Stamp};

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if hands the member over by reference"
)]
fn is_zero(count: &usize) -> bool {
    *count == 0
}

/// The buffer the frames were copied into.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct BufferUsed {
    pub width: u64,
    pub height: u64,
    pub format: String,
    /// What the buffer is, in the capture's own word. Absent for a capture
    /// whose record of the buffer does not say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// The DRM format modifier of a DMA-BUF, as its number. Absent for a
    /// buffer whose record names none, which a shared-memory one never does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modifier: Option<u64>,
}

/// The member a record names the kind of a buffer with: The record of a
/// buffer the instrument made, and of each request one was attached with.
const BUFFER_KIND: &str = "buffer_kind";

/// A buffer the instrument made for a protocol's frames, as its
/// `create_buffer` record describes it. What the record does not hold is
/// absent here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BufferMade {
    /// The record's index in the capture.
    pub index: usize,
    pub kind: String,
    pub format: Option<String>,
    pub width: Option<u64>,
    pub height: Option<u64>,
    pub stride: Option<u64>,
    /// In bytes.
    pub size: Option<u64>,
    /// A DMA-BUF's format as DRM writes it, its modifier in words, and the
    /// render node it was allocated on. Absent for a shared-memory buffer.
    pub drm_format: Option<String>,
    pub modifier: Option<String>,
    pub render_node: Option<String>,
}

impl BufferMade {
    /// What is known of the buffer beside its kind, for a statement. Empty
    /// when the record holds none of it.
    pub(crate) fn described(&self) -> String {
        let extent = self
            .width
            .zip(self.height)
            .map(|(width, height)| format!("{width} by {height}"));
        let format = self.format.clone().map(|format| match &self.drm_format {
            Some(code) => format!("{format} (DRM {code})"),
            None => format,
        });
        [
            format,
            extent,
            self.stride.map(|stride| format!("stride {stride}")),
            self.size.map(|size| format!("{size} bytes")),
            self.modifier
                .as_ref()
                .map(|modifier| format!("modifier {modifier}")),
            self.render_node
                .as_ref()
                .map(|node| format!("allocated on {node}")),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ")
    }
}

/// The buffers the instrument made for a protocol's frames, in the order it
/// made them, from the records that name a buffer's kind. A capture from
/// before the member holds no such record, and then nothing is said of the
/// kind: It is not worked out from which build wrote the capture.
pub(crate) fn buffers_made(records: &[Record], protocol: &FrameProtocol) -> Vec<BufferMade> {
    records
        .iter()
        .enumerate()
        .filter(|(_, r)| member_in(r, protocol) == Some("create_buffer"))
        .filter_map(|(index, r)| {
            let number = |member: &str| r.field(member).and_then(Native::as_u64);
            Some(BufferMade {
                index,
                kind: r.field(BUFFER_KIND)?.as_str()?.to_owned(),
                format: r
                    .field("format")
                    .and_then(Native::as_str)
                    .map(str::to_owned),
                width: number("width"),
                height: number("height"),
                stride: number("stride"),
                size: number("size"),
                drm_format: r
                    .field("drm_format")
                    .and_then(|format| format.get("code"))
                    .and_then(Native::as_str)
                    .map(str::to_owned),
                modifier: r.field("modifier").and_then(modifier_in_words),
                render_node: text_of(r, "render_node"),
            })
        })
        .collect()
}

/// A modifier as a record describes it, in words: Its number in hexadecimal,
/// with its name for the two that have one. The record holds both, so no
/// table of modifiers is needed here.
fn modifier_in_words(described: &Native) -> Option<String> {
    let hex = described.get("hex")?.as_str()?;
    Some(match described.get("name").and_then(Native::as_str) {
        Some(name) => format!("{hex} ({name})"),
        None => hex.to_owned(),
    })
}

/// What a stream's figures are named with beside the protocol's own names:
/// The kinds of buffer the instrument made for its frames, when any is not
/// shared memory. A capture of shared memory alone, and one from before a
/// buffer's record named its kind, give nothing, and their figures keep the
/// names they always had. `compare` and `matrix` pair figures by name, so a
/// figure of DMA-BUFs is never set beside one of shared memory, as a figure
/// of one output is never pooled with another's. The instrument takes the
/// buffers of one capture in one kind; a capture that held two would have
/// both in its figures' names.
pub(crate) fn buffers_infix(records: &[Record], protocol: &FrameProtocol) -> Option<String> {
    let mut kinds: Vec<String> = buffers_made(records, protocol)
        .into_iter()
        .map(|buffer| buffer.kind)
        .collect();
    kinds.sort();
    kinds.dedup();
    kinds
        .iter()
        .any(|kind| kind != "shm")
        .then(|| kinds.join("_"))
}

/// A figure's name with the infix of [`buffers_infix`], which goes before
/// its last part: `ext_image_copy.request_to_ready` of DMA-BUFs is
/// `ext_image_copy.dmabuf.request_to_ready`.
pub(crate) fn figure_named(name: &str, infix: Option<&str>) -> String {
    match (infix, name.rsplit_once('.')) {
        (None, _) => name.to_owned(),
        (Some(infix), Some((stem, last))) => format!("{stem}.{infix}.{last}"),
        (Some(infix), None) => format!("{infix}.{name}"),
    }
}

/// The part of a figure's name that says which capture route a buffer came
/// through: The route's mechanism, with the kinds of buffer its source's
/// frames were copied into when they are not shared memory.
pub(crate) fn route_stem(records: &[Record], mechanism_id: &str) -> String {
    let base = mechanism_id.replace('-', "_");
    let infix = PROTOCOLS
        .iter()
        .find(|protocol| protocol.mechanism_id == mechanism_id && protocol.member_prefix.is_empty())
        .and_then(|protocol| buffers_infix(records, protocol));
    match infix {
        Some(infix) => format!("{base}.{infix}"),
        None => base,
    }
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct FrameTiming {
    /// The capture protocol these frames came through.
    pub protocol: &'static str,
    /// The output that was captured, as `wl_output` named it.
    pub output_name: Option<String>,
    pub output_global: Option<u64>,
    pub buffer: Option<BufferUsed>,
    pub frames_requested: usize,
    pub frames_ready: usize,
    pub frames_failed: usize,
    /// From each capture request to its ready event.
    pub request_to_ready: Option<Distribution>,
    /// The intervals between successive ready events, with their gaps.
    pub ready_interval: IntervalSeries,
    /// The intervals between successive presentation times, on the
    /// compositor's clock.
    pub presentation_interval: IntervalSeries,
    /// Presentation times left out of `presentation_interval`, since they
    /// cannot be on the clock the protocol names
    /// (`timing::OneClock::NOT_AFTER_ARRIVAL`). Not written when none was.
    #[serde(skip_serializing_if = "is_zero")]
    pub presentation_times_left_out: usize,
    /// One second divided by the median ready interval. An estimate, and the
    /// rate this probe's own request loop reached: it is not the output's
    /// refresh rate.
    pub estimated_capture_rate_hz: Option<f64>,
    /// Damage rectangles per ready frame, on average.
    pub mean_damage_rects: Option<f64>,
    /// Damaged pixels per ready frame, on average. Overlapping rectangles are
    /// counted once each, so this can exceed the buffer's area.
    pub mean_damage_area_px: Option<f64>,
    /// The frames of each output, when the capture took frames of more than
    /// one. Empty otherwise: The figures above are then one output's.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<OutputFrames>,
    /// The window that was captured, when the source was a window and not an
    /// output. Absent for an output.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowCaptured>,
    /// What the cursor's own session over the source delivered, when one was
    /// asked for. Absent when none was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<Box<CursorSeen>>,
}

/// A window that was captured, by the three names its toplevel gave.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct WindowCaptured {
    pub title: Option<String>,
    pub app_id: Option<String>,
    pub identifier: Option<String>,
    /// What the command line asked for, which one of the three equals.
    pub asked_for: Option<String>,
    /// How many toplevels the compositor listed.
    pub toplevels_listed: usize,
}

/// The cursor's own session over a capture source.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct CursorSeen {
    /// Whether the session was asked for and made.
    pub session_opened: bool,
    /// Why it was not, when it was not.
    pub not_opened_because: Option<String>,
    /// Times the cursor came onto the source and left it.
    pub enters: usize,
    pub leaves: usize,
    /// Position events, and the intervals between them.
    pub positions: usize,
    pub position_interval: IntervalSeries,
    /// The hotspot the session last gave, in the cursor image's pixels.
    pub hotspots: usize,
    pub last_hotspot: Option<(i64, i64)>,
    /// Why no frame of the cursor was asked for, when the capture says so.
    pub frames_not_requested_because: Option<String>,
    /// The frames of the cursor's image, timed as a source's frames are.
    pub frames: FrameTiming,
    /// Frames of the cursor's image that became ready a second, over the
    /// time from the first request to the last ready event. Absent with
    /// fewer than two ready frames.
    pub frames_answered_per_second: Option<f64>,
    /// What the hashes of the frames' images say of successive frames.
    pub images: CursorImages,
    /// Which behavior of a compositor those counts fit. The protocol leaves
    /// to the compositor when a frame of a cursor becomes ready, so this is
    /// read from what a capture holds and never assumed.
    pub frames_fit: CursorFramesFit,
}

/// The images of a cursor session's frames, by the hash the capture holds of
/// each. No capture holds an image.
#[derive(Debug, Clone, Copy, Default, Serialize, PartialEq, Eq)]
pub(crate) struct CursorImages {
    /// Frames whose bytes were hashed, and ready frames with no hash: A
    /// capture of a build that hashed none, or an image too large.
    pub hashed: usize,
    pub not_hashed: usize,
    /// Of the hashed frames after the first: Those that held the same bytes
    /// as the hashed frame before, and those that did not.
    pub same_as_before: usize,
    pub differing_from_before: usize,
}

/// Which of two behaviors the frames of a cursor session fit.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CursorFramesFit {
    /// No frame held the bytes of the frame before: A compositor that makes
    /// a frame ready when the cursor's image changes.
    ReadyOnChange,
    /// Frames held the bytes of the frame before: A compositor that does not
    /// wait for the image to change.
    AnsweredWithoutChange,
    /// Fewer than two frames were hashed, so nothing was compared.
    NotTold,
}

impl CursorFramesFit {
    fn of(images: &CursorImages) -> Self {
        if images.same_as_before > 0 {
            Self::AnsweredWithoutChange
        } else if images.differing_from_before > 0 {
            Self::ReadyOnChange
        } else {
            Self::NotTold
        }
    }

    /// The fit of the cursor frames a set of records holds.
    pub(crate) fn of_records(records: &[Record]) -> Self {
        Self::of(&cursor_images(records))
    }

    /// What the time from a request to its ready event is, given the fit.
    pub(crate) fn request_to_ready_is(self) -> &'static str {
        match self {
            Self::ReadyOnChange => {
                "No frame held the bytes of the frame before, which fits a compositor that makes \
                 a cursor frame ready when the image changes: The time from a request is then the \
                 time to the next change, and no latency"
            }
            Self::AnsweredWithoutChange => {
                "Frames held the bytes of the frame before, which fits a compositor that does not \
                 wait for the cursor's image to change: The time from a request is then the \
                 compositor's time to answer, and the rate is that of the instrument's own \
                 request loop"
            }
            Self::NotTold => {
                "Fewer than two frames were hashed, so the capture does not tell whether the \
                 compositor waits for the cursor's image to change before a frame is ready, and \
                 the time from a request is read as neither a latency nor a time between changes"
            }
        }
    }
}

/// The member a capture writes the hash of a cursor frame's image under.
const CURSOR_IMAGE: &str = "image";

fn cursor_images(records: &[Record]) -> CursorImages {
    let of_cursor = |record: &&Record| {
        record.mechanism_id == EXT_IMAGE_COPY_CURSOR.mechanism_id
            && record.member.strip_prefix(CURSOR_PREFIX).is_some()
    };
    let mut images = CursorImages::default();
    let mut before: Option<&str> = None;
    let mut ready = 0usize;
    for record in records.iter().filter(of_cursor) {
        match member_in(record, &EXT_IMAGE_COPY_CURSOR) {
            Some("ready") => ready += 1,
            Some(CURSOR_IMAGE) => {
                let Some(hash) = record.field("fnv1a_64").and_then(Native::as_str) else {
                    // An image that was not read is no image to compare
                    // with, on either side.
                    before = None;
                    continue;
                };
                images.hashed += 1;
                match before.replace(hash) {
                    Some(earlier) if earlier == hash => images.same_as_before += 1,
                    Some(_) => images.differing_from_before += 1,
                    None => {}
                }
            }
            _ => {}
        }
    }
    images.not_hashed = ready.saturating_sub(images.hashed);
    images
}

/// The records of one frame, by what they are.
#[derive(Default)]
struct Frame<'a> {
    requested: Option<&'a Record>,
    ready: Option<&'a Record>,
    /// The record that carries the compositor's time for the frame, with
    /// its index in the capture.
    presentation: Option<(usize, &'a Record)>,
    failed: bool,
    damage: Vec<&'a Record>,
}

/// A capture protocol whose records are frames: which dissector writes them,
/// which member is the request a frame's time is counted from, and what the
/// figures are called in `dsitell timing`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FrameProtocol {
    /// The mechanism whose records these are. A whole capture can be passed
    /// in; another dissector's batches are not this protocol's frames.
    pub mechanism_id: &'static str,
    /// The protocol's name, for a person.
    pub name: &'static str,
    /// What the members of this stream of frames start with: Nothing for a
    /// source's own frames, and `cursor.` for the frames of its cursor.
    pub member_prefix: &'static str,
    /// The operation that asks for a frame.
    pub request_member: &'static str,
    pub request_to_ready: &'static str,
    pub ready_interval: &'static str,
    pub presentation_interval: &'static str,
    pub presentation_to_ready: &'static str,
    pub estimated_capture_rate: &'static str,
    /// Whether the protocol's own text names the clock of its presentation
    /// times as the system's monotonic clock, so that each is held to
    /// `timing::OneClock::NOT_AFTER_ARRIVAL`. wlr-screencopy says its time
    /// "may have an arbitrary offset at start", which names no clock, and
    /// nothing can be held to it.
    pub presentation_on_monotonic: bool,
}

/// ext-image-copy-capture-v1. A frame is asked for with `capture`, and its
/// presentation time comes in an event of its own.
pub(crate) const EXT_IMAGE_COPY: FrameProtocol = FrameProtocol {
    mechanism_id: "ext-image-copy",
    name: "ext-image-copy-capture-v1",
    member_prefix: "",
    request_member: "capture",
    request_to_ready: "ext_image_copy.request_to_ready",
    ready_interval: "ext_image_copy.ready_interval",
    presentation_interval: "ext_image_copy.presentation_interval",
    presentation_to_ready: "ext_image_copy.presentation_to_ready",
    estimated_capture_rate: "ext_image_copy.estimated_capture_rate",
    presentation_on_monotonic: true,
};

/// wlr-screencopy. A frame is asked for with `capture_output`, and its
/// presentation time is carried by the `ready` event itself.
pub(crate) const WLR_SCREENCOPY: FrameProtocol = FrameProtocol {
    mechanism_id: "wlr-screencopy",
    name: "wlr-screencopy",
    member_prefix: "",
    request_member: "capture_output",
    request_to_ready: "wlr_screencopy.request_to_ready",
    ready_interval: "wlr_screencopy.ready_interval",
    presentation_interval: "wlr_screencopy.presentation_interval",
    presentation_to_ready: "wlr_screencopy.presentation_to_ready",
    estimated_capture_rate: "wlr_screencopy.estimated_capture_rate",
    presentation_on_monotonic: false,
};

/// What every member of a cursor's own stream of frames starts with.
pub(crate) const CURSOR_PREFIX: &str = "cursor.";

/// The cursor session of ext-image-copy-capture-v1: The frames of the
/// cursor's image over a source, which come through a session of their own
/// and are never pooled with the source's.
pub(crate) const EXT_IMAGE_COPY_CURSOR: FrameProtocol = FrameProtocol {
    mechanism_id: "ext-image-copy",
    name: "ext-image-copy-capture-v1, cursor session",
    member_prefix: CURSOR_PREFIX,
    request_member: "capture",
    request_to_ready: "ext_image_copy.cursor.request_to_ready",
    ready_interval: "ext_image_copy.cursor.ready_interval",
    presentation_interval: "ext_image_copy.cursor.presentation_interval",
    presentation_to_ready: "ext_image_copy.cursor.presentation_to_ready",
    estimated_capture_rate: "ext_image_copy.cursor.estimated_capture_rate",
    presentation_on_monotonic: true,
};

/// Every stream of frames a dissector writes.
pub(crate) const PROTOCOLS: [FrameProtocol; 3] =
    [EXT_IMAGE_COPY, EXT_IMAGE_COPY_CURSOR, WLR_SCREENCOPY];

/// A record's member as this stream of frames names it, or nothing when the
/// record belongs to the other stream of its mechanism.
fn member_in<'a>(record: &'a Record, protocol: &FrameProtocol) -> Option<&'a str> {
    if record.mechanism_id != protocol.mechanism_id {
        return None;
    }
    let of_cursor = record.member.strip_prefix(CURSOR_PREFIX);
    if protocol.member_prefix.is_empty() {
        of_cursor.is_none().then_some(record.member.as_str())
    } else {
        of_cursor
    }
}

fn frames_of<'a>(records: &'a [Record], protocol: &FrameProtocol) -> Vec<Frame<'a>> {
    let mut by_serial: BTreeMap<u64, Frame<'_>> = BTreeMap::new();
    for (index, record) in records.iter().enumerate() {
        let (Some(member), Some(serial)) = (member_in(record, protocol), record.batch_ref) else {
            continue;
        };
        let frame = by_serial.entry(serial).or_default();
        if member == protocol.request_member {
            frame.requested = Some(record);
        }
        // Whichever record carries the compositor's time for the frame.
        if record.stamp("presentation").is_some() {
            frame.presentation = Some((index, record));
        }
        match member {
            "ready" => frame.ready = Some(record),
            "failed" => frame.failed = true,
            "damage" => frame.damage.push(record),
            _ => {}
        }
    }
    by_serial.into_values().collect()
}

/// One protocol sends a damage rectangle's size signed and the other
/// unsigned. Either way a negative size is no area.
fn damage_area(record: &Record) -> u64 {
    let side = |key: &str| match record.field(key) {
        Some(Native::I32(v)) => u64::try_from(*v).unwrap_or(0),
        Some(other) => other.as_u64().unwrap_or(0),
        None => 0,
    };
    side("width") * side("height")
}

/// The three series of one capture's frames, as the stamps and spans they are
/// made of. Each stays on one clock: the first two on the instrument's, the
/// third on the compositor's.
pub(crate) struct FrameSeries<'a> {
    /// From each capture request to its frame's ready event.
    pub request_to_ready: Vec<MeasuredDuration>,
    /// When each ready event was observed.
    pub ready: Vec<&'a Stamp>,
    /// Each frame's presentation time, as the compositor gave it, in the
    /// order of the frames that have one. Nothing in the place of a time
    /// that cannot be on the clock the protocol names
    /// ([`presentation_after_arrival`]), so that no interval reaches across
    /// it.
    pub presentation: Vec<Option<&'a Stamp>>,
    /// The records of the times left out of `presentation`, by index.
    pub presentation_left_out: Vec<usize>,
}

/// Whether a record's presentation time cannot be on the clock the
/// protocol names: The protocol names the monotonic clock, and the time is
/// later than the record's own arrival (`timing::OneClock::NOT_AFTER_ARRIVAL`).
/// A record with no presentation time, and one of a protocol that names no
/// clock, are never left out.
pub(crate) fn presentation_after_arrival(record: &Record, protocol: &FrameProtocol) -> bool {
    protocol.presentation_on_monotonic
        && record.stamp("presentation").is_some_and(|presented| {
            !OneClock::could_be_monotonic(presented.value_ns, record.instrument_arrival_ns)
        })
}

fn series_of<'a>(frames: &[Frame<'a>], protocol: &FrameProtocol) -> FrameSeries<'a> {
    let ready: Vec<&Frame<'a>> = frames.iter().filter(|f| f.ready.is_some()).collect();
    let carried: Vec<(usize, &Record)> = frames.iter().filter_map(|f| f.presentation).collect();
    FrameSeries {
        request_to_ready: ready
            .iter()
            .filter_map(|f| {
                Some(MeasuredDuration::between(
                    f.requested?.stamp("requested")?.clone(),
                    f.ready?.stamp("observed")?.clone(),
                ))
            })
            .collect(),
        ready: ready
            .iter()
            .filter_map(|f| f.ready?.stamp("observed"))
            .collect(),
        presentation: carried
            .iter()
            .filter_map(|(_, record)| {
                let stamp = record.stamp("presentation")?;
                Some((!presentation_after_arrival(record, protocol)).then_some(stamp))
            })
            .collect(),
        presentation_left_out: carried
            .iter()
            .filter(|(_, record)| presentation_after_arrival(record, protocol))
            .map(|(index, _)| *index)
            .collect(),
    }
}

/// The frame series of one protocol in a set of records.
pub(crate) fn series<'a>(records: &'a [Record], protocol: &FrameProtocol) -> FrameSeries<'a> {
    series_of(&frames_of(records, protocol), protocol)
}

/// Summarize one protocol's frames in a set of capture records.
pub(crate) fn summarize(records: &[Record], protocol: &FrameProtocol) -> FrameTiming {
    let frames = frames_of(records, protocol);
    let ready: Vec<&Frame<'_>> = frames.iter().filter(|f| f.ready.is_some()).collect();
    let FrameSeries {
        request_to_ready,
        ready: ready_stamps,
        presentation: presentation_stamps,
        presentation_left_out,
    } = series_of(&frames, protocol);
    let ready_interval = intervals::between_successive(&ready_stamps);

    let mean_over_ready =
        |total: u64| (!ready.is_empty()).then(|| total as f64 / ready.len() as f64);
    let damage_rects: usize = ready.iter().map(|f| f.damage.len()).sum();
    let damage_area_px: u64 = ready
        .iter()
        .flat_map(|f| f.damage.iter())
        .map(|r| damage_area(r))
        .sum();

    // The operation that named the output: `create_source` in one protocol,
    // the first `capture_output` in the other.
    let own = |r: &&Record| r.mechanism_id == protocol.mechanism_id;
    let source = records
        .iter()
        .filter(own)
        .find(|r| r.field("output_global").is_some());
    let buffer = records
        .iter()
        .find(|r| member_in(r, protocol) == Some("create_buffer"))
        .and_then(|r| {
            Some(BufferUsed {
                width: r.field("width")?.as_u64()?,
                height: r.field("height")?.as_u64()?,
                format: r.field("format")?.as_str()?.to_owned(),
                kind: r
                    .field(BUFFER_KIND)
                    .and_then(Native::as_str)
                    .map(str::to_owned),
                modifier: r
                    .field("modifier")
                    .and_then(|modifier| modifier.get("raw"))
                    .and_then(Native::as_u64),
            })
        });

    FrameTiming {
        protocol: protocol.name,
        output_name: source
            .and_then(|r| r.field("output_name"))
            .and_then(Native::as_str)
            .map(str::to_owned),
        output_global: source
            .and_then(|r| r.field("output_global"))
            .and_then(Native::as_u64),
        buffer,
        frames_requested: frames.iter().filter(|f| f.requested.is_some()).count(),
        frames_ready: ready.len(),
        frames_failed: frames.iter().filter(|f| f.failed).count(),
        request_to_ready: Distribution::of_durations(&request_to_ready),
        estimated_capture_rate_hz: ready_interval.estimated_rate_hz(),
        ready_interval,
        presentation_interval: intervals::between_successive_kept(&presentation_stamps),
        presentation_times_left_out: presentation_left_out.len(),
        mean_damage_rects: mean_over_ready(damage_rects as u64),
        mean_damage_area_px: mean_over_ready(damage_area_px),
        outputs: Some(by_output(records, protocol))
            .filter(|outputs| outputs.len() > 1)
            .unwrap_or_default(),
        window: window_captured(records, protocol),
        cursor: cursor_seen(records, protocol).map(Box::new),
    }
}

fn text_of(record: &Record, key: &str) -> Option<String> {
    record
        .field(key)
        .and_then(Native::as_str)
        .map(str::to_owned)
}

/// The frames of one output, where a capture took frames of several.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct OutputFrames {
    /// The output's name as `wl_output` gave it. Absent when it gave none.
    pub output_name: Option<String>,
    pub output_global: Option<u64>,
    pub frames_requested: usize,
    pub frames_ready: usize,
    pub frames_failed: usize,
    /// From each capture request to its ready event, for this output.
    #[serde(skip)]
    pub request_to_ready: Vec<MeasuredDuration>,
    /// The records of the requests and of the ready events.
    #[serde(skip)]
    pub requested: Vec<usize>,
    #[serde(skip)]
    pub ready: Vec<usize>,
}

impl OutputFrames {
    /// What the output is called in a line for a person and in a figure's
    /// name: Its name, or its global's number where it gave none.
    pub(crate) fn label(&self) -> String {
        match (&self.output_name, self.output_global) {
            (Some(name), _) => name.clone(),
            (None, Some(global)) => format!("global-{global}"),
            (None, None) => "unnamed".to_owned(),
        }
    }
}

/// The frames of a source's own stream, by the output each is of. A frame
/// belongs to the output named by the last record before its request that
/// names one: `create_source` in one protocol, the request itself in the
/// other. A capture of a window names no output and gives nothing here.
pub(crate) fn by_output(records: &[Record], protocol: &FrameProtocol) -> Vec<OutputFrames> {
    let mut outputs: Vec<OutputFrames> = Vec::new();
    let mut current: Option<usize> = None;
    // Each frame's output, and when it was asked for.
    let mut frames: BTreeMap<u64, (usize, Option<Stamp>)> = BTreeMap::new();
    for (index, record) in records.iter().enumerate() {
        let Some(member) = member_in(record, protocol) else {
            continue;
        };
        if let Some(global) = record.field("output_global").and_then(Native::as_u64) {
            let position = outputs
                .iter()
                .position(|seen| seen.output_global == Some(global));
            current = Some(position.unwrap_or_else(|| {
                outputs.push(OutputFrames {
                    output_name: text_of(record, "output_name"),
                    output_global: Some(global),
                    frames_requested: 0,
                    frames_ready: 0,
                    frames_failed: 0,
                    request_to_ready: Vec::new(),
                    requested: Vec::new(),
                    ready: Vec::new(),
                });
                outputs.len() - 1
            }));
        } else if member == "create_source" {
            // A source that is no output: Its frames are no output's.
            current = None;
        }
        let Some(serial) = record.batch_ref else {
            continue;
        };
        if member == protocol.request_member {
            let Some(output) = current else {
                continue;
            };
            frames.insert(serial, (output, record.stamp("requested").cloned()));
            outputs[output].frames_requested += 1;
            outputs[output].requested.push(index);
            continue;
        }
        let Some((output, asked)) = frames.get(&serial) else {
            continue;
        };
        let of = &mut outputs[*output];
        match member {
            "ready" => {
                of.frames_ready += 1;
                of.ready.push(index);
                if let (Some(asked), Some(ready)) = (asked, record.stamp("observed")) {
                    of.request_to_ready
                        .push(MeasuredDuration::between(asked.clone(), ready.clone()));
                }
            }
            "failed" => of.frames_failed += 1,
            _ => {}
        }
    }
    outputs
}

/// A toplevel the compositor listed, by what its handle said of it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct ToplevelListed {
    /// Its place among the toplevels the list announced.
    pub toplevel: u64,
    pub title: Option<String>,
    pub app_id: Option<String>,
    pub identifier: Option<String>,
    /// The compositor said the toplevel was closed while the capture ran.
    pub closed: bool,
}

/// Every toplevel a capture holds the announcement of, in the order the
/// compositor listed them. A capture that asked for no window holds none.
pub(crate) fn toplevels_listed(records: &[Record]) -> Vec<ToplevelListed> {
    let mut listed: Vec<ToplevelListed> = Vec::new();
    for record in records
        .iter()
        .filter(|r| r.mechanism_id == EXT_IMAGE_COPY.mechanism_id)
    {
        let Some(toplevel) = record
            .resource
            .as_ref()
            .filter(|resource| resource.kind == "toplevel")
            .map(|resource| resource.id)
        else {
            continue;
        };
        if record.member == "toplevel" {
            listed.push(ToplevelListed {
                toplevel,
                title: None,
                app_id: None,
                identifier: None,
                closed: false,
            });
            continue;
        }
        let Some(seen) = listed.iter_mut().find(|seen| seen.toplevel == toplevel) else {
            continue;
        };
        match record.member.as_str() {
            "toplevel.title" => seen.title = text_of(record, "title"),
            "toplevel.app_id" => seen.app_id = text_of(record, "app_id"),
            "toplevel.identifier" => seen.identifier = text_of(record, "identifier"),
            "toplevel.closed" => seen.closed = true,
            _ => {}
        }
    }
    listed
}

/// The window a capture's source was made from, when it was made from one.
fn window_captured(records: &[Record], protocol: &FrameProtocol) -> Option<WindowCaptured> {
    if !protocol.member_prefix.is_empty() {
        return None;
    }
    let own = |r: &&Record| r.mechanism_id == protocol.mechanism_id;
    let source = records
        .iter()
        .filter(own)
        .find(|r| r.member == "create_source" && r.field("toplevel").is_some())?;
    Some(WindowCaptured {
        title: text_of(source, "title"),
        app_id: text_of(source, "app_id"),
        identifier: text_of(source, "identifier"),
        asked_for: text_of(source, "asked_for"),
        toplevels_listed: toplevels_listed(records).len(),
    })
}

/// Ready events a second, over the time from the first request that was
/// answered to the last ready event: What was observed, and no estimate from
/// a median.
fn answered_per_second(frames: &FrameSeries<'_>) -> Option<f64> {
    let began_ns = frames.request_to_ready.first()?.start.value_ns;
    let ended_ns = frames.ready.last()?.value_ns;
    let over_ns = ended_ns.checked_sub(began_ns).filter(|ns| *ns > 0)?;
    (frames.ready.len() >= 2).then(|| frames.ready.len() as f64 * 1e9 / over_ns as f64)
}

/// What a capture holds of the cursor's own session, when it asked for one:
/// The session's events, and its frames timed as a stream of their own.
fn cursor_seen(records: &[Record], protocol: &FrameProtocol) -> Option<CursorSeen> {
    if *protocol != EXT_IMAGE_COPY {
        return None;
    }
    let own: Vec<&Record> = records
        .iter()
        .filter(|r| r.mechanism_id == protocol.mechanism_id)
        .collect();
    let member = |name: &'static str| own.iter().copied().filter(move |r| r.member == name);
    let reason = |name: &'static str| member(name).next().and_then(|r| text_of(r, "reason"));
    let opened = member("create_cursor_session").next().is_some();
    let not_opened_because = reason("cursor_session_not_opened");
    if !opened && not_opened_because.is_none() {
        return None;
    }
    let positions: Vec<&Stamp> = member("cursor.position")
        .filter_map(|r| r.stamp("observed"))
        .collect();
    let coordinate = |r: &Record, key: &str| match r.field(key) {
        Some(Native::I32(v)) => Some(i64::from(*v)),
        _ => None,
    };
    let images = cursor_images(records);
    Some(CursorSeen {
        session_opened: opened,
        not_opened_because,
        enters: member("cursor.enter").count(),
        leaves: member("cursor.leave").count(),
        positions: positions.len(),
        position_interval: intervals::between_successive(&positions),
        hotspots: member("cursor.hotspot").count(),
        last_hotspot: member("cursor.hotspot")
            .next_back()
            .and_then(|r| coordinate(r, "x").zip(coordinate(r, "y"))),
        frames_not_requested_because: reason("cursor_frames_not_requested"),
        frames: summarize(records, &EXT_IMAGE_COPY_CURSOR),
        frames_answered_per_second: answered_per_second(&series(records, &EXT_IMAGE_COPY_CURSOR)),
        images,
        frames_fit: CursorFramesFit::of(&images),
    })
}

#[cfg(all(test, feature = "capture"))]
mod tests {
    use super::*;
    use crate::dissect::capture::buffer_kind::BufferKind;
    use crate::dissect::capture::ext_image_copy::{
        FrameMember, InstrumentOp, frame_member_to_record, instrument_op_record,
    };

    /// One frame: requested at `requested_ns`, ready at `ready_ns`, with one
    /// damage rectangle and a presentation time on the compositor's clock.
    fn frame(serial: u64, requested_ns: u64, ready_ns: u64, presented_s: u32) -> Vec<Record> {
        vec![
            instrument_op_record(
                &InstrumentOp::Capture {
                    into: BufferKind::Shm,
                    damage_buffer: true,
                },
                Some(serial),
                requested_ns,
            ),
            frame_member_to_record(
                &FrameMember::Damage {
                    x: 0,
                    y: 0,
                    width: 100,
                    height: 50,
                },
                serial,
                ready_ns - 1,
            ),
            frame_member_to_record(
                &FrameMember::PresentationTime {
                    tv_sec_hi: 0,
                    tv_sec_lo: presented_s,
                    tv_nsec: 0,
                },
                serial,
                ready_ns - 1,
            ),
            frame_member_to_record(&FrameMember::Ready, serial, ready_ns),
        ]
    }

    fn session_ops() -> Vec<Record> {
        vec![
            instrument_op_record(
                &InstrumentOp::CreateSource {
                    output_global: 61,
                    output_name: Some("DP-1".to_owned()),
                },
                None,
                1,
            ),
            instrument_op_record(
                &InstrumentOp::CreateBuffer {
                    kind: BufferKind::Shm,
                    width: 1920,
                    height: 1080,
                    stride: 7680,
                    format: "Xrgb8888".to_owned(),
                    size: 8_294_400,
                },
                None,
                2,
            ),
        ]
    }

    /// The dissector's record of a buffer is read back whole, and a record
    /// from before the kind was written names no buffer: Its kind is not
    /// supplied from what the instrument is known to have made then.
    #[test]
    fn a_buffer_is_named_by_kind_only_where_the_record_says_it() {
        let records = session_ops();
        let made = buffers_made(&records, &EXT_IMAGE_COPY);
        assert_eq!(
            made,
            [BufferMade {
                index: 1,
                kind: "shm".to_owned(),
                format: Some("Xrgb8888".to_owned()),
                width: Some(1920),
                height: Some(1080),
                stride: Some(7680),
                size: Some(8_294_400),
                drm_format: None,
                modifier: None,
                render_node: None,
            }]
        );
        assert_eq!(
            made[0].described(),
            "Xrgb8888, 1920 by 1080, stride 7680, 8294400 bytes"
        );
        // The same records are no buffer of another protocol or stream.
        assert_eq!(buffers_made(&records, &WLR_SCREENCOPY), []);
        assert_eq!(buffers_made(&records, &EXT_IMAGE_COPY_CURSOR), []);

        let mut earlier = session_ops();
        let Native::Map(fields) = &mut earlier[1].payload else {
            panic!("the record of a buffer is a map");
        };
        fields.retain(|(member, _)| member != BUFFER_KIND && member != "size");
        assert_eq!(buffers_made(&earlier, &EXT_IMAGE_COPY), []);
        let timing = summarize(&earlier, &EXT_IMAGE_COPY);
        assert_eq!(timing.buffer.unwrap().kind, None);
    }

    /// A capture whose buffers are DMA-BUFs: Its record of the buffer is
    /// described with the format's DRM code, the modifier and the node, and
    /// its figures are named apart from those of shared memory.
    #[test]
    fn a_dmabuf_is_described_by_its_modifier_and_its_figures_are_named_apart() {
        use crate::dissect::capture::dmabuf_buffer::{FormatChosen, Made};
        use wayland_client::protocol::wl_shm;

        let shm = session_ops();
        assert_eq!(buffers_infix(&shm, &EXT_IMAGE_COPY), None);
        assert_eq!(route_stem(&shm, "ext-image-copy"), "ext_image_copy");
        assert_eq!(
            figure_named(EXT_IMAGE_COPY.request_to_ready, None),
            "ext_image_copy.request_to_ready"
        );

        let mut dmabuf = session_ops();
        dmabuf[1] = instrument_op_record(
            &InstrumentOp::CreateDmabuf(Box::new(Made {
                width: 1920,
                height: 1080,
                format: FormatChosen {
                    shm_format: wl_shm::Format::Xrgb8888,
                    fourcc: u32::from_le_bytes(*b"XR24"),
                    modifiers: vec![0x0100_0000_0000_0002, 0],
                    because: String::new(),
                },
                device: (226 << 8) | 128,
                render_node: "/dev/dri/renderD128".to_owned(),
                render_node_found: String::new(),
                gbm_backend: "drm".to_owned(),
                modifier: 0,
                allocated_with: "modifiers",
                modifier_libgbm_reported: None,
                planes: vec![(0, 7680)],
                linux_dmabuf_version: 4,
            })),
            None,
            2,
        );
        let made = buffers_made(&dmabuf, &EXT_IMAGE_COPY);
        assert_eq!(made.len(), 1);
        assert_eq!(made[0].kind, "dmabuf");
        assert_eq!(
            made[0].described(),
            "Xrgb8888 (DRM XR24), 1920 by 1080, stride 7680, modifier 0x0 \
             (DRM_FORMAT_MOD_LINEAR), allocated on /dev/dri/renderD128"
        );
        let timing = summarize(&dmabuf, &EXT_IMAGE_COPY);
        assert_eq!(timing.buffer.as_ref().unwrap().modifier, Some(0));
        let infix = buffers_infix(&dmabuf, &EXT_IMAGE_COPY);
        assert_eq!(infix.as_deref(), Some("dmabuf"));
        assert_eq!(
            figure_named(EXT_IMAGE_COPY.request_to_ready, infix.as_deref()),
            "ext_image_copy.dmabuf.request_to_ready"
        );
        assert_eq!(
            figure_named(EXT_IMAGE_COPY_CURSOR.ready_interval, Some("dmabuf")),
            "ext_image_copy.cursor.dmabuf.ready_interval"
        );
        assert_eq!(
            route_stem(&dmabuf, "ext-image-copy"),
            "ext_image_copy.dmabuf"
        );
        // Another route's stem is never one of these buffers'.
        assert_eq!(route_stem(&dmabuf, "wlr-screencopy"), "wlr_screencopy");
        assert_eq!(
            route_stem(&dmabuf, "portal-screencast"),
            "portal_screencast"
        );
        // Buffers of both kinds in one capture are named by both.
        let mut both = dmabuf.clone();
        both.push(session_ops()[1].clone());
        assert_eq!(
            buffers_infix(&both, &EXT_IMAGE_COPY).as_deref(),
            Some("dmabuf_shm")
        );
    }

    #[test]
    fn request_to_ready_is_measured_per_frame_on_the_instrument_clock() {
        let mut records = session_ops();
        records.extend(frame(0, 1_000_000, 3_000_000, 10));
        records.extend(frame(1, 4_000_000, 9_000_000, 11));
        records.extend(frame(2, 10_000_000, 13_000_000, 12));

        let timing = summarize(&records, &EXT_IMAGE_COPY);
        assert_eq!(
            (
                timing.frames_requested,
                timing.frames_ready,
                timing.frames_failed
            ),
            (3, 3, 0)
        );
        let latency = timing.request_to_ready.unwrap();
        assert_eq!(
            (
                latency.count,
                latency.min_ns,
                latency.median_ns,
                latency.max_ns
            ),
            (3, 2_000_000, 3_000_000, 5_000_000)
        );
        assert_eq!(latency.excluded_two_clock, 0);
        assert_eq!(timing.output_name.as_deref(), Some("DP-1"));
        assert_eq!(timing.output_global, Some(61));
        assert_eq!(
            timing.buffer,
            Some(BufferUsed {
                width: 1920,
                height: 1080,
                format: "Xrgb8888".to_owned(),
                kind: Some("shm".to_owned()),
                modifier: None,
            })
        );
    }

    #[test]
    fn gaps_are_computed_from_the_ready_times() {
        // Ready events 10 ms apart, with one 60 ms hole after the third.
        let ready_at = [10u64, 20, 30, 90, 100, 110].map(|ms| ms * 1_000_000);
        let records: Vec<Record> = ready_at
            .iter()
            .zip(0u64..)
            .flat_map(|(&ready_ns, serial)| frame(serial, ready_ns - 2_000_000, ready_ns, 1))
            .collect();

        let timing = summarize(&records, &EXT_IMAGE_COPY);
        let series = &timing.ready_interval;
        assert_eq!(series.distribution.as_ref().unwrap().count, 5);
        assert_eq!(series.gap_threshold_ns, Some(30_000_000));
        assert_eq!(series.gaps.len(), 1);
        assert_eq!(series.gaps[0].after_index, 2);
        assert_eq!(series.gaps[0].interval_ns, 60_000_000);
        assert!((timing.estimated_capture_rate_hz.unwrap() - 100.0).abs() < 1e-9);
    }

    #[test]
    fn evenly_spaced_frames_have_no_gap_and_one_frame_has_none_looked_for() {
        let even: Vec<Record> = (0u64..4)
            .flat_map(|i| frame(i, i * 10_000_000 + 1, i * 10_000_000 + 5_000_000, 1))
            .collect();
        let timing = summarize(&even, &EXT_IMAGE_COPY);
        assert_eq!(timing.ready_interval.gaps, []);
        assert!(timing.ready_interval.gap_threshold_ns.is_some());

        let one = summarize(&frame(0, 1, 5_000_000, 1), &EXT_IMAGE_COPY);
        assert_eq!(one.frames_ready, 1);
        assert_eq!(one.ready_interval.gap_threshold_ns, None);
        assert!(one.estimated_capture_rate_hz.is_none());
    }

    #[test]
    fn presentation_intervals_stay_on_the_compositor_clock() {
        // Each record arrives in second 200 of the boot, after the time it
        // carries, as a time on the monotonic clock does.
        const AT: u64 = 200_000_000_000;
        let mut records = frame(0, AT + 1, AT + 2, 100);
        records.extend(frame(1, AT + 3, AT + 4, 101));
        records.extend(frame(2, AT + 5, AT + 6, 103));

        let timing = summarize(&records, &EXT_IMAGE_COPY);
        let presented = timing.presentation_interval.distribution.clone().unwrap();
        assert_eq!(
            (presented.count, presented.min_ns, presented.max_ns),
            (2, 1_000_000_000, 2_000_000_000)
        );
        assert_eq!(presented.excluded_two_clock, 0);
        assert_eq!(timing.presentation_times_left_out, 0);
        assert!(
            serde_json::to_value(&timing)
                .unwrap()
                .get("presentation_times_left_out")
                .is_none()
        );
    }

    #[test]
    fn a_presentation_time_later_than_its_arrival_is_left_out_and_breaks_the_series() {
        const AT: u64 = 200_000_000_000;
        let mut records = frame(0, AT + 1, AT + 2, 100);
        records.extend(frame(1, AT + 3, AT + 4, 101));
        // Read from the wall clock: Later than the record that carried it.
        records.extend(frame(2, AT + 5, AT + 6, 1_796_406_660));
        records.extend(frame(3, AT + 7, AT + 8, 104));
        records.extend(frame(4, AT + 9, AT + 10, 105));

        let timing = summarize(&records, &EXT_IMAGE_COPY);
        let presented = timing.presentation_interval.distribution.unwrap();
        // 100-101 and 104-105; nothing reaches across the time left out.
        assert_eq!(
            (presented.count, presented.min_ns, presented.max_ns),
            (2, 1_000_000_000, 1_000_000_000)
        );
        assert_eq!(timing.presentation_times_left_out, 1);
        let left = series(&records, &EXT_IMAGE_COPY).presentation_left_out;
        let [index] = left[..] else {
            panic!("one record: {left:?}");
        };
        assert_eq!(records[index].member, "presentation_time");
        assert!(presentation_after_arrival(&records[index], &EXT_IMAGE_COPY));

        // wlr-screencopy names no clock, so its times are never held to it.
        assert!(!presentation_after_arrival(
            &records[index],
            &WLR_SCREENCOPY
        ));
    }

    #[test]
    fn failed_frames_are_counted_and_left_out_of_every_figure() {
        let mut records = frame(0, 1_000, 3_000, 1);
        records.push(instrument_op_record(
            &InstrumentOp::Capture {
                into: BufferKind::Shm,
                damage_buffer: true,
            },
            Some(1),
            4_000,
        ));
        records.push(frame_member_to_record(
            &FrameMember::Failed {
                reason: "Unknown".to_owned(),
            },
            1,
            5_000,
        ));

        let timing = summarize(&records, &EXT_IMAGE_COPY);
        assert_eq!(
            (
                timing.frames_requested,
                timing.frames_ready,
                timing.frames_failed
            ),
            (2, 1, 1)
        );
        assert_eq!(timing.request_to_ready.unwrap().count, 1);
        assert!((timing.mean_damage_rects.unwrap() - 1.0).abs() < f64::EPSILON);
        assert!((timing.mean_damage_area_px.unwrap() - 5_000.0).abs() < f64::EPSILON);
    }

    #[test]
    fn no_ready_frame_gives_no_figures() {
        let timing = summarize(&session_ops(), &EXT_IMAGE_COPY);
        assert_eq!(timing.frames_ready, 0);
        assert!(timing.request_to_ready.is_none());
        assert!(timing.mean_damage_rects.is_none());
        assert!(timing.estimated_capture_rate_hz.is_none());
        assert_eq!(timing.ready_interval.gap_threshold_ns, None);
    }

    #[test]
    fn the_estimate_is_named_as_one_and_no_fps_figure_remains() {
        let json = serde_json::to_value(summarize(&frame(0, 1, 2, 1), &EXT_IMAGE_COPY)).unwrap();
        assert!(json.get("estimated_capture_rate_hz").is_some());
        assert!(json.get("estimated_fps").is_none());
        assert!(json.get("fps").is_none());
        // Gaps are part of the ready series, never a bare empty list.
        assert!(json["ready_interval"].get("gap_threshold_ns").is_some());
    }

    /// A cursor session over a source: `frames` frames of the cursor asked
    /// for and ready a millisecond apart, each with the hash `hash_of` gives
    /// its number, or with none.
    fn cursor_session(frames: u64, hash_of: impl Fn(u64) -> Option<u64>) -> Vec<Record> {
        use crate::dissect::capture::ext_image_copy::{
            Stream, cursor_image_record, frame_member_record, instrument_op_record_of,
        };
        let mut records = vec![instrument_op_record_of(
            Stream::Source,
            &InstrumentOp::CreateCursorSession,
            None,
            900_000,
        )];
        for serial in 0..frames {
            let at = 1_000_000 + serial * 1_000_000;
            records.push(instrument_op_record_of(
                Stream::Cursor,
                &InstrumentOp::Capture {
                    into: BufferKind::Shm,
                    damage_buffer: true,
                },
                Some(serial),
                at,
            ));
            records.push(frame_member_record(
                Stream::Cursor,
                &FrameMember::Ready,
                serial,
                at + 200_000,
            ));
            if let Some(hash) = hash_of(serial) {
                records.push(cursor_image_record(
                    serial,
                    &Ok((2304, hash)),
                    at + 210_000,
                    at + 215_000,
                ));
            }
        }
        records
    }

    fn cursor_of(records: &[Record]) -> CursorSeen {
        *summarize(records, &EXT_IMAGE_COPY).cursor.unwrap()
    }

    #[test]
    fn cursor_frames_that_hold_the_same_bytes_fit_a_compositor_that_does_not_wait_for_a_change() {
        // Every request answered at once with the image as it is, as one
        // compositor was seen to do: The image changed once in 400 frames.
        let records = cursor_session(400, |serial| Some(u64::from(serial >= 250)));
        let cursor = cursor_of(&records);
        assert_eq!(
            cursor.images,
            CursorImages {
                hashed: 400,
                not_hashed: 0,
                same_as_before: 398,
                differing_from_before: 1,
            }
        );
        assert_eq!(cursor.frames_fit, CursorFramesFit::AnsweredWithoutChange);
        // 400 ready events in the 399.2 ms from the first request to the last.
        let rate = cursor.frames_answered_per_second.unwrap();
        assert!((rate - 400.0 / 0.3992).abs() < 0.01, "{rate}");
        let said = cursor.frames_fit.request_to_ready_is();
        assert!(said.contains("does not wait for the cursor's image to change"));
        assert!(!said.contains("no latency"));
        assert_eq!(
            CursorFramesFit::of_records(&records),
            CursorFramesFit::AnsweredWithoutChange
        );
    }

    #[test]
    fn cursor_frames_that_all_differ_fit_a_compositor_that_waits_for_the_image_to_change() {
        let cursor = cursor_of(&cursor_session(5, Some));
        assert_eq!(
            (
                cursor.images.same_as_before,
                cursor.images.differing_from_before
            ),
            (0, 4)
        );
        assert_eq!(cursor.frames_fit, CursorFramesFit::ReadyOnChange);
        assert!(
            cursor
                .frames_fit
                .request_to_ready_is()
                .contains("the time to the next change, and no latency")
        );
    }

    #[test]
    fn neither_behavior_is_asserted_of_frames_that_were_not_hashed_or_of_one_frame() {
        // A capture of a build that hashed no image.
        let unhashed = cursor_of(&cursor_session(30, |_| None));
        assert_eq!(
            (unhashed.images.hashed, unhashed.images.not_hashed),
            (0, 30)
        );
        assert_eq!(unhashed.frames_fit, CursorFramesFit::NotTold);
        let said = unhashed.frames_fit.request_to_ready_is();
        assert!(said.contains("does not tell"), "{said}");
        // One frame has nothing to be compared with, and no rate.
        let one = cursor_of(&cursor_session(1, Some));
        assert_eq!(one.frames_fit, CursorFramesFit::NotTold);
        assert_eq!(one.frames_answered_per_second, None);
        // A frame whose image was not read breaks the comparison on both
        // sides of it.
        let mut broken = cursor_session(3, |_| Some(7));
        let unread = broken
            .iter()
            .position(|r| r.member == "cursor.image" && r.batch_ref == Some(1))
            .unwrap();
        broken[unread] = crate::dissect::capture::ext_image_copy::cursor_image_record(
            1,
            &Err("too large".to_owned()),
            1,
            2,
        );
        let cursor = cursor_of(&broken);
        assert_eq!(
            (
                cursor.images.hashed,
                cursor.images.not_hashed,
                cursor.images.same_as_before
            ),
            (2, 1, 0)
        );
    }
}
