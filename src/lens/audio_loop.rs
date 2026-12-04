//! What a capture holds of the two audio streams, and the two paired: The
//! audio loop.
//!
//! `dsido audio play` plays a marker into a sink and records the buffer each
//! marker began with and when that buffer was handed to the graph. `dsisee
//! audio stream` listens on a sink's monitor and records each buffer that
//! arrived and each marker its detector found in the samples, with the frame
//! it found it at. Neither capture holds any sound.
//!
//! Three kinds of figure come out of them, and they are kept apart.
//!
//! - Measured, on the instrument's clock, across the two captures:
//!   [`PLAYED_TO_HEARD`], from the buffer that begins a marker being handed
//!   to the graph to the marker's first frame arriving on the monitor. Both
//!   ends are readings of one clock when the captures name one machine and
//!   one boot, which is checked before this is called. The far end is worked
//!   out from a buffer's arrival and is uncertain by one buffer period, which
//!   each duration carries.
//! - Measured within one capture: The intervals between buffers, on the
//!   instrument's clock and on `PipeWire`'s, each on its own.
//! - Reported by `PipeWire`: The delay each stream gives for itself in its
//!   time report. It is the server's figure, in ticks, and is listed as that
//!   and never added to or taken from a measured one.

use std::fmt::Write;

use serde::Serialize;

use super::intervals;
use crate::record::{Native, Record};
use crate::timing::{ClockSource, Distribution, MeasuredDuration, Stamp};

/// The mechanism of the stream on a sink's monitor, and of the stream that
/// plays the marker.
pub(crate) const MONITOR: &str = "audio-monitor-stream";
pub(crate) const PLAY: &str = "play-audio-marker";

/// The names of the figures.
pub(crate) const PLAYED_TO_HEARD: &str = "audio.played_to_heard";
pub(crate) const PLAY_REPORTED_DELAY: &str = "audio.play_stream.reported_delay";
pub(crate) const MONITOR_REPORTED_DELAY: &str = "audio.monitor_stream.reported_delay";
pub(crate) const MONITOR_BUFFER_INTERVAL: &str = "audio.monitor_stream.buffer_interval";
pub(crate) const MONITOR_STREAM_TIME_INTERVAL: &str = "audio.monitor_stream.stream_time_interval";
pub(crate) const MONITOR_STREAM_TIME_TO_ARRIVAL: &str =
    "audio.monitor_stream.stream_time_to_arrival";
pub(crate) const PLAY_BUFFER_INTERVAL: &str = "audio.play_stream.buffer_interval";
pub(crate) const PLAY_REQUESTED_TO_WRITTEN: &str = "audio.play_stream.requested_to_written";

const ABOUT_PLAYED_TO_HEARD: &str = "from the buffer that begins a marker being handed to the graph by the driver to the \
     marker's first frame arriving at the watcher on the sink's monitor; the far end is worked \
     out from a buffer's arrival and is uncertain by one buffer period of the monitor stream";
const ABOUT_PLAY_REPORTED_DELAY: &str = "the delay PipeWire reported for the play stream (pw_time.delay) with each buffer that began \
     a marker, converted from ticks at the rate it reported: PipeWire's figure, not a duration \
     the instrument measured";
const ABOUT_MONITOR_REPORTED_DELAY: &str = "the delay PipeWire reported for the monitor stream (pw_time.delay) with each buffer, \
     converted from ticks at the rate it reported: PipeWire's figure, not a duration the \
     instrument measured";
const ABOUT_MONITOR_BUFFER_INTERVAL: &str =
    "between successive buffers of the monitor stream, as they arrived";
const ABOUT_MONITOR_STREAM_TIME_INTERVAL: &str =
    "between the times of successive time reports of the monitor stream (pw_time.now)";
const ABOUT_MONITOR_STREAM_TIME_TO_ARRIVAL: &str =
    "from the time of a buffer's time report to the buffer's arrival";
const ABOUT_PLAY_BUFFER_INTERVAL: &str =
    "between successive requests of the graph for a buffer of the play stream";
const ABOUT_PLAY_REQUESTED_TO_WRITTEN: &str =
    "from the graph asking the play stream for a buffer to the buffer being handed back filled";

/// `SPA_PARAM_Format`, and the keys of a Format object that say what audio
/// it is.
const FORMAT_PARAM: &str = "Format";
const KEY_SAMPLE_FORMAT: u64 = 0x10001;
const KEY_RATE: u64 = 0x10003;
const KEY_CHANNELS: u64 = 0x10004;

/// The durations of one figure, as they were measured.
#[derive(Debug, Clone)]
pub(crate) struct Series {
    pub name: &'static str,
    pub about: &'static str,
    pub spans: Vec<MeasuredDuration>,
}

/// Lengths `PipeWire` reported, under the name they are listed by.
#[derive(Debug, Clone)]
pub(crate) struct Reported {
    pub name: &'static str,
    pub about: &'static str,
    pub lengths_ns: Vec<u64>,
}

/// An audio format, as a Format object says it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct AudioFormat {
    /// SPA's number for the sample format, and its name where the capture
    /// has one.
    pub sample_format: Option<u64>,
    pub sample_format_name: Option<String>,
    pub rate: Option<u64>,
    pub channels: Option<u64>,
}

/// A node the stream was linked to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Peer {
    /// The index of the `link` record.
    pub record: usize,
    pub node: u64,
    pub name: Option<String>,
    pub media_class: Option<String>,
}

/// What a capture holds of one stream, whichever way it runs.
#[derive(Debug, Clone, Default, Serialize)]
pub(crate) struct StreamSeen {
    /// The index of the `stream_connect` record.
    pub connect_record: Option<usize>,
    /// The node the stream was pointed at. Absent for the default sink.
    pub node_asked: Option<String>,
    pub peers: Vec<Peer>,
    /// The formats the instrument said it accepts.
    pub offered: Vec<AudioFormat>,
    /// The format the stream settled on, the last one when it did so twice.
    pub chosen: Option<AudioFormat>,
    /// The index of the `param_changed` record that holds it.
    pub chosen_record: Option<usize>,
    /// How many formats the sinks of the graph enumerated.
    pub sink_formats: usize,
    /// The states the stream entered, in order.
    pub states: Vec<String>,
    /// The text of an error state.
    pub error: Option<String>,
    /// How the stream ended, when something other than its window ended it.
    pub closed: Option<String>,
    pub buffers: usize,
    pub frames: u64,
    /// The indexes of the first and the last buffer record.
    pub buffer_records: Option<(usize, usize)>,
    /// The delay `PipeWire` reported with each buffer, in nanoseconds.
    pub reported_delay: Option<Distribution>,
    /// Buffers whose time report was not read, or gave a delay below zero.
    pub delays_not_counted: usize,
}

