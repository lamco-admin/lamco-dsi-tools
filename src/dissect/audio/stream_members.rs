//! What an audio stream says and carries, as records, for the stream that
//! listens on a sink's monitor and for the one that plays the marker.
//!
//! This is the pure half of both. Each thing a stream client sees or does is
//! an owned [`AudioMember`], and [`records_of`] turns what a client saw into
//! records in `PipeWire`'s own terms, as `capture::pipewire_stream` does for
//! a screen cast: Identifiers keep their raw numbers, with SPA's names beside
//! them.
//!
//! No record holds a sample. A buffer is recorded by what describes it: Its
//! data blocks, how many frames it carried, where in the stream its first
//! frame is, and the times. A buffer has up to three, and they stay apart:
//! The instrument's own, read when the buffer was dequeued; the `now` of the
//! stream's time report, which is `PipeWire`'s clock for the graph cycle the
//! report was made in; and the `pts` of the buffer's header, where the
//! producer attached one.
//!
//! A marker that the detector found is a record of kind `derived`: Its frame
//! is counted, and the time given for it is worked out from the arrival of
//! the buffer that holds it, which the record says, with how far off it may
//! be.
//!
//! The half that touches the system is `transport::audio_stream`, which links
//! libpipewire and is built only with the `pipewire` feature.

use super::marker::{self, Detection, MarkerPart};
use crate::dissect::capture::pipewire_stream::{self, DataBlock, HeaderMeta};
use crate::dissect::capture::spa_pod::{
    self, AUDIO_CHANNEL_MONO, AUDIO_FORMAT_F32_LE, FORMAT_AUDIO_CHANNELS, FORMAT_AUDIO_FORMAT,
    FORMAT_AUDIO_RATE, FORMAT_MEDIA_SUBTYPE, FORMAT_MEDIA_TYPE, META_KEY_TYPE, OBJECT_FORMAT,
    OBJECT_PARAM_META, TYPE_ID,
    bytes::{array, id, int, object},
};
use crate::record::{Initiative, Kind, Native, Phase, Record, Resource};
use crate::timing::{ClockSource, Stamp};

/// The mechanism and the finding prefix of the stream on a sink's monitor.
pub(crate) const MONITOR: (&str, &str) = ("audio-monitor-stream", "audio.monitor_stream");

/// The mechanism and the finding prefix of the stream that plays the marker.
pub(crate) const PLAY: (&str, &str) = ("play-audio-marker", "audio.play_marker");

/// The one channel both streams ask for. A sink of more channels gets the
/// marker on each, and its monitor is mixed down to one, by the converter
/// every stream has.
pub(crate) const CHANNELS: u32 = 1;

/// `SPA_PARAM_EnumFormat` and `SPA_PARAM_Meta`.
const PARAM_ENUM_FORMAT: u32 = 3;
const PARAM_META: u32 = 6;

/// `SPA_MEDIA_TYPE_audio` and `SPA_MEDIA_SUBTYPE_raw`.
const MEDIA_TYPE_AUDIO: u32 = 1;
const MEDIA_SUBTYPE_RAW: u32 = 1;

/// `SPA_FORMAT_AUDIO_position`, `SPA_PARAM_META_size`, `SPA_META_Header` and
/// the size of `struct spa_meta_header`.
const FORMAT_AUDIO_POSITION: u32 = 0x10005;
const META_KEY_SIZE: u32 = 2;
const META_HEADER: u32 = 1;
const SIZE_OF_META_HEADER: i32 = 32;

/// The one format both streams offer: Raw audio in 32-bit float samples at
/// the marker's rate, one channel, positioned as mono. A node of another
/// format is converted to and from it by the stream's own converter, which
/// is how every program's stream meets a device.
pub(crate) fn accepted_formats() -> Vec<Vec<u8>> {
    vec![object(
        OBJECT_FORMAT,
        PARAM_ENUM_FORMAT,
        &[
            (FORMAT_MEDIA_TYPE, 0, id(MEDIA_TYPE_AUDIO)),
            (FORMAT_MEDIA_SUBTYPE, 0, id(MEDIA_SUBTYPE_RAW)),
            (FORMAT_AUDIO_FORMAT, 0, id(AUDIO_FORMAT_F32_LE)),
            (FORMAT_AUDIO_RATE, 0, int(marker::RATE.cast_signed())),
            (FORMAT_AUDIO_CHANNELS, 0, int(CHANNELS.cast_signed())),
            (
                FORMAT_AUDIO_POSITION,
                0,
                array(TYPE_ID, 4, &AUDIO_CHANNEL_MONO.to_ne_bytes()),
            ),
        ],
    )]
}

/// What a chosen format is answered with: The header metadata, which is
/// where a producer puts a buffer's own time when it has one.
pub(crate) fn buffer_requirements() -> Vec<Vec<u8>> {
    vec![object(
        OBJECT_PARAM_META,
        PARAM_META,
        &[
            (META_KEY_TYPE, 0, id(META_HEADER)),
            (META_KEY_SIZE, 0, int(SIZE_OF_META_HEADER)),
        ],
    )]
}

/// The sample format, rate and channels of a chosen format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ChosenFormat {
    /// `enum spa_audio_format`.
    pub sample_format: u32,
    pub rate: u32,
    pub channels: u32,
}

/// The value of one property of a parsed Format object, by its key's number.
/// A property both sides named arrives as a Choice of kind `None`, whose
/// first value is the value.
fn property(format: &Native, key: u32) -> Option<&Native> {
    let value = format
        .get("properties")?
        .as_list()?
        .iter()
        .find(|property| {
            property.at(&["key", "raw"]).and_then(Native::as_u64) == Some(u64::from(key))
        })?
        .get("value")?;
    match value.get("choice") {
        None => Some(value),
        Some(kind) if kind.get("raw").and_then(Native::as_u64) == Some(0) => {
            value.get("values")?.as_list()?.first()
        }
        Some(_) => None,
    }
}

/// What the `Format` parameter of a stream settled on, from its bytes.
/// Nothing when the bytes are no raw audio format with all three set.
pub(crate) fn chosen_format(param: &[u8]) -> Option<ChosenFormat> {
    let format = spa_pod::parse(param);
    let number = |key: u32| -> Option<u32> {
        let value = property(&format, key)?;
        let raw = value.get("id").unwrap_or(value).as_u64()?;
        u32::try_from(raw).ok()
    };
    Some(ChosenFormat {
        sample_format: number(FORMAT_AUDIO_FORMAT)?,
        rate: number(FORMAT_AUDIO_RATE)?,
        channels: number(FORMAT_AUDIO_CHANNELS)?,
    })
}

