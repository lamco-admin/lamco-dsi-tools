//! What a `PipeWire` stream says and delivers, as records.
//!
//! A screen cast's frames arrive as buffers on a `PipeWire` stream. This is
//! the pure half of reading one: Each thing a stream client sees (the
//! connection it asked for, a change of state, a parameter, a buffer) is an
//! owned [`StreamMember`], and [`member_to_record`] turns it into a record in
//! `PipeWire`'s own terms. Identifiers keep their raw numbers, with SPA's
//! names beside them.
//!
//! A buffer carries two times, and they stay apart. The instrument's arrival
//! time is when the buffer was dequeued. The `pts` of the buffer's header
//! metadata is the producer's own time for the frame: The compositor's clock,
//! and nothing says where it starts counting.
//!
//! The half that touches the system is `transport::screen_cast_stream`: A
//! client that connects to the remote the portal hands out and dequeues these
//! buffers. It links libpipewire and is built only with the `pipewire`
//! feature. Without it nothing here is called outside the tests, and the
//! `portal-screencast` dissector records the portal session and writes the
//! stream as not read.

use super::drm_modifier::{self, Layout, ModifiersOffered};
use super::marker_read::{self, Geometry, Looked};
use super::portal_screencast::{FINDING_PREFIX, MECHANISM_ID};
use super::spa_pod;
use std::time::Duration;

use crate::record::{Initiative, Kind, Native, Phase, Record, Resource};
use crate::timing::{ClockSource, Stamp};

/// One data block of a buffer: `struct spa_data` with its `struct spa_chunk`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DataBlock {
    /// `enum spa_data_type`.
    pub kind: u32,
    pub flags: u32,
    /// The file descriptor, or -1 where the block has none. The number is the
    /// instrument's own and means nothing outside its process.
    pub fd: i64,
    pub map_offset: u32,
    pub max_size: u32,
    pub chunk_offset: u32,
    pub chunk_size: u32,
    pub chunk_stride: i32,
    pub chunk_flags: i32,
}

/// `struct spa_region`: A position and a size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Region {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// `struct spa_meta_header`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HeaderMeta {
    pub flags: u32,
    pub offset: u32,
    pub pts: i64,
    pub dts_offset: i64,
    pub seq: u64,
}

/// What a capture holds of a cursor's image in the place of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CursorImage {
    /// The image's bytes were hashed: Their number, their SHA-256, and how
    /// long the hashing took on the instrument's clock.
    Hashed {
        length: u64,
        sha256: String,
        took_ns: u64,
    },
    /// They were not, with why.
    NotHashed(String),
}

/// `struct spa_meta_bitmap`, without the pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CursorBitmap {
    pub format: u32,
    pub width: u32,
    pub height: u32,
    pub stride: i32,
    pub offset: u32,
    /// The image the bitmap describes, as its length and hash. Nothing for a
    /// bitmap whose image was not asked about, which is every stream that
    /// was not asked for the cursor as metadata.
    pub image: Option<CursorImage>,
}

/// The bytes of the cursor metadata the instrument asks for at most: The
/// two structures and a bitmap of 1024 by 1024 pixels of four bytes, which
/// is the upper end of the size `stream_offer` sends. An image is hashed
/// only when the metadata places all of it inside that many bytes.
pub(crate) const CURSOR_META_MOST: u64 = 28 + 20 + 1024 * 1024 * 4;

/// The size of `struct spa_meta_cursor`, before which no bitmap starts.
const SIZE_OF_META_CURSOR: u32 = 28;

/// Why the image of a bitmap is not looked at, or the bytes it takes when
/// it is: The rows at the stride, which have to lie inside the metadata the
/// instrument asked for, behind the two structures.
///
/// The client library's safe interface hands the image out as a slice whose
/// length it works out from the stride and the height the producer wrote,
/// and it does not give the size of the metadata block the slice has to lie
/// in. So what the producer wrote is held here, before the slice is asked
/// for, to the most the instrument asked a producer to give.
pub(crate) fn image_extent(bitmap_offset: u32, bitmap: &CursorBitmap) -> Result<u64, String> {
    if bitmap.width == 0 || bitmap.height == 0 {
        return Err(format!(
            "a bitmap of {} by {} has no image",
            bitmap.width, bitmap.height
        ));
    }
    let stride = u64::from(bitmap.stride.unsigned_abs());
    if stride < u64::from(bitmap.width) * 4 {
        return Err(format!(
            "a stride of {} holds no row of {} pixels of four bytes",
            bitmap.stride, bitmap.width
        ));
    }
    let length = stride * u64::from(bitmap.height);
    let end = u64::from(bitmap_offset) + u64::from(bitmap.offset) + length;
    if bitmap_offset < SIZE_OF_META_CURSOR || end > CURSOR_META_MOST {
        return Err(format!(
            "the image would lie {end} bytes into the cursor metadata, and the instrument asked \
             for {CURSOR_META_MOST} at most"
        ));
    }
    Ok(length)
}

/// Why a cursor's image is not hashed in a stream that was not asked for
/// the cursor as metadata.
pub(crate) const IMAGE_NOT_ASKED: &str = "the cursor's image is hashed only in a stream asked for the cursor as metadata \
     (--cursor-mode metadata)";

/// `struct spa_meta_cursor`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CursorMeta {
    pub id: u32,
    pub flags: u32,
    pub position: (i32, i32),
    pub hotspot: (i32, i32),
    pub bitmap_offset: u32,
    /// Present when `bitmap_offset` points at a bitmap.
    pub bitmap: Option<CursorBitmap>,
}

/// One dequeued buffer: Its data blocks, and each metadata block it carries.
/// A metadata block the buffer does not have is absent here.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct BufferSeen {
    pub datas: Vec<DataBlock>,
    pub header: Option<HeaderMeta>,
    pub video_crop: Option<Region>,
    /// The valid regions of the damage metadata, in order. Present and empty
    /// when the buffer has the metadata and it lists no region.
    pub video_damage: Option<Vec<Region>>,
    pub cursor: Option<CursorMeta>,
    /// `enum spa_meta_videotransform_value`.
    pub video_transform: Option<u32>,
}

/// One thing seen on, or done to, a stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StreamMember {
    /// The instrument connecting its stream to the node, with each format it
    /// said it accepts, as the bytes of the `EnumFormat` POD it sent, and
    /// which modifiers it was asked to offer with them and did.
    Connect {
        accepted: Vec<Vec<u8>>,
        modifiers: ModifiersOffered,
    },
    /// A parameter the node itself enumerates, which is where the formats a
    /// compositor offers are read: The `param` event of the node.
    NodeParam { id: u32, index: u32, param: Vec<u8> },
    /// The stream's `state_changed` event, with the states as `PipeWire`
    /// names them.
    StateChanged {
        old: String,
        new: String,
        error: Option<String>,
    },
    /// The stream's `param_changed` event. The `Format` parameter is the
    /// format that was chosen; no bytes means the parameter was cleared.
    ParamChanged { id: u32, param: Option<Vec<u8>> },
    /// The instrument's answer to a chosen format: The buffer and metadata
    /// parameters it sent with `pw_stream_update_params`, as their bytes, and
    /// what the call said when it did not take them.
    UpdateParams {
        params: Vec<Vec<u8>>,
        error: Option<String>,
    },
    /// A buffer dequeued in the stream's `process` event.
    Buffer(BufferSeen),
    /// What the instrument read of the buffer before it: The marker it found
    /// in the pixels, or why they were not read, and the memory they were in.
    MarkerRead { looked: Looked, memory: String },
    /// The `error` event of the core: An error the remote reports about one
    /// of the instrument's objects, named by the id of its proxy. Id 0 is the
    /// core itself, which is the connection.
    CoreError {
        id: u32,
        seq: i32,
        res: i32,
        message: String,
    },
    /// The stream ending by something other than the window running out.
    Closed {
        how: &'static str,
        detail: Option<String>,
    },
    /// The buffers a consumer that was asked to hold them gave back.
    BuffersReleased(Released),
}

/// What a consumer that holds buffers was asked to hold, and for how long:
/// How many of the buffers it is given it keeps (`None` is every one that
/// comes while it holds), and how long it keeps them from the first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HoldPlan {
    pub count: Option<u64>,
    pub for_: Duration,
}

/// How many buffers `--hold-buffers` keeps: A number, or `all` of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HoldCount {
    Some(u64),
    All,
}

impl std::str::FromStr for HoldCount {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text.trim().eq_ignore_ascii_case("all") {
            return Ok(Self::All);
        }
        match text.trim().parse::<u64>() {
            Ok(0) | Err(_) => Err(format!(
                "`{text}` is not a count of buffers to hold: Give a number from 1, or all"
            )),
            Ok(count) => Ok(Self::Some(count)),
        }
    }
}

impl HoldPlan {
    /// What was asked, as the record says it.
    fn asked(&self) -> String {
        self.count
            .map_or_else(|| "all".to_owned(), |count| count.to_string())
    }
}

/// Why held buffers were given back.
pub(crate) const RELEASED_WHEN_TIME_WAS_UP: &str = "hold_time_over";
pub(crate) const RELEASED_WHEN_READ_ENDED: &str = "read_ended";

/// The buffers a consumer held and gave back, and what the producer did
/// meanwhile: This is the observation, since a producer that is short of
/// buffers while its consumer holds them all may stop sending.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Released {
    /// How many buffers were held, and how many the command asked to hold
    /// (a number or `all`) for how long.
    pub held: u64,
    pub asked: String,
    pub hold_for_ms: u64,
    /// From the arrival of the first held buffer to the release.
    pub held_for_ns: u64,
    /// From the arrival of the last held buffer to the release: How long
    /// nothing was held back that arrived, which is how long the producer
    /// had no buffer of its own to send in.
    pub none_arrived_for_ns: u64,
    /// Buffers that came while others were held and were given back at
    /// once, since the count asked for was reached.
    pub returned_meanwhile: u64,
    pub why: &'static str,
}

/// The buffers held, of whatever type the client keeps them as, and the
/// decisions about them. It holds no buffer itself in a test.
#[derive(Debug)]
pub(crate) struct Hold<B> {
    plan: HoldPlan,
    held: Vec<B>,
    first_ns: Option<u64>,
    last_ns: u64,
    node_id: u32,
    returned_meanwhile: u64,
    done: bool,
}

impl<B> Hold<B> {
    pub(crate) fn new(plan: HoldPlan) -> Self {
        Self {
            plan,
            held: Vec::new(),
            first_ns: None,
            last_ns: 0,
            node_id: 0,
            returned_meanwhile: 0,
            done: false,
        }
    }

