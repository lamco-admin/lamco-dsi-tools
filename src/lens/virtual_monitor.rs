//! A virtual monitor asked of the portal: What the portal answered, whether
//! an output appeared for it, how long that took, and whether the output was
//! gone once the session was closed.
//!
//! A screen cast session that names the source type `virtual` asks the
//! desktop to make a monitor for it. Three things in a capture say what
//! became of that. The streams `Start` answered with each carry a source
//! type, when the portal sends one. The watch the dissector runs beside such
//! a session (`output_watch` and the records after it) holds every
//! `wl_output` global that was announced or removed while the session lived.
//! And the buffers say when the stream first delivered.
//!
//! Nothing here decides more than those records hold. A stream whose source
//! type the portal did not send is said to be of a type that is not known,
//! and a watch that could not run says nothing about outputs at all.

#[cfg(any(test, feature = "capture"))]
use std::fmt::Write;

use serde::Serialize;

use crate::lens::cast_timing;
use crate::record::{Native, Record};
use crate::timing::{ClockSource, MeasuredDuration, Stamp};

const MECHANISM: &str = cast_timing::MECHANISM_ID;

/// The names of the figures.
pub(crate) const START_TO_OUTPUT: &str = "portal_screencast.start_answered_to_output_appeared";
pub(crate) const OUTPUT_TO_START: &str = "portal_screencast.output_appeared_to_start_answered";
pub(crate) const CLOSE_TO_REMOVED: &str = "portal_screencast.close_answered_to_output_removed";

const ABOUT_START_TO_OUTPUT: &str = "from the portal answering Start to a new wl_output global \
                                     being announced, for a session that asked for a virtual \
                                     monitor";
const ABOUT_OUTPUT_TO_START: &str = "from a new wl_output global being announced to the portal \
                                     answering Start, where the output was there before the answer";
const ABOUT_CLOSE_TO_REMOVED: &str = "from the session's Close being answered to the removal of a \
                                      wl_output global that appeared during the session";

const VIRTUAL: &str = "virtual";

/// What the streams' source types say of the request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Given {
    /// A stream is of the type `virtual`.
    Virtual,
    /// Every stream says its type, and none is `virtual`.
    AnotherType,
    /// A stream did not say its type, and none says `virtual`.
    NotSaid,
    /// `Start` was not answered with a stream, or was not answered.
    NoStream,
}

/// Whether the outputs were watched while the session lived.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum OutputWatch {
    /// The capture holds no watch.
    Absent,
    /// The watch could not list the outputs, with why.
    NotRead(String),
    /// The watch ran, with this many outputs there before the session.
    Ran { outputs_before: usize },
}

/// One stream of the answer, as far as this lens reads it.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct StreamGiven {
    pub node_id: Option<u64>,
    /// The names of the stream's source type. Absent when the portal sent
    /// none.
    pub source_type: Option<Vec<String>>,
    pub size: Option<(i64, i64)>,
    pub position: Option<(i64, i64)>,
    pub mapping_id: Option<String>,
    pub record: usize,
}

/// One output that appeared while the session lived.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct OutputAppeared {
    pub global: u64,
    pub name: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    /// In millihertz.
    pub refresh_mhz: Option<i64>,
    pub removed: bool,
    /// From `Start` being answered to the output's global being announced.
    /// Absent when the output was there before the answer.
    pub start_answered_to_appeared: Option<MeasuredDuration>,
    /// The other way round, for an output that was there before the answer.
    pub appeared_to_start_answered: Option<MeasuredDuration>,
    /// From the session's `Close` being answered to the global's removal.
    pub close_answered_to_removed: Option<MeasuredDuration>,
    /// The records this rests on.
    pub records: Vec<usize>,
}