/// Why the samples of a chosen format are not read for the marker, when
/// they are not.
pub(crate) fn not_listened_to(chosen: ChosenFormat) -> Option<String> {
    if chosen.sample_format != AUDIO_FORMAT_F32_LE {
        return Some(format!(
            "the stream settled on sample format {} and the marker is looked for in 32-bit float \
             samples, which is what was asked for",
            chosen.sample_format
        ));
    }
    if chosen.channels == 0 {
        return Some("the stream settled on a format of no channels".to_owned());
    }
    None
}

/// `struct pw_time`, as `pw_stream_get_time_n` fills it: The stream's own
/// account of where it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StreamTime {
    /// The time of the graph cycle this report was made in, in nanoseconds
    /// on `PipeWire`'s clock.
    pub now: i64,
    /// The length of one tick as a fraction of a second.
    pub rate_num: u32,
    pub rate_denom: u32,
    pub ticks: u64,
    /// Ticks from the stream to the device, or from the device to the
    /// stream. It can be negative.
    pub delay: i64,
    /// Bytes queued in the stream.
    pub queued: u64,
    /// Frames held in the stream's resampler.
    pub buffered: u64,
    pub queued_buffers: u32,
    pub avail_buffers: u32,
}

/// A stream's time report, or why there is none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TimeRead {
    Read(StreamTime),
    NotRead(String),
}

/// One buffer dequeued from the stream on the monitor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BufferHeard {
    pub datas: Vec<DataBlock>,
    pub header: Option<HeaderMeta>,
    /// Frames the buffer carried: The first block's chunk size over its
    /// stride.
    pub frames: u64,
    /// The buffer's first frame, counted in the stream's frames from zero.
    pub first_frame: u64,
    pub time: TimeRead,
}

/// One buffer the play stream filled and queued.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BufferPlayed {
    pub datas: Vec<DataBlock>,
    /// How many frames the graph said it wanted. Zero is no hint.
    pub requested_frames: u64,
    pub frames: u64,
    pub first_frame: u64,
    /// When the buffer had been filled and was handed back, on the
    /// instrument's clock. The member's arrival time is when it was dequeued.
    pub written_ns: u64,
    pub time: TimeRead,
    pub marker: Option<MarkerPart>,
}

/// One thing seen on, or done to, an audio stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AudioMember {
    /// The instrument connecting its stream: Which way it runs, what it was
    /// pointed at, the properties it was made with, and each format it said
    /// it accepts, as the bytes of the `EnumFormat` POD it sent.
    Connect {
        direction: &'static str,
        /// The node asked for. Nothing is the default sink.
        target: Option<String>,
        properties: Vec<(String, String)>,
        accepted: Vec<Vec<u8>>,
    },
    /// A format a sink of the graph enumerates: The `param` event of its
    /// node.
    NodeParam {
        node_id: u32,
        id: u32,
        index: u32,
        param: Vec<u8>,
    },
    StateChanged {
        old: String,
        new: String,
        error: Option<String>,
    },
    /// The stream's `param_changed` event. The `Format` parameter is the
    /// format that was chosen.
    ParamChanged {
        id: u32,
        param: Option<Vec<u8>>,
    },
    UpdateParams {
        params: Vec<Vec<u8>>,
        error: Option<String>,
    },
    /// A link of the graph with the stream's node at one end, which says
    /// which node the session manager connected it to.
    Linked {
        link_id: u32,
        output_node: u32,
        input_node: u32,
        /// The node at the other end, with its name and class where the
        /// registry had announced it.
        peer_node: u32,
        peer_name: Option<String>,
        peer_class: Option<String>,
    },
    Heard(BufferHeard),
    Played(BufferPlayed),
    CoreError {
        id: u32,
        seq: i32,
        res: i32,
        message: String,
    },
    Closed {
        how: &'static str,
        detail: Option<String>,
    },
}

/// One member as the client saw it, and when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Seen {
    pub arrival_ns: u64,
    pub member: AudioMember,
}

/// What one run of a stream client saw.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Session {
    /// The id of the stream's own node in the graph, once it had one.
    pub node_id: Option<u32>,
    pub seen: Vec<Seen>,
    /// The markers the detector found, or why it was not listening. Nothing
    /// for a stream that plays, and for one that never settled on a format.
    pub detections: Option<Result<Vec<Detection>, String>>,
}

fn text(value: &str) -> Native {
    Native::Str(value.to_owned())
}

fn optional_text(fields: &mut Vec<(String, Native)>, key: &str, value: Option<&str>) {
    if let Some(value) = value {
        fields.push((key.to_owned(), text(value)));
    }
}

fn stream_time(time: &TimeRead) -> Native {
    let read = match time {
        TimeRead::Read(read) => read,
        TimeRead::NotRead(why) => return Native::not_read(why.clone()),
    };
    Native::Map(vec![
        ("now".to_owned(), Native::I64(read.now)),
        (
            "rate".to_owned(),
            Native::Map(vec![
                ("num".to_owned(), Native::U32(read.rate_num)),
                ("denom".to_owned(), Native::U32(read.rate_denom)),
            ]),
        ),
        ("ticks".to_owned(), Native::U64(read.ticks)),
        ("delay".to_owned(), Native::I64(read.delay)),
        ("queued".to_owned(), Native::U64(read.queued)),
        ("buffered".to_owned(), Native::U64(read.buffered)),
        (
            "queued_buffers".to_owned(),
            Native::U32(read.queued_buffers),
        ),
        ("avail_buffers".to_owned(), Native::U32(read.avail_buffers)),
    ])
}

fn stamp(role: &str, value_ns: u64) -> Stamp {
    Stamp {
        clock: ClockSource::InstrumentArrival,
        value_ns,
        role: role.to_owned(),
    }
}

/// The stamps `PipeWire` itself gives a buffer: The `now` of the stream's
/// time report, and the header's `pts`. Zero or below is "not set" for both
/// and gets no stamp; the payload keeps the number as given.
fn pipewire_stamps(time: &TimeRead, header: Option<HeaderMeta>) -> Vec<Stamp> {
    let on_the_graph_clock = |role: &str, value: i64| {
        u64::try_from(value)
            .ok()
            .filter(|ns| *ns > 0)
            .map(|value_ns| Stamp {
                clock: ClockSource::KernelMonotonic,
                value_ns,
                role: role.to_owned(),
            })
    };
    let now = match time {
        TimeRead::Read(read) => on_the_graph_clock("stream_time_now", read.now),
        TimeRead::NotRead(_) => None,
    };
    let pts = header.and_then(|meta| on_the_graph_clock("pts", meta.pts));
    now.into_iter().chain(pts).collect()
}