/// One marker the watcher's detector found.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Heard {
    /// The index of the `marker_detected` record.
    pub record: usize,
    /// The marker's first frame, counted in the stream's frames from zero.
    pub first_frame: u64,
    /// The normalized correlation: 1 for the marker alone.
    pub score: f64,
    /// When the marker's first frame arrived, on the instrument's clock, as
    /// the record worked it out. Absent when no buffer held the frame.
    pub marker_start_ns: Option<u64>,
    /// How far off that time may be.
    pub uncertainty_ns: Option<u64>,
    /// The delay `PipeWire` reported with the buffer that held it.
    pub reported_delay_ns: Option<u64>,
}

/// What the watcher records of a capture hold.
#[derive(Debug, Clone, Default, Serialize)]
pub(crate) struct Listened {
    pub stream: StreamSeen,
    /// The index of the `detector` record.
    pub detector_record: Option<usize>,
    /// Whether the detector looked at the samples. Absent when the capture
    /// has no `detector` record.
    pub listening: Option<bool>,
    /// Why it did not, in the record's words.
    pub not_listening: Option<String>,
    /// How many markers the watcher was told to expect.
    pub expected: Option<u64>,
    pub heard: Vec<Heard>,
}

/// One marker the driver played.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Played {
    /// The index of the `marker_played` record.
    pub record: usize,
    pub index: u64,
    pub first_frame: u64,
    /// When the graph asked for the buffer that begins the marker.
    pub requested_ns: Option<u64>,
    /// When that buffer was handed back, filled.
    pub written_ns: Option<u64>,
    pub reported_delay_ns: Option<u64>,
}

/// What the driver records of a capture hold.
#[derive(Debug, Clone, Default, Serialize)]
pub(crate) struct PlayRun {
    pub stream: StreamSeen,
    /// The index of the `action` record.
    pub action_record: Option<usize>,
    pub marker: Option<String>,
    pub level_dbfs: Option<f64>,
    /// How many markers the driver set out to play.
    pub repeat: Option<u64>,
    pub interval_frames: Option<u64>,
    pub played: Vec<Played>,
}

fn is_of(record: &Record, mechanism: &str) -> bool {
    record.mechanism_id == mechanism
}

/// Whether a record is of the stream that plays the marker.
pub(crate) fn is_play(record: &Record) -> bool {
    is_of(record, PLAY)
}

/// Whether a record is of the stream on a sink's monitor.
pub(crate) fn is_monitor(record: &Record) -> bool {
    is_of(record, MONITOR)
}

fn number(record: &Record, key: &str) -> Option<u64> {
    record.field(key).and_then(Native::as_u64)
}

fn text(record: &Record, key: &str) -> Option<String> {
    record
        .field(key)
        .and_then(Native::as_str)
        .map(str::to_owned)
}

fn stamp_ns(record: &Record, role: &str) -> Option<u64> {
    record.stamp(role).map(|stamp| stamp.value_ns)
}

/// The value of one property of a parsed Format object. A property both
/// sides named arrives as a Choice of kind `None`, whose first value is the
/// value; a Choice of another kind is not a value.
fn property(format: &Native, key: u64) -> Option<&Native> {
    let value = format
        .get("properties")?
        .as_list()?
        .iter()
        .find(|property| property.at(&["key", "raw"]).and_then(Native::as_u64) == Some(key))?
        .get("value")?;
    match value.get("choice") {
        None => Some(value),
        Some(kind) if kind.get("raw").and_then(Native::as_u64) == Some(0) => {
            value.get("values")?.as_list()?.first()
        }
        Some(_) => None,
    }
}

fn format_of(param: &Native) -> Option<AudioFormat> {
    param.get("properties")?;
    let sample_format = property(param, KEY_SAMPLE_FORMAT);
    Some(AudioFormat {
        sample_format: sample_format
            .and_then(|value| value.get("id"))
            .and_then(Native::as_u64),
        sample_format_name: sample_format
            .and_then(|value| value.get("name"))
            .and_then(Native::as_str)
            .map(str::to_owned),
        rate: property(param, KEY_RATE).and_then(Native::as_u64),
        channels: property(param, KEY_CHANNELS).and_then(Native::as_u64),
    })
}

/// A format on one line.
pub(crate) fn format_text(format: &AudioFormat) -> String {
    let part = |value: Option<u64>, unit: &str| {
        value.map_or_else(
            || format!("{unit} not set"),
            |value| format!("{value} {unit}"),
        )
    };
    let sample_format = match (&format.sample_format_name, format.sample_format) {
        (Some(name), Some(raw)) => format!("{name} ({raw})"),
        (None, Some(raw)) => format!("sample format {raw}"),
        _ => "sample format not set".to_owned(),
    };
    format!(
        "{sample_format}, {}, {}",
        part(format.rate, "Hz"),
        part(format.channels, "channel(s)")
    )
}

/// The delay of a `stream_time` value in nanoseconds: Its ticks at the rate
/// the same report gives. Nothing for a report that was not read, a rate of
/// zero, or a delay below zero, which is no length.
fn reported_delay_ns(stream_time: Option<&Native>) -> Option<u64> {
    let time = stream_time?;
    let delay = match time.get("delay")? {
        Native::I64(delay) => u128::try_from(*delay).ok()?,
        other => u128::from(other.as_u64()?),
    };
    let num = u128::from(time.at(&["rate", "num"]).and_then(Native::as_u64)?);
    let denom = u128::from(time.at(&["rate", "denom"]).and_then(Native::as_u64)?);
    if denom == 0 {
        return None;
    }
    u64::try_from(delay * num * 1_000_000_000 / denom).ok()
}

