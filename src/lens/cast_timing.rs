//! Buffer timing of a screen cast, worked out from the `portal-screencast`
//! dissector's records.
//!
//! A screen cast is not a request loop. The compositor sends a buffer when it
//! has one, which on most desktops is when the screen changed, so the series
//! here are of buffers arriving and not of requests being answered. Three
//! things are timed, each on one clock:
//!
//! - Buffer to buffer, by arrival: The interval between successive buffers as
//!   the instrument dequeued them, on the instrument's clock. Gaps are found
//!   in this series.
//! - Buffer to buffer, by `pts`: The interval between the times the producer
//!   stamped successive buffers with, on the producer's clock.
//! - Start to first buffer: From the portal answering `Start` to the first
//!   buffer arriving, both on the instrument's clock.
//!
//! No figure mixes the two clocks. A figure that is derived from another, and
//! not measured, has "estimated" in its name.

use std::collections::BTreeMap;

use serde::Serialize;

use super::intervals::{self, IntervalSeries};
use crate::record::{Native, Record};
use crate::timing::{MeasuredDuration, Stamp};

/// The dissector whose records these are.
pub(crate) const MECHANISM_ID: &str = "portal-screencast";

/// The member that says `Start` answered with no stream, so that no remote
/// was asked for.
pub(crate) const NO_STREAM_MEMBER: &str = "start_listed_no_stream";

/// What the figures are called in `dsitell timing`.
pub(crate) const BUFFER_INTERVAL: &str = "portal_screencast.buffer_interval";
pub(crate) const PTS_INTERVAL: &str = "portal_screencast.pts_interval";
pub(crate) const START_TO_FIRST_BUFFER: &str = "portal_screencast.start_to_first_buffer";
pub(crate) const PTS_TO_ARRIVAL: &str = "portal_screencast.pts_to_arrival";
pub(crate) const ESTIMATED_BUFFER_RATE: &str = "portal_screencast.estimated_buffer_rate";
/// The prefix of the lines for the steps of opening the session.
pub(crate) const OPEN_PREFIX: &str = "portal_screencast.open";

/// `SPA_DATA_DmaBuf`.
const DATA_DMA_BUF: u64 = 3;
/// `SPA_DATA_MemPtr` and `SPA_DATA_MemFd`: Memory the client can map.
const DATA_MEMORY: [u64; 2] = [1, 2];

/// The format a stream settled on, from its `Format` parameter.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct ChosenFormat {
    /// SPA's name for the media subtype (`raw` for unencoded video), absent
    /// when the format names none or the tables hold no name for it.
    pub media_subtype: Option<String>,
    /// SPA's name for the video format, absent when the tables hold none.
    pub format: Option<String>,
    pub format_raw: Option<u64>,
    /// The DRM format modifier, present when the format carries one.
    pub modifier: Option<i64>,
    pub width: Option<u64>,
    pub height: Option<u64>,
    /// The `framerate` property. SPA writes a variable rate as 0/1.
    pub framerate_num: Option<u64>,
    pub framerate_denom: Option<u64>,
    /// The `maxFramerate` property, which is the bound a producer with a
    /// variable rate gives.
    pub max_framerate_num: Option<u64>,
    pub max_framerate_denom: Option<u64>,
}

/// What a capture shows of the DRM format modifiers of a stream: What the
/// instrument offered, what the node listed, and how the modifier came to
/// be fixed. Every modifier is its number in hexadecimal, as the records
/// hold it under `hex`.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub(crate) struct Modifiers {
    /// What the command said to offer: `auto`, `linear`, `all` or `list`.
    /// Absent in a capture of a build from before there was a choice.
    pub asked: Option<String>,
    /// Each modifier offered with a DMA-BUF format, once.
    pub offered: Vec<String>,
    /// Why what was offered is not what was asked for, when the record of
    /// the connection says so.
    pub note: Option<String>,
    /// Each modifier the node's own formats list, once.
    pub listed_by_node: Vec<String>,
    /// How many `Format` parameters with a modifier the stream was handed,
    /// and how many of them had the modifier fixed on one value.
    pub formats_with_modifier: usize,
    pub formats_fixated: usize,
    /// Whether a second `Format` arrived when the modifier was fixed: True
    /// when a `Format` whose modifier was still a choice was followed by one
    /// with the modifier fixed, false when the first already had it fixed,
    /// and absent when no `Format` carried a modifier.
    pub second_format_when_fixated: Option<bool>,
    /// The modifier the last `Format` is fixed on.
    pub chosen: Option<String>,
}

/// How many buffers had their first data block of one type.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct DataTypeCount {
    /// SPA's name for the type, absent when it has none in the tables.
    pub name: Option<String>,
    pub raw: u64,
    pub buffers: usize,
}

/// One data block of a buffer, as the producer laid it out: Its type and the
/// chunk's offset and stride. The chunk's size is left out, since it moves
/// with what the frame holds and not with how the buffer is laid out.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct BlockLayout {
    /// SPA's name for the data type, absent when the tables hold none.
    pub data_type: Option<String>,
    pub data_type_raw: Option<u64>,
    pub chunk_offset: Option<u64>,
    pub chunk_stride: Option<i64>,
}

/// One way the data blocks of a buffer were laid out, and how many of the
/// stream's buffers had it. A DMA-BUF of several planes has a data block for
/// each plane, so the blocks are the planes where every one is a DMA-BUF.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct BufferLayout {
    pub buffers: usize,
    pub data_blocks: usize,
    pub blocks: Vec<BlockLayout>,
}

/// One `Format` the stream was handed, in the order they came: The first
/// is usually the producer's offer with the modifier still a choice, and a
/// later one the same format fixed, or a different format or size when the
/// stream was negotiated again.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct FormatStep {
    /// SPA's name for the pixel format, absent when the tables hold none.
    pub format: Option<String>,
    pub width: Option<u64>,
    pub height: Option<u64>,
    /// The modifier the format is fixed on, in hexadecimal.
    pub modifier: Option<String>,
    /// The format carries a modifier that is still a choice among several.
    pub modifier_open: bool,
}

impl FormatStep {
    fn words(&self) -> String {
        let number = |value: Option<u64>| value.map_or_else(|| "?".to_owned(), |v| v.to_string());
        let modifier = match (&self.modifier, self.modifier_open) {
            (Some(hex), _) => format!(", modifier {hex}"),
            (None, true) => ", modifier still a choice".to_owned(),
            (None, false) => String::new(),
        };
        format!(
            "{} {}x{}{modifier}",
            self.format.as_deref().unwrap_or("(no name)"),
            number(self.width),
            number(self.height)
        )
    }

    /// Whether this step changes the pixel format or the size of the one
    /// before it. A value one of them does not hold (an offer whose size is
    /// still a range) is no change: Fixing a format the stream was offered
    /// is not a negotiation again.
    fn changes(&self, before: &Self) -> bool {
        fn differs<T: PartialEq>(now: Option<&T>, then: Option<&T>) -> bool {
            matches!((now, then), (Some(a), Some(b)) if a != b)
        }
        differs(self.format.as_ref(), before.format.as_ref())
            || differs(self.width.as_ref(), before.width.as_ref())
            || differs(self.height.as_ref(), before.height.as_ref())
    }
}

/// Buffers the consumer held and gave back, as the record of their release
/// says it: What the command asked, what was held and for how long, and what
/// the producer did meanwhile. A producer short of buffers while its consumer
/// holds them may send none, which `none_arrived_for_ns` is the length of.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct BuffersHeld {
    pub held: u64,
    /// The count asked for: A number, or `all`.
    pub asked: String,
    pub hold_for_ms: u64,
    pub held_for_ns: u64,
    pub none_arrived_for_ns: u64,
    pub returned_meanwhile: u64,
    /// `hold_time_over` or `read_ended`.
    pub why: String,
}