fn marker_part(part: MarkerPart) -> Native {
    Native::Map(vec![
        ("index".to_owned(), Native::U32(part.index)),
        ("first_frame".to_owned(), Native::U64(part.first_frame)),
        ("marker_frame".to_owned(), Native::U64(part.marker_frame)),
        (
            "offset_in_buffer".to_owned(),
            Native::U64(part.offset_in_buffer),
        ),
        ("frames".to_owned(), Native::U64(part.frames)),
    ])
}

const PUSHED: Kind = Kind::Op {
    initiative: Initiative::ProtocolPush,
};

/// What the client of this build does not read, said once where the stream
/// is connected, each with why.
fn not_read_by_this_client() -> [(String, Native); 2] {
    [
        (
            "graph_position".to_owned(),
            Native::not_read(
                "the graph's position (its clock, its position in frames and its quantum) reaches \
                 a stream as a pointer to a shared area, and reading through it needs unsafe \
                 code, which this program is built without",
            ),
        ),
        (
            "stream_now".to_owned(),
            Native::not_read(
                "pw_stream_get_nsec, the stream's clock read at the moment of the call, has no \
                 binding in the PipeWire client library this is built on. The instrument's own \
                 clock is read at that moment",
            ),
        ),
    ]
}

/// The payload of the connection: What was asked for, and what this client
/// does not read.
fn connection(
    direction: &str,
    target: Option<&str>,
    properties: &[(String, String)],
    accepted: &[Vec<u8>],
) -> Native {
    let mut fields = vec![
        ("direction".to_owned(), text(direction)),
        (
            "target".to_owned(),
            target.map_or_else(
                || Native::Map(vec![("default_sink".to_owned(), Native::Bool(true))]),
                |node| Native::Map(vec![("node".to_owned(), text(node))]),
            ),
        ),
        (
            "properties".to_owned(),
            Native::Map(
                properties
                    .iter()
                    .map(|(key, value)| (key.clone(), text(value)))
                    .collect(),
            ),
        ),
        (
            "accepted_formats".to_owned(),
            Native::List(accepted.iter().map(|pod| spa_pod::parse(pod)).collect()),
        ),
    ];
    fields.extend(not_read_by_this_client());
    Native::Map(fields)
}

fn data_blocks(datas: &[DataBlock]) -> Native {
    Native::List(datas.iter().map(pipewire_stream::data_block).collect())
}

/// The payload of a buffer that arrived: Its description and no sample.
fn heard(buffer: &BufferHeard) -> Native {
    let mut metas = Vec::new();
    if let Some(meta) = buffer.header {
        metas.push(("Header".to_owned(), pipewire_stream::header(meta)));
    }
    Native::Map(vec![
        ("datas".to_owned(), data_blocks(&buffer.datas)),
        ("metas".to_owned(), Native::Map(metas)),
        ("frames".to_owned(), Native::U64(buffer.frames)),
        ("first_frame".to_owned(), Native::U64(buffer.first_frame)),
        ("stream_time".to_owned(), stream_time(&buffer.time)),
    ])
}

/// The payload of a buffer that was written.
fn played(buffer: &BufferPlayed) -> Native {
    let mut fields = vec![
        ("datas".to_owned(), data_blocks(&buffer.datas)),
        (
            "requested_frames".to_owned(),
            Native::U64(buffer.requested_frames),
        ),
        ("frames".to_owned(), Native::U64(buffer.frames)),
        ("first_frame".to_owned(), Native::U64(buffer.first_frame)),
        ("stream_time".to_owned(), stream_time(&buffer.time)),
    ];
    if let Some(part) = buffer.marker {
        fields.push(("marker".to_owned(), marker_part(part)));
    }
    Native::Map(fields)
}

/// What a member is called, what kind of record it is, and its payload.
fn described(member: &AudioMember) -> (&'static str, Kind, Native) {
    match member {
        AudioMember::Connect {
            direction,
            target,
            properties,
            accepted,
        } => (
            "stream_connect",
            PUSHED,
            connection(direction, target.as_deref(), properties, accepted),
        ),
        AudioMember::NodeParam {
            node_id,
            id,
            index,
            param,
        } => (
            "node_param",
            Kind::Event,
            Native::Map(vec![
                ("node_id".to_owned(), Native::U32(*node_id)),
                ("id".to_owned(), spa_pod::param_id(*id)),
                ("index".to_owned(), Native::U32(*index)),
                ("param".to_owned(), spa_pod::parse(param)),
            ]),
        ),
        AudioMember::StateChanged { old, new, error } => {
            let mut fields = vec![("old".to_owned(), text(old)), ("new".to_owned(), text(new))];
            optional_text(&mut fields, "error", error.as_deref());
            ("state_changed", Kind::Event, Native::Map(fields))
        }
        AudioMember::ParamChanged { id, param } => (
            "param_changed",
            Kind::Event,
            Native::Map(vec![
                ("id".to_owned(), spa_pod::param_id(*id)),
                (
                    "param".to_owned(),
                    param.as_deref().map_or(Native::Null, spa_pod::parse),
                ),
            ]),
        ),
        AudioMember::UpdateParams { params, error } => {
            let mut fields = vec![(
                "params".to_owned(),
                Native::List(params.iter().map(|pod| spa_pod::parse(pod)).collect()),
            )];
            optional_text(&mut fields, "error", error.as_deref());
            ("stream_update_params", PUSHED, Native::Map(fields))
        }
        AudioMember::Linked {
            link_id,
            output_node,
            input_node,
            peer_node,
            peer_name,
            peer_class,
        } => {
            let mut fields = vec![
                ("link_id".to_owned(), Native::U32(*link_id)),
                ("output_node".to_owned(), Native::U32(*output_node)),
                ("input_node".to_owned(), Native::U32(*input_node)),
                ("peer_node".to_owned(), Native::U32(*peer_node)),
            ];
            optional_text(&mut fields, "peer_name", peer_name.as_deref());
            optional_text(&mut fields, "peer_media_class", peer_class.as_deref());
            ("link", Kind::Event, Native::Map(fields))
        }
        AudioMember::Heard(buffer) => ("buffer", Kind::Event, heard(buffer)),
        AudioMember::Played(buffer) => (
            "buffer_written",
            Kind::Op {
                initiative: Initiative::PeerPull,
            },
            played(buffer),
        ),
        AudioMember::CoreError {
            id,
            seq,
            res,
            message,
        } => (
            "core_error",
            Kind::Event,
            Native::Map(vec![
                ("id".to_owned(), Native::U32(*id)),
                ("seq".to_owned(), Native::I32(*seq)),
                ("res".to_owned(), Native::I32(*res)),
                ("message".to_owned(), text(message)),
            ]),
        ),
        AudioMember::Closed { how, detail } => {
            let mut fields = vec![("how".to_owned(), text(how))];
            optional_text(&mut fields, "detail", detail.as_deref());
            ("stream_closed", Kind::Event, Native::Map(fields))
        }
    }
}