    /// Whether the next buffer is to be kept: Not once the hold was given
    /// back, and not past the count asked for.
    pub(crate) fn wants(&self) -> bool {
        !self.done
            && self
                .plan
                .count
                .is_none_or(|count| (self.held.len() as u64) < count)
    }

    /// Keep a buffer that arrived at `arrival_ns` on the stream of `node_id`.
    pub(crate) fn keep(&mut self, buffer: B, node_id: u32, arrival_ns: u64) {
        if self.first_ns.is_none() {
            self.first_ns = Some(arrival_ns);
            self.node_id = node_id;
        }
        self.last_ns = arrival_ns;
        self.held.push(buffer);
    }

    /// A buffer that came while others were held and was given back at once.
    pub(crate) fn returned_at_once(&mut self) {
        if self.first_ns.is_some() && !self.done {
            self.returned_meanwhile += 1;
        }
    }

    /// Whether buffers are held and not yet given back: A read is not over
    /// while they are.
    pub(crate) fn pending(&self) -> bool {
        !self.done && !self.held.is_empty()
    }

    /// Whether the time asked for has gone by since the first buffer was held.
    pub(crate) fn due(&self, now_ns: u64) -> bool {
        self.pending()
            && self.first_ns.is_some_and(|first| {
                u128::from(now_ns.saturating_sub(first)) >= self.plan.for_.as_nanos()
            })
    }

    /// Give the held buffers back, at `now_ns`: Them, to be dropped by the
    /// caller where it is safe to, and the record of it, with the node of
    /// the first buffer held. Nothing when none is held. A hold is given
    /// back once, and the buffers after it are not held.
    pub(crate) fn release(&mut self, now_ns: u64, why: &'static str) -> Option<(Vec<B>, Seen)> {
        if !self.pending() {
            return None;
        }
        self.done = true;
        let first = self.first_ns.unwrap_or(now_ns);
        let released = Released {
            held: self.held.len() as u64,
            asked: self.plan.asked(),
            hold_for_ms: u64::try_from(self.plan.for_.as_millis()).unwrap_or(u64::MAX),
            held_for_ns: now_ns.saturating_sub(first),
            none_arrived_for_ns: now_ns.saturating_sub(self.last_ns),
            returned_meanwhile: self.returned_meanwhile,
            why,
        };
        Some((
            std::mem::take(&mut self.held),
            Seen {
                node_id: self.node_id,
                arrival_ns: now_ns,
                member: StreamMember::BuffersReleased(released),
            },
        ))
    }
}

fn region(found: Region) -> Native {
    Native::Map(vec![
        ("x".to_owned(), Native::I32(found.x)),
        ("y".to_owned(), Native::I32(found.y)),
        ("width".to_owned(), Native::U32(found.width)),
        ("height".to_owned(), Native::U32(found.height)),
    ])
}

fn point((x, y): (i32, i32)) -> Native {
    Native::Map(vec![
        ("x".to_owned(), Native::I32(x)),
        ("y".to_owned(), Native::I32(y)),
    ])
}

pub(crate) fn data_block(block: &DataBlock) -> Native {
    Native::Map(vec![
        (
            "type".to_owned(),
            Native::enumerated(block.kind, spa_pod::DATA_TYPES),
        ),
        (
            "flags".to_owned(),
            Native::bitmask(block.flags, spa_pod::DATA_FLAGS),
        ),
        ("fd".to_owned(), Native::I64(block.fd)),
        ("mapoffset".to_owned(), Native::U32(block.map_offset)),
        ("maxsize".to_owned(), Native::U32(block.max_size)),
        (
            "chunk".to_owned(),
            Native::Map(vec![
                ("offset".to_owned(), Native::U32(block.chunk_offset)),
                ("size".to_owned(), Native::U32(block.chunk_size)),
                ("stride".to_owned(), Native::I32(block.chunk_stride)),
                (
                    "flags".to_owned(),
                    // The field is signed in SPA and holds bits.
                    Native::bitmask(block.chunk_flags.cast_unsigned(), spa_pod::CHUNK_FLAGS),
                ),
            ]),
        ),
    ])
}

pub(crate) fn header(meta: HeaderMeta) -> Native {
    Native::Map(vec![
        (
            "flags".to_owned(),
            Native::bitmask(meta.flags, spa_pod::HEADER_FLAGS),
        ),
        ("offset".to_owned(), Native::U32(meta.offset)),
        ("pts".to_owned(), Native::I64(meta.pts)),
        ("dts_offset".to_owned(), Native::I64(meta.dts_offset)),
        ("seq".to_owned(), Native::U64(meta.seq)),
    ])
}

fn cursor(meta: &CursorMeta) -> Native {
    let mut fields = vec![
        ("id".to_owned(), Native::U32(meta.id)),
        ("flags".to_owned(), Native::U32(meta.flags)),
        ("position".to_owned(), point(meta.position)),
        ("hotspot".to_owned(), point(meta.hotspot)),
        ("bitmap_offset".to_owned(), Native::U32(meta.bitmap_offset)),
    ];
    if let Some(bitmap) = &meta.bitmap {
        let mut format = vec![("raw".to_owned(), Native::U32(bitmap.format))];
        if let Some(name) = spa_pod::video_format_name(bitmap.format) {
            format.push(("name".to_owned(), Native::Str(name.to_owned())));
        }
        let mut described = vec![
            ("format".to_owned(), Native::Map(format)),
            ("width".to_owned(), Native::U32(bitmap.width)),
            ("height".to_owned(), Native::U32(bitmap.height)),
            ("stride".to_owned(), Native::I32(bitmap.stride)),
            ("offset".to_owned(), Native::U32(bitmap.offset)),
        ];
        // The image itself is never in a capture: Its length and its hash
        // stand for it, which is enough to say that it changed.
        match &bitmap.image {
            Some(CursorImage::Hashed {
                length,
                sha256,
                took_ns,
            }) => {
                described.push((
                    "image".to_owned(),
                    Native::Map(vec![
                        ("length".to_owned(), Native::U64(*length)),
                        ("sha256".to_owned(), Native::Str(sha256.clone())),
                    ]),
                ));
                described.push(("image_hashed_in_ns".to_owned(), Native::U64(*took_ns)));
            }
            Some(CursorImage::NotHashed(why)) => {
                described.push(("image".to_owned(), Native::not_read(why.clone())));
            }
            None => {}
        }
        fields.push(("bitmap".to_owned(), Native::Map(described)));
    }
    Native::Map(fields)
}

/// The metadata blocks a buffer carries, under SPA's names for them and in
/// the order of `enum spa_meta_type`.
fn metas(buffer: &BufferSeen) -> Native {
    let mut found = Vec::new();
    if let Some(meta) = buffer.header {
        found.push(("Header".to_owned(), header(meta)));
    }
    if let Some(crop) = buffer.video_crop {
        found.push(("VideoCrop".to_owned(), region(crop)));
    }
    if let Some(damage) = &buffer.video_damage {
        found.push((
            "VideoDamage".to_owned(),
            Native::List(damage.iter().copied().map(region).collect()),
        ));
    }
    if let Some(meta) = &buffer.cursor {
        found.push(("Cursor".to_owned(), cursor(meta)));
    }
    if let Some(transform) = buffer.video_transform {
        found.push((
            "VideoTransform".to_owned(),
            Native::enumerated(transform, spa_pod::VIDEO_TRANSFORMS),
        ));
    }
    Native::Map(found)
}

fn observed(arrival_ns: u64) -> Stamp {
    Stamp {
        clock: ClockSource::InstrumentArrival,
        value_ns: arrival_ns,
        role: "observed".to_owned(),
    }
}

/// The stamps of a buffer: When the instrument dequeued it, and the header's
/// `pts` on the producer's clock when the header gives one. A `pts` of zero
/// or below is the producer's "not set" and gets no stamp; the payload keeps
/// the number as sent.
fn buffer_stamps(buffer: &BufferSeen, arrival_ns: u64) -> Vec<Stamp> {
    let mut stamps = vec![observed(arrival_ns)];
    let pts = buffer
        .header
        .and_then(|meta| u64::try_from(meta.pts).ok())
        .filter(|pts| *pts > 0);
    if let Some(value_ns) = pts {
        stamps.push(Stamp {
            clock: ClockSource::CompositorMonotonic,
            value_ns,
            role: "pts".to_owned(),
        });
    }
    stamps
}

fn optional_text(fields: &mut Vec<(String, Native)>, key: &str, text: Option<&str>) {
    if let Some(text) = text {
        fields.push((key.to_owned(), Native::Str(text.to_owned())));
    }
}

/// The record of buffers given back after they were held.
fn released_payload(released: &Released) -> Native {
    Native::Map(vec![
        ("held".to_owned(), Native::U64(released.held)),
        ("asked".to_owned(), Native::Str(released.asked.clone())),
        ("hold_for_ms".to_owned(), Native::U64(released.hold_for_ms)),
        ("held_for_ns".to_owned(), Native::U64(released.held_for_ns)),
        (
            "none_arrived_for_ns".to_owned(),
            Native::U64(released.none_arrived_for_ns),
        ),
        (
            "returned_meanwhile".to_owned(),
            Native::U64(released.returned_meanwhile),
        ),
        ("why".to_owned(), Native::Str(released.why.to_owned())),
    ])
}