/// What a run negotiated and was given, as fields a script can read without
/// walking the typed trees the records hold. Each is read from a record and
/// none is a verdict. The DRM code of the pixel format is the one SPA's
/// format has in DRM's table, said as derived, and is absent for a format the
/// table below does not hold.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub(crate) struct Negotiation {
    /// SPA's name for the pixel format the last `Format` settled on.
    pub spa_format: Option<String>,
    /// The DRM fourcc of that format (`XR24`) and its name in DRM's table.
    pub drm_fourcc: Option<String>,
    pub drm_format: Option<String>,
    /// The DRM format modifier the format is fixed on, in hexadecimal, and
    /// the name DRM's table gives it when it has one. Absent for a format
    /// with no modifier.
    pub modifier: Option<String>,
    pub modifier_name: Option<String>,
    /// The data type of every buffer's first data block, when they are all
    /// one, and `mixed` when they are not.
    pub buffer_kind: Option<String>,
    /// Every data type seen in any data block of any buffer.
    pub data_types: Vec<String>,
    /// How many data blocks the buffers had, each count once, ascending.
    pub data_blocks_per_buffer: Vec<usize>,
    /// The planes of a buffer: Its data blocks, when every block of every
    /// buffer is a DMA-BUF and all the buffers have as many.
    pub planes: Option<usize>,
    pub layouts: Vec<BufferLayout>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct CastTiming {
    /// How many streams the portal answered `Start` with.
    pub streams_returned: usize,
    /// The node whose buffers are summarized: The one with the most. Absent
    /// when no buffer was recorded.
    pub node_id: Option<u64>,
    /// Why a stream's buffers were not read, when the capture says so.
    pub stream_not_read: Option<String>,
    /// How many formats the node enumerated.
    pub formats_offered: usize,
    pub chosen_format: Option<ChosenFormat>,
    /// The format and the buffers of the run as flat fields. Absent when no
    /// format was chosen and no buffer arrived.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub negotiation: Option<Negotiation>,
    /// Each `Format` the stream was handed, in order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub format_history: Vec<FormatStep>,
    /// How many times a `Format` changed the pixel format or the size from
    /// the one before it.
    pub renegotiations: usize,
    /// Buffers the consumer held and gave back, when it was asked to hold
    /// some.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub held: Vec<BuffersHeld>,
    /// The DRM format modifiers offered, listed and chosen.
    pub modifiers: Modifiers,
    /// Each state the stream entered, in order.
    pub states: Vec<String>,
    pub buffers: usize,
    /// Buffers by the type of their first data block.
    pub data_types: Vec<DataTypeCount>,
    /// The share of buffers whose first data block is a DMA-BUF, from 0 to 1.
    pub dmabuf_share: Option<f64>,
    /// The share whose first data block is memory the client can map
    /// (`MemFd` or `MemPtr`).
    pub memory_share: Option<f64>,
    /// Buffers whose first chunk holds no bytes. A compositor sends one when
    /// only metadata changed, such as the cursor's position.
    pub empty_buffers: usize,
    /// From the portal answering `Start` to the first buffer arriving, in
    /// nanoseconds on the instrument's clock.
    pub start_to_first_buffer_ns: Option<u64>,
    /// The intervals between successive buffers as they arrived, with gaps.
    pub arrival_interval: IntervalSeries,
    /// The intervals between successive `pts` values, on the producer's clock.
    pub pts_interval: IntervalSeries,
    /// One second divided by the median arrival interval. An estimate, and
    /// the rate buffers came at: A compositor sends none while nothing on the
    /// screen changes, so it is not the output's refresh rate.
    pub estimated_buffer_rate_hz: Option<f64>,
    /// Buffers that carry damage metadata. The two means below are over
    /// these, not over every buffer.
    pub buffers_with_damage: usize,
    pub mean_damage_rects: Option<f64>,
    /// Damaged pixels per such buffer, on average. Overlapping rectangles are
    /// counted once each.
    pub mean_damage_area_px: Option<f64>,
    /// Sequence numbers missing between successive buffers, by the header's
    /// `seq`. Absent when fewer than two buffers have a header or the number
    /// never changes, which is a producer that does not count.
    pub sequence_skipped: Option<u64>,
    /// What the buffers say of the cursor, when the session asked for it as
    /// metadata or a buffer carried a cursor block.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<Box<super::cast_cursor::CursorSeen>>,
}

fn own(records: &[Record]) -> impl DoubleEndedIterator<Item = &Record> {
    records.iter().filter(|r| r.mechanism_id == MECHANISM_ID)
}

fn stream_of(record: &Record) -> Option<u64> {
    record.resource.as_ref().map(|resource| resource.id)
}

/// The buffers of the node that has the most, in order, with that node.
fn busiest_buffers(records: &[Record]) -> (Option<u64>, Vec<&Record>) {
    let mut by_node: BTreeMap<u64, Vec<&Record>> = BTreeMap::new();
    for buffer in own(records).filter(|r| r.member == "buffer") {
        by_node
            .entry(stream_of(buffer).unwrap_or(0))
            .or_default()
            .push(buffer);
    }
    // The lowest node wins a tie, so that the choice does not depend on order.
    let busiest = by_node
        .into_iter()
        .max_by(|(a_node, a), (b_node, b)| a.len().cmp(&b.len()).then(b_node.cmp(a_node)));
    match busiest {
        Some((node, buffers)) => (Some(node), buffers),
        None => (None, Vec::new()),
    }
}

/// The node whose buffers a summary of a screen cast is of: The one with
/// the most.
pub(crate) fn busiest_node(records: &[Record]) -> Option<u64> {
    busiest_buffers(records).0
}

fn first_data(buffer: &Record) -> Option<&Native> {
    buffer.field("datas")?.as_list()?.first()
}

/// `SPA_CHOICE_None`: A Choice that holds one value and offers nothing.
const CHOICE_NONE: u64 = 0;

/// The one value a property of a chosen format holds, absent while the
/// property is still a choice among several.
///
/// A stream's format reaches its consumer through SPA's filter, which writes
/// every property that both sides named as a Choice, and fixing the format
/// then turns each into a Choice of kind `None` whose first value is the
/// value. Only a property one side alone named arrives bare. Both are read
/// here; a Choice of any other kind is not a chosen value, and its default is
/// not taken for one.
fn settled(value: &Native) -> Option<&Native> {
    let Some(kind) = value.get("choice") else {
        return Some(value);
    };
    if kind.get("raw").and_then(Native::as_u64) != Some(CHOICE_NONE) {
        return None;
    }
    value.get("values")?.as_list()?.first()
}

/// A property of a parsed Format object, by SPA's name for its key.
fn format_property<'a>(format: &'a Native, key: &str) -> Option<&'a Native> {
    let property = format
        .get("properties")?
        .as_list()?
        .iter()
        .find(|p| p.at(&["key", "name"]).and_then(Native::as_str) == Some(key))?;
    settled(property.get("value")?)
}

fn chosen_format(records: &[Record], node: Option<u64>) -> Option<ChosenFormat> {
    // The last one: A stream renegotiates, and what it ended on is what the
    // buffers after it were.
    let format = own(records)
        .filter(|r| r.member == "param_changed")
        .filter(|r| node.is_none() || stream_of(r) == node)
        .filter(|r| r.payload.at(&["id", "name"]).and_then(Native::as_str) == Some("Format"))
        .filter_map(|r| r.field("param"))
        .rfind(|param| param.get("properties").is_some())?;
    let video = format_property(format, "format");
    let modifier = match format_property(format, "modifier") {
        Some(Native::I64(modifier)) => Some(*modifier),
        _ => None,
    };
    let part = |key: &str, field: &str| {
        format_property(format, key)
            .and_then(|value| value.get(field))
            .and_then(Native::as_u64)
    };
    Some(ChosenFormat {
        media_subtype: format_property(format, "mediaSubtype")
            .and_then(|v| v.get("name"))
            .and_then(Native::as_str)
            .map(str::to_owned),
        format: video
            .and_then(|v| v.get("name"))
            .and_then(Native::as_str)
            .map(str::to_owned),
        format_raw: video.and_then(|v| v.get("id")).and_then(Native::as_u64),
        modifier,
        width: part("size", "width"),
        height: part("size", "height"),
        framerate_num: part("framerate", "num"),
        framerate_denom: part("framerate", "denom"),
        max_framerate_num: part("maxFramerate", "num"),
        max_framerate_denom: part("maxFramerate", "denom"),
    })
}

/// Every `Format` parameter the stream was handed, in order: What each says
/// of the format, the size and the modifier. A parameter of no object (the
/// stream clearing its format) is left out.
fn format_history(records: &[Record], node: Option<u64>) -> Vec<FormatStep> {
    own(records)
        .filter(|r| r.member == "param_changed")
        .filter(|r| node.is_none() || stream_of(r) == node)
        .filter(|r| r.payload.at(&["id", "name"]).and_then(Native::as_str) == Some("Format"))
        .filter_map(|r| r.field("param"))
        .filter(|param| param.get("properties").is_some())
        .map(|format| {
            let part = |key: &str, field: &str| {
                format_property(format, key)
                    .and_then(|value| value.get(field))
                    .and_then(Native::as_u64)
            };
            let carries_modifier = format
                .get("properties")
                .and_then(Native::as_list)
                .unwrap_or_default()
                .iter()
                .any(|p| p.at(&["key", "name"]).and_then(Native::as_str) == Some("modifier"));
            let modifier = match format_property(format, "modifier") {
                Some(Native::I64(modifier)) => Some(format!("{:#x}", modifier.cast_unsigned())),
                _ => None,
            };
            FormatStep {
                format: format_property(format, "format")
                    .and_then(|v| v.get("name"))
                    .and_then(Native::as_str)
                    .map(str::to_owned),
                width: part("size", "width"),
                height: part("size", "height"),
                modifier_open: carries_modifier && modifier.is_none(),
                modifier,
            }
        })
        .collect()
}

