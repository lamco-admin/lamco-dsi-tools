//! A `PipeWire` parameter, as the bytes of its SPA POD, turned into a record
//! value.
//!
//! A POD is SPA's tagged, self-describing value: A size, a type, and a body
//! padded to eight bytes. Formats, buffer requirements and every other stream
//! parameter travel as one. This reads the bytes and keeps what they say: Each
//! identifier is recorded as its raw number, and beside it the name SPA's own
//! headers give that number, when the tables below hold it. A number the
//! tables do not hold is recorded without a name. Nothing is guessed, and
//! bytes that do not parse are recorded as not read, with the reason, in the
//! place of the value.
//!
//! The numbers in the tables are the enumerations of SPA's public headers
//! (`spa/utils/type.h`, `spa/pod/pod.h`, `spa/param/param.h`,
//! `spa/param/format.h`, `spa/param/video/raw.h`, `spa/param/audio/raw.h`,
//! `spa/param/buffers.h`, `spa/buffer/buffer.h`, `spa/buffer/meta.h`), checked
//! against `PipeWire` 1.4.2. They are part of the library's binary interface and only grow.
//!
//! PODs are in the byte order of the machine that wrote them, and a stream's
//! parameters are written and read on one machine.

use crate::record::Native;

/// How deep PODs may nest before the rest is left unread. A format is three
/// deep; this only bounds what malformed bytes can cost.
const DEPTH_LIMIT: u8 = 12;

const TYPE_NONE: u32 = 1;
const TYPE_BOOL: u32 = 2;
pub(crate) const TYPE_ID: u32 = 3;
pub(crate) const TYPE_INT: u32 = 4;
pub(super) const TYPE_LONG: u32 = 5;
const TYPE_FLOAT: u32 = 6;
const TYPE_DOUBLE: u32 = 7;
const TYPE_STRING: u32 = 8;
const TYPE_BYTES: u32 = 9;
pub(super) const TYPE_RECTANGLE: u32 = 10;
pub(super) const TYPE_FRACTION: u32 = 11;
const TYPE_BITMAP: u32 = 12;
const TYPE_ARRAY: u32 = 13;
const TYPE_STRUCT: u32 = 14;
const TYPE_OBJECT: u32 = 15;
const TYPE_FD: u32 = 18;
const TYPE_CHOICE: u32 = 19;
const TYPE_POD: u32 = 20;

/// `enum spa_type`, the basic types.
const POD_TYPES: &[(u32, &str)] = &[
    (TYPE_NONE, "None"),
    (TYPE_BOOL, "Bool"),
    (TYPE_ID, "Id"),
    (TYPE_INT, "Int"),
    (TYPE_LONG, "Long"),
    (TYPE_FLOAT, "Float"),
    (TYPE_DOUBLE, "Double"),
    (TYPE_STRING, "String"),
    (TYPE_BYTES, "Bytes"),
    (TYPE_RECTANGLE, "Rectangle"),
    (TYPE_FRACTION, "Fraction"),
    (TYPE_BITMAP, "Bitmap"),
    (TYPE_ARRAY, "Array"),
    (TYPE_STRUCT, "Struct"),
    (TYPE_OBJECT, "Object"),
    (16, "Sequence"),
    (17, "Pointer"),
    (TYPE_FD, "Fd"),
    (TYPE_CHOICE, "Choice"),
    (TYPE_POD, "Pod"),
];

pub(crate) const OBJECT_FORMAT: u32 = 0x40003;
pub(super) const OBJECT_PARAM_BUFFERS: u32 = 0x40004;
pub(crate) const OBJECT_PARAM_META: u32 = 0x40005;

/// `enum spa_type`, the object types.
const OBJECT_TYPES: &[(u32, &str)] = &[
    (0x40001, "PropInfo"),
    (0x40002, "Props"),
    (OBJECT_FORMAT, "Format"),
    (OBJECT_PARAM_BUFFERS, "ParamBuffers"),
    (OBJECT_PARAM_META, "ParamMeta"),
    (0x40006, "ParamIO"),
    (0x40007, "ParamProfile"),
    (0x40008, "ParamPortConfig"),
    (0x40009, "ParamRoute"),
    (0x4000a, "Profiler"),
    (0x4000b, "ParamLatency"),
    (0x4000c, "ParamProcessLatency"),
    (0x4000d, "ParamTag"),
];

/// `enum spa_param_type`: What a parameter is, and the id of its object.
const PARAM_IDS: &[(u32, &str)] = &[
    (0, "Invalid"),
    (1, "PropInfo"),
    (2, "Props"),
    (3, "EnumFormat"),
    (4, "Format"),
    (5, "Buffers"),
    (6, "Meta"),
    (7, "IO"),
    (8, "EnumProfile"),
    (9, "Profile"),
    (10, "EnumPortConfig"),
    (11, "PortConfig"),
    (12, "EnumRoute"),
    (13, "Route"),
    (14, "Control"),
    (15, "Latency"),
    (16, "ProcessLatency"),
    (17, "Tag"),
];

pub(crate) const FORMAT_MEDIA_TYPE: u32 = 1;
pub(crate) const FORMAT_MEDIA_SUBTYPE: u32 = 2;
pub(super) const FORMAT_VIDEO_FORMAT: u32 = 0x20001;
pub(crate) const FORMAT_AUDIO_FORMAT: u32 = 0x10001;
pub(crate) const FORMAT_AUDIO_RATE: u32 = 0x10003;
pub(crate) const FORMAT_AUDIO_CHANNELS: u32 = 0x10004;
const FORMAT_AUDIO_POSITION: u32 = 0x10005;