/// The record of a marker's first frame having been handed to the graph: The
/// buffer that holds it, with that buffer's times and the stream's own
/// account of its delay at that moment.
fn marker_played(buffer: &BufferPlayed, part: MarkerPart, index: u64, arrival_ns: u64) -> Record {
    let mut stamps = vec![
        stamp("requested", arrival_ns),
        stamp("written", buffer.written_ns),
    ];
    stamps.extend(pipewire_stamps(&buffer.time, None));
    Record {
        mechanism_id: PLAY.0.into(),
        finding_prefix: PLAY.1.into(),
        member: "marker_played".to_owned(),
        kind: Kind::Op {
            initiative: Initiative::PeerPull,
        },
        stamps,
        instrument_arrival_ns: arrival_ns,
        batch_ref: Some(index),
        correlation: None,
        resource: None,
        payload: Native::Map(vec![
            ("index".to_owned(), Native::U32(part.index)),
            ("first_frame".to_owned(), Native::U64(part.first_frame)),
            ("buffer".to_owned(), Native::U64(index)),
            (
                "offset_in_buffer".to_owned(),
                Native::U64(part.offset_in_buffer),
            ),
            ("stream_time".to_owned(), stream_time(&buffer.time)),
        ]),
    }
}

/// What a client saw, in the order it saw it, as records of `mechanism`. The
/// buffers are counted from zero, and a buffer that holds a marker's first
/// frame is followed by the `marker_played` record of it.
pub(crate) fn records_of(
    mechanism: (&'static str, &'static str),
    session: &Session,
) -> Vec<Record> {
    let mut buffers = 0u64;
    let mut records = Vec::with_capacity(session.seen.len());
    for one in &session.seen {
        let (name, kind, payload) = described(&one.member);
        let arrival_ns = one.arrival_ns;
        let (stamps, batch_ref) = match &one.member {
            AudioMember::Heard(buffer) => {
                let mut stamps = vec![stamp("observed", arrival_ns)];
                stamps.extend(pipewire_stamps(&buffer.time, buffer.header));
                (stamps, Some(buffers))
            }
            AudioMember::Played(buffer) => {
                let mut stamps = vec![
                    stamp("requested", arrival_ns),
                    stamp("written", buffer.written_ns),
                ];
                stamps.extend(pipewire_stamps(&buffer.time, None));
                (stamps, Some(buffers))
            }
            AudioMember::Connect { .. } | AudioMember::UpdateParams { .. } => {
                (vec![stamp("requested", arrival_ns)], None)
            }
            _ => (vec![stamp("observed", arrival_ns)], None),
        };
        // A core error belongs to the connection, and a sink's format to
        // that sink.
        let resource = match &one.member {
            AudioMember::CoreError { .. } => None,
            AudioMember::NodeParam { node_id, .. } => Some(("node", *node_id)),
            _ => session.node_id.map(|node_id| ("stream", node_id)),
        }
        .map(|(kind, id)| Resource {
            kind: kind.to_owned(),
            id: u64::from(id),
            phase: Phase::Updated,
        });
        records.push(Record {
            mechanism_id: mechanism.0.into(),
            finding_prefix: mechanism.1.into(),
            member: name.to_owned(),
            kind,
            stamps,
            instrument_arrival_ns: arrival_ns,
            batch_ref,
            correlation: None,
            resource,
            payload,
        });
        if let AudioMember::Played(buffer) = &one.member
            && let Some(part) = buffer.marker.filter(|part| part.marker_frame == 0)
        {
            records.push(marker_played(buffer, part, buffers, arrival_ns));
        }
        if matches!(one.member, AudioMember::Heard(_) | AudioMember::Played(_)) {
            buffers += 1;
        }
    }
    records
}

/// What the driver was asked to play.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PlayPlan {
    pub level_dbfs: f64,
    pub schedule: marker::Schedule,
}

/// The record of what the driver set out to play, written before the stream
/// is connected.
pub(crate) fn plan_record(plan: &PlayPlan, target: Option<&str>, requested_ns: u64) -> Record {
    let schedule = plan.schedule;
    let mut payload = vec![
        ("action".to_owned(), text("play_marker")),
        ("marker".to_owned(), text(marker::NAME)),
        (
            "marker_frames".to_owned(),
            Native::U64(marker::FRAMES as u64),
        ),
        ("rate".to_owned(), Native::U32(marker::RATE)),
        ("channels".to_owned(), Native::U32(CHANNELS)),
        (
            "sample_format".to_owned(),
            Native::Map(vec![
                ("raw".to_owned(), Native::U32(AUDIO_FORMAT_F32_LE)),
                ("name".to_owned(), text("F32_LE")),
            ]),
        ),
        ("level_dbfs".to_owned(), Native::F64(plan.level_dbfs)),
        (
            "amplitude".to_owned(),
            Native::F64(marker::amplitude_of(plan.level_dbfs)),
        ),
        ("repeat".to_owned(), Native::U32(schedule.repeat)),
        (
            "interval_frames".to_owned(),
            Native::U64(schedule.interval_frames),
        ),
        ("lead_frames".to_owned(), Native::U64(schedule.lead_frames)),
        ("tail_frames".to_owned(), Native::U64(schedule.tail_frames)),
    ];
    optional_text(&mut payload, "node", target);
    let mut record =
        Record::observed_at(PLAY, "action", PUSHED, Native::Map(payload), requested_ns);
    record.stamps = vec![stamp("requested", requested_ns)];
    record
}

/// The record of what the watcher listens for, and whether it could.
pub(crate) fn detector_record(
    listening: Option<&Result<Vec<Detection>, String>>,
    expected: Option<u32>,
    arrival_ns: u64,
) -> Record {
    let listening = match listening {
        Some(Ok(_)) => Native::Bool(true),
        Some(Err(why)) => Native::not_read(why.clone()),
        None => Native::not_read(
            "the stream settled on no format, so no sample arrived to look for the marker in",
        ),
    };
    Record::observed_at(
        MONITOR,
        "detector",
        Kind::Derived,
        Native::Map(vec![
            ("marker".to_owned(), text(marker::NAME)),
            (
                "marker_frames".to_owned(),
                Native::U64(marker::FRAMES as u64),
            ),
            ("rate".to_owned(), Native::U32(marker::RATE)),
            ("threshold".to_owned(), Native::F64(marker::THRESHOLD)),
            (
                "expected".to_owned(),
                expected.map_or(Native::Null, Native::U32),
            ),
            ("listening".to_owned(), listening),
        ]),
        arrival_ns,
    )
}