/// What a member is called, what kind of record it is, and its payload.
fn described(member: &StreamMember, node_id: u32) -> (&'static str, Kind, Native) {
    match member {
        StreamMember::Connect {
            accepted,
            modifiers,
        } => (
            "stream_connect",
            Kind::Op {
                initiative: Initiative::ProtocolPush,
            },
            Native::Map(vec![
                ("node_id".to_owned(), Native::U32(node_id)),
                (
                    "accepted_formats".to_owned(),
                    Native::List(accepted.iter().map(|pod| spa_pod::parse(pod)).collect()),
                ),
                (
                    "modifiers".to_owned(),
                    modifiers.to_native(spa_pod::video_format_name),
                ),
            ]),
        ),
        StreamMember::NodeParam { id, index, param } => {
            let parsed = spa_pod::parse(param);
            // The modifiers the parameter lists, described beside it: The
            // parsed parameter keeps them as the numbers SPA sent.
            let listed = drm_modifier::listed_field(&parsed);
            let mut fields = vec![
                ("id".to_owned(), spa_pod::param_id(*id)),
                ("index".to_owned(), Native::U32(*index)),
                ("param".to_owned(), parsed),
            ];
            fields.extend(listed.map(|listed| ("modifiers".to_owned(), listed)));
            ("node_param", Kind::Event, Native::Map(fields))
        }
        StreamMember::StateChanged { old, new, error } => {
            let mut fields = vec![
                ("old".to_owned(), Native::Str(old.clone())),
                ("new".to_owned(), Native::Str(new.clone())),
            ];
            optional_text(&mut fields, "error", error.as_deref());
            ("state_changed", Kind::Event, Native::Map(fields))
        }
        StreamMember::ParamChanged { id, param } => {
            let parsed = param.as_deref().map_or(Native::Null, spa_pod::parse);
            // For a format with a modifier: Whether it is fixed on one, and
            // which. A producer that fixes it later sends the format again.
            let modifier = drm_modifier::chosen_field(&parsed);
            let mut fields = vec![
                ("id".to_owned(), spa_pod::param_id(*id)),
                ("param".to_owned(), parsed),
            ];
            fields.extend(modifier.map(|modifier| ("modifier".to_owned(), modifier)));
            ("param_changed", Kind::Event, Native::Map(fields))
        }
        StreamMember::UpdateParams { params, error } => {
            let mut fields = vec![(
                "params".to_owned(),
                Native::List(params.iter().map(|pod| spa_pod::parse(pod)).collect()),
            )];
            optional_text(&mut fields, "error", error.as_deref());
            (
                "stream_update_params",
                Kind::Op {
                    initiative: Initiative::ProtocolPush,
                },
                Native::Map(fields),
            )
        }
        StreamMember::CoreError {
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
                ("message".to_owned(), Native::Str(message.clone())),
            ]),
        ),
        StreamMember::Buffer(buffer) => (
            "buffer",
            Kind::Event,
            Native::Map(vec![
                (
                    "datas".to_owned(),
                    Native::List(buffer.datas.iter().map(data_block).collect()),
                ),
                ("metas".to_owned(), metas(buffer)),
            ]),
        ),
        StreamMember::Closed { how, detail } => {
            let mut fields = vec![("how".to_owned(), Native::Str((*how).to_owned()))];
            optional_text(&mut fields, "detail", detail.as_deref());
            ("stream_closed", Kind::Event, Native::Map(fields))
        }
        StreamMember::BuffersReleased(released) => {
            ("buffers_released", Kind::Event, released_payload(released))
        }
        // Written by `marker_read`, which every capture route shares, and
        // never reaches here.
        StreamMember::MarkerRead { .. } => (marker_read::MEMBER, Kind::Derived, Native::Null),
    }
}

/// What a stream's buffers are read from, when their pixels are read and
/// the instrument maps nothing of its own: With `--no-dmabuf-map`, and in a
/// build that reads no stream.
pub(crate) const WHERE_MAPPED: &str =
    "where the PipeWire client library mapped each buffer; a buffer it did not map is not read";

/// The same when the helper crate may map a DMA-BUF, which is the default.
pub(crate) const WHERE_MAPPED_OR_HELPED: &str = "where the PipeWire client library mapped each buffer; a DMA-BUF it did not map, of a \
     stream whose format is fixed on the linear modifier, through a read-only mapping the \
     instrument's helper makes, with DMA_BUF_IOCTL_SYNC around the copy of its rows; any other \
     buffer the library did not map is not read";

/// `SPA_DATA_DmaBuf`, and the data flag by which a producer says a client
/// may map a block with a plain `mmap`.
const DATA_DMA_BUF: u32 = 3;
const DATA_FLAG_MAPPABLE: u32 = 1 << 3;

/// The names of the data flags a block carries, as SPA names them, or
/// "none".
fn data_flag_names(flags: u32) -> String {
    let names: Vec<&str> = spa_pod::DATA_FLAGS
        .iter()
        .filter(|(bit, _)| flags & bit != 0)
        .map(|(_, name)| *name)
        .collect();
    if names.is_empty() {
        "none".to_owned()
    } else {
        names.join(", ")
    }
}

/// Why the pixels of a buffer's first data block are not read, or nothing
/// when they are to be searched where the client library mapped them.
///
/// A DMA-BUF is read only when its layout is rows of pixels as far as the
/// stream's format says, which a modifier other than the linear one says
/// it is not, mapped or not. And it is read only where the client library
/// mapped it, which the library does for a DMA-BUF whose producer set the
/// `MAPPABLE` data flag and for no other. This crate maps nothing itself:
/// It forbids `unsafe`, and both taking the descriptor from the buffer and
/// mapping it need it. The flags a block came with are in the reason, so a
/// capture says what the producer did set.
pub(crate) fn why_not_read(kind: u32, flags: u32, mapped: bool, layout: &Layout) -> Option<String> {
    if kind != DATA_DMA_BUF {
        return (!mapped)
            .then(|| "the PipeWire client library did not map the buffer's memory".to_owned());
    }
    if let Some(not_rows) = layout.why_not_rows() {
        return Some(not_rows);
    }
    (!mapped).then(|| {
        format!(
            "{} (its data flags: {})",
            marker_read::DMA_BUF_NOT_MAPPABLE,
            data_flag_names(flags)
        )
    })
}

/// How the pixels of a buffer's first data block are read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReadBy {
    /// Where the client library mapped them.
    Library,
    /// Through rows the helper crate copies out of a mapping of its own.
    Helper,
    /// Not at all, with why.
    Nothing(String),
}

/// How the pixels of a buffer's first data block are read, or why they are
/// not. What [`why_not_read`] says stands, with one case more: A DMA-BUF the
/// client library did not map is read through the helper crate when that is
/// allowed and the stream's format is fixed on the linear modifier, which
/// `marker_read::through_helper` decides. A format
/// that names no modifier but the implicit one has a layout that is the
/// driver's own, and is not read that way: Its reason stays what it was.
pub(crate) fn read_by(
    (kind, flags): (u32, u32),
    mapped: bool,
    layout: &Layout,
    helper_allowed: bool,
) -> ReadBy {
    match why_not_read(kind, flags, mapped, layout) {
        None => ReadBy::Library,
        Some(_)
            if kind == DATA_DMA_BUF
                && !mapped
                && marker_read::through_helper(layout, helper_allowed).is_ok() =>
        {
            ReadBy::Helper
        }
        Some(why) => ReadBy::Nothing(why),
    }
}

/// Where a DMA-BUF's rows are, as the helper crate is told: Bytes from the
/// start of the buffer's memory to the first row, the bytes the rows take,
/// the stride and the number of rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RowsAt {
    pub offset: u64,
    pub size: u64,
    pub stride: u32,
    pub height: u32,
}

/// Where the rows of a data block are, from the block's own numbers and the
/// height of the stream's format, or why that cannot be said.
///
/// The rows begin at the block's map offset plus its chunk's offset, since
/// the helper maps the buffer from its start. A chunk that names no size has
/// its size taken as the height at the stride, which is what its rows need;
/// the helper holds either against the buffer's own size before it maps.
pub(crate) fn rows_at(block: &DataBlock, height: u32) -> Result<RowsAt, String> {
    let stride = u32::try_from(block.chunk_stride)
        .ok()
        .filter(|stride| *stride > 0)
        .ok_or_else(|| {
            format!(
                "the chunk's stride is {}, and rows are read only at a stride above zero",
                block.chunk_stride
            )
        })?;
    let needed = u64::from(stride) * u64::from(height);
    Ok(RowsAt {
        offset: u64::from(block.map_offset) + u64::from(block.chunk_offset),
        size: if block.chunk_size == 0 {
            needed
        } else {
            u64::from(block.chunk_size)
        },
        stride,
        height,
    })
}

/// The memory a DMA-BUF read through the helper crate was in, in words:
/// What [`memory_of`] says of it, and what the helper did.
pub(crate) fn memory_through_helper(flags: u32, layout: &Layout) -> String {
    format!(
        "{}; mapped read-only by the instrument's helper, with DMA_BUF_IOCTL_SYNC around the \
         copy of its rows",
        memory_of(DATA_DMA_BUF, flags, false, layout)
    )
}

/// The reason of a buffer the helper crate refused, around the helper's own
/// words for the refusal.
pub(crate) fn helper_refused(refusal: &str) -> String {
    format!("the instrument's DMA-BUF helper did not read it: {refusal}")
}

/// The layout a stream settled on, from the bytes of its `Format` parameter.
pub(crate) fn settled_layout(param: &[u8]) -> Layout {
    Layout::of(&spa_pod::parse(param))
}

/// The memory one buffer's pixels were in, in words: SPA's name for the kind
/// of its first data block, whether the client library mapped it, and for a
/// DMA-BUF the data flags its producer set, whether they name it mappable,
/// and the layout the stream's format names.
pub(crate) fn memory_of(kind: u32, flags: u32, mapped: bool, layout: &Layout) -> String {
    const DMA_BUF: u32 = DATA_DMA_BUF;
    const MAPPABLE: u32 = DATA_FLAG_MAPPABLE;
    let name = spa_pod::DATA_TYPES
        .iter()
        .find(|(raw, _)| *raw == kind)
        .map_or_else(
            || format!("data type {kind}"),
            |(_, name)| (*name).to_owned(),
        );
    let how = if mapped {
        "mapped by the PipeWire client library"
    } else {
        "not mapped by the PipeWire client library"
    };
    if kind == DMA_BUF {
        let flagged = if flags & MAPPABLE == 0 {
            "do not name it mappable"
        } else {
            "name it mappable"
        };
        // What the instrument does not do around a read of mapped memory
        // that a graphics driver owns, said where it applies.
        let unsynced = if mapped {
            "; the instrument issues no DMA_BUF_IOCTL_SYNC around its read"
        } else {
            ""
        };
        format!(
            "{name}, {how}; its producer's flags ({}) {flagged}; {}{unsynced}",
            data_flag_names(flags),
            layout.in_words()
        )
    } else {
        format!("{name}, {how}")
    }
}

/// A chosen value of a parsed Format object's property: The first value of a
/// Choice of kind `None`, which is what fixing a format leaves, or the bare
/// value of a property only one side named.
fn chosen<'a>(format: &'a Native, key: &str) -> Option<&'a Native> {
    let value = format
        .get("properties")?
        .as_list()?
        .iter()
        .find(|property| property.at(&["key", "name"]).and_then(Native::as_str) == Some(key))?
        .get("value")?;
    match value.get("choice") {
        None => Some(value),
        Some(kind) if kind.get("raw").and_then(Native::as_u64) == Some(0) => {
            value.get("values")?.as_list()?.first()
        }
        Some(_) => None,
    }
}