/// What a capture shows of a virtual monitor that was asked for.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct VirtualMonitor {
    /// The request named no other source type.
    pub asked_for_nothing_else: bool,
    /// Whether the portal's `AvailableSourceTypes` holds `virtual`. Absent
    /// when the property was not read.
    pub offered: Option<bool>,
    pub streams: Vec<StreamGiven>,
    pub given: Given,
    pub watched: OutputWatch,
    pub appeared: Vec<OutputAppeared>,
    /// Whether the instrument closed the session and the portal answered.
    /// Absent when the watch did not end.
    pub session_closed: Option<bool>,
    /// The outputs that appeared and were still there when the watch stopped
    /// looking, by name, or by global for one that sent no name.
    pub left_behind: Vec<String>,
    /// How long the watch looked for removals after the session was closed.
    pub waited_after_close_ms: Option<u64>,
    pub start_to_first_buffer: Option<MeasuredDuration>,
    /// The request, and the records of the watch.
    pub request_record: usize,
    pub watch_records: Vec<usize>,
}

fn names(value: Option<&Native>) -> Option<Vec<String>> {
    Some(
        value?
            .get("names")?
            .as_list()?
            .iter()
            .filter_map(Native::as_str)
            .map(str::to_owned)
            .collect(),
    )
}

fn whole(value: Option<&Native>) -> Option<i64> {
    match value? {
        Native::I32(v) => Some(i64::from(*v)),
        Native::I64(v) => Some(*v),
        Native::U32(v) => Some(i64::from(*v)),
        Native::U64(v) => i64::try_from(*v).ok(),
        _ => None,
    }
}

fn pair(value: Option<&Native>, keys: (&str, &str)) -> Option<(i64, i64)> {
    let value = value?;
    Some((whole(value.get(keys.0))?, whole(value.get(keys.1))?))
}

fn arrival(record: &Record) -> Stamp {
    Stamp {
        clock: ClockSource::InstrumentArrival,
        value_ns: record.instrument_arrival_ns,
        role: "arrived".to_owned(),
    }
}

/// A span from one stamp to a later one. Nothing when the second is not
/// later: The two then belong to the figure that runs the other way.
fn forward(from: &Stamp, to: &Stamp) -> Option<MeasuredDuration> {
    (to.value_ns >= from.value_ns).then(|| MeasuredDuration::between(from.clone(), to.clone()))
}

fn stream_given(index: usize, record: &Record) -> StreamGiven {
    StreamGiven {
        node_id: record.field("node_id").and_then(Native::as_u64),
        source_type: names(record.field("source_type")),
        size: pair(record.field("size"), ("width", "height")),
        position: pair(record.field("position"), ("x", "y")),
        mapping_id: record
            .field("mapping_id")
            .and_then(Native::as_str)
            .map(str::to_owned),
        record: index,
    }
}

fn given_by(streams: &[StreamGiven]) -> Given {
    let is_virtual = |stream: &StreamGiven| {
        stream
            .source_type
            .as_ref()
            .is_some_and(|names| names.iter().any(|name| name == VIRTUAL))
    };
    if streams.is_empty() {
        Given::NoStream
    } else if streams.iter().any(is_virtual) {
        Given::Virtual
    } else if streams.iter().all(|stream| stream.source_type.is_some()) {
        Given::AnotherType
    } else {
        Given::NotSaid
    }
}

fn listed_names(value: Option<&Native>) -> Vec<String> {
    value
        .and_then(Native::as_list)
        .unwrap_or_default()
        .iter()
        .map(|output| {
            output.get("name").and_then(Native::as_str).map_or_else(
                || {
                    format!(
                        "wl_output global {}",
                        output
                            .get("global")
                            .map_or_else(String::new, Native::to_text)
                    )
                },
                str::to_owned,
            )
        })
        .collect()
}