/// `enum spa_format`: The keys of a Format object. SPA gives the sample
/// format of audio and the pixel format of video the same name, `format`,
/// under two numbers.
const FORMAT_KEYS: &[(u32, &str)] = &[
    (FORMAT_MEDIA_TYPE, "mediaType"),
    (FORMAT_MEDIA_SUBTYPE, "mediaSubtype"),
    (FORMAT_AUDIO_FORMAT, "format"),
    (0x10002, "flags"),
    (FORMAT_AUDIO_RATE, "rate"),
    (FORMAT_AUDIO_CHANNELS, "channels"),
    (FORMAT_AUDIO_POSITION, "position"),
    (0x10006, "iec958Codec"),
    (0x10007, "bitorder"),
    (0x10008, "interleave"),
    (0x10009, "bitrate"),
    (0x1000a, "blockAlign"),
    (FORMAT_VIDEO_FORMAT, "format"),
    (0x20002, "modifier"),
    (0x20003, "size"),
    (0x20004, "framerate"),
    (0x20005, "maxFramerate"),
    (0x20006, "views"),
    (0x20007, "interlaceMode"),
    (0x20008, "pixelAspectRatio"),
    (0x20009, "multiviewMode"),
    (0x2000a, "multiviewFlags"),
    (0x2000b, "chromaSite"),
    (0x2000c, "colorRange"),
    (0x2000d, "colorMatrix"),
    (0x2000e, "transferFunction"),
    (0x2000f, "colorPrimaries"),
    (0x20010, "profile"),
    (0x20011, "level"),
    (0x20012, "H264_streamFormat"),
    (0x20013, "H264_alignment"),
];

/// `enum spa_param_buffers`.
const BUFFERS_KEYS: &[(u32, &str)] = &[
    (1, "buffers"),
    (2, "blocks"),
    (3, "size"),
    (4, "stride"),
    (5, "align"),
    (6, "dataType"),
    (7, "metaType"),
];

pub(crate) const META_KEY_TYPE: u32 = 1;

/// `enum spa_param_meta`.
const META_KEYS: &[(u32, &str)] = &[(META_KEY_TYPE, "type"), (2, "size")];

/// `enum spa_media_type`.
const MEDIA_TYPES: &[(u32, &str)] = &[
    (0, "unknown"),
    (1, "audio"),
    (2, "video"),
    (3, "image"),
    (4, "binary"),
    (5, "stream"),
    (6, "application"),
];

/// `enum spa_media_subtype`, without the audio codecs.
const MEDIA_SUBTYPES: &[(u32, &str)] = &[
    (0, "unknown"),
    (1, "raw"),
    (2, "dsp"),
    (3, "iec958"),
    (4, "dsd"),
    (0x20001, "h264"),
    (0x20002, "mjpg"),
    (0x20003, "dv"),
    (0x20004, "mpegts"),
    (0x20005, "h263"),
    (0x20006, "mpeg1"),
    (0x20007, "mpeg2"),
    (0x20008, "mpeg4"),
    (0x20009, "xvid"),
    (0x2000a, "vc1"),
    (0x2000b, "vp8"),
    (0x2000c, "vp9"),
    (0x2000d, "bayer"),
    (0x30001, "jpeg"),
];

/// `enum spa_video_format`, in the header's order from zero.
const VIDEO_FORMATS: &[&str] = &[
    "UNKNOWN",
    "ENCODED",
    "I420",
    "YV12",
    "YUY2",
    "UYVY",
    "AYUV",
    "RGBx",
    "BGRx",
    "xRGB",
    "xBGR",
    "RGBA",
    "BGRA",
    "ARGB",
    "ABGR",
    "RGB",
    "BGR",
    "Y41B",
    "Y42B",
    "YVYU",
    "Y444",
    "v210",
    "v216",
    "NV12",
    "NV21",
    "GRAY8",
    "GRAY16_BE",
    "GRAY16_LE",
    "v308",
    "RGB16",
    "BGR16",
    "RGB15",
    "BGR15",
    "UYVP",
    "A420",
    "RGB8P",
    "YUV9",
    "YVU9",
    "IYU1",
    "ARGB64",
    "AYUV64",
    "r210",
    "I420_10BE",
    "I420_10LE",
    "I422_10BE",
    "I422_10LE",
    "Y444_10BE",
    "Y444_10LE",
    "GBR",
    "GBR_10BE",
    "GBR_10LE",
    "NV16",
    "NV24",
    "NV12_64Z32",
    "A420_10BE",
    "A420_10LE",
    "A422_10BE",
    "A422_10LE",
    "A444_10BE",
    "A444_10LE",
    "NV61",
    "P010_10BE",
    "P010_10LE",
    "IYU2",
    "VYUY",
    "GBRA",
    "GBRA_10BE",
    "GBRA_10LE",
    "GBR_12BE",
    "GBR_12LE",
    "GBRA_12BE",
    "GBRA_12LE",
    "I420_12BE",
    "I420_12LE",
    "I422_12BE",
    "I422_12LE",
    "Y444_12BE",
    "Y444_12LE",
    "RGBA_F16",
    "RGBA_F32",
    "xRGB_210LE",
    "xBGR_210LE",
    "RGBx_102LE",
    "BGRx_102LE",
    "ARGB_210LE",
    "ABGR_210LE",
    "RGBA_102LE",
    "BGRA_102LE",
];

/// `enum spa_audio_format`: The interleaved formats from 0x101 and the
/// planar ones from 0x201.
const AUDIO_FORMATS: &[(u32, &str)] = &[
    (0, "UNKNOWN"),
    (1, "ENCODED"),
    (0x101, "S8"),
    (0x102, "U8"),
    (0x103, "S16_LE"),
    (0x104, "S16_BE"),
    (0x105, "U16_LE"),
    (0x106, "U16_BE"),
    (0x107, "S24_32_LE"),
    (0x108, "S24_32_BE"),
    (0x109, "U24_32_LE"),
    (0x10a, "U24_32_BE"),
    (0x10b, "S32_LE"),
    (0x10c, "S32_BE"),
    (0x10d, "U32_LE"),
    (0x10e, "U32_BE"),
    (0x10f, "S24_LE"),
    (0x110, "S24_BE"),
    (0x111, "U24_LE"),
    (0x112, "U24_BE"),
    (0x113, "S20_LE"),
    (0x114, "S20_BE"),
    (0x115, "U20_LE"),
    (0x116, "U20_BE"),
    (0x117, "S18_LE"),
    (0x118, "S18_BE"),
    (0x119, "U18_LE"),
    (0x11a, "U18_BE"),
    (AUDIO_FORMAT_F32_LE, "F32_LE"),
    (0x11c, "F32_BE"),
    (0x11d, "F64_LE"),
    (0x11e, "F64_BE"),
    (0x11f, "ULAW"),
    (0x120, "ALAW"),
    (0x201, "U8P"),
    (0x202, "S16P"),
    (0x203, "S24_32P"),
    (0x204, "S32P"),
    (0x205, "S24P"),
    (0x206, "F32P"),
    (0x207, "F64P"),
    (0x208, "S8P"),
];