/// The buffers held and given back, as each release record says it.
fn buffers_held(records: &[Record], node: Option<u64>) -> Vec<BuffersHeld> {
    own(records)
        .filter(|r| r.member == "buffers_released")
        .filter(|r| node.is_none() || stream_of(r) == node)
        .filter_map(|r| {
            let number = |key: &str| r.field(key).and_then(Native::as_u64);
            Some(BuffersHeld {
                held: number("held")?,
                asked: r.field("asked")?.as_str()?.to_owned(),
                hold_for_ms: number("hold_for_ms")?,
                held_for_ns: number("held_for_ns")?,
                none_arrived_for_ns: number("none_arrived_for_ns")?,
                returned_meanwhile: number("returned_meanwhile")?,
                why: r.field("why")?.as_str()?.to_owned(),
            })
        })
        .collect()
}

/// The `hex` of each described modifier in a list, each once.
fn hex_of(listed: Option<&Native>, into: &mut Vec<String>) {
    for modifier in listed.and_then(Native::as_list).unwrap_or_default() {
        if let Some(hex) = modifier.get("hex").and_then(Native::as_str)
            && !into.iter().any(|known| known == hex)
        {
            into.push(hex.to_owned());
        }
    }
}

/// What the records of one stream say of modifiers. The fields are the ones
/// the dissector writes beside each parsed parameter, so nothing is worked
/// out from a parameter here.
fn modifiers(records: &[Record], node: Option<u64>) -> Modifiers {
    let of_stream = |member: &'static str| {
        own(records)
            .filter(move |r| r.member == member)
            .filter(move |r| node.is_none() || stream_of(r) == node)
    };
    let mut found = Modifiers::default();
    if let Some(offer) = of_stream("stream_connect").find_map(|r| r.field("modifiers")) {
        found.asked = offer
            .get("asked")
            .and_then(Native::as_str)
            .map(str::to_owned);
        found.note = offer
            .get("note")
            .and_then(Native::as_str)
            .map(str::to_owned);
        for format in offer
            .get("offered")
            .and_then(Native::as_list)
            .unwrap_or_default()
        {
            hex_of(format.get("modifiers"), &mut found.offered);
        }
    }
    for param in of_stream("node_param") {
        hex_of(param.field("modifiers"), &mut found.listed_by_node);
    }
    let mut open_before = false;
    for chosen in of_stream("param_changed").filter_map(|r| r.field("modifier")) {
        found.formats_with_modifier += 1;
        if matches!(chosen.get("fixated"), Some(Native::Bool(true))) {
            found.formats_fixated += 1;
            found.second_format_when_fixated.get_or_insert(open_before);
            let mut fixed_on = Vec::new();
            hex_of(chosen.get("values"), &mut fixed_on);
            found.chosen = fixed_on.pop();
        } else {
            open_before = true;
        }
    }
    found
}

/// What the summary says of modifiers, as lines for a person. Nothing for a
/// capture whose records say nothing of them.
#[cfg(feature = "capture")]
pub(crate) fn modifiers_text(found: &Modifiers) -> Vec<String> {
    let listed = |modifiers: &[String]| {
        if modifiers.is_empty() {
            "none".to_owned()
        } else {
            modifiers.join(", ")
        }
    };
    let mut lines = Vec::new();
    if let Some(asked) = &found.asked {
        lines.push(format!(
            "Modifiers offered (--modifiers {asked}): {}{}",
            listed(&found.offered),
            found
                .note
                .as_ref()
                .map_or_else(String::new, |note| format!(". Note: {note}"))
        ));
    }
    // `all` is every modifier the node lists, so a node that lists none is a
    // result and is said, where for another choice it would be noise.
    let asked_all = found.asked.as_deref() == Some("all");
    if !found.listed_by_node.is_empty() || asked_all {
        lines.push(format!(
            "Modifiers the node lists: {}",
            listed(&found.listed_by_node)
        ));
    }
    if asked_all && found.offered.is_empty() {
        lines.push(
            "--modifiers all found no modifier on the node, so no DMA-BUF format was offered and \
             the stream could be of memory only"
                .to_owned(),
        );
    }
    match (found.second_format_when_fixated, &found.chosen) {
        (Some(true), Some(chosen)) => lines.push(format!(
            "Modifier chosen: {chosen}. The format first came with the modifier still a choice, \
             and a second Format arrived when it was fixed ({} Format parameters with a \
             modifier in all)",
            found.formats_with_modifier
        )),
        (Some(false), Some(chosen)) => lines.push(format!(
            "Modifier chosen: {chosen}. The first Format already had it fixed, and no second \
             one arrived for it"
        )),
        _ if found.formats_with_modifier > 0 => lines.push(format!(
            "Modifier: Not fixed on one value in any of the {} Format parameter(s) that carry \
             one",
            found.formats_with_modifier
        )),
        _ => {}
    }
    lines
}

fn data_types(buffers: &[&Record]) -> Vec<DataTypeCount> {
    let mut counts: BTreeMap<u64, DataTypeCount> = BTreeMap::new();
    for kind in buffers.iter().filter_map(|b| first_data(b)?.get("type")) {
        let Some(raw) = kind.get("raw").and_then(Native::as_u64) else {
            continue;
        };
        counts
            .entry(raw)
            .or_insert_with(|| DataTypeCount {
                name: kind.get("name").and_then(Native::as_str).map(str::to_owned),
                raw,
                buffers: 0,
            })
            .buffers += 1;
    }
    counts.into_values().collect()
}

/// An integer of either sign, whatever width it was recorded at.
fn as_i64(value: &Native) -> Option<i64> {
    match value {
        Native::I32(v) => Some(i64::from(*v)),
        Native::I64(v) => Some(*v),
        Native::U32(v) => Some(i64::from(*v)),
        Native::U64(v) => i64::try_from(*v).ok(),
        _ => None,
    }
}

/// The DRM fourcc and the name of its code in DRM's table, for the eight
/// 8-bit RGB pixel formats of SPA's (`enum spa_video_format`, 7 to 14). SPA
/// names the bytes in memory order and DRM the little-endian word, so `BGRx`
/// is `XRGB8888`. A format not here has no DRM code in this report.
fn drm_of(spa_format: u64) -> Option<(&'static str, &'static str)> {
    Some(match spa_format {
        7 => ("XB24", "DRM_FORMAT_XBGR8888"),
        8 => ("XR24", "DRM_FORMAT_XRGB8888"),
        9 => ("BX24", "DRM_FORMAT_BGRX8888"),
        10 => ("RX24", "DRM_FORMAT_RGBX8888"),
        11 => ("AB24", "DRM_FORMAT_ABGR8888"),
        12 => ("AR24", "DRM_FORMAT_ARGB8888"),
        13 => ("BA24", "DRM_FORMAT_BGRA8888"),
        14 => ("RA24", "DRM_FORMAT_RGBA8888"),
        _ => return None,
    })
}

/// The block of a buffer's `datas` list as its layout.
fn block_layout(data: &Native) -> BlockLayout {
    BlockLayout {
        data_type: data
            .at(&["type", "name"])
            .and_then(Native::as_str)
            .map(str::to_owned),
        data_type_raw: data.at(&["type", "raw"]).and_then(Native::as_u64),
        chunk_offset: data.at(&["chunk", "offset"]).and_then(Native::as_u64),
        chunk_stride: data.at(&["chunk", "stride"]).and_then(as_i64),
    }
}