/// The outputs that appeared while the session lived, each with what its
/// later records say of it and with its times against the two answers.
fn outputs_appeared(
    records: &[Record],
    start_answered: Option<&Stamp>,
    close_answered: Option<&Stamp>,
) -> Vec<OutputAppeared> {
    let own = || {
        records
            .iter()
            .enumerate()
            .filter(|(_, r)| r.mechanism_id == MECHANISM)
    };
    let mut appeared: Vec<OutputAppeared> = Vec::new();
    for (index, record) in own() {
        let Some(global) = record.field("global").and_then(Native::as_u64) else {
            continue;
        };
        match record.member.as_str() {
            "output_appeared" => {
                let at = arrival(record);
                appeared.push(OutputAppeared {
                    global,
                    name: None,
                    width: None,
                    height: None,
                    refresh_mhz: None,
                    removed: false,
                    start_answered_to_appeared: start_answered
                        .and_then(|start| forward(start, &at)),
                    appeared_to_start_answered: start_answered
                        .filter(|start| start.value_ns > at.value_ns)
                        .and_then(|start| forward(&at, start)),
                    close_answered_to_removed: None,
                    records: vec![index],
                });
            }
            "output_described" => {
                // The last output of that global that has not been removed:
                // A global's number can be used again.
                let Some(output) = appeared
                    .iter_mut()
                    .rev()
                    .find(|output| output.global == global && !output.removed)
                else {
                    continue;
                };
                output.records.push(index);
                if let Some(name) = record.field("name").and_then(Native::as_str) {
                    output.name = Some(name.to_owned());
                }
                output.width = whole(record.field("width")).or(output.width);
                output.height = whole(record.field("height")).or(output.height);
                output.refresh_mhz = whole(record.field("refresh")).or(output.refresh_mhz);
            }
            "output_removed" => {
                let Some(output) = appeared
                    .iter_mut()
                    .rev()
                    .find(|output| output.global == global && !output.removed)
                else {
                    continue;
                };
                output.removed = true;
                output.records.push(index);
                output.close_answered_to_removed =
                    close_answered.and_then(|closed| forward(closed, &arrival(record)));
            }
            _ => {}
        }
    }
    appeared
}

/// What a capture shows of a virtual monitor. Nothing when its screen cast
/// session did not ask for one.
pub(crate) fn read(records: &[Record]) -> Option<VirtualMonitor> {
    let own = || {
        records
            .iter()
            .enumerate()
            .filter(|(_, r)| r.mechanism_id == MECHANISM)
    };
    let member = |name: &'static str| own().filter(move |(_, r)| r.member == name);
    let (request_record, request) = member("sources_requested").next()?;
    let asked = names(request.field("types"))?;
    if !asked.iter().any(|name| name == VIRTUAL) {
        return None;
    }

    let streams: Vec<StreamGiven> = member("stream")
        .map(|(index, record)| stream_given(index, record))
        .collect();
    let offered = member("source_types_available")
        .next()
        .and_then(|(_, r)| names(r.field("types")))
        .map(|names| names.iter().any(|name| name == VIRTUAL));

    let begun = member("output_watch").next();
    let watched = match begun {
        None => OutputWatch::Absent,
        Some((_, r)) => match r.field("outputs") {
            Some(outputs) => match outputs.why_not_read() {
                Some(why) => OutputWatch::NotRead(why.to_owned()),
                None => OutputWatch::Ran {
                    outputs_before: outputs.as_list().map_or(0, <[Native]>::len),
                },
            },
            None => OutputWatch::NotRead("the record holds no list of outputs".to_owned()),
        },
    };
    let ended = member("output_watch_end").next();
    let start_answered = member("portal_start")
        .next()
        .and_then(|(_, r)| r.stamp("phase_end").cloned());
    let close_answered = ended.and_then(|(_, r)| r.stamp("session_closed").cloned());

    let appeared = outputs_appeared(records, start_answered.as_ref(), close_answered.as_ref());

    let watch_records = own()
        .filter(|(_, r)| r.member.starts_with("output_"))
        .map(|(index, _)| index)
        .collect();
    Some(VirtualMonitor {
        asked_for_nothing_else: asked.len() == 1,
        offered,
        given: given_by(&streams),
        streams,
        watched,
        appeared,
        session_closed: ended.and_then(|(_, r)| match r.field("session_closed") {
            Some(Native::Bool(closed)) => Some(*closed),
            _ => None,
        }),
        left_behind: ended.map_or_else(Vec::new, |(_, r)| listed_names(r.field("remaining"))),
        waited_after_close_ms: ended
            .and_then(|(_, r)| r.field("waited_after_close_ms"))
            .and_then(Native::as_u64),
        start_to_first_buffer: cast_timing::series(records).start_to_first_buffer,
        request_record,
        watch_records,
    })
}