/// How the time of a marker's first frame is worked out, as the record says
/// it.
const DERIVATION: &str = "the arrival of the buffer that holds the marker's first frame, plus that \
                          frame's offset in the buffer at the stream's rate: The buffer's first \
                          frame is taken to be at the buffer's arrival";

/// How far off that time may be, in words.
const UNCERTAINTY: &str = "one buffer period at worst: A buffer's frames belong to one cycle of \
                           the graph, and where in that cycle the instrument was handed the \
                           buffer is not known";

/// One nanosecond count from a frame count at a rate, rounded down.
fn frames_to_ns(frames: u64, rate: u32) -> u64 {
    if rate == 0 {
        return 0;
    }
    let ns = u128::from(frames) * 1_000_000_000 / u128::from(rate);
    u64::try_from(ns).unwrap_or(u64::MAX)
}

/// The records of the markers the detector found: One for each, tied to the
/// buffer that holds its first frame. A detection whose frame no recorded
/// buffer holds gets a record that says so and no time.
pub(crate) fn detected_records(session: &Session, rate: u32) -> Vec<Record> {
    let Some(Ok(detections)) = &session.detections else {
        return Vec::new();
    };
    let buffers: Vec<(u64, u64, &BufferHeard)> = session
        .seen
        .iter()
        .filter_map(|one| match &one.member {
            AudioMember::Heard(buffer) => Some((one.arrival_ns, buffer)),
            _ => None,
        })
        .zip(0u64..)
        .map(|((arrival_ns, buffer), index)| (index, arrival_ns, buffer))
        .collect();
    let last_arrival = buffers.last().map_or(0, |(_, arrival_ns, _)| *arrival_ns);
    detections
        .iter()
        .zip(0u32..)
        .map(|(detection, index)| {
            let mut payload = vec![
                ("index".to_owned(), Native::U32(index)),
                ("marker".to_owned(), text(marker::NAME)),
                ("first_frame".to_owned(), Native::U64(detection.first_frame)),
                ("score".to_owned(), Native::F64(detection.score)),
            ];
            let holder = buffers.iter().find(|(_, _, buffer)| {
                (buffer.first_frame..buffer.first_frame + buffer.frames)
                    .contains(&detection.first_frame)
            });
            let Some((buffer_index, arrival_ns, buffer)) = holder else {
                payload.push((
                    "marker_start".to_owned(),
                    Native::not_read("no recorded buffer holds the marker's first frame"),
                ));
                return Record::observed_at(
                    MONITOR,
                    "marker_detected",
                    Kind::Derived,
                    Native::Map(payload),
                    last_arrival,
                );
            };
            let offset = detection.first_frame - buffer.first_frame;
            let marker_start_ns = arrival_ns + frames_to_ns(offset, rate);
            payload.extend([
                ("buffer".to_owned(), Native::U64(*buffer_index)),
                ("offset_in_buffer".to_owned(), Native::U64(offset)),
                ("buffer_frames".to_owned(), Native::U64(buffer.frames)),
                ("derivation".to_owned(), text(DERIVATION)),
                (
                    "uncertainty_ns".to_owned(),
                    Native::U64(frames_to_ns(buffer.frames, rate)),
                ),
                ("uncertainty".to_owned(), text(UNCERTAINTY)),
                ("stream_time".to_owned(), stream_time(&buffer.time)),
            ]);
            let mut record = Record::observed_at(
                MONITOR,
                "marker_detected",
                Kind::Derived,
                Native::Map(payload),
                *arrival_ns,
            );
            record.stamps.push(stamp("marker_start", marker_start_ns));
            record.stamps.extend(pipewire_stamps(&buffer.time, None));
            record.batch_ref = Some(*buffer_index);
            record
        })
        .collect()
}

/// Members for tests, here and in the transport.
#[cfg(test)]
pub(crate) mod sample {
    use super::{BufferHeard, BufferPlayed, DataBlock, StreamTime, TimeRead};
    use crate::dissect::audio::marker::MarkerPart;

    pub(crate) fn time(now: i64, delay: i64) -> TimeRead {
        TimeRead::Read(StreamTime {
            now,
            rate_num: 1,
            rate_denom: 48_000,
            ticks: 96_000,
            delay,
            queued: 0,
            buffered: 0,
            queued_buffers: 1,
            avail_buffers: 7,
        })
    }

    pub(crate) fn block(frames: u32) -> DataBlock {
        DataBlock {
            kind: 2,
            flags: 3,
            fd: 17,
            map_offset: 0,
            max_size: 32_768,
            chunk_offset: 0,
            chunk_size: frames * 4,
            chunk_stride: 4,
            chunk_flags: 0,
        }
    }

    pub(crate) fn heard(first_frame: u64, frames: u32, now: i64) -> BufferHeard {
        BufferHeard {
            datas: vec![block(frames)],
            header: None,
            frames: u64::from(frames),
            first_frame,
            time: time(now, 1024),
        }
    }

    pub(crate) fn played(
        first_frame: u64,
        frames: u32,
        written_ns: u64,
        marker: Option<MarkerPart>,
    ) -> BufferPlayed {
        BufferPlayed {
            datas: vec![block(frames)],
            requested_frames: u64::from(frames),
            frames: u64::from(frames),
            first_frame,
            written_ns,
            time: time(i64::try_from(written_ns).unwrap() - 500, 2048),
            marker,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dissect::capture::spa_pod::bytes::{choice, words};

    fn seen(arrival_ns: u64, member: AudioMember) -> Seen {
        Seen { arrival_ns, member }
    }

    fn property_named<'a>(parsed: &'a Native, key: &str) -> &'a Native {
        parsed
            .get("properties")
            .and_then(Native::as_list)
            .unwrap()
            .iter()
            .find(|p| p.at(&["key", "name"]).and_then(Native::as_str) == Some(key))
            .unwrap_or_else(|| panic!("no property named {key}"))
    }