/// What the buffers of a stream say of how they were laid out, and what the
/// last chosen format says of the pixel format and the modifier.
fn negotiation(
    buffers: &[&Record],
    chosen: Option<&ChosenFormat>,
    modifiers: &Modifiers,
) -> Option<Negotiation> {
    if chosen.is_none() && buffers.is_empty() {
        return None;
    }
    let mut found = Negotiation::default();
    if let Some(chosen) = chosen {
        found.spa_format.clone_from(&chosen.format);
        if let Some((fourcc, name)) = chosen.format_raw.and_then(drm_of) {
            found.drm_fourcc = Some(fourcc.to_owned());
            found.drm_format = Some(name.to_owned());
        }
        found.modifier = chosen
            .modifier
            .map(|modifier| format!("{:#x}", modifier.cast_unsigned()));
        found.modifier_name = found
            .modifier
            .as_deref()
            .and_then(|hex| u64::from_str_radix(hex.trim_start_matches("0x"), 16).ok())
            .and_then(|value| match value {
                0 => Some("DRM_FORMAT_MOD_LINEAR"),
                0x00ff_ffff_ffff_ffff => Some("DRM_FORMAT_MOD_INVALID"),
                _ => None,
            })
            .map(str::to_owned);
    }
    // A modifier the format fixes is what the run settled on; one the
    // `Format` still left open is not.
    if found.modifier.is_none() {
        found.modifier.clone_from(&modifiers.chosen);
    }

    let mut first_kinds: Vec<Option<String>> = Vec::new();
    let mut all_dmabuf = !buffers.is_empty();
    for buffer in buffers {
        let blocks: Vec<BlockLayout> = buffer
            .field("datas")
            .and_then(Native::as_list)
            .unwrap_or_default()
            .iter()
            .map(block_layout)
            .collect();
        for block in &blocks {
            let word = block
                .data_type
                .clone()
                .or_else(|| block.data_type_raw.map(|raw| format!("type {raw}")));
            if let Some(word) = word
                && !found.data_types.contains(&word)
            {
                found.data_types.push(word);
            }
        }
        all_dmabuf &= blocks
            .iter()
            .all(|block| block.data_type_raw == Some(DATA_DMA_BUF));
        first_kinds.push(blocks.first().and_then(|block| block.data_type.clone()));
        if !found.data_blocks_per_buffer.contains(&blocks.len()) {
            found.data_blocks_per_buffer.push(blocks.len());
        }
        match found
            .layouts
            .iter_mut()
            .find(|known| known.blocks == blocks)
        {
            Some(known) => known.buffers += 1,
            None => found.layouts.push(BufferLayout {
                buffers: 1,
                data_blocks: blocks.len(),
                blocks,
            }),
        }
    }
    found.data_blocks_per_buffer.sort_unstable();
    if let Some(first) = first_kinds.first() {
        found.buffer_kind = if first_kinds.iter().all(|kind| kind == first) {
            first.clone()
        } else {
            Some("mixed".to_owned())
        };
    }
    if let [only] = found.data_blocks_per_buffer[..]
        && all_dmabuf
        && only > 0
    {
        found.planes = Some(only);
    }
    Some(found)
}

fn region_area(region: &Native) -> u64 {
    let side = |key: &str| region.get(key).and_then(Native::as_u64).unwrap_or(0);
    side("width") * side("height")
}

/// Sequence numbers that went missing: For each step up of more than one,
/// the numbers skipped. Nothing when the producer does not count.
fn sequence_skipped(buffers: &[&Record]) -> Option<u64> {
    let numbers: Vec<u64> = buffers
        .iter()
        .filter_map(|b| b.field("metas")?.at(&["Header", "seq"])?.as_u64())
        .collect();
    if numbers.len() < 2 || numbers.windows(2).all(|pair| pair[0] == pair[1]) {
        return None;
    }
    Some(
        numbers
            .windows(2)
            .filter_map(|pair| pair[1].checked_sub(pair[0]))
            .map(|step| step.saturating_sub(1))
            .sum(),
    )
}

/// The series of one capture's screen cast, as the stamps and spans they are
/// made of. The first two are on the instrument's clock, the third on the
/// producer's.
pub(crate) struct CastSeries<'a> {
    /// When each buffer arrived.
    pub arrival: Vec<&'a Stamp>,
    /// From the portal answering `Start` to the first buffer arriving.
    pub start_to_first_buffer: Option<MeasuredDuration>,
    /// Each buffer's `pts`, as the producer gave it.
    pub pts: Vec<&'a Stamp>,
}

fn series_of<'a>(records: &'a [Record], buffers: &[&'a Record]) -> CastSeries<'a> {
    let arrival: Vec<&Stamp> = buffers.iter().filter_map(|b| b.stamp("observed")).collect();
    let answered = own(records)
        .find(|r| r.member == "portal_start")
        .and_then(|r| r.stamp("phase_end"));
    CastSeries {
        start_to_first_buffer: answered
            .zip(arrival.first())
            .map(|(start, first)| MeasuredDuration::between(start.clone(), (*first).clone())),
        arrival,
        pts: buffers.iter().filter_map(|b| b.stamp("pts")).collect(),
    }
}

/// The member that names the clock the compositor says its presentation
/// times are on, as `wp_presentation`'s `clock_id` event gives it.
pub(crate) const PRESENTATION_CLOCK_MEMBER: &str = "presentation_clock";

/// The POSIX clock id the compositor named for its presentation times, as
/// the capture recorded it. Nothing when the capture holds none or holds one
/// that could not be read.
pub(crate) fn presentation_clock_named(records: &[Record]) -> Option<u64> {
    own(records)
        .find(|r| r.member == PRESENTATION_CLOCK_MEMBER)?
        .field("clock_id")?
        .as_u64()
}

/// Each buffer of the busiest node as the producer's `pts` and the
/// instrument's arrival stamp of it: Only a buffer that has both is a pair,
/// so that a producer that stamps some buffers and not others still pairs
/// each time with its own buffer's arrival.
pub(crate) fn pts_and_arrival(records: &[Record]) -> Vec<(&Stamp, &Stamp)> {
    let (_, buffers) = busiest_buffers(records);
    buffers
        .iter()
        .filter_map(|buffer| Some((buffer.stamp("pts")?, buffer.stamp("observed")?)))
        .collect()
}

/// The series of the screen cast in a set of records.
pub(crate) fn series(records: &[Record]) -> CastSeries<'_> {
    let (_, buffers) = busiest_buffers(records);
    series_of(records, &buffers)
}

/// Summarize the screen cast in a set of capture records.
pub(crate) fn summarize(records: &[Record]) -> CastTiming {
    let (node_id, buffers) = busiest_buffers(records);
    let CastSeries {
        arrival,
        start_to_first_buffer,
        pts,
    } = series_of(records, &buffers);
    let arrival_interval = intervals::between_successive(&arrival);

    let kinds = data_types(&buffers);
    let share = |wanted: &[u64]| {
        (!buffers.is_empty()).then(|| {
            let matching: usize = kinds
                .iter()
                .filter(|k| wanted.contains(&k.raw))
                .map(|k| k.buffers)
                .sum();
            matching as f64 / buffers.len() as f64
        })
    };

    let damage: Vec<&[Native]> = buffers
        .iter()
        .filter_map(|b| b.field("metas")?.get("VideoDamage")?.as_list())
        .collect();
    let mean_over_damaged =
        |total: u64| (!damage.is_empty()).then(|| total as f64 / damage.len() as f64);
    let damage_rects: usize = damage.iter().map(|regions| regions.len()).sum();
    let damage_area: u64 = damage
        .iter()
        .flat_map(|regions| regions.iter())
        .map(region_area)
        .sum();

    let chosen = chosen_format(records, node_id);
    let found_modifiers = modifiers(records, node_id);
    let history = format_history(records, node_id);
    let renegotiations = history
        .windows(2)
        .filter(|pair| pair[1].changes(&pair[0]))
        .count();

    CastTiming {
        streams_returned: own(records).filter(|r| r.member == "stream").count(),
        node_id,
        stream_not_read: own(records)
            .filter(|r| r.member == "pipewire_stream")
            .find_map(|r| r.field("buffers")?.why_not_read())
            .map(str::to_owned),
        formats_offered: own(records)
            .filter(|r| r.member == "node_param")
            .filter(|r| {
                r.payload.at(&["id", "name"]).and_then(Native::as_str) == Some("EnumFormat")
            })
            .count(),
        negotiation: negotiation(&buffers, chosen.as_ref(), &found_modifiers),
        format_history: history,
        renegotiations,
        held: buffers_held(records, node_id),
        chosen_format: chosen,
        modifiers: found_modifiers,
        states: own(records)
            .filter(|r| r.member == "state_changed")
            .filter_map(|r| r.field("new")?.as_str())
            .map(str::to_owned)
            .collect(),
        buffers: buffers.len(),
        dmabuf_share: share(&[DATA_DMA_BUF]),
        memory_share: share(&DATA_MEMORY),
        data_types: kinds,
        empty_buffers: buffers
            .iter()
            .filter(|b| {
                first_data(b)
                    .and_then(|data| data.at(&["chunk", "size"]))
                    .and_then(Native::as_u64)
                    == Some(0)
            })
            .count(),
        start_to_first_buffer_ns: start_to_first_buffer
            .as_ref()
            .and_then(MeasuredDuration::elapsed_ns),
        estimated_buffer_rate_hz: arrival_interval.estimated_rate_hz(),
        arrival_interval,
        pts_interval: intervals::between_successive(&pts),
        buffers_with_damage: damage.len(),
        mean_damage_rects: mean_over_damaged(damage_rects as u64),
        mean_damage_area_px: mean_over_damaged(damage_area),
        sequence_skipped: sequence_skipped(&buffers),
        cursor: super::cast_cursor::read(records).map(Box::new),
    }
}