impl VirtualMonitor {
    /// Whether the records show that a virtual source was asked for and none
    /// was given, with what shows it. A stream that says it is of another
    /// type shows it. So does a stream that says no type, when the outputs
    /// were watched and none appeared.
    pub(crate) fn none_given(&self) -> Option<String> {
        let no_output = matches!(self.watched, OutputWatch::Ran { .. }) && self.appeared.is_empty();
        match self.given {
            Given::AnotherType => Some(format!(
                "the portal answered with {} stream(s), of the source type(s) {}, and none is \
                 `virtual`{}",
                self.streams.len(),
                self.types_named(),
                if no_output {
                    "; no new wl_output appeared while the session lived"
                } else {
                    ""
                }
            )),
            Given::NotSaid if no_output => Some(format!(
                "the portal answered with {} stream(s) and did not say of what source type, and \
                 no new wl_output appeared while the session lived",
                self.streams.len()
            )),
            Given::Virtual | Given::NotSaid | Given::NoStream => None,
        }
    }

    /// Whether an output that appeared during the session was still there
    /// after the session had been closed and the watch had waited.
    pub(crate) fn left_behind_after_close(&self) -> bool {
        self.session_closed == Some(true) && !self.left_behind.is_empty()
    }

    fn types_named(&self) -> String {
        let mut all: Vec<&str> = Vec::new();
        for name in self
            .streams
            .iter()
            .filter_map(|s| s.source_type.as_ref())
            .flatten()
        {
            if !all.contains(&name.as_str()) {
                all.push(name);
            }
        }
        if all.is_empty() {
            "(none named)".to_owned()
        } else {
            all.join(", ")
        }
    }
}

/// The durations of one figure, as they were measured.
#[derive(Debug, Clone)]
pub(crate) struct Series {
    pub name: &'static str,
    pub about: &'static str,
    pub spans: Vec<MeasuredDuration>,
}

/// The figures of a virtual monitor: From `Start` being answered to each
/// output's appearing, the other way round for an output that was there
/// first, and from `Close` being answered to each output's removal.
pub(crate) fn series(records: &[Record]) -> Vec<Series> {
    let Some(seen) = read(records) else {
        return Vec::new();
    };
    let of = |name, about, take: &dyn Fn(&OutputAppeared) -> Option<MeasuredDuration>| Series {
        name,
        about,
        spans: seen.appeared.iter().filter_map(take).collect(),
    };
    vec![
        of(START_TO_OUTPUT, ABOUT_START_TO_OUTPUT, &|output| {
            output.start_answered_to_appeared.clone()
        }),
        of(OUTPUT_TO_START, ABOUT_OUTPUT_TO_START, &|output| {
            output.appeared_to_start_answered.clone()
        }),
        of(CLOSE_TO_REMOVED, ABOUT_CLOSE_TO_REMOVED, &|output| {
            output.close_answered_to_removed.clone()
        }),
    ]
}

#[cfg(any(test, feature = "capture"))]
fn ms(span: Option<&MeasuredDuration>) -> Option<f64> {
    span.and_then(MeasuredDuration::elapsed_ns)
        .map(|ns| ns as f64 / 1e6)
}

#[cfg(any(test, feature = "capture"))]
fn output_line(output: &OutputAppeared) -> String {
    let mut line = format!(
        "  {} (wl_output global {})",
        output.name.as_deref().unwrap_or("(sent no name)"),
        output.global
    );
    if let (Some(width), Some(height)) = (output.width, output.height) {
        let _ = write!(line, ": {width}x{height}");
        if let Some(mhz) = output.refresh_mhz {
            let _ = write!(line, " at {:.3} Hz", mhz as f64 / 1000.0);
        }
    }
    if let Some(took) = ms(output.start_answered_to_appeared.as_ref()) {
        let _ = write!(line, "; appeared {took:.1} ms after Start was answered");
    }
    if let Some(took) = ms(output.appeared_to_start_answered.as_ref()) {
        let _ = write!(line, "; appeared {took:.1} ms before Start was answered");
    }
    match (
        output.removed,
        ms(output.close_answered_to_removed.as_ref()),
    ) {
        (true, Some(took)) => {
            let _ = write!(line, "; removed {took:.1} ms after Close was answered");
        }
        (true, None) => line.push_str("; removed"),
        (false, _) => line.push_str("; not removed while the watch ran"),
    }
    line
}

