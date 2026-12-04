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
    if !found.listed_by_node.is_empty() {
        lines.push(format!(
            "Modifiers the node lists: {}",
            listed(&found.listed_by_node)
        ));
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
        chosen_format: chosen_format(records, node_id),
        modifiers: modifiers(records, node_id),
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
    for line in modifiers_text(&timing.modifiers) {
        println!("{line}");
    }
    if !timing.states.is_empty() {
        println!("Stream states: {}", timing.states.join(", "));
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
        let offer = stream_offer::offer(&ModifierChoice::All, false, Some(&node_formats));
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