/// The most layouts of a buffer's data blocks a text report lists; the JSON
/// report lists every one.
const MOST_LAYOUTS_SHOWN: usize = 4;

/// What the run negotiated and the buffers' layout, as lines for a person.
pub(crate) fn negotiation_text(found: &Negotiation) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(format) = &found.spa_format {
        let drm = match (&found.drm_fourcc, &found.drm_format) {
            (Some(fourcc), Some(name)) => format!(" (DRM {fourcc}, {name})"),
            _ => String::new(),
        };
        let modifier = match (&found.modifier, &found.modifier_name) {
            (Some(hex), Some(name)) => format!(", modifier {hex} ({name})"),
            (Some(hex), None) => format!(", modifier {hex}"),
            _ => ", no modifier fixed".to_owned(),
        };
        lines.push(format!("Negotiated: {format}{drm}{modifier}"));
    }
    if let Some(kind) = &found.buffer_kind {
        let blocks = found
            .data_blocks_per_buffer
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join(" or ");
        let planes = found.planes.map_or_else(String::new, |planes| {
            format!(", so {planes} plane(s) of a DMA-BUF")
        });
        lines.push(format!(
            "Buffer data: {kind} first in each buffer (every type seen: {}); {blocks} data \
             block(s) per buffer{planes}",
            found.data_types.join(", ")
        ));
    }
    let block = |block: &BlockLayout| {
        format!(
            "{} offset {} stride {}",
            block.data_type.clone().unwrap_or_else(|| "?".to_owned()),
            block
                .chunk_offset
                .map_or_else(|| "?".to_owned(), |offset| offset.to_string()),
            block
                .chunk_stride
                .map_or_else(|| "?".to_owned(), |stride| stride.to_string())
        )
    };
    for layout in found.layouts.iter().take(MOST_LAYOUTS_SHOWN) {
        lines.push(format!(
            "Buffer layout, {} buffer(s): {}",
            layout.buffers,
            layout
                .blocks
                .iter()
                .map(block)
                .collect::<Vec<_>>()
                .join("; ")
        ));
    }
    if found.layouts.len() > MOST_LAYOUTS_SHOWN {
        lines.push(format!(
            "and {} more layouts, every one in the JSON report",
            found.layouts.len() - MOST_LAYOUTS_SHOWN
        ));
    }
    lines
}

/// The buffers held and given back, as lines for a person.
pub(crate) fn held_text(held: &[BuffersHeld]) -> Vec<String> {
    held.iter()
        .map(|one| {
            format!(
                "Buffers held: {} (asked for {}) were kept {:.1} ms, of the {} ms asked, and \
                 given back when {}; none arrived to be held in the last {:.1} ms before that, \
                 and {} more arrived meanwhile and went back at once",
                one.held,
                one.asked,
                one.held_for_ns as f64 / 1e6,
                one.hold_for_ms,
                if one.why == "read_ended" {
                    "the read ended"
                } else {
                    "the time was up"
                },
                one.none_arrived_for_ns as f64 / 1e6,
                one.returned_meanwhile
            )
        })
        .collect()
}

/// How the stream was negotiated, as lines for a person: Each `Format` it was
/// handed, how many times it was negotiated again, and the states it entered.
pub(crate) fn history_text(timing: &CastTiming) -> Vec<String> {
    history_text_of(
        &timing.format_history,
        timing.renegotiations,
        &timing.states,
    )
}

/// The same from the parts of a summary.
pub(crate) fn history_text_of(
    history: &[FormatStep],
    renegotiations: usize,
    states: &[String],
) -> Vec<String> {
    let mut lines = Vec::new();
    if !history.is_empty() {
        lines.push(format!(
            "Formats the stream was handed: {}; renegotiated {renegotiations} time(s) (a \
             change of pixel format or size)",
            history
                .iter()
                .map(FormatStep::words)
                .collect::<Vec<_>>()
                .join(" -> ")
        ));
    }
    if !states.is_empty() {
        lines.push(format!("Stream states: {}", states.join(", ")));
    }
    lines
}

/// The summary as text for a person.
#[cfg(feature = "capture")]
pub(crate) fn print(timing: &CastTiming) {
    if let Some(node) = timing.node_id {
        println!("Stream: PipeWire node {node}");
    }
    if let Some(format) = &timing.chosen_format {
        let number = |value: Option<u64>| value.map_or_else(|| "?".to_owned(), |v| v.to_string());
        println!(
            "Format chosen: {}{} {}x{}, framerate {}/{}{}{} (of {} the node offered)",
            format
                .media_subtype
                .as_deref()
                .map_or_else(String::new, |subtype| format!("{subtype} ")),
            format
                .format
                .as_deref()
                .unwrap_or("(no name in SPA's table)"),
            number(format.width),
            number(format.height),
            number(format.framerate_num),
            number(format.framerate_denom),
            match (format.max_framerate_num, format.max_framerate_denom) {
                (Some(num), Some(denom)) => format!(", maxFramerate {num}/{denom}"),
                _ => String::new(),
            },
            format
                .modifier
                .map_or_else(String::new, |m| format!(", modifier {m:#x}")),
            timing.formats_offered
        );
    }
    for line in timing.negotiation.iter().flat_map(negotiation_text) {
        println!("{line}");
    }
    for line in modifiers_text(&timing.modifiers) {
        println!("{line}");
    }
    for line in history_text(timing)
        .into_iter()
        .chain(held_text(&timing.held))
    {
        println!("{line}");
    }

    println!("Buffers: {}", timing.buffers);
    for kind in &timing.data_types {
        println!(
            "  {:<10} {}",
            kind.name
                .clone()
                .unwrap_or_else(|| format!("type {}", kind.raw)),
            kind.buffers
        );
    }
    if let (Some(dmabuf), Some(memory)) = (timing.dmabuf_share, timing.memory_share) {
        println!(
            "  DMA-BUF {:.0} %, memory {:.0} % (by each buffer's first data block)",
            dmabuf * 100.0,
            memory * 100.0
        );
    }
    if timing.empty_buffers > 0 {
        println!(
            "  {} of them held no bytes: Metadata only",
            timing.empty_buffers
        );
    }

    match timing.start_to_first_buffer_ns {
        Some(ns) => println!(
            "\nStart answered to first buffer: {:.3} ms",
            ns as f64 / 1e6
        ),
        None => println!("\nStart answered to first buffer: Not computed (no buffer arrived)"),
    }

    println!();
    intervals::print(&timing.arrival_interval, "buffers, by arrival");
    if let Some(rate) = timing.estimated_buffer_rate_hz {
        println!(
            "Estimated buffer rate: {rate:.1} per second (an estimate, computed from the median \
             arrival interval; a compositor sends no buffer while nothing changes, so this is not \
             the output's refresh rate)"
        );
    }
    println!();
    intervals::print(
        &timing.pts_interval,
        "buffers, by the producer's pts (its own clock)",
    );

    match (timing.mean_damage_rects, timing.mean_damage_area_px) {
        (Some(rects), Some(area)) => println!(
            "\nDamage per buffer that carries damage metadata ({} of {}): {rects:.1} rectangles, \
             {area:.0} pixels on average",
            timing.buffers_with_damage, timing.buffers
        ),
        _ => println!("\nDamage: Not computed (no buffer carried damage metadata)"),
    }
    if let Some(skipped) = timing.sequence_skipped {
        println!("Sequence numbers skipped between buffers: {skipped}");
    }
    if let Some(cursor) = &timing.cursor {
        print!("\n{}", super::cast_cursor::to_text(cursor));
    }
}