/// What the records of one mechanism say of its stream. `buffer_member` is
/// what that mechanism calls a buffer.
fn stream_seen(records: &[Record], mechanism: &str, buffer_member: &str) -> StreamSeen {
    let mut seen = StreamSeen::default();
    let mut delays = Vec::new();
    for (index, record) in records
        .iter()
        .enumerate()
        .filter(|(_, record)| is_of(record, mechanism))
    {
        match record.member.as_str() {
            "stream_connect" => {
                seen.connect_record = Some(index);
                seen.node_asked = record
                    .payload
                    .at(&["target", "node"])
                    .and_then(Native::as_str)
                    .map(str::to_owned);
                seen.offered = record
                    .field("accepted_formats")
                    .and_then(Native::as_list)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(format_of)
                    .collect();
            }
            "link" => {
                if let Some(node) = number(record, "peer_node") {
                    seen.peers.push(Peer {
                        record: index,
                        node,
                        name: text(record, "peer_name"),
                        media_class: text(record, "peer_media_class"),
                    });
                }
            }
            "node_param" => seen.sink_formats += 1,
            "param_changed" => {
                let is_format = record.payload.at(&["id", "name"]).and_then(Native::as_str)
                    == Some(FORMAT_PARAM);
                if let Some(format) = record
                    .field("param")
                    .filter(|_| is_format)
                    .and_then(format_of)
                {
                    seen.chosen = Some(format);
                    seen.chosen_record = Some(index);
                }
            }
            "state_changed" => {
                if let Some(state) = text(record, "new") {
                    seen.states.push(state);
                }
                if let Some(error) = text(record, "error") {
                    seen.error = Some(error);
                }
            }
            "stream_closed" => seen.closed = text(record, "how"),
            member if member == buffer_member => {
                seen.buffers += 1;
                seen.frames += number(record, "frames").unwrap_or(0);
                seen.buffer_records =
                    Some((seen.buffer_records.map_or(index, |(first, _)| first), index));
                match reported_delay_ns(record.field("stream_time")) {
                    Some(delay) => delays.push(delay),
                    None => seen.delays_not_counted += 1,
                }
            }
            _ => {}
        }
    }
    seen.reported_delay = Distribution::of_lengths(&delays);
    seen
}

/// Summarize the watcher records of a capture.
pub(crate) fn listened(records: &[Record]) -> Listened {
    let mut seen = Listened {
        stream: stream_seen(records, MONITOR, "buffer"),
        ..Listened::default()
    };
    for (index, record) in records
        .iter()
        .enumerate()
        .filter(|(_, record)| is_monitor(record))
    {
        match record.member.as_str() {
            "detector" => {
                seen.detector_record = Some(index);
                let listening = record.field("listening");
                seen.listening = Some(matches!(listening, Some(Native::Bool(true))));
                seen.not_listening = listening.and_then(Native::why_not_read).map(str::to_owned);
                seen.expected = number(record, "expected");
            }
            "marker_detected" => {
                let Some(first_frame) = number(record, "first_frame") else {
                    continue;
                };
                let score = match record.field("score") {
                    Some(Native::F64(score)) => *score,
                    _ => 0.0,
                };
                seen.heard.push(Heard {
                    record: index,
                    first_frame,
                    score,
                    marker_start_ns: stamp_ns(record, "marker_start"),
                    uncertainty_ns: number(record, "uncertainty_ns"),
                    reported_delay_ns: reported_delay_ns(record.field("stream_time")),
                });
            }
            _ => {}
        }
    }
    seen
}

/// Summarize the driver records of a capture.
pub(crate) fn play_run(records: &[Record]) -> PlayRun {
    let mut run = PlayRun {
        stream: stream_seen(records, PLAY, "buffer_written"),
        ..PlayRun::default()
    };
    for (index, record) in records
        .iter()
        .enumerate()
        .filter(|(_, record)| is_play(record))
    {
        match record.member.as_str() {
            "action" => {
                run.action_record = Some(index);
                run.marker = text(record, "marker");
                run.level_dbfs = match record.field("level_dbfs") {
                    Some(Native::F64(level)) => Some(*level),
                    _ => None,
                };
                run.repeat = number(record, "repeat");
                run.interval_frames = number(record, "interval_frames");
            }
            "marker_played" => {
                let (Some(marker), Some(first_frame)) =
                    (number(record, "index"), number(record, "first_frame"))
                else {
                    continue;
                };
                run.played.push(Played {
                    record: index,
                    index: marker,
                    first_frame,
                    requested_ns: stamp_ns(record, "requested"),
                    written_ns: stamp_ns(record, "written"),
                    reported_delay_ns: reported_delay_ns(record.field("stream_time")),
                });
            }
            _ => {}
        }
    }
    run
}

/// The stamps of one role on the buffers of one mechanism, in order.
fn buffer_stamps<'a>(
    records: &'a [Record],
    mechanism: &str,
    member: &str,
    role: &str,
) -> Vec<&'a Stamp> {
    records
        .iter()
        .filter(|record| is_of(record, mechanism) && record.member == member)
        .filter_map(|record| record.stamp(role))
        .collect()
}

/// What one capture supports by itself: The intervals between the buffers
/// of each stream, each series on its own clock, and how long the driver
/// took over each buffer. The time from a time report to its buffer's
/// arrival is asked for with the first buffer that has both; its two stamps
/// are on two clocks, so whoever gathers the series refuses it, where a
/// reader can see that it was.
pub(crate) fn stream_series(records: &[Record]) -> Vec<Series> {
    let arrived = buffer_stamps(records, MONITOR, "buffer", "observed");
    let reported = buffer_stamps(records, MONITOR, "buffer", "stream_time_now");
    let across = records
        .iter()
        .filter(|record| is_monitor(record) && record.member == "buffer")
        .find_map(|record| {
            Some(MeasuredDuration::between(
                record.stamp("stream_time_now")?.clone(),
                record.stamp("observed")?.clone(),
            ))
        });
    let requested = buffer_stamps(records, PLAY, "buffer_written", "requested");
    let to_written = records
        .iter()
        .filter(|record| is_play(record) && record.member == "buffer_written")
        .filter_map(|record| {
            Some(MeasuredDuration::between(
                record.stamp("requested")?.clone(),
                record.stamp("written")?.clone(),
            ))
        })
        .collect();
    vec![
        Series {
            name: MONITOR_BUFFER_INTERVAL,
            about: ABOUT_MONITOR_BUFFER_INTERVAL,
            spans: intervals::successive(&arrived),
        },
        Series {
            name: MONITOR_STREAM_TIME_INTERVAL,
            about: ABOUT_MONITOR_STREAM_TIME_INTERVAL,
            spans: intervals::successive(&reported),
        },
        Series {
            name: MONITOR_STREAM_TIME_TO_ARRIVAL,
            about: ABOUT_MONITOR_STREAM_TIME_TO_ARRIVAL,
            spans: across.into_iter().collect(),
        },
        Series {
            name: PLAY_BUFFER_INTERVAL,
            about: ABOUT_PLAY_BUFFER_INTERVAL,
            spans: intervals::successive(&requested),
        },
        Series {
            name: PLAY_REQUESTED_TO_WRITTEN,
            about: ABOUT_PLAY_REQUESTED_TO_WRITTEN,
            spans: to_written,
        },
    ]
}