/// `SPA_AUDIO_FORMAT_F32_LE`: 32-bit float samples, little-endian, the
/// channels interleaved.
pub(crate) const AUDIO_FORMAT_F32_LE: u32 = 0x11b;

/// `enum spa_audio_channel`, up to the last position with a name of its own.
/// The auxiliary channels, from 0x1000, are left as their numbers.
const AUDIO_CHANNELS: &[(u32, &str)] = &[
    (0, "UNKNOWN"),
    (1, "NA"),
    (AUDIO_CHANNEL_MONO, "MONO"),
    (3, "FL"),
    (4, "FR"),
    (5, "FC"),
    (6, "LFE"),
    (7, "SL"),
    (8, "SR"),
    (9, "FLC"),
    (10, "FRC"),
    (11, "RC"),
    (12, "RL"),
    (13, "RR"),
    (14, "TC"),
    (15, "TFL"),
    (16, "TFC"),
    (17, "TFR"),
    (18, "TRL"),
    (19, "TRC"),
    (20, "TRR"),
    (21, "RLC"),
    (22, "RRC"),
    (23, "FLW"),
    (24, "FRW"),
    (25, "LFE2"),
    (26, "FLH"),
    (27, "FCH"),
    (28, "FRH"),
    (29, "TFLC"),
    (30, "TFRC"),
    (31, "TSL"),
    (32, "TSR"),
    (33, "LLFE"),
    (34, "RLFE"),
    (35, "BC"),
    (36, "BLC"),
    (37, "BRC"),
];

/// `SPA_AUDIO_CHANNEL_MONO`.
pub(crate) const AUDIO_CHANNEL_MONO: u32 = 2;

/// `enum spa_choice_type`.
const CHOICE_TYPES: &[(u32, &str)] = &[
    (0, "None"),
    (1, "Range"),
    (2, "Step"),
    (3, "Enum"),
    (4, "Flags"),
];

/// The `SPA_POD_PROP_FLAG_` bits of an object's property.
const PROP_FLAGS: &[(u32, &str)] = &[
    (1, "READONLY"),
    (1 << 1, "HARDWARE"),
    (1 << 2, "HINT_DICT"),
    (1 << 3, "MANDATORY"),
    (1 << 4, "DONT_FIXATE"),
];

/// `enum spa_data_type`: What a buffer's data block is.
pub(crate) const DATA_TYPES: &[(u32, &str)] = &[
    (0, "Invalid"),
    (1, "MemPtr"),
    (2, "MemFd"),
    (3, "DmaBuf"),
    (4, "MemId"),
    (5, "SyncObj"),
];

/// `enum spa_meta_type`: What a buffer's metadata block is.
pub(crate) const META_TYPES: &[(u32, &str)] = &[
    (0, "Invalid"),
    (1, "Header"),
    (2, "VideoCrop"),
    (3, "VideoDamage"),
    (4, "Bitmap"),
    (5, "Cursor"),
    (6, "Control"),
    (7, "Busy"),
    (8, "VideoTransform"),
    (9, "SyncTimeline"),
];

/// `enum spa_meta_videotransform_value`.
pub(crate) const VIDEO_TRANSFORMS: &[(u32, &str)] = &[
    (0, "None"),
    (1, "90"),
    (2, "180"),
    (3, "270"),
    (4, "Flipped"),
    (5, "Flipped90"),
    (6, "Flipped180"),
    (7, "Flipped270"),
];

/// The `SPA_META_HEADER_FLAG_` bits.
pub(crate) const HEADER_FLAGS: &[(u32, &str)] = &[
    (1, "DISCONT"),
    (1 << 1, "CORRUPTED"),
    (1 << 2, "MARKER"),
    (1 << 3, "HEADER"),
    (1 << 4, "GAP"),
    (1 << 5, "DELTA_UNIT"),
];

/// The `SPA_CHUNK_FLAG_` bits.
pub(crate) const CHUNK_FLAGS: &[(u32, &str)] = &[(1, "CORRUPTED"), (1 << 1, "EMPTY")];

/// The `SPA_DATA_FLAG_` bits.
pub(crate) const DATA_FLAGS: &[(u32, &str)] = &[
    (1, "READABLE"),
    (1 << 1, "WRITABLE"),
    (1 << 2, "DYNAMIC"),
    (1 << 3, "MAPPABLE"),
];