/// The pixel format and the size a stream settled on, from the bytes of its
/// `Format` parameter. The stride is each buffer's own and is nothing here.
/// Nothing comes back for a parameter that names no format or no size.
pub(crate) fn settled_geometry(param: &[u8]) -> Option<Geometry> {
    let format = spa_pod::parse(param);
    let size = chosen(&format, "size")?;
    let length_of = |key: &str| {
        size.get(key)
            .and_then(Native::as_u64)
            .and_then(|side| u32::try_from(side).ok())
    };
    Some(Geometry {
        width: length_of("width")?,
        height: length_of("height")?,
        stride: 0,
        format: chosen(&format, "format")?
            .get("name")
            .and_then(Native::as_str)?
            .to_owned(),
    })
}

/// One member as its record. `node_id` is the stream's node, which every
/// record of a stream names as its resource. `buffer_index` counts the
/// stream's buffers from zero and is the batch of a buffer's record.
pub(crate) fn member_to_record(
    member: &StreamMember,
    node_id: u32,
    buffer_index: u64,
    arrival_ns: u64,
) -> Record {
    if let StreamMember::MarkerRead { looked, memory } = member {
        return marker_read::record(
            (MECHANISM_ID, FINDING_PREFIX),
            looked,
            memory,
            buffer_index,
            Some(Resource {
                kind: "stream".to_owned(),
                id: u64::from(node_id),
                phase: Phase::Updated,
            }),
        );
    }
    let (name, kind, payload) = described(member, node_id);
    let (stamps, batch_ref) = match member {
        StreamMember::Buffer(buffer) => (buffer_stamps(buffer, arrival_ns), Some(buffer_index)),
        StreamMember::Connect { .. } | StreamMember::UpdateParams { .. } => (
            vec![Stamp {
                role: "requested".to_owned(),
                ..observed(arrival_ns)
            }],
            None,
        ),
        _ => (vec![observed(arrival_ns)], None),
    };
    // A core error is about the connection or a proxy, and belongs to no one
    // stream.
    let resource = (!matches!(member, StreamMember::CoreError { .. })).then(|| Resource {
        kind: "stream".to_owned(),
        id: u64::from(node_id),
        phase: Phase::Updated,
    });
    Record {
        mechanism_id: MECHANISM_ID.into(),
        finding_prefix: FINDING_PREFIX.into(),
        member: name.to_owned(),
        kind,
        stamps,
        instrument_arrival_ns: arrival_ns,
        batch_ref,
        correlation: None,
        resource,
        payload,
    }
}

/// One member as the client saw it: The node of its stream, and when. For a
/// core error, which belongs to no stream, the id is the core's own, 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Seen {
    pub node_id: u32,
    pub arrival_ns: u64,
    pub member: StreamMember,
}

/// How many buffers of each stream have been turned into records. It is
/// what a record of a buffer needs from the records before it, and all it
/// needs, so a read whose members are handed over as they come keeps one of
/// these for its length and nothing else of what it has handed over.
#[derive(Debug, Default)]
pub(crate) struct Numbering {
    buffers_of: Vec<(u32, u64)>,
}

impl Numbering {
    /// The next members a client saw, in the order it saw them, as records.
    /// Each stream's buffers are counted from zero, across every call.
    pub(crate) fn records_of(&mut self, seen: &[Seen]) -> Vec<Record> {
        seen.iter().map(|one| self.record_of(one)).collect()
    }

    fn record_of(&mut self, one: &Seen) -> Record {
        let buffers_of = &mut self.buffers_of;
        let mut index = 0;
        if matches!(one.member, StreamMember::Buffer(_)) {
            let at = buffers_of
                .iter()
                .position(|(node_id, _)| *node_id == one.node_id)
                .unwrap_or_else(|| {
                    buffers_of.push((one.node_id, 0));
                    buffers_of.len() - 1
                });
            index = buffers_of[at].1;
            buffers_of[at].1 += 1;
        }
        // What was read of a buffer has the index of that buffer, which is
        // the last one counted for its stream.
        if matches!(one.member, StreamMember::MarkerRead { .. }) {
            index = buffers_of
                .iter()
                .find(|(node_id, _)| *node_id == one.node_id)
                .map_or(0, |(_, counted)| counted.saturating_sub(1));
        }
        member_to_record(&one.member, one.node_id, index, one.arrival_ns)
    }
}

/// What a client saw, in the order it saw it, as records. Each stream's
/// buffers are counted from zero.
#[cfg(test)]
pub(crate) fn records_of(seen: &[Seen]) -> Vec<Record> {
    Numbering::default().records_of(seen)
}

/// Stream records for tests, here and in the lenses that read them.
#[cfg(test)]
pub(crate) mod sample {
    use super::{BufferSeen, DataBlock, HeaderMeta, Region};

    /// A buffer of one data block of `kind`, with a header whose sequence
    /// number and `pts` are given, and one damage region covering `damaged`
    /// pixels in a row.
    pub(crate) fn buffer(kind: u32, seq: u64, pts: i64, damaged: u32) -> BufferSeen {
        BufferSeen {
            datas: vec![DataBlock {
                kind,
                flags: 1,
                fd: 23,
                map_offset: 0,
                max_size: 14_745_600,
                chunk_offset: 0,
                chunk_size: 14_745_600,
                chunk_stride: 10_240,
                chunk_flags: 0,
            }],
            header: Some(HeaderMeta {
                flags: 0,
                offset: 0,
                pts,
                dts_offset: 0,
                seq,
            }),
            video_damage: Some(vec![Region {
                x: 0,
                y: 0,
                width: damaged,
                height: 1,
            }]),
            ..BufferSeen::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dissect::capture::spa_pod::bytes::video_format;

    const DMA_BUF: u32 = 3;
    const MEM_FD: u32 = 2;

    fn full_buffer() -> BufferSeen {
        BufferSeen {
            datas: vec![DataBlock {
                kind: DMA_BUF,
                flags: 0,
                fd: 31,
                map_offset: 0,
                max_size: 0,
                chunk_offset: 0,
                chunk_size: 14_745_600,
                chunk_stride: 10_240,
                chunk_flags: 0,
            }],
            header: Some(HeaderMeta {
                flags: 1,
                offset: 0,
                pts: 12_871_400_000_000,
                dts_offset: 0,
                seq: 41,
            }),
            video_crop: Some(Region {
                x: 0,
                y: 0,
                width: 2560,
                height: 1440,
            }),
            video_damage: Some(vec![
                Region {
                    x: 10,
                    y: 20,
                    width: 300,
                    height: 200,
                },
                Region {
                    x: 0,
                    y: 1400,
                    width: 2560,
                    height: 40,
                },
            ]),
            cursor: Some(CursorMeta {
                id: 1,
                flags: 0,
                position: (640, 512),
                hotspot: (4, 4),
                bitmap_offset: 28,
                bitmap: Some(CursorBitmap {
                    format: 11,
                    width: 24,
                    height: 24,
                    stride: 96,
                    offset: 20,
                    image: None,
                }),
            }),
            video_transform: Some(0),
        }
    }

    #[test]
    fn a_buffer_keeps_both_times_apart_and_every_block_as_spa_names_it() {
        let record = member_to_record(&StreamMember::Buffer(full_buffer()), 87, 3, 9_000);
        assert_eq!(record.member, "buffer");
        assert_eq!(record.mechanism_id, "portal-screencast");
        assert_eq!(record.batch_ref, Some(3));
        assert_eq!(record.instrument_arrival_ns, 9_000);
        assert!(matches!(
            &record.resource,
            Some(Resource { kind, id: 87, .. }) if kind == "stream"
        ));

        // Two stamps on two clocks, and nothing computed between them.
        let arrived = record.stamp("observed").unwrap();
        assert_eq!(
            (arrived.clock, arrived.value_ns),
            (ClockSource::InstrumentArrival, 9_000)
        );
        let pts = record.stamp("pts").unwrap();
        assert_eq!(
            (pts.clock, pts.value_ns),
            (ClockSource::CompositorMonotonic, 12_871_400_000_000)
        );

        let data = &record.field("datas").and_then(Native::as_list).unwrap()[0];
        assert_eq!(data.at(&["type", "raw"]).and_then(Native::as_u64), Some(3));
        assert_eq!(
            data.at(&["type", "name"]).and_then(Native::as_str),
            Some("DmaBuf")
        );
        assert!(matches!(data.get("fd"), Some(Native::I64(31))));
        assert_eq!(
            data.at(&["chunk", "size"]).and_then(Native::as_u64),
            Some(14_745_600)
        );
        assert!(matches!(
            data.at(&["chunk", "stride"]),
            Some(Native::I32(10_240))
        ));
        assert_eq!(
            data.at(&["chunk", "offset"]).and_then(Native::as_u64),
            Some(0)
        );

        let metas = record.field("metas").unwrap();
        let Native::Map(present) = metas else {
            panic!("metas is a map");
        };
        let names: Vec<&str> = present.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Header",
                "VideoCrop",
                "VideoDamage",
                "Cursor",
                "VideoTransform"
            ]
        );
        assert_eq!(
            metas.at(&["Header", "seq"]).and_then(Native::as_u64),
            Some(41)
        );
        assert!(matches!(
            metas.at(&["Header", "pts"]),
            Some(Native::I64(12_871_400_000_000))
        ));
        assert_eq!(
            metas.at(&["Header", "flags", "names"]).unwrap().to_text(),
            "[DISCONT]"
        );
        let damage = metas.get("VideoDamage").and_then(Native::as_list).unwrap();
        assert_eq!(damage.len(), 2);
        assert!(matches!(damage[1].get("y"), Some(Native::I32(1400))));
        assert_eq!(damage[1].get("width").and_then(Native::as_u64), Some(2560));
        assert!(matches!(
            metas.at(&["Cursor", "position", "x"]),
            Some(Native::I32(640))
        ));
        assert_eq!(
            metas
                .at(&["Cursor", "bitmap", "format", "name"])
                .and_then(Native::as_str),
            Some("RGBA")
        );
        assert_eq!(
            metas
                .at(&["VideoTransform", "name"])
                .and_then(Native::as_str),
            Some("None")
        );
    }