    #[test]
    fn the_one_format_offered_is_mono_float_at_the_markers_rate_with_spas_names() {
        let offered = accepted_formats();
        assert_eq!(offered.len(), 1);
        let parsed = spa_pod::parse(&offered[0]);
        assert!(parsed.why_not_read().is_none());
        assert_eq!(
            parsed.at(&["object_id", "name"]).and_then(Native::as_str),
            Some("EnumFormat")
        );
        let name = |key: &str| {
            property_named(&parsed, key)
                .at(&["value", "name"])
                .and_then(Native::as_str)
        };
        assert_eq!(name("mediaType"), Some("audio"));
        assert_eq!(name("mediaSubtype"), Some("raw"));
        assert_eq!(name("format"), Some("F32_LE"));
        let format = property_named(&parsed, "format");
        assert_eq!(
            format.at(&["key", "raw"]).and_then(Native::as_u64),
            Some(0x10001)
        );
        assert_eq!(
            format.at(&["value", "id"]).and_then(Native::as_u64),
            Some(0x11b)
        );
        assert!(matches!(
            property_named(&parsed, "rate").get("value"),
            Some(Native::I32(48_000))
        ));
        assert!(matches!(
            property_named(&parsed, "channels").get("value"),
            Some(Native::I32(1))
        ));
        let position = property_named(&parsed, "position")
            .get("value")
            .and_then(Native::as_list)
            .unwrap();
        assert_eq!(position.len(), 1);
        assert_eq!(
            position[0].get("name").and_then(Native::as_str),
            Some("MONO")
        );

        // What was offered reads back as a chosen format of the same three.
        assert_eq!(
            chosen_format(&offered[0]),
            Some(ChosenFormat {
                sample_format: AUDIO_FORMAT_F32_LE,
                rate: 48_000,
                channels: 1,
            })
        );
    }

    /// A Format as a stream's consumer is handed it: Each property both
    /// sides named is a Choice of kind `None`.
    fn negotiated(sample_format: u32, rate: i32, channels: i32) -> Vec<u8> {
        let fixed_id = |raw: u32| choice(0, TYPE_ID, 4, &words(&[raw]));
        let fixed_int = |value: i32| choice(0, spa_pod::TYPE_INT, 4, &value.to_ne_bytes());
        object(
            OBJECT_FORMAT,
            4,
            &[
                (FORMAT_MEDIA_TYPE, 0, fixed_id(MEDIA_TYPE_AUDIO)),
                (FORMAT_MEDIA_SUBTYPE, 0, fixed_id(MEDIA_SUBTYPE_RAW)),
                (FORMAT_AUDIO_FORMAT, 0, fixed_id(sample_format)),
                (FORMAT_AUDIO_RATE, 0, fixed_int(rate)),
                (FORMAT_AUDIO_CHANNELS, 0, fixed_int(channels)),
            ],
        )
    }

    #[test]
    fn a_negotiated_format_is_read_through_its_fixed_choices() {
        assert_eq!(
            chosen_format(&negotiated(0x11b, 44_100, 2)),
            Some(ChosenFormat {
                sample_format: 0x11b,
                rate: 44_100,
                channels: 2,
            })
        );
        // A range is no chosen value, and bytes that are no format give none.
        let ranged = object(
            OBJECT_FORMAT,
            4,
            &[
                (FORMAT_AUDIO_FORMAT, 0, id(0x11b)),
                (
                    FORMAT_AUDIO_RATE,
                    0,
                    choice(1, spa_pod::TYPE_INT, 4, &words(&[48_000, 8_000, 192_000])),
                ),
                (FORMAT_AUDIO_CHANNELS, 0, int(2)),
            ],
        );
        assert_eq!(chosen_format(&ranged), None);
        assert_eq!(chosen_format(&[0u8; 4]), None);
    }

    #[test]
    fn a_format_that_is_not_float_or_has_no_channel_is_not_listened_to() {
        let float = ChosenFormat {
            sample_format: AUDIO_FORMAT_F32_LE,
            rate: 48_000,
            channels: 2,
        };
        assert!(not_listened_to(float).is_none());
        let integer = ChosenFormat {
            sample_format: 0x103,
            ..float
        };
        assert!(not_listened_to(integer).unwrap().contains("259"));
        assert!(
            not_listened_to(ChosenFormat {
                channels: 0,
                ..float
            })
            .is_some()
        );
    }