/// The delays `PipeWire` reported in one capture: For the play stream with
/// each buffer that began a marker, and for the monitor stream with every
/// buffer.
pub(crate) fn reported_delays(records: &[Record]) -> [Reported; 2] {
    let of = |mechanism: &str, member: &str| -> Vec<u64> {
        records
            .iter()
            .filter(|record| is_of(record, mechanism) && record.member == member)
            .filter_map(|record| reported_delay_ns(record.field("stream_time")))
            .collect()
    };
    [
        Reported {
            name: PLAY_REPORTED_DELAY,
            about: ABOUT_PLAY_REPORTED_DELAY,
            lengths_ns: of(PLAY, "marker_played"),
        },
        Reported {
            name: MONITOR_REPORTED_DELAY,
            about: ABOUT_MONITOR_REPORTED_DELAY,
            lengths_ns: of(MONITOR, "buffer"),
        },
    ]
}

/// One marker played, and the marker heard that answers it.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Pair {
    /// Which marker of the run, from zero.
    pub index: u64,
    /// The index of the driver's `marker_played` record.
    pub played_record: usize,
    /// The index of the watcher's `marker_detected` record. Absent when the
    /// marker was not heard.
    pub heard_record: Option<usize>,
    pub score: Option<f64>,
    /// From the buffer that begins the marker being handed to the graph to
    /// the marker's first frame arriving on the monitor, with how far off it
    /// may be.
    pub played_to_heard: Option<MeasuredDuration>,
    /// What `PipeWire` reported as the play stream's delay with that buffer.
    pub play_reported_delay_ns: Option<u64>,
    /// What it reported as the monitor stream's delay with the buffer that
    /// held the marker's first frame.
    pub monitor_reported_delay_ns: Option<u64>,
}

/// The audio loop: What was played, what was heard, and the pairs.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct AudioLoop {
    pub play: PlayRun,
    pub listen: Listened,
    pub pairs: Vec<Pair>,
    /// Markers the watcher heard that answer no marker played: The indexes
    /// of their records.
    pub unpaired_heard: Vec<usize>,
    /// Whether both streams were linked to one node. Absent when either
    /// capture has no `link` record.
    pub same_node: Option<bool>,
    pub played_to_heard: Option<Distribution>,
    /// The largest uncertainty among the pairs.
    pub played_to_heard_uncertainty_ns: Option<u64>,
    pub play_reported_delay: Option<Distribution>,
    pub monitor_reported_delay: Option<Distribution>,
}

impl AudioLoop {
    /// Whether every marker the driver played was heard by the watcher.
    pub(crate) fn closed(&self) -> bool {
        !self.pairs.is_empty() && self.pairs.iter().all(|pair| pair.heard_record.is_some())
    }

    pub(crate) fn heard_count(&self) -> usize {
        self.pairs
            .iter()
            .filter(|pair| pair.heard_record.is_some())
            .count()
    }
}

fn at(role: &str, value_ns: u64) -> Stamp {
    Stamp {
        clock: ClockSource::InstrumentArrival,
        value_ns,
        role: role.to_owned(),
    }
}

/// Pair a driver capture's records with a watcher capture's.
///
/// A marker heard answers a marker played when its first frame arrived at
/// or after the time the marker's buffer was handed to the graph, and before
/// the next marker's was. Each heard marker answers one played at most, and
/// nothing else ties the two: A marker another program's run of the driver
/// played at that time would be taken for this one's.
pub(crate) fn pair(drive: &[Record], watch: &[Record]) -> AudioLoop {
    let play = play_run(drive);
    let listen = listened(watch);
    let mut taken = vec![false; listen.heard.len()];
    let mut pairs = Vec::with_capacity(play.played.len());
    for (position, played) in play.played.iter().enumerate() {
        let until = play.played[position + 1..]
            .iter()
            .find_map(|next| next.written_ns);
        let answer = played.written_ns.and_then(|written| {
            listen.heard.iter().enumerate().find(|(index, heard)| {
                !taken[*index]
                    && heard.marker_start_ns.is_some_and(|start| {
                        start >= written && until.is_none_or(|until| start < until)
                    })
            })
        });
        if let Some((index, _)) = answer {
            taken[index] = true;
        }
        let heard = answer.map(|(_, heard)| heard);
        pairs.push(Pair {
            index: played.index,
            played_record: played.record,
            heard_record: heard.map(|heard| heard.record),
            score: heard.map(|heard| heard.score),
            played_to_heard: heard.and_then(|heard| {
                let mut span = MeasuredDuration::between(
                    at("marker_buffer_written", played.written_ns?),
                    at("marker_start", heard.marker_start_ns?),
                );
                span.uncertainty_ns = heard.uncertainty_ns;
                Some(span)
            }),
            play_reported_delay_ns: played.reported_delay_ns,
            monitor_reported_delay_ns: heard.and_then(|heard| heard.reported_delay_ns),
        });
    }
    let unpaired_heard = listen
        .heard
        .iter()
        .zip(&taken)
        .filter(|(_, taken)| !**taken)
        .map(|(heard, _)| heard.record)
        .collect();
    let same_node = match (play.stream.peers.first(), listen.stream.peers.first()) {
        (Some(played_into), Some(heard_from)) => Some(played_into.node == heard_from.node),
        _ => None,
    };
    let spans: Vec<MeasuredDuration> = pairs
        .iter()
        .filter_map(|pair| pair.played_to_heard.clone())
        .collect();
    let delays = |pick: fn(&Pair) -> Option<u64>| -> Option<Distribution> {
        Distribution::of_lengths(&pairs.iter().filter_map(pick).collect::<Vec<u64>>())
    };
    AudioLoop {
        played_to_heard: Distribution::of_durations(&spans),
        played_to_heard_uncertainty_ns: spans.iter().filter_map(|span| span.uncertainty_ns).max(),
        play_reported_delay: delays(|pair| pair.play_reported_delay_ns),
        monitor_reported_delay: delays(|pair| pair.monitor_reported_delay_ns),
        play,
        listen,
        pairs,
        unpaired_heard,
        same_node,
    }
}

/// The durations of an audio loop's pairs, for the timing report.
pub(crate) fn loop_series(report: &AudioLoop) -> Series {
    Series {
        name: PLAYED_TO_HEARD,
        about: ABOUT_PLAYED_TO_HEARD,
        spans: report
            .pairs
            .iter()
            .filter_map(|pair| pair.played_to_heard.clone())
            .collect(),
    }
}