    #[test]
    fn what_was_read_of_a_buffer_is_a_record_of_its_own_with_the_buffers_index() {
        use crate::dissect::capture::marker_read::{Looked, Outcome};
        use crate::screen_marker::{Emitter, Place, Reading};

        let read = |outcome: Outcome, ended_ns: u64| StreamMember::MarkerRead {
            looked: Looked {
                outcome,
                pixel_format: Some("BGRx".to_owned()),
                bytes_copied: 0,
                started_ns: ended_ns - 300,
                ended_ns,
                read_path: None,
                map_stride: None,
                rows_held: None,
            },
            memory: memory_of(MEM_FD, 1, true, &Layout::NotNamed),
        };
        let decoded = Outcome::Read(Reading::Decoded {
            counter: 17,
            emitter: Emitter::Animation,
            place: Place {
                x: 24,
                y: 24,
                width: 168,
                height: 168,
            },
            confidence: 986,
            flipped: false,
        });
        let buffer = |seq: u64| StreamMember::Buffer(sample::buffer(MEM_FD, seq, 5, 1));
        let seen = |node_id: u32, arrival_ns: u64, member: StreamMember| Seen {
            node_id,
            arrival_ns,
            member,
        };
        let records = records_of(&[
            seen(87, 1_000, buffer(1)),
            seen(87, 1_400, read(decoded, 1_400)),
            seen(91, 1_500, buffer(1)),
            seen(87, 2_000, buffer(2)),
            seen(
                87,
                2_050,
                read(
                    Outcome::NotRead(marker_read::DMA_BUF_NOT_MAPPABLE.to_owned()),
                    2_050,
                ),
            ),
        ]);
        let members: Vec<(&str, Option<u64>)> = records
            .iter()
            .map(|r| (r.member.as_str(), r.batch_ref))
            .collect();
        assert_eq!(
            members,
            [
                ("buffer", Some(0)),
                ("marker_read", Some(0)),
                ("buffer", Some(0)),
                ("buffer", Some(1)),
                ("marker_read", Some(1)),
            ]
        );
        let first = &records[1];
        assert_eq!(first.mechanism_id, "portal-screencast");
        assert!(matches!(first.kind, Kind::Derived));
        assert!(matches!(
            &first.resource,
            Some(Resource { kind, id: 87, .. }) if kind == "stream"
        ));
        assert_eq!(first.field("counter").and_then(Native::as_u64), Some(17));
        assert!(
            matches!(first.field("confidence"), Some(Native::F64(sure)) if (*sure - 0.986).abs() < 1e-9)
        );
        assert_eq!(
            first.field("memory").and_then(Native::as_str),
            Some("MemFd, mapped by the PipeWire client library")
        );
        assert_eq!(first.stamp("read_started").unwrap().value_ns, 1_100);
        assert_eq!(first.instrument_arrival_ns, 1_400);
        assert_eq!(
            records[4].field("outcome").and_then(Native::as_str),
            Some("not_read")
        );
    }

    #[test]
    fn the_memory_a_buffer_was_in_is_said_with_whether_it_was_mapped() {
        const MAPPABLE: u32 = 8;
        // What the GPU machine handed out: Readable and writable, and not
        // named mappable.
        assert_eq!(
            memory_of(DMA_BUF, 1 | 2, false, &Layout::NotNamed),
            "DmaBuf, not mapped by the PipeWire client library; its producer's flags (READABLE, \
             WRITABLE) do not name it mappable; its format names no modifier but the implicit \
             one, so the layout is the driver's own"
        );
        assert_eq!(
            memory_of(DMA_BUF, 1 | MAPPABLE, true, &Layout::Linear),
            "DmaBuf, mapped by the PipeWire client library; its producer's flags (READABLE, \
             MAPPABLE) name it mappable; modifier 0x0 (DRM_FORMAT_MOD_LINEAR); the instrument \
             issues no DMA_BUF_IOCTL_SYNC around its read"
        );
        assert_eq!(
            memory_of(1, 0, true, &Layout::NotNamed),
            "MemPtr, mapped by the PipeWire client library"
        );
        assert_eq!(
            memory_of(77, 0, false, &Layout::NotNamed),
            "data type 77, not mapped by the PipeWire client library"
        );
    }

    #[test]
    fn a_dma_buf_is_read_only_where_it_was_mapped_and_never_in_a_layout_that_is_not_linear() {
        const MAPPABLE: u32 = 8;
        let tiled = Layout::Other(0x0100_0000_0000_0009);
        // Mapped or not, a tiled buffer is not rows of pixels.
        for mapped in [true, false] {
            let why = why_not_read(DMA_BUF, 1 | 2 | MAPPABLE, mapped, &tiled).unwrap();
            assert!(
                why.starts_with("modifier 0x100000000000009 is not linear"),
                "{why}"
            );
        }
        let open = Layout::Open(vec![0x0100_0000_0000_0009, 0]);
        assert!(
            why_not_read(DMA_BUF, 1, true, &open)
                .unwrap()
                .contains("not fixed on one value")
        );

        // A linear one, and one whose layout is not named, are read where
        // the library mapped them.
        for layout in [Layout::Linear, Layout::NotNamed] {
            assert_eq!(why_not_read(DMA_BUF, 1 | MAPPABLE, true, &layout), None);
            // And not where it did not: The reason names the flags seen.
            let why = why_not_read(DMA_BUF, 1 | 2, false, &layout).unwrap();
            assert!(why.starts_with("DMA-BUF not mappable"), "{why}");
            assert!(
                why.ends_with("(its data flags: READABLE, WRITABLE)"),
                "{why}"
            );
        }
        assert!(
            why_not_read(DMA_BUF, 0, false, &Layout::Linear)
                .unwrap()
                .ends_with("(its data flags: none)")
        );

        // Memory buffers have no modifier to go by.
        assert_eq!(why_not_read(MEM_FD, 1, true, &tiled), None);
        assert_eq!(
            why_not_read(MEM_FD, 1, false, &Layout::NotNamed).as_deref(),
            Some("the PipeWire client library did not map the buffer's memory")
        );

        // The layout is read from the chosen format.
        let chosen = |modifier| {
            settled_layout(
                &crate::dissect::capture::spa_pod::bytes::negotiated_video_format(
                    8,
                    modifier,
                    (640, 360),
                    (0, 1),
                    [(60, 1), (1, 1), (60, 1)],
                ),
            )
        };
        assert_eq!(chosen(Some(0)), Layout::Linear);
        assert_eq!(chosen(None), Layout::NotNamed);
        assert_eq!(chosen(Some(0x0100_0000_0000_0009)), tiled);
    }

    #[test]
    fn a_cursors_image_is_its_length_and_hash_and_is_held_to_the_metadata_asked_for() {
        let bitmap = |width: u32, height: u32, stride: i32, offset: u32| CursorBitmap {
            format: 11,
            width,
            height,
            stride,
            offset,
            image: None,
        };
        // 24 rows of 96 bytes, behind the two structures.
        assert_eq!(image_extent(28, &bitmap(24, 24, 96, 20)), Ok(2304));
        // A stride that counts upward from the last row is as long.
        assert_eq!(image_extent(28, &bitmap(24, 24, -96, 20)), Ok(2304));
        // The largest the instrument asks for fits, and one row more does not.
        assert_eq!(
            image_extent(28, &bitmap(1024, 1024, 4096, 20)),
            Ok(1024 * 1024 * 4)
        );
        let beyond = image_extent(28, &bitmap(1024, 1025, 4096, 20)).unwrap_err();
        assert!(beyond.contains("asked for 4194352 at most"), "{beyond}");
        // A bitmap that starts inside the cursor structure, one with no
        // pixels, and a stride too short for its width.
        assert!(image_extent(8, &bitmap(24, 24, 96, 20)).is_err());
        assert_eq!(
            image_extent(28, &bitmap(0, 0, 0, 20)).unwrap_err(),
            "a bitmap of 0 by 0 has no image"
        );
        assert!(
            image_extent(28, &bitmap(24, 24, 48, 20))
                .unwrap_err()
                .starts_with("a stride of 48 holds no row of 24 pixels")
        );

        let with_image = |image: Option<CursorImage>| {
            let buffer = BufferSeen {
                cursor: Some(CursorMeta {
                    id: 1,
                    flags: 0,
                    position: (640, 512),
                    hotspot: (4, 4),
                    bitmap_offset: 28,
                    bitmap: Some(CursorBitmap {
                        image,
                        ..bitmap(24, 24, 96, 20)
                    }),
                }),
                ..BufferSeen::default()
            };
            member_to_record(&StreamMember::Buffer(buffer), 64, 0, 5)
        };
        let hashed = with_image(Some(CursorImage::Hashed {
            length: 2304,
            sha256: "ab".repeat(32),
            took_ns: 61_000,
        }));
        let bitmap_of = |record: &Record| {
            record
                .field("metas")
                .and_then(|metas| metas.at(&["Cursor", "bitmap"]))
                .cloned()
                .unwrap()
        };
        let described = bitmap_of(&hashed);
        assert_eq!(
            described.at(&["image", "length"]).and_then(Native::as_u64),
            Some(2304)
        );
        assert_eq!(
            described.at(&["image", "sha256"]).and_then(Native::as_str),
            Some("ab".repeat(32).as_str())
        );
        assert_eq!(
            described.get("image_hashed_in_ns").and_then(Native::as_u64),
            Some(61_000)
        );
        // Nothing of the record is as long as the image.
        assert!(serde_json::to_string(&hashed).unwrap().len() < 1_500);

        let unasked = bitmap_of(&with_image(Some(CursorImage::NotHashed(
            IMAGE_NOT_ASKED.to_owned(),
        ))));
        assert!(
            unasked
                .get("image")
                .and_then(Native::why_not_read)
                .unwrap()
                .contains("--cursor-mode metadata")
        );
        assert!(unasked.get("image_hashed_in_ns").is_none());
        // A bitmap whose image was never asked about says nothing of one.
        assert!(bitmap_of(&with_image(None)).get("image").is_none());
    }