#[cfg(all(test, feature = "capture"))]
mod tests {
    use super::*;
    use crate::dissect::capture::pipewire_stream::{StreamMember, member_to_record, sample};
    use crate::dissect::capture::spa_pod::bytes::{
        choice, id, negotiated_video_format, object, video_format, words,
    };
    use crate::record::Kind;
    use crate::timing::ClockSource;

    const NODE: u32 = 87;
    const DMA_BUF: u32 = 3;
    const MEM_FD: u32 = 2;
    const MS: u64 = 1_000_000;

    fn buffer(kind: u32, index: u64, arrival_ns: u64, pts: i64) -> Record {
        member_to_record(
            &StreamMember::Buffer(sample::buffer(kind, 100 + index, pts, 500)),
            NODE,
            index,
            arrival_ns,
        )
    }

    /// The portal answering `Start` at `answered_ns`.
    fn start_answered(answered_ns: u64) -> Record {
        let stamp = |role: &str, value_ns: u64| Stamp {
            clock: ClockSource::InstrumentArrival,
            value_ns,
            role: role.to_owned(),
        };
        let mut start = Record::observed_at(
            (MECHANISM_ID, "capture.portal_screencast"),
            "portal_start",
            Kind::Snapshot,
            Native::Map(vec![("awaits_person".to_owned(), Native::Bool(true))]),
            answered_ns,
        );
        start.stamps = vec![
            stamp("phase_start", answered_ns - 3_000 * MS),
            stamp("phase_end", answered_ns),
        ];
        start
    }

    fn negotiation() -> Vec<Record> {
        let member = |member: StreamMember, at: u64| member_to_record(&member, NODE, 0, at);
        vec![
            member(
                StreamMember::NodeParam {
                    id: 3,
                    index: 0,
                    param: video_format(3, 8, Some(0), (2560, 1440), (0, 1)),
                },
                1,
            ),
            member(
                StreamMember::NodeParam {
                    id: 3,
                    index: 1,
                    param: video_format(3, 12, None, (2560, 1440), (0, 1)),
                },
                2,
            ),
            member(
                StreamMember::StateChanged {
                    old: "connecting".to_owned(),
                    new: "paused".to_owned(),
                    error: None,
                },
                3,
            ),
            member(
                StreamMember::ParamChanged {
                    id: 4,
                    param: Some(negotiated_video_format(
                        8,
                        Some(0x0100_0000_0000_0002),
                        (2560, 1440),
                        (0, 1),
                        [(60, 1), (1, 1), (60, 1)],
                    )),
                },
                4,
            ),
            member(
                StreamMember::StateChanged {
                    old: "paused".to_owned(),
                    new: "streaming".to_owned(),
                    error: None,
                },
                5,
            ),
        ]
    }

    #[test]
    fn buffers_are_timed_by_arrival_and_by_pts_each_on_its_own_clock() {
        // Arrivals 16 ms apart on the instrument's clock; pts 16.6 ms apart on
        // a clock that started somewhere else entirely.
        let mut records = vec![start_answered(5_000 * MS)];
        records.extend(negotiation());
        for i in 0..5u64 {
            records.push(buffer(
                DMA_BUF,
                i,
                (5_040 + i * 16) * MS,
                i64::try_from(90_000_000 * MS + i * 16_600_000).unwrap(),
            ));
        }
        let timing = summarize(&records);
        assert_eq!(timing.buffers, 5);
        assert_eq!(timing.node_id, Some(87));

        let arrival = timing.arrival_interval.distribution.as_ref().unwrap();
        assert_eq!(
            (arrival.count, arrival.median_ns, arrival.excluded_two_clock),
            (4, 16 * MS, 0)
        );
        let pts = timing.pts_interval.distribution.as_ref().unwrap();
        assert_eq!((pts.count, pts.median_ns), (4, 16_600_000));
        assert!((timing.estimated_buffer_rate_hz.unwrap() - 62.5).abs() < 1e-9);

        // From Start being answered to the first buffer: 40 ms, and the three
        // seconds a person took to answer are not in it.
        assert_eq!(timing.start_to_first_buffer_ns, Some(40 * MS));

        let series = series(&records);
        assert!(
            series
                .arrival
                .iter()
                .all(|s| s.clock == ClockSource::InstrumentArrival)
        );
        assert!(
            series
                .pts
                .iter()
                .all(|s| s.clock == ClockSource::CompositorMonotonic)
        );
    }

    #[test]
    fn a_long_wait_between_buffers_is_a_gap() {
        let arrivals = [10u64, 26, 42, 142, 158, 174].map(|ms| ms * MS);
        let records: Vec<Record> = arrivals
            .iter()
            .zip(0u64..)
            .map(|(&at, i)| buffer(MEM_FD, i, at, 1))
            .collect();
        let timing = summarize(&records);
        let gaps = &timing.arrival_interval.gaps;
        assert_eq!(timing.arrival_interval.gap_threshold_ns, Some(48 * MS));
        assert_eq!(gaps.len(), 1);
        assert_eq!((gaps[0].after_index, gaps[0].interval_ns), (2, 100 * MS));
    }

    #[test]
    fn the_share_of_dma_buf_and_memory_buffers_is_counted_by_first_data_block() {
        let mut records: Vec<Record> = (0..3u64)
            .map(|i| buffer(DMA_BUF, i, (i + 1) * MS, 1))
            .collect();
        records.push(buffer(MEM_FD, 3, 4 * MS, 1));
        let timing = summarize(&records);

        assert_eq!(
            timing.data_types,
            [
                DataTypeCount {
                    name: Some("MemFd".to_owned()),
                    raw: 2,
                    buffers: 1
                },
                DataTypeCount {
                    name: Some("DmaBuf".to_owned()),
                    raw: 3,
                    buffers: 3
                },
            ]
        );
        assert!((timing.dmabuf_share.unwrap() - 0.75).abs() < f64::EPSILON);
        assert!((timing.memory_share.unwrap() - 0.25).abs() < f64::EPSILON);

        let none = summarize(&[]);
        assert!(none.dmabuf_share.is_none() && none.memory_share.is_none());
    }

    #[test]
    fn damage_is_averaged_over_the_buffers_that_carry_it() {
        let mut with = sample::buffer(DMA_BUF, 1, 1, 200);
        with.video_damage.as_mut().unwrap().push(
            crate::dissect::capture::pipewire_stream::Region {
                x: 5,
                y: 5,
                width: 10,
                height: 30,
            },
        );
        let mut without = sample::buffer(DMA_BUF, 2, 1, 0);
        without.video_damage = None;
        let records = vec![
            member_to_record(&StreamMember::Buffer(with), NODE, 0, MS),
            member_to_record(&StreamMember::Buffer(without), NODE, 1, 2 * MS),
        ];
        let timing = summarize(&records);
        assert_eq!((timing.buffers, timing.buffers_with_damage), (2, 1));
        assert!((timing.mean_damage_rects.unwrap() - 2.0).abs() < f64::EPSILON);
        assert!((timing.mean_damage_area_px.unwrap() - 500.0).abs() < f64::EPSILON);
    }

    #[test]
    fn the_chosen_format_is_the_last_format_parameter_and_offers_are_counted() {
        let mut records = negotiation();
        records.push(buffer(DMA_BUF, 0, 10 * MS, 1));
        let timing = summarize(&records);
        assert_eq!(timing.formats_offered, 2);
        assert_eq!(timing.states, ["paused", "streaming"]);
        assert_eq!(
            timing.chosen_format,
            Some(ChosenFormat {
                media_subtype: Some("raw".to_owned()),
                format: Some("BGRx".to_owned()),
                format_raw: Some(8),
                modifier: Some(0x0100_0000_0000_0002),
                width: Some(2560),
                height: Some(1440),
                framerate_num: Some(0),
                framerate_denom: Some(1),
                max_framerate_num: Some(60),
                max_framerate_denom: Some(1),
            })
        );

        // A later renegotiation replaces it; a cleared parameter does not.
        // This one is the bare object, which a property only one side named
        // arrives as, and reads the same.
        records.push(member_to_record(
            &StreamMember::ParamChanged {
                id: 4,
                param: Some(video_format(4, 12, None, (1920, 1080), (0, 1))),
            },
            NODE,
            0,
            11 * MS,
        ));
        records.push(member_to_record(
            &StreamMember::ParamChanged { id: 4, param: None },
            NODE,
            0,
            12 * MS,
        ));
        let renegotiated = summarize(&records).chosen_format.unwrap();
        assert_eq!(renegotiated.format.as_deref(), Some("BGRA"));
        assert_eq!(renegotiated.modifier, None);
        assert_eq!(renegotiated.width, Some(1920));
    }