/// What became of the virtual monitor, as text for a person.
#[cfg(any(test, feature = "capture"))]
pub(crate) fn to_text(seen: &VirtualMonitor) -> String {
    let mut out = String::from("Virtual monitor: Asked for");
    out.push_str(if seen.asked_for_nothing_else {
        ", and no other source type\n"
    } else {
        ", beside other source types\n"
    });
    match seen.offered {
        Some(true) => out.push_str("  The portal lists `virtual` among its source types.\n"),
        Some(false) => {
            out.push_str("  The portal does NOT list `virtual` among its source types.\n");
        }
        None => {}
    }
    match seen.given {
        Given::Virtual => out.push_str("  The portal answered with a stream of type `virtual`.\n"),
        Given::AnotherType => {
            let _ = writeln!(
                out,
                "  The portal answered with stream(s) of type {}, and none of type `virtual`.",
                seen.types_named()
            );
        }
        Given::NotSaid => out
            .push_str("  The portal answered with a stream and did not say of what source type.\n"),
        Given::NoStream => out.push_str("  The portal answered with no stream.\n"),
    }
    for stream in &seen.streams {
        let size = stream
            .size
            .map_or_else(|| "size not sent".to_owned(), |(w, h)| format!("{w}x{h}"));
        let position = stream
            .position
            .map_or_else(String::new, |(x, y)| format!(" at ({x}, {y})"));
        let mapping = stream.mapping_id.as_ref().map_or_else(
            || ", no mapping id".to_owned(),
            |id| format!(", mapping id {id}"),
        );
        let _ = writeln!(
            out,
            "  Stream of node {}: {size}{position}{mapping}",
            stream
                .node_id
                .map_or_else(|| "?".to_owned(), |node| node.to_string())
        );
    }
    match &seen.watched {
        OutputWatch::Absent => out.push_str(
            "  The outputs were not watched in this capture, so whether one appeared is not \
             known.\n",
        ),
        OutputWatch::NotRead(why) => {
            let _ = writeln!(out, "  The outputs could not be watched: {why}");
        }
        OutputWatch::Ran { outputs_before } => {
            let _ = writeln!(
                out,
                "  wl_output globals before the session: {outputs_before}. Appeared while it \
                 lived: {}",
                seen.appeared.len()
            );
            for output in &seen.appeared {
                let _ = writeln!(out, "{}", output_line(output));
            }
        }
    }
    if let Some(first) = ms(seen.start_to_first_buffer.as_ref()) {
        let _ = writeln!(
            out,
            "  First buffer: {first:.1} ms after Start was answered"
        );
    }
    if seen.left_behind_after_close() {
        let _ = writeln!(
            out,
            "  LEFT BEHIND after the session was closed ({} ms waited): {}",
            seen.waited_after_close_ms.unwrap_or(0),
            seen.left_behind.join(", ")
        );
    } else if seen.session_closed == Some(true) && !seen.appeared.is_empty() {
        out.push_str("  Every output that appeared was gone after the session was closed.\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::Kind;

    const MS: u64 = 1_000_000;

    fn record(member: &str, fields: Vec<(&str, Native)>, at: u64) -> Record {
        Record::observed_at(
            (MECHANISM, "capture.portal_screencast"),
            member,
            Kind::Snapshot,
            Native::Map(
                fields
                    .into_iter()
                    .map(|(key, value)| (key.to_owned(), value))
                    .collect(),
            ),
            at,
        )
    }

    fn s(text: &str) -> Native {
        Native::Str(text.to_owned())
    }

    fn types(raw: u32, names: &[&str]) -> Native {
        Native::Map(vec![
            ("raw".to_owned(), Native::U32(raw)),
            (
                "names".to_owned(),
                Native::List(names.iter().map(|n| s(n)).collect()),
            ),
        ])
    }

    fn listed(global: u32, name: &str) -> Native {
        Native::Map(vec![
            ("global".to_owned(), Native::U32(global)),
            ("name".to_owned(), s(name)),
        ])
    }

    fn start(answered: u64) -> Record {
        let mut step = record("portal_start", vec![("phase", s("start"))], answered);
        step.stamps = vec![
            Stamp {
                clock: ClockSource::InstrumentArrival,
                value_ns: answered - 3_000 * MS,
                role: "phase_start".to_owned(),
            },
            Stamp {
                clock: ClockSource::InstrumentArrival,
                value_ns: answered,
                role: "phase_end".to_owned(),
            },
        ];
        step
    }

    fn stream(source: Option<(u32, &[&str])>) -> Record {
        let mut fields = vec![
            ("node_id", Native::U32(91)),
            (
                "size",
                Native::Map(vec![
                    ("width".to_owned(), Native::I32(1920)),
                    ("height".to_owned(), Native::I32(1080)),
                ]),
            ),
            ("mapping_id", s("virt-1")),
        ];
        if let Some((raw, names)) = source {
            fields.push(("source_type", types(raw, names)));
        }
        record("stream", fields, 5_000 * MS)
    }

    fn watch_end(remaining: Vec<Native>, closed_at: u64, at: u64) -> Record {
        let mut end = record(
            "output_watch_end",
            vec![
                ("remaining", Native::List(remaining)),
                ("session_closed", Native::Bool(true)),
                ("waited_after_close_ms", Native::U64(40)),
            ],
            at,
        );
        end.stamps.insert(
            0,
            Stamp {
                clock: ClockSource::InstrumentArrival,
                value_ns: closed_at,
                role: "session_closed".to_owned(),
            },
        );
        end
    }

    /// A session that asked for a virtual monitor and got one: The output
    /// appears 18 ms after `Start` is answered and goes 25 ms after `Close`.
    fn given() -> Vec<Record> {
        vec![
            record(
                "output_watch",
                vec![("outputs", Native::List(vec![listed(40, "DP-1")]))],
                MS,
            ),
            record(
                "source_types_available",
                vec![("types", types(7, &["monitor", "window", "virtual"]))],
                2 * MS,
            ),
            record(
                "sources_requested",
                vec![("types", types(4, &["virtual"]))],
                3 * MS,
            ),
            start(5_000 * MS),
            stream(Some((4, &["virtual"]))),
            record(
                "output_appeared",
                vec![("global", Native::U32(71))],
                5_018 * MS,
            ),
            record(
                "output_described",
                vec![
                    ("global", Native::U32(71)),
                    ("name", s("Meta-0")),
                    ("width", Native::I32(1920)),
                    ("height", Native::I32(1080)),
                    ("refresh", Native::I32(60_000)),
                ],
                5_020 * MS,
            ),
            record(
                "output_removed",
                vec![("global", Native::U32(71))],
                9_025 * MS,
            ),
            watch_end(Vec::new(), 9_000 * MS, 9_030 * MS),
        ]
    }

    #[test]
    fn a_virtual_monitor_that_was_given_is_timed_to_its_output_and_to_its_removal() {
        let seen = read(&given()).unwrap();
        assert!(seen.asked_for_nothing_else);
        assert_eq!(seen.offered, Some(true));
        assert_eq!(seen.given, Given::Virtual);
        assert_eq!(seen.watched, OutputWatch::Ran { outputs_before: 1 });
        assert_eq!(seen.appeared.len(), 1);
        let output = &seen.appeared[0];
        assert_eq!(output.name.as_deref(), Some("Meta-0"));
        assert_eq!((output.width, output.height), (Some(1920), Some(1080)));
        assert!(output.removed);
        assert_eq!(
            output
                .start_answered_to_appeared
                .as_ref()
                .and_then(MeasuredDuration::elapsed_ns),
            Some(18 * MS)
        );
        assert!(output.appeared_to_start_answered.is_none());
        assert_eq!(
            output
                .close_answered_to_removed
                .as_ref()
                .and_then(MeasuredDuration::elapsed_ns),
            Some(25 * MS)
        );
        assert_eq!(seen.none_given(), None);
        assert!(!seen.left_behind_after_close());
        assert_eq!(seen.streams[0].mapping_id.as_deref(), Some("virt-1"));

        let figures = series(&given());
        let count = |name: &str| figures.iter().find(|s| s.name == name).unwrap().spans.len();
        assert_eq!(count(START_TO_OUTPUT), 1);
        assert_eq!(count(OUTPUT_TO_START), 0);
        assert_eq!(count(CLOSE_TO_REMOVED), 1);

        let said = to_text(&seen);
        assert!(said.contains("stream of type `virtual`"), "{said}");
        assert!(said.contains("Meta-0 (wl_output global 71): 1920x1080 at 60.000 Hz"));
        assert!(
            said.contains("appeared 18.0 ms after Start was answered"),
            "{said}"
        );
        assert!(
            said.contains("removed 25.0 ms after Close was answered"),
            "{said}"
        );
        assert!(
            said.contains("Every output that appeared was gone"),
            "{said}"
        );
    }

    #[test]
    fn an_output_that_was_there_before_the_answer_is_timed_the_other_way() {
        let mut records = given();
        records[5] = record(
            "output_appeared",
            vec![("global", Native::U32(71))],
            4_990 * MS,
        );
        let seen = read(&records).unwrap();
        let output = &seen.appeared[0];
        assert!(output.start_answered_to_appeared.is_none());
        assert_eq!(
            output
                .appeared_to_start_answered
                .as_ref()
                .and_then(MeasuredDuration::elapsed_ns),
            Some(10 * MS)
        );
        assert!(to_text(&seen).contains("appeared 10.0 ms before Start was answered"));
    }

    #[test]
    fn a_monitor_given_for_a_virtual_one_is_said_as_none_given() {
        let mut records = given();
        records[4] = stream(Some((1, &["monitor"])));
        records.retain(|r| {
            !matches!(
                r.member.as_str(),
                "output_appeared" | "output_described" | "output_removed"
            )
        });
        let seen = read(&records).unwrap();
        assert_eq!(seen.given, Given::AnotherType);
        let why = seen.none_given().unwrap();
        assert!(why.contains("source type(s) monitor"), "{why}");
        assert!(why.contains("no new wl_output appeared"), "{why}");
        assert!(to_text(&seen).contains("none of type `virtual`"));

        // A stream that says no type decides nothing by itself.
        records[4] = stream(None);
        let unsaid = read(&records).unwrap();
        assert_eq!(unsaid.given, Given::NotSaid);
        assert!(unsaid.none_given().unwrap().contains("did not say"));
        // And nothing at all where the outputs were not watched.
        records.retain(|r| !r.member.starts_with("output_"));
        let unwatched = read(&records).unwrap();
        assert_eq!(unwatched.watched, OutputWatch::Absent);
        assert_eq!(unwatched.none_given(), None);
    }

    #[test]
    fn an_output_still_there_after_the_session_closed_is_left_behind() {
        let mut records = given();
        records.retain(|r| r.member != "output_removed");
        let last = records.len() - 1;
        records[last] = watch_end(vec![listed(71, "Meta-0")], 9_000 * MS, 12_000 * MS);
        let seen = read(&records).unwrap();
        assert!(seen.left_behind_after_close());
        assert_eq!(seen.left_behind, ["Meta-0"]);
        assert!(!seen.appeared[0].removed);
        let said = to_text(&seen);
        assert!(said.contains("LEFT BEHIND"), "{said}");
        assert!(said.contains("not removed while the watch ran"), "{said}");
    }

    #[test]
    fn a_session_that_asked_for_no_virtual_monitor_is_not_read_as_one() {
        let records = vec![record(
            "sources_requested",
            vec![("types", types(1, &["monitor"]))],
            MS,
        )];
        assert!(read(&records).is_none());
        assert!(series(&records).is_empty());

        // A watch that could not run says why and nothing about outputs.
        let mut unread = given();
        unread[0] = record(
            "output_watch",
            vec![("outputs", Native::not_read("no Wayland display"))],
            MS,
        );
        let seen = read(&unread).unwrap();
        assert_eq!(
            seen.watched,
            OutputWatch::NotRead("no Wayland display".to_owned())
        );
        assert!(to_text(&seen).contains("could not be watched: no Wayland display"));
    }
}