fn ms(ns: u64) -> f64 {
    ns as f64 / 1e6
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

fn figures_line(out: &mut String, name: &str, about: &str, figures: Option<&Distribution>) {
    match figures {
        Some(d) => {
            let _ = writeln!(
                out,
                "  {name}\n    {about}\n    count {}  min {:.3}  median {:.3}  p95 {:.3}  max \
                 {:.3} ms  jitter {:.3} ms",
                d.count,
                ms(d.min_ns),
                ms(d.median_ns),
                ms(d.p95_ns),
                ms(d.max_ns),
                d.jitter_ns / 1e6
            );
        }
        None => {
            let _ = writeln!(
                out,
                "  {name}\n    {about}\n    Not computed: Nothing to compute it from"
            );
        }
    }
}

/// What a capture holds of one stream, as lines for a person.
fn stream_text(out: &mut String, stream: &StreamSeen, buffers_are: &str) {
    let _ = writeln!(
        out,
        "  Pointed at: {}",
        stream.node_asked.as_deref().map_or_else(
            || "the default sink".to_owned(),
            |node| format!("node {node}")
        )
    );
    for peer in &stream.peers {
        let _ = writeln!(
            out,
            "  Linked to: Node {}{}{}",
            peer.node,
            peer.name
                .as_deref()
                .map_or_else(String::new, |name| format!(" `{name}`")),
            peer.media_class
                .as_deref()
                .map_or_else(String::new, |class| format!(" ({class})"))
        );
    }
    if stream.peers.is_empty() {
        out.push_str("  Linked to: No link with the stream's node was announced\n");
    }
    for format in &stream.offered {
        let _ = writeln!(out, "  Format offered: {}", format_text(format));
    }
    match &stream.chosen {
        Some(format) => {
            let _ = writeln!(out, "  Format chosen: {}", format_text(format));
        }
        None => out.push_str("  Format chosen: None; the stream settled on no format\n"),
    }
    let _ = writeln!(
        out,
        "  Formats the graph's sinks enumerate: {}",
        stream.sink_formats
    );
    let _ = writeln!(
        out,
        "  States: {}",
        if stream.states.is_empty() {
            "none recorded".to_owned()
        } else {
            stream.states.join(", ")
        }
    );
    if let Some(error) = &stream.error {
        let _ = writeln!(out, "  Error: {error}");
    }
    if let Some(how) = &stream.closed {
        let _ = writeln!(out, "  Ended: {how}");
    }
    let _ = writeln!(
        out,
        "  Buffers {buffers_are}: {} ({} frames)",
        stream.buffers, stream.frames
    );
    match &stream.reported_delay {
        Some(delay) => {
            let _ = writeln!(
                out,
                "  Delay PipeWire reported for the stream: median {:.3} ms, {:.3} to {:.3} ms, \
                 over {} buffer{}",
                ms(delay.median_ns),
                ms(delay.min_ns),
                ms(delay.max_ns),
                delay.count,
                plural(delay.count)
            );
        }
        None => {
            out.push_str("  Delay PipeWire reported for the stream: Not read with any buffer\n");
        }
    }
}

/// The watcher's records as text for a person.
pub(crate) fn listened_text(seen: &Listened) -> String {
    let mut out = String::from("Stream on a sink's monitor:\n");
    stream_text(&mut out, &seen.stream, "that arrived");
    match (seen.listening, &seen.not_listening) {
        (Some(true), _) => {
            let _ = writeln!(
                out,
                "  Markers found in the samples: {}{}",
                seen.heard.len(),
                seen.expected
                    .map_or_else(String::new, |expected| format!(" of {expected} expected"))
            );
        }
        (_, Some(why)) => {
            let _ = writeln!(out, "  Markers: Not looked for ({why})");
        }
        _ => out.push_str("  Markers: The capture holds no record of the detector\n"),
    }
    for heard in &seen.heard {
        let _ = writeln!(
            out,
            "    frame {:>9}  score {:.3}  {}",
            heard.first_frame,
            heard.score,
            match (heard.marker_start_ns, heard.uncertainty_ns) {
                (Some(start), Some(doubt)) => format!(
                    "arrived at {start} ns on the instrument's clock, give or take {:.3} ms",
                    ms(doubt)
                ),
                (Some(start), None) => format!("arrived at {start} ns on the instrument's clock"),
                (None, _) => "no time: No recorded buffer holds the frame".to_owned(),
            }
        );
    }
    out.push_str("  No sound is stored: A buffer is recorded by its description and its times.\n");
    out
}

/// The driver's records as text for a person.
pub(crate) fn play_text(run: &PlayRun) -> String {
    let mut out = String::from("Stream that plays the marker:\n");
    stream_text(&mut out, &run.stream, "written");
    let _ = writeln!(
        out,
        "  Markers played: {}{}{}",
        run.played.len(),
        run.repeat
            .map_or_else(String::new, |repeat| format!(" of {repeat} set out to")),
        run.level_dbfs
            .map_or_else(String::new, |level| format!(", at {level} dBFS"))
    );
    for played in &run.played {
        let _ = writeln!(
            out,
            "    marker {}  frame {:>9}  {}",
            played.index,
            played.first_frame,
            played.written_ns.map_or_else(
                || "no time recorded".to_owned(),
                |written| format!("its buffer handed to the graph at {written} ns")
            )
        );
    }
    out
}

/// The loop as text for a person.
pub(crate) fn loop_text(report: &AudioLoop) -> String {
    let mut out = play_text(&report.play);
    out.push_str(&listened_text(&report.listen));
    match report.same_node {
        Some(true) => out.push_str("Both streams were linked to one node.\n"),
        Some(false) => out.push_str(
            "The two streams were linked to different nodes: What was played into one sink was \
             listened for on another.\n",
        ),
        None => out.push_str(
            "Whether the two streams were linked to one node is not in the captures: One of \
             them holds no link record.\n",
        ),
    }
    let heard = report.heard_count();
    let _ = writeln!(
        out,
        "\n{heard} of {} marker{} played {} heard on the monitor.",
        report.pairs.len(),
        plural(report.pairs.len()),
        if heard == 1 { "was" } else { "were" }
    );
    for pair in &report.pairs {
        let _ = writeln!(
            out,
            "  marker {}: {}",
            pair.index,
            match (&pair.played_to_heard, pair.heard_record) {
                (Some(span), _) => format!(
                    "heard after {} (score {:.3}){}",
                    span.elapsed_ns().map_or_else(
                        || "a time not computed".to_owned(),
                        |ns| format!("{:.3} ms", ms(ns))
                    ),
                    pair.score.unwrap_or(0.0),
                    span.uncertainty_ns
                        .map_or_else(String::new, |doubt| format!(
                            ", give or take {:.3} ms",
                            ms(doubt)
                        ))
                ),
                (None, Some(_)) => "heard, with no time on one of the two sides".to_owned(),
                (None, None) => "not heard".to_owned(),
            }
        );
    }
    if !report.unpaired_heard.is_empty() {
        let records: Vec<String> = report
            .unpaired_heard
            .iter()
            .map(ToString::to_string)
            .collect();
        let _ = writeln!(
            out,
            "Markers heard that answer no marker played: record{} {}",
            plural(records.len()),
            records.join(", ")
        );
    }
    out.push_str("\nMeasured, on the instrument's clock:\n");
    figures_line(
        &mut out,
        PLAYED_TO_HEARD,
        ABOUT_PLAYED_TO_HEARD,
        report.played_to_heard.as_ref(),
    );
    if let Some(doubt) = report.played_to_heard_uncertainty_ns {
        let _ = writeln!(
            out,
            "    Each is uncertain by one buffer period of the monitor stream, {:.3} ms at most \
             here.",
            ms(doubt)
        );
    }
    out.push_str(
        "\nReported by PipeWire, in ticks at the rate it gave, on its own account and not \
         measured here:\n",
    );
    figures_line(
        &mut out,
        PLAY_REPORTED_DELAY,
        ABOUT_PLAY_REPORTED_DELAY,
        report.play_reported_delay.as_ref(),
    );
    figures_line(
        &mut out,
        MONITOR_REPORTED_DELAY,
        "the delay PipeWire reported for the monitor stream (pw_time.delay) with the buffer \
         that held each marker's first frame",
        report.monitor_reported_delay.as_ref(),
    );
    out.push_str(
        "\nNo figure here adds a reported delay to a measured time or takes one from it. The \
         time PipeWire gives a buffer is on its clock and the arrival on the instrument's, and a \
         duration across the two is not computed; `dsitell timing` lists it as refused.\n",
    );
    out
}

/// Driver and watcher records for tests, here and in the lenses that read
/// them.
#[cfg(test)]
pub(crate) mod sample {
    use crate::record::{Kind, Native, Record};
    use crate::timing::{ClockSource, Stamp};

    pub(crate) const MS: u64 = 1_000_000;

    fn record(
        mechanism: &'static str,
        member: &str,
        arrival_ns: u64,
        fields: Vec<(&str, Native)>,
    ) -> Record {
        let prefix = if mechanism == super::PLAY {
            "audio.play_marker"
        } else {
            "audio.monitor_stream"
        };
        Record::observed_at(
            (mechanism, prefix),
            member,
            Kind::Event,
            Native::Map(
                fields
                    .into_iter()
                    .map(|(key, value)| (key.to_owned(), value))
                    .collect(),
            ),
            arrival_ns,
        )
    }

    fn stamped(mut record: Record, stamps: &[(&str, ClockSource, u64)]) -> Record {
        record.stamps = stamps
            .iter()
            .map(|(role, clock, value_ns)| Stamp {
                clock: *clock,
                value_ns: *value_ns,
                role: (*role).to_owned(),
            })
            .collect();
        record
    }

    fn s(text: &str) -> Native {
        Native::Str(text.to_owned())
    }

    /// A time report with a delay in ticks of 1/48000 s.
    pub(crate) fn stream_time(now: i64, delay: i64) -> Native {
        Native::Map(vec![
            ("now".to_owned(), Native::I64(now)),
            (
                "rate".to_owned(),
                Native::Map(vec![
                    ("num".to_owned(), Native::U32(1)),
                    ("denom".to_owned(), Native::U32(48_000)),
                ]),
            ),
            ("ticks".to_owned(), Native::U64(0)),
            ("delay".to_owned(), Native::I64(delay)),
        ])
    }

    /// A Format object as a stream is handed it: Float samples, a rate and a
    /// channel count, each a Choice of kind `None`.
    pub(crate) fn format(rate: u32, channels: u32) -> Native {
        let fixed = |value: Native| {
            Native::Map(vec![
                (
                    "choice".to_owned(),
                    Native::Map(vec![
                        ("raw".to_owned(), Native::U32(0)),
                        ("name".to_owned(), s("None")),
                    ]),
                ),
                ("flags".to_owned(), Native::U32(0)),
                ("values".to_owned(), Native::List(vec![value])),
            ])
        };
        let property = |key: u32, name: &str, value: Native| {
            Native::Map(vec![
                (
                    "key".to_owned(),
                    Native::Map(vec![
                        ("raw".to_owned(), Native::U32(key)),
                        ("name".to_owned(), s(name)),
                    ]),
                ),
                ("value".to_owned(), fixed(value)),
            ])
        };
        Native::Map(vec![(
            "properties".to_owned(),
            Native::List(vec![
                property(
                    0x10001,
                    "format",
                    Native::Map(vec![
                        ("id".to_owned(), Native::U32(0x11b)),
                        ("name".to_owned(), s("F32_LE")),
                    ]),
                ),
                property(0x10003, "rate", Native::I32(rate.cast_signed())),
                property(0x10004, "channels", Native::I32(channels.cast_signed())),
            ]),
        )])
    }

    /// What every stream's capture begins with: The connection, the link to
    /// node `peer`, the chosen format and the state it reached.
    pub(crate) fn opening(mechanism: &'static str, at_ns: u64, peer: u32) -> Vec<Record> {
        vec![
            record(
                mechanism,
                "stream_connect",
                at_ns,
                vec![
                    ("direction", s("input")),
                    (
                        "target",
                        Native::Map(vec![("default_sink".to_owned(), Native::Bool(true))]),
                    ),
                    ("accepted_formats", Native::List(vec![format(48_000, 1)])),
                ],
            ),
            record(
                mechanism,
                "link",
                at_ns + MS,
                vec![
                    ("link_id", Native::U32(140)),
                    ("peer_node", Native::U32(peer)),
                    ("peer_name", s("alsa_output.example")),
                    ("peer_media_class", s("Audio/Sink")),
                ],
            ),
            record(
                mechanism,
                "param_changed",
                at_ns + 2 * MS,
                vec![
                    (
                        "id",
                        Native::Map(vec![
                            ("raw".to_owned(), Native::U32(4)),
                            ("name".to_owned(), s("Format")),
                        ]),
                    ),
                    ("param", format(48_000, 1)),
                ],
            ),
            record(
                mechanism,
                "state_changed",
                at_ns + 3 * MS,
                vec![("old", s("paused")), ("new", s("streaming"))],
            ),
        ]
    }

    /// One buffer of the monitor stream, with a time report.
    pub(crate) fn buffer(arrival_ns: u64, first_frame: u64) -> Record {
        stamped(
            record(
                super::MONITOR,
                "buffer",
                arrival_ns,
                vec![
                    ("frames", Native::U64(1024)),
                    ("first_frame", Native::U64(first_frame)),
                    (
                        "stream_time",
                        stream_time(i64::try_from(arrival_ns).unwrap() - 300_000, 480),
                    ),
                ],
            ),
            &[
                ("observed", ClockSource::InstrumentArrival, arrival_ns),
                (
                    "stream_time_now",
                    ClockSource::KernelMonotonic,
                    arrival_ns - 300_000,
                ),
            ],
        )
    }

    /// A marker the detector found, whose first frame arrived at `start_ns`.
    pub(crate) fn detected(index: u32, first_frame: u64, start_ns: u64) -> Record {
        stamped(
            record(
                super::MONITOR,
                "marker_detected",
                start_ns - 2 * MS,
                vec![
                    ("index", Native::U32(index)),
                    ("first_frame", Native::U64(first_frame)),
                    ("score", Native::F64(0.997)),
                    ("uncertainty_ns", Native::U64(21_333_333)),
                    ("stream_time", stream_time(0, 480)),
                ],
            ),
            &[
                (
                    "observed",
                    ClockSource::InstrumentArrival,
                    start_ns - 2 * MS,
                ),
                ("marker_start", ClockSource::InstrumentArrival, start_ns),
            ],
        )
    }

    pub(crate) fn detector(listening: Native, expected: Option<u32>) -> Record {
        record(
            super::MONITOR,
            "detector",
            0,
            vec![
                ("marker", s("mls-11x2")),
                ("expected", expected.map_or(Native::Null, Native::U32)),
                ("listening", listening),
            ],
        )
    }

    /// A buffer the driver wrote, asked for at `requested_ns`.
    pub(crate) fn written(requested_ns: u64, first_frame: u64) -> Record {
        stamped(
            record(
                super::PLAY,
                "buffer_written",
                requested_ns,
                vec![
                    ("frames", Native::U64(1024)),
                    ("first_frame", Native::U64(first_frame)),
                    ("stream_time", stream_time(0, 2048)),
                ],
            ),
            &[
                ("requested", ClockSource::InstrumentArrival, requested_ns),
                (
                    "written",
                    ClockSource::InstrumentArrival,
                    requested_ns + 40_000,
                ),
            ],
        )
    }

    /// The record of marker `index` having begun with the buffer handed to
    /// the graph at `written_ns`.
    pub(crate) fn played(index: u32, first_frame: u64, written_ns: u64) -> Record {
        stamped(
            record(
                super::PLAY,
                "marker_played",
                written_ns - 40_000,
                vec![
                    ("index", Native::U32(index)),
                    ("first_frame", Native::U64(first_frame)),
                    ("stream_time", stream_time(0, 2048)),
                ],
            ),
            &[
                (
                    "requested",
                    ClockSource::InstrumentArrival,
                    written_ns - 40_000,
                ),
                ("written", ClockSource::InstrumentArrival, written_ns),
            ],
        )
    }

    pub(crate) fn action(repeat: u32) -> Record {
        record(
            super::PLAY,
            "action",
            0,
            vec![
                ("action", s("play_marker")),
                ("marker", s("mls-11x2")),
                ("level_dbfs", Native::F64(-40.0)),
                ("repeat", Native::U32(repeat)),
                ("interval_frames", Native::U64(48_000)),
            ],
        )
    }

    /// A driver capture's records: `markers` played a second apart from
    /// `first_written_ns`, into node `peer`.
    pub(crate) fn driven(markers: u32, first_written_ns: u64, peer: u32) -> Vec<Record> {
        let mut records = vec![action(markers)];
        records.extend(opening(super::PLAY, first_written_ns - 500 * MS, peer));
        for index in 0..markers {
            let written_ns = first_written_ns + u64::from(index) * 1000 * MS;
            let first_frame = 24_576 + u64::from(index) * 48_128;
            records.push(written(written_ns - 40_000, first_frame));
            records.push(played(index, first_frame, written_ns));
        }
        records
    }

    /// A watcher capture's records: A marker heard `latency_ns` after each
    /// of `heard` markers a second apart from `first_written_ns`.
    pub(crate) fn watched(
        heard: u32,
        first_written_ns: u64,
        latency_ns: u64,
        peer: u32,
    ) -> Vec<Record> {
        let mut records = opening(super::MONITOR, first_written_ns - 900 * MS, peer);
        for index in 0..4u64 {
            records.push(buffer(
                first_written_ns - 800 * MS + index * 21_333_333,
                index * 1024,
            ));
        }
        records.push(detector(Native::Bool(true), None));
        for index in 0..heard {
            let start_ns = first_written_ns + u64::from(index) * 1000 * MS + latency_ns;
            records.push(detected(
                index,
                40_000 + u64::from(index) * 48_000,
                start_ns,
            ));
        }
        records
    }
}

#[cfg(test)]
mod tests {
    use super::sample::{MS, driven, watched};
    use super::*;

    const T0: u64 = 5_000_000 * MS;

    #[test]
    fn every_marker_played_is_paired_with_the_marker_heard_after_it() {
        let report = pair(&driven(3, T0, 48), &watched(3, T0, 43 * MS, 48));
        assert!(report.closed());
        assert_eq!(report.pairs.len(), 3);
        assert_eq!(report.heard_count(), 3);
        assert_eq!(report.unpaired_heard.len(), 0);
        assert_eq!(report.same_node, Some(true));

        let figures = report.played_to_heard.as_ref().unwrap();
        assert_eq!(figures.count, 3);
        assert_eq!(figures.median_ns, 43 * MS);
        assert_eq!(report.played_to_heard_uncertainty_ns, Some(21_333_333));
        let first = report.pairs[0].played_to_heard.as_ref().unwrap();
        assert!(!first.spans_two_clocks);
        assert_eq!(first.start.clock, ClockSource::InstrumentArrival);
        assert_eq!(first.uncertainty_ns, Some(21_333_333));

        // What PipeWire reported stays what PipeWire reported: 2048 ticks of
        // 1/48000 s for the play stream, 480 for the monitor's.
        assert_eq!(
            report.play_reported_delay.as_ref().unwrap().median_ns,
            42_666_666
        );
        assert_eq!(
            report.monitor_reported_delay.as_ref().unwrap().median_ns,
            10 * MS
        );

        let said = loop_text(&report);
        assert!(said.contains("3 of 3 markers played were heard"), "{said}");
        assert!(said.contains("heard after 43.000 ms"), "{said}");
        assert!(said.contains("give or take 21.333 ms"), "{said}");
        assert!(said.contains("Both streams were linked to one node"));
        assert!(said.contains("Reported by PipeWire"));
        assert!(
            said.contains("F32_LE (283), 48000 Hz, 1 channel(s)"),
            "{said}"
        );
    }

    #[test]
    fn a_marker_that_was_not_heard_is_listed_and_given_no_time() {
        // The watcher heard the first and the third only.
        let mut watch = watched(3, T0, 43 * MS, 48);
        let second = watch
            .iter()
            .position(|record| {
                record.member == "marker_detected" && number(record, "index") == Some(1)
            })
            .unwrap();
        watch.remove(second);
        let report = pair(&driven(3, T0, 48), &watch);
        assert!(!report.closed());
        assert_eq!(report.heard_count(), 2);
        assert!(report.pairs[1].heard_record.is_none());
        assert!(report.pairs[1].played_to_heard.is_none());
        // The third marker heard is not taken for the second played.
        assert!(report.pairs[2].heard_record.is_some());
        assert_eq!(report.played_to_heard.as_ref().unwrap().count, 2);
        let said = loop_text(&report);
        assert!(said.contains("2 of 3 markers played were heard"), "{said}");
        assert!(said.contains("marker 1: not heard"), "{said}");
    }

    #[test]
    fn a_marker_heard_before_any_was_played_answers_none() {
        let mut watch = watched(1, T0, 43 * MS, 48);
        watch.push(sample::detected(9, 100, T0 - 300 * MS));
        let report = pair(&driven(1, T0, 48), &watch);
        assert!(report.closed());
        assert_eq!(report.unpaired_heard.len(), 1);
        assert!(loop_text(&report).contains("answer no marker played"));

        // Nothing played, nothing closed.
        let nothing = pair(&[], &watch);
        assert!(!nothing.closed());
        assert_eq!(nothing.unpaired_heard.len(), 2);
    }

    #[test]
    fn two_streams_on_different_nodes_are_said_to_be() {
        let report = pair(&driven(1, T0, 48), &watched(1, T0, 43 * MS, 61));
        assert_eq!(report.same_node, Some(false));
        assert!(loop_text(&report).contains("different nodes"));

        let mut unlinked = watched(1, T0, 43 * MS, 48);
        unlinked.retain(|record| record.member != "link");
        let report = pair(&driven(1, T0, 48), &unlinked);
        assert_eq!(report.same_node, None);
    }

    #[test]
    fn a_stream_is_read_from_its_own_records_in_their_own_terms() {
        let seen = listened(&watched(2, T0, 43 * MS, 48));
        assert_eq!(seen.stream.buffers, 4);
        assert_eq!(seen.stream.frames, 4096);
        assert_eq!(seen.stream.states, ["streaming"]);
        assert_eq!(seen.stream.peers[0].node, 48);
        assert_eq!(
            seen.stream.peers[0].media_class.as_deref(),
            Some("Audio/Sink")
        );
        assert_eq!(
            seen.stream.chosen,
            Some(AudioFormat {
                sample_format: Some(0x11b),
                sample_format_name: Some("F32_LE".to_owned()),
                rate: Some(48_000),
                channels: Some(1),
            })
        );
        assert_eq!(seen.stream.offered.len(), 1);
        assert_eq!(seen.stream.reported_delay.as_ref().unwrap().count, 4);
        assert_eq!(seen.listening, Some(true));
        assert_eq!(seen.heard.len(), 2);

        let run = play_run(&driven(2, T0, 48));
        assert_eq!(run.repeat, Some(2));
        assert_eq!(run.level_dbfs, Some(-40.0));
        assert_eq!(run.played.len(), 2);
        assert_eq!(run.played[1].written_ns, Some(T0 + 1000 * MS));
        assert_eq!(run.stream.buffers, 2);
        // A capture of one holds nothing of the other.
        assert_eq!(play_run(&watched(2, T0, MS, 48)).played.len(), 0);
        assert_eq!(listened(&driven(2, T0, 48)).stream.buffers, 0);
    }

    #[test]
    fn a_detector_that_did_not_listen_says_why_in_the_records_words() {
        let mut watch = watched(0, T0, MS, 48);
        watch.retain(|record| record.member != "detector");
        watch.push(sample::detector(
            Native::not_read("the stream's rate is 44100 Hz"),
            Some(5),
        ));
        let seen = listened(&watch);
        assert_eq!(seen.listening, Some(false));
        assert_eq!(seen.expected, Some(5));
        assert_eq!(
            seen.not_listening.as_deref(),
            Some("the stream's rate is 44100 Hz")
        );
        assert!(listened_text(&seen).contains("Not looked for (the stream's rate is 44100 Hz)"));
    }

    #[test]
    fn a_reported_delay_is_ticks_at_the_reports_own_rate_and_never_a_negative_length() {
        assert_eq!(
            reported_delay_ns(Some(&sample::stream_time(0, 1024))),
            Some(21_333_333)
        );
        assert_eq!(reported_delay_ns(Some(&sample::stream_time(0, 0))), Some(0));
        assert_eq!(reported_delay_ns(Some(&sample::stream_time(0, -5))), None);
        assert_eq!(
            reported_delay_ns(Some(&Native::not_read("no time yet"))),
            None
        );
        assert_eq!(reported_delay_ns(None), None);
    }

    #[test]
    fn each_series_of_one_capture_is_on_one_clock_and_the_pair_across_two_is_left_whole() {
        let watch = watched(1, T0, MS, 48);
        let series = stream_series(&watch);
        let named = |name: &str| series.iter().find(|s| s.name == name).unwrap();
        let arrivals = named(MONITOR_BUFFER_INTERVAL);
        assert_eq!(arrivals.spans.len(), 3);
        assert!(arrivals.spans.iter().all(|span| {
            !span.spans_two_clocks && span.start.clock == ClockSource::InstrumentArrival
        }));
        let reports = named(MONITOR_STREAM_TIME_INTERVAL);
        assert!(reports.spans.iter().all(|span| {
            !span.spans_two_clocks && span.start.clock == ClockSource::KernelMonotonic
        }));
        // One span across the two clocks, with no length, for the gatherer
        // to refuse.
        let across = named(MONITOR_STREAM_TIME_TO_ARRIVAL);
        assert_eq!(across.spans.len(), 1);
        assert!(across.spans[0].spans_two_clocks);
        assert_eq!(across.spans[0].elapsed_ns(), None);

        let drive = driven(3, T0, 48);
        let series = stream_series(&drive);
        let named = |name: &str| series.iter().find(|s| s.name == name).unwrap();
        assert_eq!(named(PLAY_BUFFER_INTERVAL).spans.len(), 2);
        assert_eq!(
            named(PLAY_REQUESTED_TO_WRITTEN).spans[0].elapsed_ns(),
            Some(40_000)
        );
        let [play_delay, monitor_delay] = reported_delays(&drive);
        assert_eq!(play_delay.lengths_ns.len(), 3);
        assert_eq!(monitor_delay.lengths_ns.len(), 0);
    }
}