fn name_in(table: &[(u32, &'static str)], raw: u32) -> Option<&'static str> {
    table
        .iter()
        .find(|(value, _)| *value == raw)
        .map(|(_, name)| *name)
}

/// The name SPA gives a video format number.
pub(crate) fn video_format_name(raw: u32) -> Option<&'static str> {
    VIDEO_FORMATS.get(usize::try_from(raw).ok()?).copied()
}

/// An `Id` value: The number under `id`, and the name its place in an object
/// gives it, when a table holds it.
fn identifier(raw: u32, name: Option<&str>) -> Native {
    let mut fields = vec![("id".to_owned(), Native::U32(raw))];
    if let Some(name) = name {
        fields.push(("name".to_owned(), Native::Str(name.to_owned())));
    }
    Native::Map(fields)
}

/// The name of a parameter id (`EnumFormat`, `Format`, `Buffers`, ...).
pub(crate) fn param_id(raw: u32) -> Native {
    Native::enumerated(raw, PARAM_IDS)
}

/// What an `Id` value enumerates, which its place in an object decides.
#[derive(Clone, Copy)]
enum IdOf {
    Unknown,
    MediaType,
    MediaSubtype,
    VideoFormat,
    AudioFormat,
    AudioChannel,
    MetaType,
}

impl IdOf {
    fn name(self, raw: u32) -> Option<&'static str> {
        match self {
            Self::Unknown => None,
            Self::MediaType => name_in(MEDIA_TYPES, raw),
            Self::MediaSubtype => name_in(MEDIA_SUBTYPES, raw),
            Self::VideoFormat => video_format_name(raw),
            Self::AudioFormat => name_in(AUDIO_FORMATS, raw),
            Self::AudioChannel => name_in(AUDIO_CHANNELS, raw),
            Self::MetaType => name_in(META_TYPES, raw),
        }
    }

    /// What the value of one property of one object type enumerates.
    fn of_property(object_type: u32, key: u32) -> Self {
        match (object_type, key) {
            (OBJECT_FORMAT, FORMAT_MEDIA_TYPE) => Self::MediaType,
            (OBJECT_FORMAT, FORMAT_MEDIA_SUBTYPE) => Self::MediaSubtype,
            (OBJECT_FORMAT, FORMAT_VIDEO_FORMAT) => Self::VideoFormat,
            (OBJECT_FORMAT, FORMAT_AUDIO_FORMAT) => Self::AudioFormat,
            (OBJECT_FORMAT, FORMAT_AUDIO_POSITION) => Self::AudioChannel,
            (OBJECT_PARAM_META, META_KEY_TYPE) => Self::MetaType,
            _ => Self::Unknown,
        }
    }
}

/// A property's key, named from the table of its object's type. The keys of
/// an object type no table covers are kept raw.
fn key_of(object_type: u32, key: u32) -> Native {
    let table = match object_type {
        OBJECT_FORMAT => FORMAT_KEYS,
        OBJECT_PARAM_BUFFERS => BUFFERS_KEYS,
        OBJECT_PARAM_META => META_KEYS,
        _ => &[],
    };
    Native::enumerated(key, table)
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let field = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_ne_bytes(field.try_into().ok()?))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    let field = bytes.get(at..at.checked_add(8)?)?;
    Some(u64::from_ne_bytes(field.try_into().ok()?))
}

/// The next multiple of eight: Every POD is padded to one.
fn padded(len: usize) -> usize {
    len.saturating_add(7) & !7
}

fn unread(why: impl Into<String>) -> Native {
    Native::not_read(why)
}

/// One POD at the start of `bytes`: Its type, its body, and how many bytes it
/// takes up with its padding.
fn pod_at(bytes: &[u8]) -> Result<(u32, &[u8], usize), String> {
    let (Some(size), Some(kind)) = (u32_at(bytes, 0), u32_at(bytes, 4)) else {
        return Err(format!(
            "{} bytes are too few for a POD header, which is 8",
            bytes.len()
        ));
    };
    let size = size as usize;
    let body = bytes.get(8..8usize.saturating_add(size)).ok_or_else(|| {
        format!(
            "the POD says its body is {size} bytes and {} follow its header",
            bytes.len().saturating_sub(8)
        )
    })?;
    Ok((kind, body, 8usize.saturating_add(padded(size))))
}

/// A parameter's bytes as a record value.
pub(crate) fn parse(bytes: &[u8]) -> Native {
    match pod_at(bytes) {
        Ok((kind, body, _)) => value(kind, body, IdOf::Unknown, 0),
        Err(why) => unread(why),
    }
}

/// A fixed-size value of `width` bytes, or why the body does not hold one.
fn fixed(kind: u32, body: &[u8], width: usize) -> Result<&[u8], Native> {
    body.get(..width).ok_or_else(|| {
        unread(format!(
            "a {} needs {width} bytes and its body has {}",
            name_in(POD_TYPES, kind).unwrap_or("value"),
            body.len()
        ))
    })
}

/// The body of one POD of type `kind`.
fn value(kind: u32, body: &[u8], id_of: IdOf, depth: u8) -> Native {
    if depth > DEPTH_LIMIT {
        return unread(format!("nested more than {DEPTH_LIMIT} deep"));
    }
    match kind {
        TYPE_NONE => Native::Null,
        TYPE_ARRAY => array(body, id_of, depth),
        TYPE_STRUCT => Native::List(children(body, depth)),
        TYPE_OBJECT => object(body, depth),
        TYPE_CHOICE => choice(body, id_of, depth),
        TYPE_POD => match pod_at(body) {
            Ok((inner, inner_body, _)) => value(inner, inner_body, id_of, depth + 1),
            Err(why) => unread(why),
        },
        TYPE_STRING => string(body),
        TYPE_BYTES | TYPE_BITMAP => Native::Bytes(body.to_vec()),
        _ => scalar(kind, body, id_of),
    }
}

/// The values whose size their type fixes.
fn scalar(kind: u32, body: &[u8], id_of: IdOf) -> Native {
    let width = match kind {
        TYPE_BOOL | TYPE_ID | TYPE_INT | TYPE_FLOAT => 4,
        TYPE_LONG | TYPE_DOUBLE | TYPE_RECTANGLE | TYPE_FRACTION | TYPE_FD => 8,
        // Sequence, Pointer and anything newer: The type and the bytes are
        // kept, since the bytes alone would not say what they are.
        _ => {
            return Native::Map(vec![
                ("pod_type".to_owned(), Native::enumerated(kind, POD_TYPES)),
                ("bytes".to_owned(), Native::Bytes(body.to_vec())),
            ]);
        }
    };
    let bytes = match fixed(kind, body, width) {
        Ok(bytes) => bytes,
        Err(short) => return short,
    };
    let (low, high) = (u32_at(bytes, 0).unwrap_or(0), u32_at(bytes, 4).unwrap_or(0));
    let wide = u64_at(bytes, 0).unwrap_or(0);
    match kind {
        TYPE_BOOL => Native::Bool(low != 0),
        TYPE_ID => identifier(low, id_of.name(low)),
        TYPE_INT => Native::I32(low.cast_signed()),
        TYPE_FLOAT => Native::F64(f64::from(f32::from_bits(low))),
        TYPE_DOUBLE => Native::F64(f64::from_bits(wide)),
        TYPE_RECTANGLE => Native::Map(vec![
            ("width".to_owned(), Native::U32(low)),
            ("height".to_owned(), Native::U32(high)),
        ]),
        TYPE_FRACTION => Native::Map(vec![
            ("num".to_owned(), Native::U32(low)),
            ("denom".to_owned(), Native::U32(high)),
        ]),
        // Long, and Fd, which is an index into the message's descriptors.
        _ => Native::I64(wide.cast_signed()),
    }
}