    #[test]
    fn the_helper_reads_a_linear_dma_buf_the_library_left_unmapped_and_nothing_else() {
        const MAPPABLE: u32 = 8;
        let unmapped = (DMA_BUF, 1 | 2);
        // The one case: A DMA-BUF, not mapped, fixed on the linear modifier.
        assert_eq!(
            read_by(unmapped, false, &Layout::Linear, true),
            ReadBy::Helper
        );
        // With the helper turned off, what a capture said before there was
        // one, word for word.
        assert_eq!(
            read_by(unmapped, false, &Layout::Linear, false),
            ReadBy::Nothing(why_not_read(DMA_BUF, 1 | 2, false, &Layout::Linear).unwrap())
        );
        // The implicit modifier is the driver's own layout, and every other
        // one is not rows: Neither is read, with the reason each had.
        let tiled = Layout::Other(0x0100_0000_0000_0009);
        let open = Layout::Open(vec![0, 0x0100_0000_0000_0009]);
        for layout in [Layout::NotNamed, tiled, open] {
            assert_eq!(
                read_by(unmapped, false, &layout, true),
                ReadBy::Nothing(why_not_read(DMA_BUF, 1 | 2, false, &layout).unwrap()),
                "{layout:?}"
            );
        }
        // What the library mapped is read where it mapped it, as before.
        assert_eq!(
            read_by((DMA_BUF, 1 | MAPPABLE), true, &Layout::Linear, true),
            ReadBy::Library
        );
        assert_eq!(
            read_by((MEM_FD, 1), true, &Layout::NotNamed, true),
            ReadBy::Library
        );
        // Memory that is no DMA-BUF is never the helper's.
        assert!(matches!(
            read_by((MEM_FD, 1), false, &Layout::Linear, true),
            ReadBy::Nothing(_)
        ));

        assert_eq!(
            memory_through_helper(1 | 2, &Layout::Linear),
            "DmaBuf, not mapped by the PipeWire client library; its producer's flags (READABLE, \
             WRITABLE) do not name it mappable; modifier 0x0 (DRM_FORMAT_MOD_LINEAR); mapped \
             read-only by the instrument's helper, with DMA_BUF_IOCTL_SYNC around the copy of \
             its rows"
        );
        assert_eq!(
            helper_refused("mmap of the DMA-BUF, read-only and shared, was refused: EACCES"),
            "the instrument's DMA-BUF helper did not read it: mmap of the DMA-BUF, read-only \
             and shared, was refused: EACCES"
        );
        assert!(WHERE_MAPPED_OR_HELPED.starts_with(WHERE_MAPPED.split(';').next().unwrap()));
    }

    #[test]
    fn the_rows_of_a_data_block_begin_at_its_two_offsets_and_take_its_chunks_size() {
        let block = |chunk_size: u32, chunk_stride: i32| DataBlock {
            kind: DMA_BUF,
            flags: 3,
            fd: 31,
            map_offset: 4096,
            max_size: 0,
            chunk_offset: 64,
            chunk_size,
            chunk_stride,
            chunk_flags: 0,
        };
        assert_eq!(
            rows_at(&block(14_745_600, 10_240), 1440),
            Ok(RowsAt {
                offset: 4160,
                size: 14_745_600,
                stride: 10_240,
                height: 1440,
            })
        );
        // A chunk with no size has the size its rows need.
        assert_eq!(
            rows_at(&block(0, 10_240), 1440).map(|rows| rows.size),
            Ok(14_745_600)
        );
        // A size below what the rows need is passed on as it is: The helper
        // refuses it, and its refusal is the record's reason.
        assert_eq!(
            rows_at(&block(100, 10_240), 1440).map(|rows| rows.size),
            Ok(100)
        );
        for stride in [0, -10_240] {
            let why = rows_at(&block(14_745_600, stride), 1440).unwrap_err();
            assert!(why.contains(&format!("stride is {stride}")), "{why}");
        }
    }

    #[test]
    fn the_size_and_the_pixel_format_of_a_stream_are_read_from_its_chosen_format() {
        use crate::dissect::capture::spa_pod::bytes::negotiated_video_format;

        let chosen = negotiated_video_format(
            8,
            Some(0),
            (2560, 1440),
            (0, 1),
            [(60, 1), (1, 1), (1000, 1)],
        );
        assert_eq!(
            settled_geometry(&chosen),
            Some(Geometry {
                width: 2560,
                height: 1440,
                stride: 0,
                format: "BGRx".to_owned(),
            })
        );
        // A format on offer, whose size is a range, is not a chosen one.
        let offered = crate::dissect::capture::stream_offer::accepted_formats();
        assert_eq!(settled_geometry(&offered[0]), None);
        assert_eq!(settled_geometry(&[0u8; 8]), None);
    }

    #[test]
    fn a_buffer_with_no_metadata_has_only_the_instruments_time() {
        let bare = BufferSeen {
            datas: vec![DataBlock {
                kind: MEM_FD,
                flags: 9,
                fd: 12,
                map_offset: 4096,
                max_size: 8_294_400,
                chunk_offset: 0,
                chunk_size: 0,
                chunk_stride: 0,
                chunk_flags: 2,
            }],
            ..BufferSeen::default()
        };
        let record = member_to_record(&StreamMember::Buffer(bare), 61, 0, 5);
        assert_eq!(record.stamps.len(), 1);
        assert!(record.stamp("pts").is_none());
        assert!(matches!(record.field("metas"), Some(Native::Map(none)) if none.is_empty()));

        let data = &record.field("datas").and_then(Native::as_list).unwrap()[0];
        assert_eq!(
            data.at(&["type", "name"]).and_then(Native::as_str),
            Some("MemFd")
        );
        assert_eq!(
            data.at(&["flags", "names"]).unwrap().to_text(),
            "[READABLE, MAPPABLE]"
        );
        assert_eq!(
            data.at(&["chunk", "flags", "names"]).unwrap().to_text(),
            "[EMPTY]"
        );
        assert_eq!(data.get("mapoffset").and_then(Native::as_u64), Some(4096));
    }

    #[test]
    fn a_pts_that_is_not_set_gets_no_stamp_and_stays_in_the_payload() {
        for unset in [0, -1] {
            let record = member_to_record(
                &StreamMember::Buffer(sample::buffer(MEM_FD, 7, unset, 10)),
                61,
                0,
                5,
            );
            assert!(record.stamp("pts").is_none(), "pts {unset}");
            assert!(matches!(
                record.field("metas").unwrap().at(&["Header", "pts"]),
                Some(Native::I64(sent)) if *sent == unset
            ));
        }
    }

    #[test]
    fn a_data_type_spa_does_not_name_is_kept_as_its_number() {
        let odd = member_to_record(&StreamMember::Buffer(sample::buffer(77, 0, 1, 1)), 1, 0, 1);
        let data = &odd.field("datas").and_then(Native::as_list).unwrap()[0];
        assert_eq!(data.at(&["type", "raw"]).and_then(Native::as_u64), Some(77));
        assert!(data.at(&["type", "name"]).is_none());
    }

    #[test]
    fn the_damage_metadata_with_no_region_is_present_and_empty() {
        let mut buffer = sample::buffer(DMA_BUF, 0, 1, 1);
        buffer.video_damage = Some(Vec::new());
        let record = member_to_record(&StreamMember::Buffer(buffer), 1, 0, 1);
        let damage = record.field("metas").unwrap().get("VideoDamage").unwrap();
        assert!(matches!(damage, Native::List(regions) if regions.is_empty()));
    }

    #[test]
    fn the_formats_asked_for_offered_and_chosen_are_three_different_records() {
        let accepted = member_to_record(
            &StreamMember::Connect {
                accepted: vec![video_format(3, 8, None, (2560, 1440), (60, 1))],
                modifiers: ModifiersOffered::default(),
            },
            87,
            0,
            100,
        );
        assert_eq!(accepted.member, "stream_connect");
        assert!(matches!(accepted.kind, Kind::Op { .. }));
        assert!(accepted.stamp("requested").is_some());
        assert_eq!(accepted.field("node_id").and_then(Native::as_u64), Some(87));
        let asked = &accepted
            .field("accepted_formats")
            .and_then(Native::as_list)
            .unwrap()[0];
        assert_eq!(
            asked.at(&["object_id", "name"]).and_then(Native::as_str),
            Some("EnumFormat")
        );

        let offered = member_to_record(
            &StreamMember::NodeParam {
                id: 3,
                index: 1,
                param: video_format(3, 12, Some(0), (2560, 1440), (0, 1)),
            },
            87,
            0,
            200,
        );
        assert_eq!(offered.member, "node_param");
        assert_eq!(
            offered.payload.at(&["id", "name"]).and_then(Native::as_str),
            Some("EnumFormat")
        );
        assert_eq!(offered.field("index").and_then(Native::as_u64), Some(1));

        let chosen = member_to_record(
            &StreamMember::ParamChanged {
                id: 4,
                param: Some(video_format(4, 8, Some(0), (2560, 1440), (0, 1))),
            },
            87,
            0,
            300,
        );
        assert_eq!(chosen.member, "param_changed");
        assert_eq!(
            chosen.payload.at(&["id", "raw"]).and_then(Native::as_u64),
            Some(4)
        );
        assert_eq!(
            chosen
                .payload
                .at(&["param", "object_type", "name"])
                .and_then(Native::as_str),
            Some("Format")
        );
        assert_eq!(chosen.batch_ref, None);

        // A parameter that was cleared is the protocol's own "no value".
        let cleared = member_to_record(
            &StreamMember::ParamChanged { id: 4, param: None },
            87,
            0,
            400,
        );
        assert!(matches!(cleared.field("param"), Some(Native::Null)));
    }

    #[test]
    fn a_state_change_and_an_ending_keep_the_words_they_came_with() {
        let failed = member_to_record(
            &StreamMember::StateChanged {
                old: "connecting".to_owned(),
                new: "error".to_owned(),
                error: Some("no more input formats".to_owned()),
            },
            87,
            0,
            1,
        );
        assert_eq!(failed.member, "state_changed");
        assert_eq!(failed.field("new").and_then(Native::as_str), Some("error"));
        assert_eq!(
            failed.field("error").and_then(Native::as_str),
            Some("no more input formats")
        );

        let streaming = member_to_record(
            &StreamMember::StateChanged {
                old: "paused".to_owned(),
                new: "streaming".to_owned(),
                error: None,
            },
            87,
            0,
            2,
        );
        assert!(streaming.field("error").is_none());

        let closed = member_to_record(
            &StreamMember::Closed {
                how: "portal_session_closed",
                detail: Some("{}".to_owned()),
            },
            87,
            0,
            3,
        );
        assert_eq!(closed.member, "stream_closed");
        assert_eq!(
            closed.field("how").and_then(Native::as_str),
            Some("portal_session_closed")
        );
    }