    #[test]
    fn a_buffer_heard_keeps_its_three_times_apart_and_holds_no_sample() {
        let mut buffer = sample::heard(2048, 1024, 9_000_000);
        buffer.header = Some(HeaderMeta {
            flags: 0,
            offset: 0,
            pts: 8_990_000,
            dts_offset: 0,
            seq: 3,
        });
        let session = Session {
            node_id: Some(112),
            seen: vec![
                seen(9_000_300, AudioMember::Heard(sample::heard(1024, 1024, 0))),
                seen(9_021_600, AudioMember::Heard(buffer)),
            ],
            detections: None,
        };
        let records = records_of(MONITOR, &session);
        assert_eq!(records.len(), 2);
        // A report whose `now` is zero is "not set" and gets no stamp.
        assert_eq!(records[0].stamps.len(), 1);
        assert_eq!(records[0].batch_ref, Some(0));

        let record = &records[1];
        assert_eq!(record.mechanism_id, "audio-monitor-stream");
        assert_eq!(record.member, "buffer");
        assert_eq!(record.batch_ref, Some(1));
        assert_eq!(record.instrument_arrival_ns, 9_021_600);
        assert!(matches!(
            &record.resource,
            Some(Resource { kind, id: 112, .. }) if kind == "stream"
        ));
        let observed = record.stamp("observed").unwrap();
        assert_eq!(
            (observed.clock, observed.value_ns),
            (ClockSource::InstrumentArrival, 9_021_600)
        );
        let now = record.stamp("stream_time_now").unwrap();
        assert_eq!(
            (now.clock, now.value_ns),
            (ClockSource::KernelMonotonic, 9_000_000)
        );
        let pts = record.stamp("pts").unwrap();
        assert_eq!(
            (pts.clock, pts.value_ns),
            (ClockSource::KernelMonotonic, 8_990_000)
        );
        assert_eq!(record.field("frames").and_then(Native::as_u64), Some(1024));
        assert_eq!(
            record.field("first_frame").and_then(Native::as_u64),
            Some(2048)
        );
        let time = record.field("stream_time").unwrap();
        assert!(matches!(time.get("delay"), Some(Native::I64(1024))));
        assert_eq!(
            time.at(&["rate", "denom"]).and_then(Native::as_u64),
            Some(48_000)
        );
        assert_eq!(time.get("queued_buffers").and_then(Native::as_u64), Some(1));
        // The payload is the description and nothing of the sound.
        let Native::Map(fields) = &record.payload else {
            panic!("a buffer's payload is a map");
        };
        let names: Vec<&str> = fields.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            names,
            ["datas", "metas", "frames", "first_frame", "stream_time"]
        );
        assert!(!serde_json::to_string(record).unwrap().contains("bytes"));
    }

    #[test]
    fn a_time_report_that_could_not_be_read_is_recorded_as_not_read() {
        let mut buffer = sample::heard(0, 480, 0);
        buffer.time = TimeRead::NotRead("the stream has no time yet".to_owned());
        let session = Session {
            node_id: None,
            seen: vec![seen(5, AudioMember::Heard(buffer))],
            detections: None,
        };
        let record = &records_of(MONITOR, &session)[0];
        assert_eq!(
            record.field("stream_time").and_then(Native::why_not_read),
            Some("the stream has no time yet")
        );
        assert!(record.resource.is_none());
        assert_eq!(record.stamps.len(), 1);
    }

    #[test]
    fn the_connection_says_what_was_asked_for_and_what_this_client_does_not_read() {
        let session = Session {
            node_id: Some(88),
            seen: vec![seen(
                100,
                AudioMember::Connect {
                    direction: "input",
                    target: None,
                    properties: vec![("stream.capture.sink".to_owned(), "true".to_owned())],
                    accepted: accepted_formats(),
                },
            )],
            detections: None,
        };
        let record = &records_of(MONITOR, &session)[0];
        assert_eq!(record.member, "stream_connect");
        assert_eq!(record.stamps[0].role, "requested");
        assert_eq!(
            record.field("direction").and_then(Native::as_str),
            Some("input")
        );
        assert!(matches!(
            record.payload.at(&["target", "default_sink"]),
            Some(Native::Bool(true))
        ));
        assert_eq!(
            record
                .payload
                .at(&["properties", "stream.capture.sink"])
                .and_then(Native::as_str),
            Some("true")
        );
        for unread in ["graph_position", "stream_now"] {
            let why = record.field(unread).and_then(Native::why_not_read).unwrap();
            assert!(!why.is_empty(), "{unread}");
        }
        assert!(
            record
                .field("graph_position")
                .and_then(Native::why_not_read)
                .unwrap()
                .contains("unsafe")
        );

        let named = Session {
            node_id: None,
            seen: vec![seen(
                1,
                AudioMember::Connect {
                    direction: "output",
                    target: Some("alsa_output.example".to_owned()),
                    properties: Vec::new(),
                    accepted: Vec::new(),
                },
            )],
            detections: None,
        };
        assert_eq!(
            records_of(PLAY, &named)[0]
                .payload
                .at(&["target", "node"])
                .and_then(Native::as_str),
            Some("alsa_output.example")
        );
    }

    #[test]
    fn a_buffer_that_begins_a_marker_is_followed_by_the_record_of_its_playing() {
        let first = MarkerPart {
            index: 0,
            first_frame: 24_576,
            marker_frame: 0,
            offset_in_buffer: 0,
            frames: 1024,
        };
        let second = MarkerPart {
            marker_frame: 1024,
            ..first
        };
        let session = Session {
            node_id: Some(131),
            seen: vec![
                seen(
                    1_000,
                    AudioMember::Played(sample::played(23_552, 1024, 1_090, None)),
                ),
                seen(
                    2_000,
                    AudioMember::Played(sample::played(24_576, 1024, 2_070, Some(first))),
                ),
                seen(
                    3_000,
                    AudioMember::Played(sample::played(25_600, 1024, 3_080, Some(second))),
                ),
            ],
            detections: None,
        };
        let records = records_of(PLAY, &session);
        let members: Vec<&str> = records.iter().map(|r| r.member.as_str()).collect();
        assert_eq!(
            members,
            [
                "buffer_written",
                "buffer_written",
                "marker_played",
                "buffer_written"
            ]
        );
        let written = &records[1];
        assert_eq!(written.mechanism_id, "play-audio-marker");
        assert_eq!(written.stamp("requested").unwrap().value_ns, 2_000);
        assert_eq!(written.stamp("written").unwrap().value_ns, 2_070);
        assert_eq!(
            written
                .payload
                .at(&["marker", "marker_frame"])
                .and_then(Native::as_u64),
            Some(0)
        );
        assert!(records[0].field("marker").is_none());

        let played = &records[2];
        assert_eq!(played.batch_ref, Some(1));
        assert_eq!(played.field("index").and_then(Native::as_u64), Some(0));
        assert_eq!(
            played.field("first_frame").and_then(Native::as_u64),
            Some(24_576)
        );
        assert_eq!(played.stamp("written").unwrap().value_ns, 2_070);
        assert!(matches!(
            played.payload.at(&["stream_time", "delay"]),
            Some(Native::I64(2048))
        ));
        // The buffer after it is the third buffer, whatever came between.
        assert_eq!(records[3].batch_ref, Some(2));
    }

    #[test]
    fn the_plan_says_what_is_played_at_what_level_and_when() {
        let plan = PlayPlan {
            level_dbfs: -40.0,
            schedule: marker::Schedule {
                lead_frames: 24_000,
                interval_frames: 48_000,
                repeat: 5,
                tail_frames: 24_000,
            },
        };
        let record = plan_record(&plan, Some("57"), 700);
        assert_eq!(record.member, "action");
        assert_eq!(record.mechanism_id, "play-audio-marker");
        assert_eq!(record.stamps[0].role, "requested");
        assert_eq!(
            record.field("marker").and_then(Native::as_str),
            Some("mls-11x2")
        );
        assert_eq!(
            record.field("marker_frames").and_then(Native::as_u64),
            Some(4094)
        );
        assert_eq!(record.field("repeat").and_then(Native::as_u64), Some(5));
        assert!(matches!(
            record.field("amplitude"),
            Some(Native::F64(amplitude)) if (amplitude - 0.01).abs() < 1e-12
        ));
        assert_eq!(record.field("node").and_then(Native::as_str), Some("57"));
        assert!(plan_record(&plan, None, 700).field("node").is_none());
    }

    #[test]
    fn a_detection_is_given_the_time_of_its_buffer_plus_its_offset_and_one_period_of_doubt() {
        // Buffers of 1024 frames, one every 21.333 ms.
        let seen: Vec<Seen> = (0..6u64)
            .map(|index| {
                seen(
                    1_000_000_000 + index * 21_333_333,
                    AudioMember::Heard(sample::heard(index * 1024, 1024, 5)),
                )
            })
            .collect();
        let session = Session {
            node_id: Some(112),
            seen,
            detections: Some(Ok(vec![
                Detection {
                    first_frame: 2048 + 480,
                    score: 0.998,
                },
                // Past the last buffer recorded.
                Detection {
                    first_frame: 9000,
                    score: 0.5,
                },
            ])),
        };
        let records = detected_records(&session, 48_000);
        assert_eq!(records.len(), 2);
        let found = &records[0];
        assert_eq!(found.member, "marker_detected");
        assert!(matches!(found.kind, Kind::Derived));
        assert_eq!(found.batch_ref, Some(2));
        assert_eq!(found.instrument_arrival_ns, 1_042_666_666);
        assert_eq!(found.stamp("observed").unwrap().value_ns, 1_042_666_666);
        // 480 frames at 48 kHz are 10 ms.
        let start = found.stamp("marker_start").unwrap();
        assert_eq!(
            (start.clock, start.value_ns),
            (ClockSource::InstrumentArrival, 1_052_666_666)
        );
        assert_eq!(
            found.field("offset_in_buffer").and_then(Native::as_u64),
            Some(480)
        );
        assert_eq!(
            found.field("uncertainty_ns").and_then(Native::as_u64),
            Some(21_333_333)
        );
        assert!(
            found
                .field("uncertainty")
                .and_then(Native::as_str)
                .unwrap()
                .starts_with("one buffer period at worst")
        );
        assert!(
            found
                .field("derivation")
                .and_then(Native::as_str)
                .unwrap()
                .contains("arrival of the buffer")
        );
        assert!(matches!(
            found.field("score"),
            Some(Native::F64(score)) if (score - 0.998).abs() < 1e-12
        ));

        let lost = &records[1];
        assert!(lost.stamp("marker_start").is_none());
        assert!(
            lost.field("marker_start")
                .and_then(Native::why_not_read)
                .is_some()
        );
        assert_eq!(lost.field("index").and_then(Native::as_u64), Some(1));
    }

    #[test]
    fn the_detector_record_says_whether_it_listened_and_what_was_expected() {
        let listened = detector_record(Some(&Ok(Vec::new())), Some(5), 9);
        assert_eq!(listened.member, "detector");
        assert!(matches!(
            listened.field("listening"),
            Some(Native::Bool(true))
        ));
        assert_eq!(listened.field("expected").and_then(Native::as_u64), Some(5));
        assert!(matches!(
            listened.field("threshold"),
            Some(Native::F64(threshold)) if (threshold - 0.25).abs() < 1e-12
        ));

        let refused = detector_record(Some(&Err("another rate".to_owned())), None, 9);
        assert_eq!(
            refused.field("listening").and_then(Native::why_not_read),
            Some("another rate")
        );
        assert!(matches!(refused.field("expected"), Some(Native::Null)));

        let no_format = detector_record(None, None, 9);
        assert!(
            no_format
                .field("listening")
                .and_then(Native::why_not_read)
                .unwrap()
                .contains("no format")
        );
        // A session with no detections, or a detector that did not listen,
        // has no detection records.
        assert_eq!(detected_records(&Session::default(), 48_000).len(), 0);
    }

    #[test]
    fn a_link_names_the_node_at_the_other_end() {
        let session = Session {
            node_id: Some(112),
            seen: vec![seen(
                7,
                AudioMember::Linked {
                    link_id: 140,
                    output_node: 48,
                    input_node: 112,
                    peer_node: 48,
                    peer_name: Some("alsa_output.example".to_owned()),
                    peer_class: Some("Audio/Sink".to_owned()),
                },
            )],
            detections: None,
        };
        let record = &records_of(MONITOR, &session)[0];
        assert_eq!(record.member, "link");
        assert_eq!(record.field("peer_node").and_then(Native::as_u64), Some(48));
        assert_eq!(
            record.field("peer_media_class").and_then(Native::as_str),
            Some("Audio/Sink")
        );
    }

    #[test]
    fn the_answer_to_a_format_asks_for_the_header_metadata_and_nothing_else() {
        let asked = buffer_requirements();
        assert_eq!(asked.len(), 1);
        let parsed = spa_pod::parse(&asked[0]);
        assert_eq!(
            parsed.at(&["object_type", "name"]).and_then(Native::as_str),
            Some("ParamMeta")
        );
        assert_eq!(
            property_named(&parsed, "type")
                .at(&["value", "name"])
                .and_then(Native::as_str),
            Some("Header")
        );
        assert!(matches!(
            property_named(&parsed, "size").get("value"),
            Some(Native::I32(32))
        ));
    }

    #[test]
    fn what_a_stream_says_of_itself_is_recorded_in_pipewires_own_terms() {
        let session = Session {
            node_id: Some(112),
            seen: vec![
                seen(
                    1,
                    AudioMember::NodeParam {
                        node_id: 48,
                        id: 3,
                        index: 0,
                        param: accepted_formats().remove(0),
                    },
                ),
                seen(
                    2,
                    AudioMember::StateChanged {
                        old: "connecting".to_owned(),
                        new: "error".to_owned(),
                        error: Some("no target node available".to_owned()),
                    },
                ),
                seen(
                    3,
                    AudioMember::ParamChanged {
                        id: 4,
                        param: Some(negotiated(0x11b, 48_000, 1)),
                    },
                ),
                seen(
                    4,
                    AudioMember::UpdateParams {
                        params: buffer_requirements(),
                        error: None,
                    },
                ),
                seen(
                    5,
                    AudioMember::CoreError {
                        id: 0,
                        seq: 7,
                        res: -32,
                        message: "connection error".to_owned(),
                    },
                ),
                seen(
                    6,
                    AudioMember::Closed {
                        how: "stream_error",
                        detail: Some("no target node available".to_owned()),
                    },
                ),
                seen(7, AudioMember::ParamChanged { id: 4, param: None }),
            ],
            detections: None,
        };
        let records = records_of(MONITOR, &session);
        let members: Vec<&str> = records.iter().map(|r| r.member.as_str()).collect();
        assert_eq!(
            members,
            [
                "node_param",
                "state_changed",
                "param_changed",
                "stream_update_params",
                "core_error",
                "stream_closed",
                "param_changed"
            ]
        );
        // A sink's format belongs to the sink, a core error to nothing.
        assert!(matches!(
            &records[0].resource,
            Some(Resource { kind, id: 48, .. }) if kind == "node"
        ));
        assert_eq!(
            records[0]
                .payload
                .at(&["id", "name"])
                .and_then(Native::as_str),
            Some("EnumFormat")
        );
        assert_eq!(
            records[1].field("error").and_then(Native::as_str),
            Some("no target node available")
        );
        assert_eq!(
            records[2]
                .payload
                .at(&["id", "name"])
                .and_then(Native::as_str),
            Some("Format")
        );
        assert_eq!(records[3].stamps[0].role, "requested");
        assert!(records[3].field("error").is_none());
        assert!(records[4].resource.is_none());
        assert!(matches!(records[4].field("res"), Some(Native::I32(-32))));
        assert_eq!(
            records[5].field("how").and_then(Native::as_str),
            Some("stream_error")
        );
        // A parameter that was cleared is the protocol's own "no value".
        assert!(matches!(records[6].field("param"), Some(Native::Null)));
    }

    #[test]
    fn frames_become_nanoseconds_at_the_rate() {
        assert_eq!(frames_to_ns(48_000, 48_000), 1_000_000_000);
        assert_eq!(frames_to_ns(1024, 48_000), 21_333_333);
        assert_eq!(frames_to_ns(1, 0), 0);
    }
}