/// A string is its bytes up to the terminating zero.
fn string(body: &[u8]) -> Native {
    let text = body.split(|byte| *byte == 0).next().unwrap_or_default();
    Native::Str(String::from_utf8_lossy(text).into_owned())
}

/// PODs laid end to end, each padded to eight bytes: A Struct's body.
fn children(mut rest: &[u8], depth: u8) -> Vec<Native> {
    let mut found = Vec::new();
    while !rest.is_empty() {
        match pod_at(rest) {
            Ok((kind, body, taken)) => {
                found.push(value(kind, body, IdOf::Unknown, depth + 1));
                rest = rest.get(taken..).unwrap_or_default();
            }
            Err(why) => {
                found.push(unread(why));
                break;
            }
        }
    }
    found
}

/// Values of one type and one size laid end to end with no headers: What an
/// Array and a Choice both hold after their child description.
fn elements(body: &[u8], id_of: IdOf, depth: u8) -> Result<Vec<Native>, String> {
    let (Some(child_size), Some(child_type)) = (u32_at(body, 0), u32_at(body, 4)) else {
        return Err("the body is too short to say what its elements are".to_owned());
    };
    let values = body.get(8..).unwrap_or_default();
    if child_size == 0 {
        return Ok(Vec::new());
    }
    Ok(values
        .chunks_exact(child_size as usize)
        .map(|element| value(child_type, element, id_of, depth + 1))
        .collect())
}

fn array(body: &[u8], id_of: IdOf, depth: u8) -> Native {
    match elements(body, id_of, depth) {
        Ok(values) => Native::List(values),
        Err(why) => unread(why),
    }
}

/// A Choice: The kind of choice, and its values. For `None` the first value
/// is the value; for `Range` they are default, minimum and maximum; for
/// `Enum` the default and then each alternative, as SPA lays them out.
fn choice(body: &[u8], id_of: IdOf, depth: u8) -> Native {
    let (Some(kind), Some(flags)) = (u32_at(body, 0), u32_at(body, 4)) else {
        return unread("the body is too short for a Choice");
    };
    let values = match elements(body.get(8..).unwrap_or_default(), id_of, depth) {
        Ok(values) => Native::List(values),
        Err(why) => unread(why),
    };
    Native::Map(vec![
        ("choice".to_owned(), Native::enumerated(kind, CHOICE_TYPES)),
        ("flags".to_owned(), Native::U32(flags)),
        ("values".to_owned(), values),
    ])
}

/// An Object: Its type, its id, and its properties in the order sent, each
/// with its key, its flags and its value.
fn object(body: &[u8], depth: u8) -> Native {
    let (Some(object_type), Some(object_id)) = (u32_at(body, 0), u32_at(body, 4)) else {
        return unread("the body is too short for an Object");
    };
    let mut properties = Vec::new();
    let mut rest = body.get(8..).unwrap_or_default();
    while !rest.is_empty() {
        let (Some(key), Some(flags)) = (u32_at(rest, 0), u32_at(rest, 4)) else {
            properties.push(unread("a property is cut off before its value"));
            break;
        };
        let (found, taken) = match pod_at(rest.get(8..).unwrap_or_default()) {
            Ok((kind, value_body, taken)) => (
                value(
                    kind,
                    value_body,
                    IdOf::of_property(object_type, key),
                    depth + 1,
                ),
                taken,
            ),
            Err(why) => (unread(why), rest.len()),
        };
        properties.push(Native::Map(vec![
            ("key".to_owned(), key_of(object_type, key)),
            ("flags".to_owned(), Native::bitmask(flags, PROP_FLAGS)),
            ("value".to_owned(), found),
        ]));
        rest = rest.get(8usize.saturating_add(taken)..).unwrap_or_default();
    }
    Native::Map(vec![
        (
            "object_type".to_owned(),
            Native::enumerated(object_type, OBJECT_TYPES),
        ),
        // For the parameter objects a stream exchanges, the id is the
        // parameter id the object was sent as.
        ("object_id".to_owned(), param_id(object_id)),
        ("properties".to_owned(), Native::List(properties)),
    ])
}

/// Builders for POD bytes: For the parameters the instrument sends on a
/// stream, and for the tests of whatever reads the parsed value.
#[cfg(any(test, feature = "pipewire"))]
pub(crate) mod bytes {
    use super::{TYPE_CHOICE, TYPE_FRACTION, TYPE_ID, TYPE_INT, TYPE_OBJECT, padded};