    #[test]
    fn each_streams_buffers_are_counted_from_zero_in_the_order_seen() {
        let buffer = |node_id, arrival_ns| Seen {
            node_id,
            arrival_ns,
            member: StreamMember::Buffer(sample::buffer(MEM_FD, arrival_ns, 1, 1)),
        };
        let seen = [
            Seen {
                node_id: 87,
                arrival_ns: 1,
                member: StreamMember::Connect {
                    accepted: Vec::new(),
                    modifiers: ModifiersOffered::default(),
                },
            },
            buffer(87, 2),
            buffer(91, 3),
            buffer(87, 4),
            buffer(91, 5),
            buffer(87, 6),
        ];
        let records = records_of(&seen);
        assert_eq!(records.len(), 6);
        assert_eq!(records[0].member, "stream_connect");
        assert_eq!(records[0].batch_ref, None);
        let batches: Vec<(u64, Option<u64>)> = records[1..]
            .iter()
            .map(|r| (r.resource.as_ref().unwrap().id, r.batch_ref))
            .collect();
        assert_eq!(
            batches,
            [
                (87, Some(0)),
                (91, Some(0)),
                (87, Some(1)),
                (91, Some(1)),
                (87, Some(2))
            ]
        );
        let arrivals: Vec<u64> = records.iter().map(|r| r.instrument_arrival_ns).collect();
        assert_eq!(arrivals, [1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn the_answer_to_a_format_is_an_operation_of_the_instrument() {
        use crate::dissect::capture::stream_offer;

        let sent = member_to_record(
            &StreamMember::UpdateParams {
                params: stream_offer::buffer_requirements(),
                error: None,
            },
            87,
            0,
            350,
        );
        assert_eq!(sent.member, "stream_update_params");
        assert!(matches!(sent.kind, Kind::Op { .. }));
        assert_eq!(sent.stamp("requested").unwrap().value_ns, 350);
        assert!(sent.field("error").is_none());
        let params = sent.field("params").and_then(Native::as_list).unwrap();
        assert_eq!(params.len(), 6);
        assert_eq!(
            params[0]
                .at(&["object_id", "name"])
                .and_then(Native::as_str),
            Some("Buffers")
        );
        assert_eq!(
            params[1]
                .at(&["object_id", "name"])
                .and_then(Native::as_str),
            Some("Meta")
        );

        let refused = member_to_record(
            &StreamMember::UpdateParams {
                params: Vec::new(),
                error: Some("Invalid argument".to_owned()),
            },
            87,
            0,
            351,
        );
        assert_eq!(
            refused.field("error").and_then(Native::as_str),
            Some("Invalid argument")
        );
    }

    #[test]
    fn a_core_error_keeps_the_events_four_values_and_belongs_to_no_stream() {
        let record = member_to_record(
            &StreamMember::CoreError {
                id: 0,
                seq: 12,
                res: -32,
                message: "connection error".to_owned(),
            },
            0,
            0,
            9,
        );
        assert_eq!(record.member, "core_error");
        assert!(matches!(record.kind, Kind::Event));
        assert!(record.resource.is_none());
        assert_eq!(record.field("id").and_then(Native::as_u64), Some(0));
        assert!(matches!(record.field("seq"), Some(Native::I32(12))));
        assert!(matches!(record.field("res"), Some(Native::I32(-32))));
        assert_eq!(
            record.field("message").and_then(Native::as_str),
            Some("connection error")
        );
    }

    /// The records of one member in a fixture capture.
    fn fixture_records(text: &str, member: &str) -> Vec<Record> {
        crate::capture::parse(text, "fixture")
            .unwrap()
            .records
            .into_iter()
            .filter(|r| r.mechanism_id == MECHANISM_ID && r.member == member)
            .collect()
    }

    fn same(ours: &Record, theirs: &Record) {
        assert_eq!(
            serde_json::to_value(ours).unwrap(),
            serde_json::to_value(theirs).unwrap(),
            "{}",
            theirs.member
        );
    }

    #[test]
    fn members_handed_over_in_parts_are_numbered_as_they_are_when_handed_over_whole() {
        use crate::dissect::capture::marker_read::Outcome;

        let seen = |node_id: u32, arrival_ns: u64, member: StreamMember| Seen {
            node_id,
            arrival_ns,
            member,
        };
        let buffer = |seq: u64| StreamMember::Buffer(sample::buffer(MEM_FD, seq, 5, 1));
        let read = |ended_ns: u64| StreamMember::MarkerRead {
            looked: Looked {
                outcome: Outcome::NotRead("x".to_owned()),
                pixel_format: None,
                bytes_copied: 0,
                started_ns: ended_ns - 1,
                ended_ns,
                read_path: None,
                map_stride: None,
                rows_held: None,
            },
            memory: String::new(),
        };
        let all = [
            seen(87, 10, buffer(1)),
            seen(87, 11, read(11)),
            seen(91, 12, buffer(1)),
            seen(87, 20, buffer(2)),
            seen(87, 21, read(21)),
            seen(91, 22, buffer(2)),
            seen(
                87,
                30,
                StreamMember::Closed {
                    how: "stream_unconnected",
                    detail: None,
                },
            ),
            seen(91, 31, buffer(3)),
        ];
        let whole = records_of(&all);
        // One turn of the reader's loop at a time, the split falling between
        // a buffer and what was read of it, and between two streams.
        for sizes in [vec![1usize; 8], vec![3, 1, 4], vec![2, 2, 2, 2], vec![7, 1]] {
            let mut numbering = Numbering::default();
            let mut in_parts = Vec::new();
            let mut rest = &all[..];
            for size in sizes {
                let (part, after) = rest.split_at(size);
                in_parts.extend(numbering.records_of(part));
                rest = after;
            }
            assert_eq!(rest.len(), 0);
            assert_eq!(
                serde_json::to_value(&in_parts).unwrap(),
                serde_json::to_value(&whole).unwrap()
            );
        }
        let batches: Vec<Option<u64>> = whole.iter().map(|r| r.batch_ref).collect();
        assert_eq!(
            batches,
            [
                Some(0),
                Some(0),
                Some(0),
                Some(1),
                Some(1),
                Some(1),
                None,
                Some(2)
            ]
        );
    }

    #[test]
    fn the_fixture_of_dma_bufs_read_through_the_helper_is_what_the_reader_writes() {
        use crate::dissect::capture::marker_read::{HELPER_PATH, Outcome};
        use crate::screen_marker::{Emitter, Place, Reading};

        let text = include_str!("../../../tests/fixtures/captures/gnome-screencast-markers.json");
        let said = &fixture_records(text, marker_read::STATEMENT)[0];
        assert_eq!(
            said.field("memory").and_then(Native::as_str),
            Some(WHERE_MAPPED_OR_HELPED)
        );
        let reads = fixture_records(text, marker_read::MEMBER);
        assert_eq!(reads.len(), 9);
        let stamps = |record: &Record| {
            (
                record.stamp("read_started").unwrap().value_ns,
                record.stamp("observed").unwrap().value_ns,
            )
        };
        let looked = |outcome: Outcome, bytes_copied: u64, theirs: &Record| Looked {
            outcome,
            pixel_format: Some("BGRx".to_owned()),
            bytes_copied,
            started_ns: stamps(theirs).0,
            ended_ns: stamps(theirs).1,
            read_path: Some(HELPER_PATH),
            map_stride: None,
            rows_held: None,
        };
        let ours = |looked: Looked, index: u64| {
            member_to_record(
                &StreamMember::MarkerRead {
                    looked,
                    memory: memory_through_helper(1 | 2, &Layout::Linear),
                },
                87,
                index,
                0,
            )
        };
        // The first buffer, copied whole and showing no marker.
        same(
            &ours(
                looked(Outcome::Read(Reading::NotFound), 2560 * 4 * 1440, &reads[0]),
                0,
            ),
            &reads[0],
        );
        // One decoded from the rows the marker was in before.
        let decoded = Outcome::Read(Reading::Decoded {
            counter: 2,
            emitter: Emitter::Animation,
            place: Place {
                x: 24,
                y: 24,
                width: 168,
                height: 168,
            },
            confidence: 1000,
            flipped: false,
        });
        same(
            &ours(looked(decoded, 168 * 10_240, &reads[3]), 3),
            &reads[3],
        );
        // The one whose sync the driver refused, as the helper words it.
        let refusal = dsi_refusal();
        same(
            &ours(
                looked(Outcome::NotRead(helper_refused(&refusal)), 0, &reads[5]),
                5,
            ),
            &reads[5],
        );
    }

    /// What the helper crate says of a sync refused at the start with `EIO`.
    /// The crate is in a build with the `pipewire` feature only, so its
    /// words are written out here, and the stream reader's tests hold the
    /// helper's path to the constant.
    fn dsi_refusal() -> String {
        format!(
            "DMA_BUF_IOCTL_SYNC at the start of the read was refused: {}",
            std::io::Error::from_raw_os_error(5)
        )
    }

    #[test]
    fn the_fixture_buffers_are_what_these_builders_write() {
        // The fixtures are written by a script and the lenses are tested on
        // them. Built from the same facts, a record here has to be the same,
        // field for field.
        let gnome = include_str!("../../../tests/fixtures/captures/gnome-screencast.json");
        let first = &fixture_records(gnome, "buffer")[0];
        let mut buffer = sample::buffer(DMA_BUF, 2200, 23_415_900_000_000, 0);
        buffer.datas[0] = DataBlock {
            kind: DMA_BUF,
            flags: 0,
            fd: 31,
            map_offset: 0,
            max_size: 0,
            chunk_offset: 0,
            chunk_size: 14_745_600,
            chunk_stride: 10_240,
            chunk_flags: 0,
        };
        buffer.video_damage = Some(vec![Region {
            x: 0,
            y: 0,
            width: 2560,
            height: 1440,
        }]);
        same(
            &member_to_record(
                &StreamMember::Buffer(buffer),
                87,
                0,
                first.instrument_arrival_ns,
            ),
            first,
        );

        // A memory buffer with the cursor as metadata.
        let kde = include_str!("../../../tests/fixtures/captures/kde-screencast.json");
        let third = &fixture_records(kde, "buffer")[2];
        let with_cursor = BufferSeen {
            datas: vec![DataBlock {
                kind: MEM_FD,
                flags: 9,
                fd: 27,
                map_offset: 0,
                max_size: 8_294_400,
                chunk_offset: 0,
                chunk_size: 8_294_400,
                chunk_stride: 7_680,
                chunk_flags: 0,
            }],
            header: Some(HeaderMeta {
                flags: 0,
                offset: 0,
                pts: 9_126_033_333_000,
                dts_offset: 0,
                seq: 102,
            }),
            video_damage: Some(vec![Region {
                x: 300,
                y: 200,
                width: 800,
                height: 600,
            }]),
            cursor: Some(CursorMeta {
                id: 1,
                flags: 0,
                position: (664, 512),
                hotspot: (4, 4),
                bitmap_offset: 0,
                bitmap: None,
            }),
            ..BufferSeen::default()
        };
        same(
            &member_to_record(
                &StreamMember::Buffer(with_cursor),
                64,
                2,
                third.instrument_arrival_ns,
            ),
            third,
        );
    }

    #[test]
    fn the_fixture_negotiation_is_what_these_builders_write() {
        use crate::dissect::capture::spa_pod::bytes::{
            choice, fraction, id, negotiated_video_format, object, rectangle, words,
        };

        let kde = include_str!("../../../tests/fixtures/captures/kde-screencast.json");
        // A fixed BGRx or BGRA format of 1920x1080 with a frame rate range.
        let format = |param: u32, video: u32, framerate: (u32, u32)| {
            object(
                0x40003,
                param,
                &[
                    (1, 0, id(2)),
                    (2, 0, id(1)),
                    (0x20001, 0, id(video)),
                    (0x20003, 0, rectangle(1920, 1080)),
                    (0x20004, 0, fraction(framerate.0, framerate.1)),
                    (0x20005, 0, choice(1, 11, 8, &words(&[60, 1, 1, 1, 60, 1]))),
                ],
            )
        };

        // The chosen format is the negotiated one, each property a Choice
        // the server fixed, and not the bare object a producer offers.
        let chosen = &fixture_records(kde, "param_changed")[0];
        same(
            &member_to_record(
                &StreamMember::ParamChanged {
                    id: 4,
                    param: Some(negotiated_video_format(
                        8,
                        None,
                        (1920, 1080),
                        (0, 1),
                        [(60, 1), (1, 1), (60, 1)],
                    )),
                },
                64,
                0,
                chosen.instrument_arrival_ns,
            ),
            chosen,
        );
        let gnome = include_str!("../../../tests/fixtures/captures/gnome-screencast.json");
        let with_modifier = &fixture_records(gnome, "param_changed")[0];
        same(
            &member_to_record(
                &StreamMember::ParamChanged {
                    id: 4,
                    param: Some(negotiated_video_format(
                        8,
                        Some(0x0100_0000_0000_0002),
                        (2560, 1440),
                        (0, 1),
                        [(60, 1), (1, 1), (60, 1)],
                    )),
                },
                87,
                0,
                with_modifier.instrument_arrival_ns,
            ),
            with_modifier,
        );

        let offered = fixture_records(kde, "node_param");
        for (index, (theirs, video)) in offered.iter().zip([8u32, 12]).enumerate() {
            same(
                &member_to_record(
                    &StreamMember::NodeParam {
                        id: 3,
                        index: u32::try_from(index).unwrap(),
                        param: format(3, video, (0, 1)),
                    },
                    64,
                    0,
                    theirs.instrument_arrival_ns,
                ),
                theirs,
            );
        }

        let states = fixture_records(kde, "state_changed");
        same(
            &member_to_record(
                &StreamMember::StateChanged {
                    old: "paused".to_owned(),
                    new: "streaming".to_owned(),
                    error: None,
                },
                64,
                0,
                states[2].instrument_arrival_ns,
            ),
            &states[2],
        );
    }

    #[test]
    fn the_fixture_formats_with_modifiers_are_what_these_builders_write() {
        use crate::dissect::capture::spa_pod::bytes::{
            choice, fraction, id, object, rectangle, words,
        };

        // The modifier choice and its flags, as GNOME's DMA-BUF format has.
        let gnome = include_str!("../../../tests/fixtures/captures/gnome-screencast.json");
        let modifiers: Vec<u8> = [0x0100_0000_0000_0002i64, 0, 0x00ff_ffff_ffff_ffff]
            .iter()
            .flat_map(|m| m.to_ne_bytes())
            .collect();
        let listed = vec![0x0100_0000_0000_0002, 0, 0x00ff_ffff_ffff_ffff];
        let with_modifiers = object(
            0x40003,
            3,
            &[
                (1, 0, id(2)),
                (2, 0, id(1)),
                (0x20001, 0, id(8)),
                (0x20002, 8 | 16, choice(3, 5, 8, &modifiers)),
                (0x20003, 0, rectangle(2560, 1440)),
                (0x20004, 0, fraction(0, 1)),
                (0x20005, 0, choice(1, 11, 8, &words(&[60, 1, 1, 1, 240, 1]))),
            ],
        );
        let without = object(
            0x40003,
            3,
            &[
                (1, 0, id(2)),
                (2, 0, id(1)),
                (0x20001, 0, id(8)),
                (0x20003, 0, rectangle(2560, 1440)),
                (0x20004, 0, fraction(0, 1)),
                (0x20005, 0, choice(1, 11, 8, &words(&[60, 1, 1, 1, 240, 1]))),
            ],
        );
        let connect = &fixture_records(gnome, "stream_connect")[0];
        same(
            &member_to_record(
                &StreamMember::Connect {
                    accepted: vec![with_modifiers, without],
                    // The fixture is of a capture that named the three.
                    modifiers: ModifiersOffered {
                        asked: drm_modifier::ModifierChoice::Listed(listed.clone()),
                        by_format: vec![(8, listed)],
                        note: None,
                    },
                },
                87,
                0,
                connect.instrument_arrival_ns,
            ),
            connect,
        );
    }

    const MS: u64 = 1_000_000;

    fn plan(count: Option<u64>, ms: u64) -> HoldPlan {
        HoldPlan {
            count,
            for_: Duration::from_millis(ms),
        }
    }

    #[test]
    fn a_hold_keeps_the_count_asked_for_and_lets_the_rest_go_back_at_once() {
        let mut hold: Hold<u32> = Hold::new(plan(Some(2), 100));
        assert!(hold.wants());
        assert!(!hold.pending() && !hold.due(10_000 * MS));
        // A buffer given back before any is held is not one that came meanwhile.
        hold.returned_at_once();
        hold.keep(1, 87, 10 * MS);
        assert!(hold.pending() && hold.wants());
        hold.keep(2, 87, 30 * MS);
        assert!(!hold.wants());
        hold.returned_at_once();
        hold.returned_at_once();
        // Not due until the time has gone by from the first held, not the last.
        assert!(!hold.due(109 * MS));
        assert!(hold.due(110 * MS));

        let (buffers, seen) = hold.release(115 * MS, RELEASED_WHEN_TIME_WAS_UP).unwrap();
        assert_eq!(buffers, [1, 2]);
        assert_eq!((seen.node_id, seen.arrival_ns), (87, 115 * MS));
        let StreamMember::BuffersReleased(released) = seen.member else {
            panic!("a release is a member of its own");
        };
        assert_eq!(
            released,
            Released {
                held: 2,
                asked: "2".to_owned(),
                hold_for_ms: 100,
                held_for_ns: 105 * MS,
                none_arrived_for_ns: 85 * MS,
                returned_meanwhile: 2,
                why: "hold_time_over",
            }
        );
        // It is given back once, and what comes after it is not held.
        assert!(!hold.pending() && !hold.wants() && !hold.due(1_000 * MS));
        assert!(hold.release(120 * MS, RELEASED_WHEN_READ_ENDED).is_none());
    }

    #[test]
    fn a_hold_of_all_keeps_every_buffer_until_it_is_given_back_and_a_read_that_ends_first_gives_them_back()
     {
        let mut hold: Hold<u32> = Hold::new(plan(None, 2_000));
        for at in 0..50 {
            assert!(hold.wants());
            hold.keep(at, 3, at as u64 * MS);
        }
        assert!(!hold.due(1_000 * MS));
        let (buffers, seen) = hold.release(60 * MS, RELEASED_WHEN_READ_ENDED).unwrap();
        assert_eq!(buffers.len(), 50);
        let StreamMember::BuffersReleased(released) = seen.member else {
            panic!("a release is a member of its own");
        };
        assert_eq!((released.asked.as_str(), released.held), ("all", 50));
        assert_eq!(released.why, "read_ended");
        assert_eq!(released.none_arrived_for_ns, 11 * MS);
        // A hold that kept nothing has nothing to give back and no record.
        let mut empty: Hold<u32> = Hold::new(plan(None, 1));
        assert!(empty.release(5, RELEASED_WHEN_READ_ENDED).is_none());
    }

    #[test]
    fn a_release_is_a_record_of_its_own_and_no_buffer_of_the_stream() {
        let mut held: Hold<u32> = Hold::new(plan(Some(1), 50));
        held.keep(1, 64, 5 * MS);
        let (_, seen) = held.release(60 * MS, RELEASED_WHEN_TIME_WAS_UP).unwrap();
        let record = member_to_record(&seen.member, seen.node_id, 0, seen.arrival_ns);
        assert_eq!(record.member, "buffers_released");
        assert_eq!(record.batch_ref, None);
        assert_eq!(record.resource.as_ref().map(|r| r.id), Some(64));
        let number = |key: &str| record.field(key).and_then(Native::as_u64);
        assert_eq!(number("held"), Some(1));
        assert_eq!(number("held_for_ns"), Some(55 * MS));
        assert_eq!(number("hold_for_ms"), Some(50));
        assert_eq!(record.field("asked").and_then(Native::as_str), Some("1"));
        assert_eq!(
            record.field("why").and_then(Native::as_str),
            Some("hold_time_over")
        );
        // It does not count as a buffer: The numbering of buffers goes on.
        let mut numbering = Numbering::default();
        let records = numbering.records_of(&[
            Seen {
                node_id: 64,
                arrival_ns: 1,
                member: StreamMember::Buffer(sample::buffer(MEM_FD, 1, 5, 1)),
            },
            seen,
            Seen {
                node_id: 64,
                arrival_ns: 99,
                member: StreamMember::Buffer(sample::buffer(MEM_FD, 2, 5, 1)),
            },
        ]);
        let batches: Vec<Option<u64>> = records.iter().map(|r| r.batch_ref).collect();
        assert_eq!(batches, [Some(0), None, Some(1)]);
    }

    #[test]
    fn the_count_to_hold_is_a_number_from_one_or_all() {
        assert_eq!("3".parse::<HoldCount>(), Ok(HoldCount::Some(3)));
        assert_eq!(" ALL ".parse::<HoldCount>(), Ok(HoldCount::All));
        for bad in ["0", "-1", "some", ""] {
            assert!(bad.parse::<HoldCount>().is_err(), "{bad}");
        }
    }
}