    #[test]
    fn modifiers_are_summed_up_from_what_was_offered_listed_and_fixed() {
        use crate::dissect::capture::drm_modifier::ModifierChoice;
        use crate::dissect::capture::stream_offer;

        let (tiled, hex) = (0x0100_0000_0000_0009u64, "0x100000000000009");
        let node_formats = [
            stream_offer::video_format(8, &[tiled, 0]),
            stream_offer::video_format(8, &[]),
        ];
        let offer = stream_offer::offer(
            &crate::dissect::capture::pixel_formats::PIXEL_FORMATS,
            &ModifierChoice::All,
            false,
            Some(&node_formats),
        );
        let member = |member: StreamMember, at: u64| member_to_record(&member, NODE, 0, at);
        let format = |param: Vec<u8>, at: u64| {
            member(
                StreamMember::ParamChanged {
                    id: 4,
                    param: Some(param),
                },
                at,
            )
        };
        let fixed = || {
            negotiated_video_format(
                8,
                Some(tiled.cast_signed()),
                (2560, 1440),
                (0, 1),
                [(60, 1), (1, 1), (60, 1)],
            )
        };
        let mut records: Vec<Record> = node_formats
            .iter()
            .zip(0u32..)
            .map(|(param, index)| {
                member(
                    StreamMember::NodeParam {
                        id: 3,
                        index,
                        param: param.clone(),
                    },
                    u64::from(index) + 1,
                )
            })
            .collect();
        records.push(member(
            StreamMember::Connect {
                accepted: offer.formats.clone(),
                modifiers: offer.modifiers.clone(),
            },
            3,
        ));
        // The format first comes with the modifier still a choice, and again
        // when the producer has fixed it.
        records.push(format(stream_offer::video_format(8, &[tiled, 0]), 4));
        records.push(format(fixed(), 5));

        let found = summarize(&records).modifiers;
        assert_eq!(found.asked.as_deref(), Some("all"));
        assert_eq!(found.offered, [hex, "0x0"]);
        assert_eq!(found.listed_by_node, [hex, "0x0"]);
        assert_eq!(found.note, None);
        assert_eq!((found.formats_with_modifier, found.formats_fixated), (2, 1));
        assert_eq!(found.second_format_when_fixated, Some(true));
        assert_eq!(found.chosen.as_deref(), Some(hex));
        let said = modifiers_text(&found).join("\n");
        assert!(said.contains("Modifiers offered (--modifiers all): 0x100000000000009, 0x0"));
        assert!(
            said.contains("a second Format arrived when it was fixed"),
            "{said}"
        );

        // A producer that fixes the modifier in the first Format.
        records.remove(records.len() - 2);
        let at_once = summarize(&records).modifiers;
        assert_eq!(at_once.second_format_when_fixated, Some(false));
        assert!(
            modifiers_text(&at_once)
                .join("\n")
                .contains("no second one arrived")
        );

        // A capture of a build from before the option says nothing of it.
        let before = summarize(&negotiation_without_the_new_fields()).modifiers;
        assert_eq!(before, Modifiers::default());
        assert_eq!(modifiers_text(&before), Vec::<String>::new());
    }

    #[test]
    fn a_node_that_lists_no_modifier_is_said_when_every_one_was_asked_for() {
        use crate::dissect::capture::drm_modifier::ModifierChoice;
        use crate::dissect::capture::stream_offer;

        let member = |member: StreamMember, at: u64| member_to_record(&member, NODE, 0, at);
        // `all` on a node that lists no modifier says so, with what it meant.
        let memory_only = [stream_offer::video_format(8, &[])];
        let offer = stream_offer::offer(
            &crate::dissect::capture::pixel_formats::PIXEL_FORMATS,
            &ModifierChoice::All,
            false,
            Some(&memory_only),
        );
        let none = vec![
            member(
                StreamMember::NodeParam {
                    id: 3,
                    index: 0,
                    param: memory_only[0].clone(),
                },
                1,
            ),
            member(
                StreamMember::Connect {
                    accepted: offer.formats.clone(),
                    modifiers: offer.modifiers.clone(),
                },
                2,
            ),
        ];
        let found = summarize(&none).modifiers;
        let said = modifiers_text(&found).join("\n");
        assert!(said.contains("Modifiers the node lists: none"), "{said}");
        assert!(
            said.contains("--modifiers all found no modifier on the node"),
            "{said}"
        );
        // Another choice on such a node is not a surprise and is not said.
        let linear = stream_offer::offer(
            &crate::dissect::capture::pixel_formats::PIXEL_FORMATS,
            &ModifierChoice::Linear,
            false,
            Some(&memory_only),
        );
        let quiet = vec![member(
            StreamMember::Connect {
                accepted: linear.formats.clone(),
                modifiers: linear.modifiers.clone(),
            },
            1,
        )];
        let said = modifiers_text(&summarize(&quiet).modifiers).join("\n");
        assert!(!said.contains("the node lists"), "{said}");
    }

    fn fixture_records(text: &str) -> Vec<Record> {
        crate::capture::parse(text, "fixture").unwrap().records
    }

    #[test]
    fn a_dmabuf_run_is_summed_up_as_flat_fields_with_its_format_modifier_and_planes() {
        let records = fixture_records(include_str!(
            "../../tests/fixtures/captures/gnome-screencast.json"
        ));
        let found = summarize(&records).negotiation.unwrap();
        assert_eq!(found.spa_format.as_deref(), Some("BGRx"));
        assert_eq!(found.drm_fourcc.as_deref(), Some("XR24"));
        assert_eq!(found.drm_format.as_deref(), Some("DRM_FORMAT_XRGB8888"));
        assert_eq!(found.modifier.as_deref(), Some("0x100000000000002"));
        assert_eq!(found.buffer_kind.as_deref(), Some("DmaBuf"));
        assert_eq!(found.data_types, ["DmaBuf"]);
        assert_eq!(found.data_blocks_per_buffer, [1]);
        assert_eq!(found.planes, Some(1));
        let [layout] = &found.layouts[..] else {
            panic!("every buffer has the one layout: {:?}", found.layouts);
        };
        assert_eq!(layout.buffers, summarize(&records).buffers);
        assert_eq!(layout.blocks[0].chunk_stride, Some(10240));
        assert_eq!(layout.blocks[0].chunk_offset, Some(0));
        let said = negotiation_text(&found).join("\n");
        assert!(
            said.contains(
                "Negotiated: BGRx (DRM XR24, DRM_FORMAT_XRGB8888), modifier 0x100000000000002"
            ),
            "{said}"
        );
        assert!(
            said.contains("1 data block(s) per buffer, so 1 plane(s) of a DMA-BUF"),
            "{said}"
        );
        assert!(said.contains("DmaBuf offset 0 stride 10240"), "{said}");
    }

    #[test]
    fn a_buffer_of_two_data_blocks_is_two_planes_and_says_each_blocks_stride_and_offset() {
        let mut records = fixture_records(include_str!(
            "../../tests/fixtures/captures/gnome-screencast.json"
        ));
        for record in &mut records {
            let Native::Map(fields) = &mut record.payload else {
                continue;
            };
            if record.member != "buffer" {
                continue;
            }
            for (key, value) in fields.iter_mut() {
                let Native::List(datas) = value else { continue };
                if key != "datas" {
                    continue;
                }
                let mut second = datas[0].clone();
                if let Native::Map(block) = &mut second {
                    for (name, value) in block.iter_mut() {
                        if name == "chunk"
                            && let Native::Map(chunk) = value
                        {
                            for (field, value) in chunk.iter_mut() {
                                match field.as_str() {
                                    "offset" => *value = Native::U32(4096),
                                    "stride" => *value = Native::I32(5120),
                                    _ => {}
                                }
                            }
                        }
                    }
                }
                datas.push(second);
            }
        }
        let found = summarize(&records).negotiation.unwrap();
        assert_eq!(found.data_blocks_per_buffer, [2]);
        assert_eq!(found.planes, Some(2));
        let [layout] = &found.layouts[..] else {
            panic!("{:?}", found.layouts);
        };
        assert_eq!(layout.data_blocks, 2);
        assert_eq!(
            layout
                .blocks
                .iter()
                .map(|block| (block.chunk_offset, block.chunk_stride))
                .collect::<Vec<_>>(),
            [(Some(0), Some(10240)), (Some(4096), Some(5120))]
        );
        let said = negotiation_text(&found).join("\n");
        assert!(
            said.contains("2 data block(s) per buffer, so 2 plane(s)"),
            "{said}"
        );
        assert!(
            said.contains("DmaBuf offset 0 stride 10240; DmaBuf offset 4096 stride 5120"),
            "{said}"
        );
    }