    /// A POD: header, body, padding.
    pub(crate) fn pod(kind: u32, body: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + padded(body.len()));
        // A parameter is tens of bytes; the size field is 32 bits wide.
        out.extend((body.len() as u32).to_ne_bytes());
        out.extend(kind.to_ne_bytes());
        out.extend(body);
        out.resize(8 + padded(body.len()), 0);
        out
    }

    pub(crate) fn words(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_ne_bytes()).collect()
    }

    pub(crate) fn id(raw: u32) -> Vec<u8> {
        pod(TYPE_ID, &raw.to_ne_bytes())
    }

    pub(crate) fn int(value: i32) -> Vec<u8> {
        pod(TYPE_INT, &value.to_ne_bytes())
    }

    #[cfg(test)]
    pub(crate) fn long(value: i64) -> Vec<u8> {
        pod(super::TYPE_LONG, &value.to_ne_bytes())
    }

    #[cfg(test)]
    pub(crate) fn rectangle(width: u32, height: u32) -> Vec<u8> {
        pod(super::TYPE_RECTANGLE, &words(&[width, height]))
    }

    /// An Array of values of one type, each already as bytes of
    /// `child_size`.
    pub(crate) fn array(child_type: u32, child_size: u32, values: &[u8]) -> Vec<u8> {
        let mut body = words(&[child_size, child_type]);
        body.extend(values);
        pod(super::TYPE_ARRAY, &body)
    }

    pub(crate) fn fraction(num: u32, denom: u32) -> Vec<u8> {
        pod(TYPE_FRACTION, &words(&[num, denom]))
    }

    /// A Choice of `kind` over values of one type, each already as bytes of
    /// `child_size`.
    pub(crate) fn choice(kind: u32, child_type: u32, child_size: u32, values: &[u8]) -> Vec<u8> {
        let mut body = words(&[kind, 0, child_size, child_type]);
        body.extend(values);
        pod(TYPE_CHOICE, &body)
    }

    /// An Object of `object_type` sent as parameter `object_id`, with
    /// properties given as (key, flags, value POD).
    pub(crate) fn object(
        object_type: u32,
        object_id: u32,
        properties: &[(u32, u32, Vec<u8>)],
    ) -> Vec<u8> {
        let mut body = words(&[object_type, object_id]);
        for (key, flags, value) in properties {
            body.extend(words(&[*key, *flags]));
            body.extend(value);
        }
        pod(TYPE_OBJECT, &body)
    }

    /// A fixed video format, as a compositor's stream settles on one:
    /// `video/raw`, the format, optionally a modifier, a size and a
    /// frame rate. `param` is the parameter id it is sent as.
    #[cfg(test)]
    pub(crate) fn video_format(
        param: u32,
        format: u32,
        modifier: Option<i64>,
        (width, height): (u32, u32),
        (num, denom): (u32, u32),
    ) -> Vec<u8> {
        let mut properties = vec![
            (super::FORMAT_MEDIA_TYPE, 0, id(2)),
            (super::FORMAT_MEDIA_SUBTYPE, 0, id(1)),
            (super::FORMAT_VIDEO_FORMAT, 0, id(format)),
        ];
        if let Some(modifier) = modifier {
            // MANDATORY, as a producer that hands out DMA-BUFs marks it.
            properties.push((0x20002, 1 << 3, long(modifier)));
        }
        properties.push((0x20003, 0, rectangle(width, height)));
        properties.push((0x20004, 0, fraction(num, denom)));
        object(super::OBJECT_FORMAT, param, &properties)
    }

    /// The Format a stream's consumer is handed once a format is chosen.
    ///
    /// It is not the bare object a producer offers. The server writes it
    /// through `spa_pod_filter`, which makes a Choice of every property both
    /// sides named, and `spa_pod_fixate` then sets each Choice's kind to
    /// `None` and leaves its values where they were: The first is the value.
    /// `max_framerate` is (default, minimum, maximum), the three values the
    /// range it was filtered from leaves behind.
    #[cfg(test)]
    pub(crate) fn negotiated_video_format(
        format: u32,
        modifier: Option<i64>,
        (width, height): (u32, u32),
        (num, denom): (u32, u32),
        max_framerate: [(u32, u32); 3],
    ) -> Vec<u8> {
        const CHOICE_NONE: u32 = 0;
        let fixed_id = |raw: u32| choice(CHOICE_NONE, TYPE_ID, 4, &words(&[raw]));
        let mut properties = vec![
            (super::FORMAT_MEDIA_TYPE, 0, fixed_id(2)),
            (super::FORMAT_MEDIA_SUBTYPE, 0, fixed_id(1)),
            (super::FORMAT_VIDEO_FORMAT, 0, fixed_id(format)),
        ];
        if let Some(modifier) = modifier {
            properties.push((
                0x20002,
                1 << 3,
                choice(CHOICE_NONE, super::TYPE_LONG, 8, &modifier.to_ne_bytes()),
            ));
        }
        properties.push((
            0x20003,
            0,
            choice(
                CHOICE_NONE,
                super::TYPE_RECTANGLE,
                8,
                &words(&[width, height]),
            ),
        ));
        properties.push((
            0x20004,
            0,
            choice(CHOICE_NONE, TYPE_FRACTION, 8, &words(&[num, denom])),
        ));
        let rates: Vec<u32> = max_framerate
            .iter()
            .flat_map(|(num, denom)| [*num, *denom])
            .collect();
        properties.push((
            0x20005,
            0,
            choice(CHOICE_NONE, TYPE_FRACTION, 8, &words(&rates)),
        ));
        object(super::OBJECT_FORMAT, 4, &properties)
    }
}

#[cfg(test)]
mod tests {
    use super::bytes::{choice, fraction, id, long, object, pod, rectangle, video_format, words};
    use super::*;