    #[test]
    fn a_run_in_memory_has_a_kind_and_no_planes() {
        let found = summarize(&fixture_records(include_str!(
            "../../tests/fixtures/captures/kde-screencast.json"
        )))
        .negotiation
        .unwrap();
        assert_eq!(found.buffer_kind.as_deref(), Some("MemFd"));
        assert_eq!(found.data_types, ["MemFd"]);
        assert_eq!(found.planes, None);
        let plain = summarize(&[]).negotiation;
        assert_eq!(plain, None);
    }

    #[test]
    fn the_spa_formats_of_eight_bit_rgb_are_mapped_to_their_drm_codes() {
        // Each SPA format names the bytes in memory order, and DRM the
        // little-endian word they make.
        assert_eq!(drm_of(8), Some(("XR24", "DRM_FORMAT_XRGB8888")));
        assert_eq!(drm_of(7), Some(("XB24", "DRM_FORMAT_XBGR8888")));
        assert_eq!(drm_of(12), Some(("AR24", "DRM_FORMAT_ARGB8888")));
        assert_eq!(drm_of(11), Some(("AB24", "DRM_FORMAT_ABGR8888")));
        assert_eq!(drm_of(2), None);
    }

    #[test]
    fn a_format_that_changes_pixel_format_or_size_is_a_renegotiation_and_fixing_the_modifier_is_not()
     {
        use crate::dissect::capture::spa_pod::bytes::negotiated_video_format;

        let tiled = 0x0100_0000_0000_0009u64;
        let member = |member: StreamMember, at: u64| member_to_record(&member, NODE, 0, at);
        let format = |param: Vec<u8>, at: u64| {
            member(
                StreamMember::ParamChanged {
                    id: 4,
                    param: Some(param),
                },
                at,
            )
        };
        let fixed = |pixel_format: u32, size: (u32, u32)| {
            negotiated_video_format(
                pixel_format,
                Some(tiled.cast_signed()),
                size,
                (0, 1),
                [(60, 1), (1, 1), (60, 1)],
            )
        };
        let records = vec![
            // The offer with the modifier still a choice, then the same
            // format fixed, then another size, then another pixel format.
            format(
                crate::dissect::capture::stream_offer::video_format(8, &[tiled, 0]),
                1,
            ),
            format(fixed(8, (2560, 1440)), 2),
            format(fixed(8, (1920, 1080)), 3),
            format(fixed(12, (1920, 1080)), 4),
        ];
        let found = summarize(&records);
        assert_eq!(found.format_history.len(), 4);
        assert!(found.format_history[0].modifier_open);
        assert_eq!(
            found.format_history[1].modifier.as_deref(),
            Some("0x100000000000009")
        );
        assert_eq!(found.format_history[1].width, Some(2560));
        assert_eq!(found.renegotiations, 2);
        let said = history_text(&found).join("\n");
        assert!(said.contains("BGRx 1920x1080"), "{said}");
        assert!(said.contains("renegotiated 2 time(s)"), "{said}");
        assert!(said.contains("modifier still a choice"), "{said}");

        let steady = summarize(&records[..2]);
        assert_eq!(steady.renegotiations, 0);
        assert_eq!(summarize(&[]).format_history, Vec::new());
    }

    /// Stream records as a build wrote them before modifiers were described
    /// beside the parameters.
    fn negotiation_without_the_new_fields() -> Vec<Record> {
        negotiation()
            .into_iter()
            .map(|mut record| {
                if let Native::Map(fields) = &mut record.payload {
                    fields.retain(|(key, _)| key != "modifiers" && key != "modifier");
                }
                record
            })
            .collect()
    }

    #[test]
    fn a_property_that_is_still_a_choice_is_not_read_as_chosen() {
        // An Enum of two video formats: Nothing was fixed, so the default is
        // an offer and not the format of any buffer.
        let open = object(
            0x40003,
            4,
            &[
                (1, 0, choice(0, 3, 4, &words(&[2]))),
                (2, 0, id(1)),
                (0x20001, 0, choice(3, 3, 4, &words(&[8, 8, 12]))),
            ],
        );
        let record = member_to_record(
            &StreamMember::ParamChanged {
                id: 4,
                param: Some(open),
            },
            NODE,
            0,
            MS,
        );
        let chosen = summarize(&[record]).chosen_format.unwrap();
        assert_eq!(chosen.media_subtype.as_deref(), Some("raw"));
        assert_eq!((chosen.format, chosen.format_raw), (None, None));
        assert_eq!(chosen.width, None);
    }

    #[test]
    fn skipped_sequence_numbers_are_counted_only_when_the_producer_counts() {
        let numbered = |seqs: &[u64]| -> Vec<Record> {
            seqs.iter()
                .zip(0u64..)
                .map(|(&seq, i)| {
                    member_to_record(
                        &StreamMember::Buffer(sample::buffer(DMA_BUF, seq, 1, 1)),
                        NODE,
                        i,
                        (i + 1) * MS,
                    )
                })
                .collect()
        };
        assert_eq!(
            summarize(&numbered(&[10, 11, 14, 15, 17])).sequence_skipped,
            Some(3)
        );
        assert_eq!(
            summarize(&numbered(&[10, 11, 12])).sequence_skipped,
            Some(0)
        );
        // A producer that leaves the number at zero is not counting.
        assert_eq!(summarize(&numbered(&[0, 0, 0])).sequence_skipped, None);
        assert_eq!(summarize(&numbered(&[5])).sequence_skipped, None);
    }

    #[test]
    fn a_buffer_with_no_bytes_is_counted_as_empty() {
        let mut empty = sample::buffer(MEM_FD, 1, 1, 0);
        empty.datas[0].chunk_size = 0;
        let records = vec![
            member_to_record(&StreamMember::Buffer(empty), NODE, 0, MS),
            buffer(MEM_FD, 1, 2 * MS, 1),
        ];
        assert_eq!(summarize(&records).empty_buffers, 1);
    }

    #[test]
    fn the_node_with_the_most_buffers_is_the_one_summarized() {
        let other = |index: u64, at: u64| {
            member_to_record(
                &StreamMember::Buffer(sample::buffer(MEM_FD, index, 1, 1)),
                91,
                index,
                at,
            )
        };
        let records = vec![
            other(0, MS),
            buffer(DMA_BUF, 0, 2 * MS, 1),
            buffer(DMA_BUF, 1, 3 * MS, 1),
        ];
        let timing = summarize(&records);
        assert_eq!((timing.node_id, timing.buffers), (Some(87), 2));
        assert!((timing.dmabuf_share.unwrap() - 1.0).abs() < f64::EPSILON);
    }

    #[test]
    fn a_session_whose_stream_was_not_read_gives_no_figure_and_says_why() {
        let unread = Record::observed_at(
            (MECHANISM_ID, "capture.portal_screencast"),
            "pipewire_stream",
            Kind::Snapshot,
            Native::Map(vec![
                ("node_id".to_owned(), Native::U32(NODE)),
                (
                    "buffers".to_owned(),
                    Native::not_read("this build has no PipeWire client"),
                ),
            ]),
            5,
        );
        let timing = summarize(&[start_answered(5_000 * MS), unread]);
        assert_eq!(timing.buffers, 0);
        assert_eq!(timing.node_id, None);
        assert_eq!(
            timing.stream_not_read.as_deref(),
            Some("this build has no PipeWire client")
        );
        assert!(timing.start_to_first_buffer_ns.is_none());
        assert!(timing.arrival_interval.distribution.is_none());
        assert_eq!(timing.arrival_interval.gap_threshold_ns, None);
        assert!(timing.estimated_buffer_rate_hz.is_none());
        assert!(timing.mean_damage_rects.is_none());
    }

    #[test]
    fn another_dissectors_records_are_not_this_streams() {
        let mut foreign = buffer(DMA_BUF, 0, MS, 1);
        foreign.mechanism_id = "ext-image-copy".into();
        assert_eq!(summarize(&[foreign]).buffers, 0);
    }

    #[test]
    fn the_estimate_is_named_as_one_in_the_json() {
        let json = serde_json::to_value(summarize(&[])).unwrap();
        assert!(json.get("estimated_buffer_rate_hz").is_some());
        assert!(json.get("fps").is_none());
        assert!(json["arrival_interval"].get("gap_threshold_ns").is_some());
        assert!(json.get("stream_not_read").is_some());
    }
}