    fn property<'a>(parsed: &'a Native, key: &str) -> &'a Native {
        parsed
            .get("properties")
            .and_then(Native::as_list)
            .unwrap()
            .iter()
            .find(|p| p.at(&["key", "name"]).and_then(Native::as_str) == Some(key))
            .unwrap_or_else(|| panic!("no property named {key}"))
    }

    #[test]
    fn a_fixed_video_format_reads_with_raw_numbers_and_spa_names() {
        // BGRx is 8, with the invalid modifier a producer sends for "implicit".
        let parsed = parse(&video_format(
            4,
            8,
            Some(0x00ff_ffff_ffff_ffff),
            (2560, 1440),
            (0, 1),
        ));

        assert_eq!(
            parsed.at(&["object_type", "raw"]).and_then(Native::as_u64),
            Some(0x40003)
        );
        assert_eq!(
            parsed.at(&["object_type", "name"]).and_then(Native::as_str),
            Some("Format")
        );
        assert_eq!(
            parsed.at(&["object_id", "name"]).and_then(Native::as_str),
            Some("Format")
        );

        let media_type = property(&parsed, "mediaType");
        assert_eq!(
            media_type.at(&["value", "id"]).and_then(Native::as_u64),
            Some(2)
        );
        assert_eq!(
            media_type.at(&["value", "name"]).and_then(Native::as_str),
            Some("video")
        );
        assert_eq!(
            property(&parsed, "mediaSubtype")
                .at(&["value", "name"])
                .and_then(Native::as_str),
            Some("raw")
        );

        let format = property(&parsed, "format");
        assert_eq!(
            format.at(&["key", "raw"]).and_then(Native::as_u64),
            Some(0x20001)
        );
        assert_eq!(
            format.at(&["value", "id"]).and_then(Native::as_u64),
            Some(8)
        );
        assert_eq!(
            format.at(&["value", "name"]).and_then(Native::as_str),
            Some("BGRx")
        );

        let modifier = property(&parsed, "modifier");
        assert!(matches!(
            modifier.get("value"),
            Some(Native::I64(0x00ff_ffff_ffff_ffff))
        ));
        assert_eq!(
            modifier.at(&["flags", "raw"]).and_then(Native::as_u64),
            Some(8)
        );
        assert_eq!(
            modifier.at(&["flags", "names"]).unwrap().to_text(),
            "[MANDATORY]"
        );

        let size = property(&parsed, "size");
        assert_eq!(
            size.at(&["value", "width"]).and_then(Native::as_u64),
            Some(2560)
        );
        assert_eq!(
            size.at(&["value", "height"]).and_then(Native::as_u64),
            Some(1440)
        );
        let framerate = property(&parsed, "framerate");
        assert_eq!(
            framerate.at(&["value", "num"]).and_then(Native::as_u64),
            Some(0)
        );
        assert_eq!(
            framerate.at(&["value", "denom"]).and_then(Native::as_u64),
            Some(1)
        );
    }

    #[test]
    fn an_offered_format_keeps_every_alternative_of_each_choice() {
        // EnumFormat: BGRx or RGBx (Enum repeats the default first), three
        // modifiers, a size range and a frame rate range.
        let formats = choice(3, TYPE_ID, 4, &words(&[8, 8, 7]));
        let modifiers: Vec<u8> = [0x0100_0000_0000_0002i64, 0, 0x00ff_ffff_ffff_ffff]
            .iter()
            .flat_map(|m| m.to_ne_bytes())
            .collect();
        let offered = object(
            OBJECT_FORMAT,
            3,
            &[
                (FORMAT_MEDIA_TYPE, 0, id(2)),
                (FORMAT_MEDIA_SUBTYPE, 0, id(1)),
                (FORMAT_VIDEO_FORMAT, 0, formats),
                (
                    0x20002,
                    (1 << 3) | (1 << 4),
                    choice(3, TYPE_LONG, 8, &modifiers),
                ),
                (
                    0x20003,
                    0,
                    choice(
                        1,
                        TYPE_RECTANGLE,
                        8,
                        &words(&[1920, 1080, 1, 1, 8192, 8192]),
                    ),
                ),
                (
                    0x20005,
                    0,
                    choice(1, TYPE_FRACTION, 8, &words(&[60, 1, 1, 1, 144, 1])),
                ),
            ],
        );
        let parsed = parse(&offered);
        assert_eq!(
            parsed.at(&["object_id", "name"]).and_then(Native::as_str),
            Some("EnumFormat")
        );

        let format = property(&parsed, "format").get("value").unwrap();
        assert_eq!(
            format.at(&["choice", "name"]).and_then(Native::as_str),
            Some("Enum")
        );
        let names: Vec<&str> = format
            .get("values")
            .and_then(Native::as_list)
            .unwrap()
            .iter()
            .filter_map(|v| v.get("name").and_then(Native::as_str))
            .collect();
        assert_eq!(names, ["BGRx", "BGRx", "RGBx"]);

        let modifier = property(&parsed, "modifier");
        assert_eq!(
            modifier.at(&["flags", "names"]).unwrap().to_text(),
            "[MANDATORY, DONT_FIXATE]"
        );
        let values = modifier
            .at(&["value", "values"])
            .and_then(Native::as_list)
            .unwrap();
        assert_eq!(values.len(), 3);
        assert!(matches!(values[0], Native::I64(0x0100_0000_0000_0002)));
        assert!(matches!(values[1], Native::I64(0)));

        let size = property(&parsed, "size").get("value").unwrap();
        assert_eq!(
            size.at(&["choice", "name"]).and_then(Native::as_str),
            Some("Range")
        );
        let sizes = size.get("values").and_then(Native::as_list).unwrap();
        assert_eq!(sizes.len(), 3);
        assert_eq!(sizes[2].get("width").and_then(Native::as_u64), Some(8192));

        let rate = property(&parsed, "maxFramerate").get("value").unwrap();
        let rates = rate.get("values").and_then(Native::as_list).unwrap();
        assert_eq!(rates[2].get("num").and_then(Native::as_u64), Some(144));
    }

    #[test]
    fn a_number_no_table_holds_is_kept_raw_and_given_no_name() {
        // A video format past the end of the table, and a key no header names.
        let parsed = parse(&object(
            OBJECT_FORMAT,
            4,
            &[
                (FORMAT_VIDEO_FORMAT, 0, id(9_999)),
                (0x2_0f00, 1 << 9, id(3)),
            ],
        ));
        let properties = parsed.get("properties").and_then(Native::as_list).unwrap();
        assert_eq!(
            properties[0].at(&["value", "id"]).and_then(Native::as_u64),
            Some(9_999)
        );
        assert!(properties[0].at(&["value", "name"]).is_none());
        assert_eq!(
            properties[1].at(&["key", "raw"]).and_then(Native::as_u64),
            Some(0x2_0f00)
        );
        assert!(properties[1].at(&["key", "name"]).is_none());
        // A flag bit with no name is still there to see.
        assert_eq!(
            properties[1]
                .at(&["flags", "unnamed_bits"])
                .and_then(Native::as_u64),
            Some(1 << 9)
        );
        // The same Id outside a Format means nothing this table knows.
        assert!(properties[1].at(&["value", "name"]).is_none());

        let other = parse(&object(0x4_0fff, 77, &[]));
        assert!(other.at(&["object_type", "name"]).is_none());
        assert!(other.at(&["object_id", "name"]).is_none());
    }

    #[test]
    fn each_basic_type_keeps_its_own_width_and_sign() {
        assert!(matches!(parse(&pod(TYPE_NONE, &[])), Native::Null));
        assert!(matches!(
            parse(&pod(TYPE_BOOL, &1u32.to_ne_bytes())),
            Native::Bool(true)
        ));
        assert!(matches!(
            parse(&pod(TYPE_INT, &(-7i32).to_ne_bytes())),
            Native::I32(-7)
        ));
        assert!(matches!(parse(&long(-9)), Native::I64(-9)));
        assert!(matches!(
            parse(&pod(TYPE_FLOAT, &0.5f32.to_ne_bytes())),
            Native::F64(v) if (v - 0.5).abs() < f64::EPSILON
        ));
        assert!(matches!(
            parse(&pod(TYPE_DOUBLE, &0.25f64.to_ne_bytes())),
            Native::F64(v) if (v - 0.25).abs() < f64::EPSILON
        ));
        assert_eq!(
            parse(&pod(TYPE_STRING, b"video/raw\0")).as_str(),
            Some("video/raw")
        );
        assert!(matches!(
            parse(&pod(TYPE_BYTES, &[1, 2, 3])),
            Native::Bytes(bytes) if bytes == [1, 2, 3]
        ));
        assert_eq!(
            parse(&rectangle(3, 4))
                .get("height")
                .and_then(Native::as_u64),
            Some(4)
        );
        assert_eq!(
            parse(&fraction(60, 1)).get("num").and_then(Native::as_u64),
            Some(60)
        );

        // An Array of three Ints, and a Struct of two different PODs.
        let mut ints = words(&[4, TYPE_INT]);
        ints.extend(words(&[10, 20, 30]));
        let array = parse(&pod(TYPE_ARRAY, &ints));
        assert_eq!(array.to_text(), "[10, 20, 30]");

        let mut pair = id(5);
        pair.extend(pod(TYPE_STRING, b"x\0"));
        let list = parse(&pod(TYPE_STRUCT, &pair));
        assert_eq!(list.as_list().unwrap().len(), 2);
        assert_eq!(list.as_list().unwrap()[1].as_str(), Some("x"));

        // A POD inside a POD is the inner value.
        assert!(matches!(parse(&pod(TYPE_POD, &long(6))), Native::I64(6)));
    }

    #[test]
    fn a_type_with_no_reading_keeps_its_number_and_its_bytes() {
        // A Pointer: type, padding, address.
        let parsed = parse(&pod(17, &[9; 16]));
        assert_eq!(
            parsed.at(&["pod_type", "name"]).and_then(Native::as_str),
            Some("Pointer")
        );
        assert!(matches!(parsed.get("bytes"), Some(Native::Bytes(b)) if b.len() == 16));

        let unknown = parse(&pod(0x77, &[1, 2]));
        assert_eq!(
            unknown.at(&["pod_type", "raw"]).and_then(Native::as_u64),
            Some(0x77)
        );
        assert!(unknown.at(&["pod_type", "name"]).is_none());
    }

    #[test]
    fn bytes_that_do_not_parse_are_not_read_with_the_reason_and_never_a_value() {
        assert!(parse(&[]).why_not_read().unwrap().contains("too few"));
        assert!(parse(&[1, 2, 3]).why_not_read().is_some());

        // A header that promises more body than there is.
        let mut cut = words(&[64, TYPE_INT]);
        cut.extend([0; 4]);
        assert!(
            parse(&cut)
                .why_not_read()
                .unwrap()
                .contains("says its body is 64 bytes")
        );

        // An Int whose body is two bytes.
        assert!(
            parse(&pod(TYPE_INT, &[1, 2]))
                .why_not_read()
                .unwrap()
                .contains("needs 4 bytes")
        );

        // An object whose second property is cut off keeps the first.
        let mut whole = object(OBJECT_FORMAT, 4, &[(FORMAT_MEDIA_TYPE, 0, id(2))]);
        let body_len = u32::from_ne_bytes(whole[..4].try_into().unwrap()) + 12;
        whole[..4].copy_from_slice(&body_len.to_ne_bytes());
        whole.extend(words(&[FORMAT_VIDEO_FORMAT, 0, 4]));
        let parsed = parse(&whole);
        let properties = parsed.get("properties").and_then(Native::as_list).unwrap();
        assert_eq!(properties.len(), 2);
        assert_eq!(
            properties[0]
                .at(&["value", "name"])
                .and_then(Native::as_str),
            Some("video")
        );
        assert!(
            properties[1]
                .get("value")
                .and_then(Native::why_not_read)
                .is_some()
        );
    }

    #[test]
    fn nesting_without_end_stops_and_says_so() {
        let mut nested = long(1);
        for _ in 0..40 {
            nested = pod(TYPE_POD, &nested);
        }
        assert!(
            parse(&nested)
                .why_not_read()
                .unwrap()
                .contains("nested more than")
        );
    }

    #[test]
    fn the_tables_agree_with_the_headers_at_the_values_a_screen_cast_uses() {
        assert_eq!(video_format_name(7), Some("RGBx"));
        assert_eq!(video_format_name(8), Some("BGRx"));
        assert_eq!(video_format_name(11), Some("RGBA"));
        assert_eq!(video_format_name(12), Some("BGRA"));
        assert_eq!(video_format_name(23), Some("NV12"));
        assert_eq!(video_format_name(87), Some("BGRA_102LE"));
        assert_eq!(video_format_name(88), None);
        assert_eq!(name_in(DATA_TYPES, 2), Some("MemFd"));
        assert_eq!(name_in(DATA_TYPES, 3), Some("DmaBuf"));
        assert_eq!(name_in(META_TYPES, 3), Some("VideoDamage"));
        assert_eq!(name_in(META_TYPES, 5), Some("Cursor"));
        assert_eq!(name_in(PARAM_IDS, 3), Some("EnumFormat"));
        assert_eq!(name_in(PARAM_IDS, 4), Some("Format"));

        let flags = Native::bitmask(0b1_0001, HEADER_FLAGS);
        assert_eq!(flags.get("names").unwrap().to_text(), "[DISCONT, GAP]");
        assert!(flags.get("unnamed_bits").is_none());

        // A Meta parameter names the metadata type it asks for.
        let meta = parse(&object(OBJECT_PARAM_META, 6, &[(META_KEY_TYPE, 0, id(3))]));
        assert_eq!(
            meta.at(&["object_type", "name"]).and_then(Native::as_str),
            Some("ParamMeta")
        );
        let wanted = property(&meta, "type");
        assert_eq!(
            wanted.at(&["value", "name"]).and_then(Native::as_str),
            Some("VideoDamage")
        );
    }
}
