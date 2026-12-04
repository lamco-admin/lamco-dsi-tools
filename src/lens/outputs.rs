//! What a capture holds about the outputs: Each output as each interface
//! describes it, and what a change of one took.
//!
//! Five dissectors write the records read here. `wayland-outputs` records the
//! `wl_output` and `xdg_output` events of every output, `wlr-output-management`
//! the heads and modes the wlroots protocol announces, `kde-output-device`
//! the devices and modes `KWin` announces through `kde_output_device_v2`, and
//! `mutter-display-config` and `kscreen` the answer of the display
//! configuration interface GNOME and KDE each keep on the session bus. Each
//! is read in its own terms and listed under its own name: An output that two
//! interfaces describe is listed twice, and nothing here merges the two or
//! decides between them.
//!
//! A change is what `dsido output set` did: A configuration tested where the
//! interface has a test, applied and put back, each with when it was asked
//! and when the desktop answered. Three drivers write one, each through its
//! desktop's own interface and in that interface's words: `set-wlr-output`
//! (answers `succeeded`, `failed`, `cancelled`), `set-mutter-display-config`
//! (a method that `returned` or answered with an `error`) and
//! `set-kde-output` (`applied` or `failed`, and no test). The requests have
//! one shape on all three, which is what is read here. The events the change
//! caused are in the same capture, and in the capture of a watcher that ran
//! meanwhile.

use std::fmt::Write;

use serde::Serialize;

use crate::record::{Native, Record};
use crate::timing::{ClockSource, MeasuredDuration, Stamp};

pub(crate) const WAYLAND: &str = "wayland-outputs";
pub(crate) const WLR: &str = "wlr-output-management";
pub(crate) const KDE: &str = "kde-output-device";
pub(crate) const MUTTER: &str = "mutter-display-config";
pub(crate) const KSCREEN: &str = "kscreen";
/// The drivers' mechanism identifiers.
pub(crate) const SET: &str = "set-wlr-output";
pub(crate) const SET_MUTTER: &str = "set-mutter-display-config";
pub(crate) const SET_KDE: &str = "set-kde-output";
/// Every driver that changes an output.
pub(crate) const SETS: [&str; 3] = [SET, SET_MUTTER, SET_KDE];

/// The members that are a desktop's answer to a configuration. `KWin`'s
/// `configuration.failure_reason` comes before its answer and is none.
const ANSWERS: [&str; 6] = [
    "configuration.succeeded",
    "configuration.failed",
    "configuration.cancelled",
    "configuration.returned",
    "configuration.error",
    "configuration.applied",
];

/// Whether an answer, by the word its interface has for it, says that the
/// desktop took the configuration.
pub(crate) fn took(answer: &str) -> bool {
    matches!(answer, "succeeded" | "returned" | "applied")
}

/// The names of the figures.
pub(crate) const TEST_TO_ANSWERED: &str = "output.test_to_answered";
pub(crate) const APPLY_TO_ANSWERED: &str = "output.apply_to_answered";
pub(crate) const RESTORE_TO_ANSWERED: &str = "output.restore_to_answered";
pub(crate) const APPLY_TO_HEAD_EVENT: &str = "output.apply_to_head_event";
pub(crate) const APPLY_TO_DONE: &str = "output.apply_to_done";
pub(crate) const APPLY_TO_DEVICE_EVENT: &str = "output.apply_to_device_event";
pub(crate) const APPLY_TO_MONITORS_CHANGED: &str = "output.apply_to_monitors_changed";
pub(crate) const APPLY_TO_WL_OUTPUT: &str = "output.apply_to_wl_output_event";
pub(crate) const APPLY_TO_CAST_FORMAT: &str = "output.apply_to_cast_format";
pub(crate) const APPLY_TO_BUFFER_SIZE: &str = "output.apply_to_capture_buffer_size";

const ABOUT_TEST: &str = "from a configuration's test being asked to the compositor's answer";
const ABOUT_APPLY: &str = "from a configuration being applied to the compositor's answer";
const ABOUT_RESTORE: &str = "from the prior state being applied again to the compositor's answer";
const ABOUT_HEAD_EVENT: &str = "from a configuration being applied or restored to the first \
                                head event that reports the new state";
const ABOUT_DONE: &str = "from a configuration being applied or restored to the manager's \
                          `done`, which closes the new state";
const ABOUT_DEVICE_EVENT: &str = "from a configuration being applied or restored on KWin to the \
                                  first kde_output_device_v2 event that reports the new state";
const ABOUT_MONITORS_CHANGED: &str = "from a configuration being applied or restored on GNOME to \
                                      Mutter's MonitorsChanged signal";
const ABOUT_WL_OUTPUT: &str = "from a configuration being applied or restored to the first \
                               wl_output or xdg_output event an independent client received";
const ABOUT_CAST_FORMAT: &str = "from a configuration being applied or restored to a screen \
                                 cast's stream settling on a format again";
const ABOUT_BUFFER_SIZE: &str = "from a configuration being applied or restored to a capture \
                                 protocol describing a buffer of another size";

fn text<'a>(record: &'a Record, key: &str) -> Option<&'a str> {
    record.field(key).and_then(Native::as_str)
}

fn number(value: Option<&Native>) -> Option<i64> {
    match value? {
        Native::I32(v) => Some(i64::from(*v)),
        Native::I64(v) => Some(*v),
        Native::U32(v) => Some(i64::from(*v)),
        Native::U64(v) => i64::try_from(*v).ok(),
        // Mutter sends a refresh rate as a floating-point number.
        Native::F64(v) => Some(v.round() as i64),
        _ => None,
    }
}

fn float(value: Option<&Native>) -> Option<f64> {
    match value? {
        Native::F64(v) => Some(*v),
        other => number(Some(other)).map(|v| v as f64),
    }
}

/// One output as one interface describes it. What the interface did not send
/// is absent.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub(crate) struct OutputSeen {
    /// The dissector the description came from.
    pub source: String,
    /// The interface's own number for the output: The registry's name for
    /// the `wl_output` global, the head's number, or its place in a list.
    pub id: u64,
    pub name: Option<String>,
    pub enabled: Option<bool>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    /// In millihertz.
    pub refresh_mhz: Option<i64>,
    pub scale: Option<f64>,
    pub logical_width: Option<i64>,
    pub logical_height: Option<i64>,
    pub modes: usize,
    /// The records the description rests on.
    pub records: Vec<usize>,
}

impl OutputSeen {
    /// Whether the interface gave the output a current mode.
    pub(crate) fn has_mode(&self) -> bool {
        self.width.is_some() && self.height.is_some()
    }
}

fn entry<'a>(outputs: &'a mut Vec<OutputSeen>, source: &str, id: u64) -> &'a mut OutputSeen {
    if let Some(at) = outputs
        .iter()
        .position(|output| output.source == source && output.id == id)
    {
        return &mut outputs[at];
    }
    outputs.push(OutputSeen {
        source: source.to_owned(),
        id,
        ..OutputSeen::default()
    });
    let last = outputs.len() - 1;
    &mut outputs[last]
}

fn wayland_outputs(records: &[Record], outputs: &mut Vec<OutputSeen>) {
    for (index, record) in records.iter().enumerate() {
        if record.mechanism_id != WAYLAND {
            continue;
        }
        let Some(resource) = &record.resource else {
            continue;
        };
        let output = entry(outputs, WAYLAND, resource.id);
        output.records.push(index);
        match record.member.as_str() {
            "wl_output.mode" => {
                output.modes += 1;
                let current = record
                    .payload
                    .at(&["flags", "names"])
                    .and_then(Native::as_list)
                    .is_some_and(|names| names.iter().any(|n| n.as_str() == Some("current")));
                if current {
                    output.width = number(record.field("width"));
                    output.height = number(record.field("height"));
                    output.refresh_mhz = number(record.field("refresh"));
                }
            }
            "wl_output.scale" => output.scale = float(record.field("factor")),
            "wl_output.name" | "xdg_output.name" => {
                output.name = text(record, "name").map(str::to_owned);
            }
            "xdg_output.logical_size" => {
                output.logical_width = number(record.field("width"));
                output.logical_height = number(record.field("height"));
            }
            _ => {}
        }
    }
}

/// A mode of `wlr-output-management`, as its events have described it so far.
#[derive(Default)]
struct ModeSeen {
    id: u64,
    width: Option<i64>,
    height: Option<i64>,
    refresh_mhz: Option<i64>,
}

fn wlr_heads(records: &[Record], mechanism: &str, outputs: &mut Vec<OutputSeen>) {
    // Each mode's size and rate, by its number, as the mode events gave them.
    let mut modes: Vec<ModeSeen> = Vec::new();
    let mut current: Vec<(u64, u64)> = Vec::new();
    for (index, record) in records.iter().enumerate() {
        if record.mechanism_id != mechanism {
            continue;
        }
        let member = record.member.as_str();
        if let Some(event) = member.strip_prefix("mode.") {
            let Some(mode) = record.field("mode").and_then(Native::as_u64) else {
                continue;
            };
            if !modes.iter().any(|known| known.id == mode) {
                modes.push(ModeSeen {
                    id: mode,
                    ..ModeSeen::default()
                });
            }
            let Some(known) = modes.iter_mut().find(|known| known.id == mode) else {
                continue;
            };
            match event {
                "size" => {
                    known.width = number(record.field("width"));
                    known.height = number(record.field("height"));
                }
                "refresh" => known.refresh_mhz = number(record.field("refresh")),
                _ => {}
            }
            continue;
        }
        let Some(event) = member.strip_prefix("head.") else {
            continue;
        };
        let Some(head) = record.field("head").and_then(Native::as_u64) else {
            continue;
        };
        let output = entry(outputs, mechanism, head);
        output.records.push(index);
        match event {
            "name" => output.name = text(record, "name").map(str::to_owned),
            "enabled" => output.enabled = number(record.field("enabled")).map(|v| v != 0),
            "mode" => output.modes += 1,
            "scale" => output.scale = float(record.field("scale")),
            "current_mode" => {
                if let Some(mode) = record.field("mode").and_then(Native::as_u64) {
                    current.retain(|(of, _)| *of != head);
                    current.push((head, mode));
                }
            }
            _ => {}
        }
    }
    for (head, mode) in current {
        let Some(known) = modes.iter().find(|known| known.id == mode) else {
            continue;
        };
        let output = entry(outputs, mechanism, head);
        (output.width, output.height, output.refresh_mhz) =
            (known.width, known.height, known.refresh_mhz);
    }
}

/// `kde_output_device_v2`: Each device is an output, by the registry's name
/// for its global or by the number of the object the output device registry
/// handed out, and announces its modes as objects whose size and rate
/// follow in events of their own. `device.current_mode` names the one in
/// use. A mode's number is its object's and is used again once the mode was
/// removed, so the events are read in order.
fn kde_devices(records: &[Record], outputs: &mut Vec<OutputSeen>) {
    let mut modes: Vec<ModeSeen> = Vec::new();
    // The mode each device named as current, as it was described when the
    // device named it or later.
    let mut current: Vec<(u64, u64)> = Vec::new();
    for (index, record) in records.iter().enumerate() {
        if record.mechanism_id != KDE {
            continue;
        }
        let member = record.member.as_str();
        if let Some(event) = member.strip_prefix("mode.") {
            let Some(mode) = record.field("mode").and_then(Native::as_u64) else {
                continue;
            };
            match event {
                "removed" => modes.retain(|known| known.id != mode),
                "size" | "refresh" => {
                    if !modes.iter().any(|known| known.id == mode) {
                        modes.push(ModeSeen {
                            id: mode,
                            ..ModeSeen::default()
                        });
                    }
                    let Some(known) = modes.iter_mut().find(|known| known.id == mode) else {
                        continue;
                    };
                    if event == "size" {
                        known.width = number(record.field("width"));
                        known.height = number(record.field("height"));
                    } else {
                        known.refresh_mhz = number(record.field("refresh"));
                    }
                }
                _ => {}
            }
            continue;
        }
        let Some(event) = member.strip_prefix("device.") else {
            continue;
        };
        let Some(device) = record.field("device").and_then(Native::as_u64) else {
            continue;
        };
        let output = entry(outputs, KDE, device);
        output.records.push(index);
        match event {
            "name" => output.name = text(record, "name").map(str::to_owned),
            "enabled" => output.enabled = number(record.field("enabled")).map(|v| v != 0),
            "mode" => output.modes += 1,
            "scale" => output.scale = float(record.field("factor")),
            "current_mode" => {
                if let Some(mode) = record.field("mode").and_then(Native::as_u64) {
                    current.retain(|(of, _)| *of != device);
                    current.push((device, mode));
                }
            }
            _ => {}
        }
    }
    for (device, mode) in current {
        let Some(known) = modes.iter().find(|known| known.id == mode) else {
            continue;
        };
        let output = entry(outputs, KDE, device);
        (output.width, output.height, output.refresh_mhz) =
            (known.width, known.height, known.refresh_mhz);
    }
}

/// Mutter's `GetCurrentState`: Each monitor is `((connector, vendor,
/// product, serial), modes, properties)`, and each mode `(id, width, height,
/// refresh, preferred_scale, supported_scales, properties)`, where the
/// properties of the mode in use hold `is-current`.
fn mutter_monitors(records: &[Record], outputs: &mut Vec<OutputSeen>) {
    for (index, record) in records.iter().enumerate() {
        if record.mechanism_id != MUTTER || record.member != "current_state" {
            continue;
        }
        let monitors = record
            .field("monitors")
            .and_then(Native::as_list)
            .unwrap_or_default();
        for (place, monitor) in monitors.iter().enumerate() {
            let parts = monitor.as_list().unwrap_or_default();
            let output = entry(outputs, MUTTER, place as u64);
            output.records.push(index);
            output.name = parts
                .first()
                .and_then(Native::as_list)
                .and_then(<[Native]>::first)
                .and_then(Native::as_str)
                .map(str::to_owned);
            let modes = parts.get(1).and_then(Native::as_list).unwrap_or_default();
            output.modes = modes.len();
            let in_use = modes.iter().filter_map(Native::as_list).find(|mode| {
                matches!(
                    mode.get(6).and_then(|props| props.get("is-current")),
                    Some(Native::Bool(true))
                )
            });
            if let Some(mode) = in_use {
                output.width = number(mode.get(1));
                output.height = number(mode.get(2));
                output.refresh_mhz = float(mode.get(3)).map(|hz| (hz * 1000.0).round() as i64);
            }
        }
    }
}

/// The members of a collection `KScreen` sends: The items of a list, or the
/// values of a map keyed by identifier. Its JSON form writes outputs and
/// modes as lists, and its own model keeps both as maps by identifier, so
/// either is read.
fn collected(value: Option<&Native>) -> Vec<&Native> {
    match value {
        Some(Native::List(items)) => items.iter().collect(),
        Some(Native::Map(entries)) => entries.iter().map(|(_, entry)| entry).collect(),
        _ => Vec::new(),
    }
}

/// `KScreen`'s `getConfig`: A map whose `outputs` holds one map for each
/// output, with `name`, `enabled`, `scale`, `currentModeId` and its `modes`,
/// a mode being a map with `id`, `size` and `refreshRate`.
///
/// This reading has not been held against an answer from a live session.
/// It takes each value by its key and takes nothing for granted: A value
/// that is missing or of another kind leaves that one fact unread, and an
/// answer of another shape describes no output, which the health summary
/// says. The record holds the answer as sent, with its signature in the
/// `reply` record, for checking this against.
fn kscreen_outputs(records: &[Record], outputs: &mut Vec<OutputSeen>) {
    for (index, record) in records.iter().enumerate() {
        if record.mechanism_id != KSCREEN || record.member != "config" {
            continue;
        }
        for (place, described) in collected(record.field("outputs")).into_iter().enumerate() {
            let output = entry(outputs, KSCREEN, place as u64);
            output.records.push(index);
            output.name = described
                .get("name")
                .and_then(Native::as_str)
                .map(str::to_owned);
            output.enabled = match described.get("enabled") {
                Some(Native::Bool(enabled)) => Some(*enabled),
                _ => None,
            };
            output.scale = float(described.get("scale"));
            let modes = collected(described.get("modes"));
            output.modes = modes.len();
            let current = described.get("currentModeId").map(Native::to_text);
            let in_use = modes
                .iter()
                .find(|mode| mode.get("id").map(Native::to_text) == current);
            if let Some(mode) = in_use.filter(|_| current.is_some()) {
                output.width = number(mode.at(&["size", "width"]));
                output.height = number(mode.at(&["size", "height"]));
                output.refresh_mhz =
                    float(mode.get("refreshRate")).map(|hz| (hz * 1000.0).round() as i64);
            }
        }
    }
}

/// Every output a capture's records describe, each under the interface that
/// described it.
pub(crate) fn described(records: &[Record]) -> Vec<OutputSeen> {
    let mut outputs = Vec::new();
    wayland_outputs(records, &mut outputs);
    wlr_heads(records, WLR, &mut outputs);
    kde_devices(records, &mut outputs);
    mutter_monitors(records, &mut outputs);
    kscreen_outputs(records, &mut outputs);
    outputs
}

fn output_line(output: &OutputSeen) -> String {
    let mut line = format!(
        "  {} {}",
        output.name.as_deref().unwrap_or("(sent no name)"),
        match output.enabled {
            Some(false) => "(disabled)",
            _ => "",
        }
    )
    .trim_end()
    .to_owned();
    match (output.width, output.height) {
        (Some(width), Some(height)) => {
            let _ = write!(line, ": {width}x{height}");
            if let Some(mhz) = output.refresh_mhz {
                let _ = write!(line, " at {:.3} Hz", mhz as f64 / 1000.0);
            }
        }
        _ => line.push_str(": no current mode sent"),
    }
    if let Some(scale) = output.scale {
        let _ = write!(line, ", scale {scale}");
    }
    if let (Some(width), Some(height)) = (output.logical_width, output.logical_height) {
        let _ = write!(line, ", logical size {width}x{height}");
    }
    let _ = write!(
        line,
        ", {} mode{}",
        output.modes,
        if output.modes == 1 { "" } else { "s" }
    );
    line
}

/// The outputs as text for a person, grouped by the interface that described
/// them.
pub(crate) fn described_text(outputs: &[OutputSeen]) -> String {
    let mut out = String::new();
    let mut sources: Vec<&str> = Vec::new();
    for output in outputs {
        if !sources.contains(&output.source.as_str()) {
            sources.push(&output.source);
        }
    }
    if sources.is_empty() {
        out.push_str("No output was described by any interface that was read.\n");
    }
    for source in sources {
        let _ = writeln!(out, "{source}:");
        for output in outputs.iter().filter(|output| output.source == source) {
            let _ = writeln!(out, "{}", output_line(output));
        }
    }
    out
}

/// One configuration the driver asked for, and the compositor's answer.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Configuration {
    /// The index of the `test` or `apply` record.
    pub record: usize,
    /// `test`, `apply` or `restore`.
    pub purpose: String,
    /// The answer in the interface's own word: `succeeded`, `failed` or
    /// `cancelled` of wlr-output-management, `returned` or `error` of
    /// Mutter, `applied` or `failed` of `KWin`. Absent when no answer came.
    pub answer: Option<String>,
    /// What the desktop said with a refusal, when it said anything: The
    /// error Mutter answered with, or the reason `KWin` sent.
    pub said: Option<String>,
    pub requested_to_answered: Option<MeasuredDuration>,
}

/// What a driver capture holds.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct SetSummary {
    /// The driver the change went through, by its mechanism identifier.
    pub driver: Option<String>,
    /// Why the change was not tested first, on a route that has no test.
    pub not_tested_because: Option<String>,
    pub output: Option<String>,
    /// What was asked for, as the `action` record holds it.
    pub asked: Option<String>,
    pub test_only: bool,
    pub configurations: Vec<Configuration>,
    /// Whether the last record of the head's state says it is what it was.
    pub restored: Option<bool>,
    pub before: Option<String>,
    pub after: Option<String>,
}

fn is_set(record: &Record) -> bool {
    SETS.contains(&record.mechanism_id.as_ref())
}

fn is_answer(record: &Record) -> bool {
    ANSWERS.contains(&record.member.as_str())
}

/// What a desktop said with a refusal: Mutter's error, by name and message,
/// or the reason `KWin` sent before its `failed`.
fn said_with(answer: &Record, records: &[Record]) -> Option<String> {
    if let Some(error) = answer.field("error") {
        let name = error.get("name").and_then(Native::as_str)?;
        return Some(match error.get("message").and_then(Native::as_str) {
            Some(message) => format!("{name}: {message}"),
            None => name.to_owned(),
        });
    }
    let number = answer.field("configuration").and_then(Native::as_u64);
    records
        .iter()
        .filter(|r| is_set(r) && r.member == "configuration.failure_reason")
        .find(|r| r.field("configuration").and_then(Native::as_u64) == number)
        .and_then(|r| text(r, "reason"))
        .map(str::to_owned)
}

/// Whether a capture's records hold an output change.
pub(crate) fn holds_set(records: &[Record]) -> bool {
    records.iter().any(is_set)
}

fn arrival(record: &Record) -> Stamp {
    Stamp {
        clock: ClockSource::InstrumentArrival,
        value_ns: record.instrument_arrival_ns,
        role: "arrived".to_owned(),
    }
}

/// The time a configuration was asked for, from its record.
fn requested(record: &Record) -> Option<Stamp> {
    record.stamp("requested").cloned()
}

/// The state a `state_before` or `state_after` record holds, on one line.
fn state_text(record: &Record) -> String {
    let mode = record.field("mode");
    let size = match (
        number(mode.and_then(|m| m.get("width"))),
        number(mode.and_then(|m| m.get("height"))),
    ) {
        (Some(width), Some(height)) => format!("{width}x{height}"),
        _ => "no mode".to_owned(),
    };
    let refresh = number(mode.and_then(|m| m.get("refresh"))).map_or_else(String::new, |mhz| {
        format!(" at {:.3} Hz", mhz as f64 / 1000.0)
    });
    let scale = float(record.field("scale")).map_or_else(String::new, |s| format!(", scale {s}"));
    let transform = record
        .payload
        .at(&["transform", "name"])
        .and_then(Native::as_str)
        .map_or_else(String::new, |name| format!(", transform {name}"));
    format!("{size}{refresh}{scale}{transform}")
}

/// Summarize the driver records of a capture.
pub(crate) fn set_summary(records: &[Record]) -> SetSummary {
    let of_driver = || records.iter().enumerate().filter(|(_, r)| is_set(r));
    let action = of_driver()
        .find(|(_, r)| r.member == "action")
        .map(|(_, r)| r);
    let answers: Vec<&Record> = of_driver()
        .map(|(_, r)| r)
        .filter(|r| is_answer(r))
        .collect();
    let configurations = of_driver()
        .filter(|(_, r)| matches!(r.member.as_str(), "test" | "apply"))
        .map(|(index, asked)| {
            let number = asked.field("configuration").and_then(Native::as_u64);
            let answer = answers
                .iter()
                .find(|a| a.field("configuration").and_then(Native::as_u64) == number);
            Configuration {
                record: index,
                purpose: text(asked, "purpose").unwrap_or(&asked.member).to_owned(),
                answer: answer
                    .and_then(|a| a.member.strip_prefix("configuration."))
                    .map(str::to_owned),
                said: answer.and_then(|a| said_with(a, records)),
                requested_to_answered: answer
                    .and_then(|a| Some(MeasuredDuration::between(requested(asked)?, arrival(a)))),
            }
        })
        .collect();
    let state = |member: &str| {
        of_driver()
            .filter(|(_, r)| r.member == member)
            .map(|(_, r)| r)
            .next_back()
    };
    SetSummary {
        driver: of_driver()
            .next()
            .map(|(_, r)| r.mechanism_id.clone().into_owned()),
        not_tested_because: action
            .and_then(|r| r.field("tested"))
            .and_then(Native::why_not_read)
            .map(str::to_owned),
        output: action.and_then(|r| text(r, "output")).map(str::to_owned),
        asked: action.and_then(|r| r.field("set")).map(Native::to_text),
        test_only: action.is_some_and(|r| matches!(r.field("test_only"), Some(Native::Bool(true)))),
        configurations,
        restored: state("state_after").and_then(|r| match r.field("restored") {
            Some(Native::Bool(restored)) => Some(*restored),
            _ => None,
        }),
        before: state("state_before").map(state_text),
        after: state("state_after").map(state_text),
    }
}

/// The driver summary as text for a person.
#[cfg(any(test, feature = "outputs"))]
pub(crate) fn set_text(set: &SetSummary) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Output: {}",
        set.output.as_deref().unwrap_or("not recorded")
    );
    if let Some(before) = &set.before {
        let _ = writeln!(out, "Before: {before}");
    }
    if let Some(asked) = &set.asked {
        let _ = writeln!(out, "Asked for: {asked}");
    }
    for configuration in &set.configurations {
        let took = configuration
            .requested_to_answered
            .as_ref()
            .and_then(MeasuredDuration::elapsed_ns)
            .map_or_else(String::new, |ns| {
                format!(" after {:.3} ms", ns as f64 / 1e6)
            });
        let said = configuration
            .said
            .as_ref()
            .map_or_else(String::new, |said| format!(" ({said})"));
        let _ = writeln!(
            out,
            "  {}: {}{said}{took}",
            configuration.purpose,
            configuration
                .answer
                .as_deref()
                .unwrap_or("the compositor gave no answer")
        );
    }
    if let Some(why) = &set.not_tested_because {
        let _ = writeln!(out, "Not tested first: {why}.");
    }
    if set.test_only {
        out.push_str("Nothing was applied: The change was only tested.\n");
    }
    if let Some(after) = &set.after {
        let _ = writeln!(out, "After: {after}");
    }
    match set.restored {
        Some(true) => out.push_str("The output is in the state it was in before.\n"),
        Some(false) => out.push_str(
            "The output is NOT in the state it was in before. `state_before` in the capture \
             holds what it was.\n",
        ),
        None => {}
    }
    out
}

/// The durations of one figure, as they were measured.
#[derive(Debug, Clone)]
pub(crate) struct Series {
    pub name: &'static str,
    pub about: &'static str,
    pub spans: Vec<MeasuredDuration>,
}

/// Whether a record is the first sign, outside the driver, that a capture
/// stream is being described anew: The size a capture protocol asks a buffer
/// to have.
fn buffer_size(record: &Record) -> Option<(i64, i64)> {
    let described = matches!(
        (record.mechanism_id.as_ref(), record.member.as_str()),
        ("wlr-screencopy", "buffer") | ("ext-image-copy", "buffer_size")
    );
    if !described {
        return None;
    }
    Some((
        number(record.field("width"))?,
        number(record.field("height"))?,
    ))
}

/// What applying a configuration took, from the records of one or more
/// captures that share a clock: To the compositor's answer, to the events
/// the change caused, and to what a watcher or a capture running meanwhile
/// then saw.
///
/// What follows a request is looked for up to the next request, so that the
/// events a restore caused are not taken for the apply's.
pub(crate) fn change_series(records: &[Record]) -> Vec<Series> {
    let mut asked: Vec<(&Record, u64)> = records
        .iter()
        .filter(|r| is_set(r) && matches!(r.member.as_str(), "test" | "apply"))
        .filter_map(|r| Some((r, r.stamp("requested")?.value_ns)))
        .collect();
    asked.sort_by_key(|(_, at)| *at);
    let mut series: Vec<Series> = [
        (TEST_TO_ANSWERED, ABOUT_TEST),
        (APPLY_TO_ANSWERED, ABOUT_APPLY),
        (RESTORE_TO_ANSWERED, ABOUT_RESTORE),
        (APPLY_TO_HEAD_EVENT, ABOUT_HEAD_EVENT),
        (APPLY_TO_DONE, ABOUT_DONE),
        (APPLY_TO_DEVICE_EVENT, ABOUT_DEVICE_EVENT),
        (APPLY_TO_MONITORS_CHANGED, ABOUT_MONITORS_CHANGED),
        (APPLY_TO_WL_OUTPUT, ABOUT_WL_OUTPUT),
        (APPLY_TO_CAST_FORMAT, ABOUT_CAST_FORMAT),
        (APPLY_TO_BUFFER_SIZE, ABOUT_BUFFER_SIZE),
    ]
    .into_iter()
    .map(|(name, about)| Series {
        name,
        about,
        spans: Vec::new(),
    })
    .collect();
    let mut add = |name: &str, from: &Record, to: &Record| {
        let (Some(start), Some(series)) =
            (requested(from), series.iter_mut().find(|s| s.name == name))
        else {
            return;
        };
        series
            .spans
            .push(MeasuredDuration::between(start, arrival(to)));
    };

    for (place, (request, at)) in asked.iter().enumerate() {
        let until = asked.get(place + 1).map_or(u64::MAX, |(_, next)| *next);
        let within =
            |r: &&Record| r.instrument_arrival_ns >= *at && r.instrument_arrival_ns < until;
        let number = request.field("configuration").and_then(Native::as_u64);
        let purpose = text(request, "purpose").unwrap_or_default();
        let answered = records
            .iter()
            .filter(|r| is_set(r))
            .find(|r| is_answer(r) && r.field("configuration").and_then(Native::as_u64) == number);
        let name = match purpose {
            "test" => TEST_TO_ANSWERED,
            "restore" => RESTORE_TO_ANSWERED,
            _ => APPLY_TO_ANSWERED,
        };
        if let Some(answer) = answered {
            add(name, request, answer);
        }
        // A test changes nothing, so nothing follows it.
        if purpose == "test" {
            continue;
        }
        let first = |matches: &dyn Fn(&Record) -> bool| {
            records
                .iter()
                .filter(within)
                .filter(|r| matches(r))
                .min_by_key(|r| r.instrument_arrival_ns)
        };
        if let Some(event) = first(&|r| is_set(r) && r.member.starts_with("head.")) {
            add(APPLY_TO_HEAD_EVENT, request, event);
        }
        if let Some(done) = first(&|r| is_set(r) && r.member == "done") {
            add(APPLY_TO_DONE, request, done);
        }
        if let Some(event) = first(&|r| is_set(r) && r.member.starts_with("device.")) {
            add(APPLY_TO_DEVICE_EVENT, request, event);
        }
        if let Some(changed) = first(&|r| is_set(r) && r.member == "monitors_changed") {
            add(APPLY_TO_MONITORS_CHANGED, request, changed);
        }
        if let Some(event) = first(&|r| r.mechanism_id == WAYLAND && r.resource.is_some()) {
            add(APPLY_TO_WL_OUTPUT, request, event);
        }
        if let Some(format) =
            first(&|r| r.mechanism_id == "portal-screencast" && r.member == "param_changed")
        {
            add(APPLY_TO_CAST_FORMAT, request, format);
        }
        // The size the capture protocol asked for last before the request,
        // and the first other size after it.
        let size_before = records
            .iter()
            .filter(|r| r.instrument_arrival_ns < *at)
            .filter_map(|r| Some((r.instrument_arrival_ns, buffer_size(r)?)))
            .max_by_key(|(when, _)| *when)
            .map(|(_, size)| size);
        if let Some(resized) = first(&|r| {
            buffer_size(r).is_some_and(|size| size_before.is_some_and(|before| before != size))
        }) {
            add(APPLY_TO_BUFFER_SIZE, request, resized);
        }
    }
    series
}

/// The figures of a change as text.
#[cfg(any(test, feature = "outputs"))]
pub(crate) fn change_text(records: &[Record]) -> String {
    let mut out = String::from("Measured, on the instrument's clock:\n");
    for series in change_series(records) {
        let Some(d) = crate::timing::Distribution::of_durations(&series.spans) else {
            continue;
        };
        let ms = |ns: u64| ns as f64 / 1e6;
        let _ = writeln!(
            out,
            "  {}\n    {}\n    count {}  min {:.3}  median {:.3}  max {:.3} ms",
            series.name,
            series.about,
            d.count,
            ms(d.min_ns),
            ms(d.median_ns),
            ms(d.max_ns)
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::{Kind, Phase, Resource};
    use crate::timing::Distribution;

    const MS: u64 = 1_000_000;

    fn record(
        mechanism: &'static str,
        member: &str,
        fields: Vec<(&str, Native)>,
        at: u64,
    ) -> Record {
        Record::observed_at(
            (mechanism, "output.test"),
            member,
            Kind::Event,
            Native::Map(
                fields
                    .into_iter()
                    .map(|(key, value)| (key.to_owned(), value))
                    .collect(),
            ),
            at,
        )
    }

    fn of_output(mut record: Record, global: u64) -> Record {
        record.resource = Some(Resource {
            kind: "output".to_owned(),
            id: global,
            phase: Phase::Updated,
        });
        record
    }

    fn s(text: &str) -> Native {
        Native::Str(text.to_owned())
    }

    fn flags(names: &[&str]) -> Native {
        Native::Map(vec![(
            "names".to_owned(),
            Native::List(names.iter().map(|n| s(n)).collect()),
        )])
    }

    fn wayland_output() -> Vec<Record> {
        vec![
            of_output(
                record(
                    WAYLAND,
                    "wl_output.mode",
                    vec![
                        ("flags", flags(&["preferred"])),
                        ("width", Native::I32(3840)),
                        ("height", Native::I32(2160)),
                        ("refresh", Native::I32(60_000)),
                    ],
                    MS,
                ),
                40,
            ),
            of_output(
                record(
                    WAYLAND,
                    "wl_output.mode",
                    vec![
                        ("flags", flags(&["current"])),
                        ("width", Native::I32(2560)),
                        ("height", Native::I32(1440)),
                        ("refresh", Native::I32(59_951)),
                    ],
                    MS,
                ),
                40,
            ),
            of_output(
                record(
                    WAYLAND,
                    "wl_output.scale",
                    vec![("factor", Native::I32(2))],
                    MS,
                ),
                40,
            ),
            of_output(
                record(WAYLAND, "wl_output.name", vec![("name", s("DP-1"))], MS),
                40,
            ),
            of_output(
                record(
                    WAYLAND,
                    "xdg_output.logical_size",
                    vec![("width", Native::I32(1280)), ("height", Native::I32(720))],
                    MS,
                ),
                40,
            ),
        ]
    }

    fn wlr_head(mechanism: &'static str) -> Vec<Record> {
        vec![
            record(
                mechanism,
                "head.name",
                vec![("head", Native::U64(5)), ("name", s("DP-1"))],
                MS,
            ),
            record(
                mechanism,
                "head.mode",
                vec![("head", Native::U64(5)), ("mode", Native::U64(9))],
                MS,
            ),
            record(
                mechanism,
                "mode.size",
                vec![
                    ("mode", Native::U64(9)),
                    ("width", Native::I32(1920)),
                    ("height", Native::I32(1080)),
                ],
                MS,
            ),
            record(
                mechanism,
                "mode.refresh",
                vec![("mode", Native::U64(9)), ("refresh", Native::I32(60_000))],
                MS,
            ),
            record(
                mechanism,
                "head.enabled",
                vec![("head", Native::U64(5)), ("enabled", Native::I32(1))],
                MS,
            ),
            record(
                mechanism,
                "head.current_mode",
                vec![("head", Native::U64(5)), ("mode", Native::U64(9))],
                MS,
            ),
            record(
                mechanism,
                "head.scale",
                vec![("head", Native::U64(5)), ("scale", Native::F64(1.5))],
                MS,
            ),
        ]
    }

    #[test]
    fn each_interface_describes_its_output_in_its_own_terms() {
        let mut records = wayland_output();
        records.extend(wlr_head(WLR));
        let outputs = described(&records);
        assert_eq!(outputs.len(), 2, "one per interface, and not merged");
        let wayland = &outputs[0];
        assert_eq!(wayland.source, WAYLAND);
        assert_eq!(wayland.id, 40);
        assert_eq!((wayland.width, wayland.height), (Some(2560), Some(1440)));
        assert_eq!(wayland.refresh_mhz, Some(59_951));
        assert_eq!(wayland.scale, Some(2.0));
        assert_eq!((wayland.logical_width, wayland.modes), (Some(1280), 2));
        assert!(wayland.has_mode());
        let head = &outputs[1];
        assert_eq!(head.source, WLR);
        assert_eq!((head.width, head.refresh_mhz), (Some(1920), Some(60_000)));
        assert_eq!((head.enabled, head.scale), (Some(true), Some(1.5)));
        let said = described_text(&outputs);
        assert!(
            said.contains("DP-1: 2560x1440 at 59.951 Hz, scale 2, logical size 1280x720, 2 modes"),
            "{said}"
        );
        assert!(said.contains("wlr-output-management:"), "{said}");
        assert!(described_text(&[]).contains("No output was described"));
    }

    /// One output as `kde_output_device_v2` announces it: Two modes, the
    /// second current, a fractional scale.
    fn kde_device() -> Vec<Record> {
        let device = ("device", Native::U32(64));
        let mode = |id: u64| ("mode", Native::U64(id));
        vec![
            record(
                KDE,
                "device.name",
                vec![device.clone(), ("name", s("DP-1"))],
                MS,
            ),
            record(
                KDE,
                "device.enabled",
                vec![device.clone(), ("enabled", Native::I32(1))],
                MS,
            ),
            record(KDE, "device.mode", vec![device.clone(), mode(101)], MS),
            record(KDE, "device.mode", vec![device.clone(), mode(102)], MS),
            record(
                KDE,
                "device.current_mode",
                vec![device.clone(), mode(102)],
                MS,
            ),
            record(
                KDE,
                "device.scale",
                vec![device.clone(), ("factor", Native::F64(1.25))],
                MS,
            ),
            record(KDE, "device.done", vec![device.clone()], MS),
            record(
                KDE,
                "mode.size",
                vec![
                    mode(101),
                    device.clone(),
                    ("width", Native::I32(1920)),
                    ("height", Native::I32(1080)),
                ],
                2 * MS,
            ),
            record(
                KDE,
                "mode.refresh",
                vec![mode(101), device.clone(), ("refresh", Native::I32(60_000))],
                2 * MS,
            ),
            record(
                KDE,
                "mode.size",
                vec![
                    mode(102),
                    device.clone(),
                    ("width", Native::I32(3840)),
                    ("height", Native::I32(2160)),
                ],
                2 * MS,
            ),
            record(
                KDE,
                "mode.refresh",
                vec![mode(102), device, ("refresh", Native::I32(143_998))],
                2 * MS,
            ),
        ]
    }

    #[test]
    fn a_kde_device_is_read_with_the_mode_it_names_as_current() {
        let outputs = described(&kde_device());
        assert_eq!(outputs.len(), 1);
        let output = &outputs[0];
        assert_eq!((output.source.as_str(), output.id), (KDE, 64));
        assert_eq!(output.name.as_deref(), Some("DP-1"));
        assert_eq!(output.enabled, Some(true));
        // The mode's events come after the device named it, and are found.
        assert_eq!((output.width, output.height), (Some(3840), Some(2160)));
        assert_eq!(output.refresh_mhz, Some(143_998));
        assert_eq!((output.scale, output.modes), (Some(1.25), 2));
        assert!(output.has_mode());
        let said = described_text(&outputs);
        assert!(said.contains("kde-output-device:"), "{said}");
        assert!(
            said.contains("DP-1: 3840x2160 at 143.998 Hz, scale 1.25, 2 modes"),
            "{said}"
        );
    }

    #[test]
    fn a_kde_device_with_no_current_mode_or_a_removed_one_has_none() {
        let mut records = kde_device();
        records.retain(|r| r.member != "device.current_mode");
        assert!(!described(&records)[0].has_mode());

        // The current mode was removed: Its number stands for nothing now.
        let mut records = kde_device();
        records.push(record(
            KDE,
            "mode.removed",
            vec![("mode", Native::U64(102)), ("device", Native::U32(64))],
            3 * MS,
        ));
        assert!(!described(&records)[0].has_mode());
    }

    #[test]
    fn mutters_answer_is_read_by_the_place_of_each_value() {
        let mode = |id: &str, width: i32, height: i32, refresh: f64, current: bool| {
            Native::List(vec![
                s(id),
                Native::I32(width),
                Native::I32(height),
                Native::F64(refresh),
                Native::F64(1.0),
                Native::List(vec![Native::F64(1.0)]),
                Native::Map(if current {
                    vec![("is-current".to_owned(), Native::Bool(true))]
                } else {
                    Vec::new()
                }),
            ])
        };
        let monitor = Native::List(vec![
            Native::List(vec![s("eDP-1"), s("VND"), s("Panel"), s("0x0")]),
            Native::List(vec![
                mode("a", 1920, 1200, 59.95, false),
                mode("b", 2880, 1800, 90.001, true),
            ]),
            Native::Map(Vec::new()),
        ]);
        let state = record(
            MUTTER,
            "current_state",
            vec![
                ("serial", Native::U32(3)),
                ("monitors", Native::List(vec![monitor])),
            ],
            MS,
        );
        let outputs = described(&[state]);
        assert_eq!(outputs.len(), 1);
        assert_eq!(outputs[0].name.as_deref(), Some("eDP-1"));
        assert_eq!(
            (outputs[0].width, outputs[0].height),
            (Some(2880), Some(1800))
        );
        assert_eq!(outputs[0].refresh_mhz, Some(90_001));
        assert_eq!(outputs[0].modes, 2);

        // An answer of another shape describes nothing, and invents nothing.
        let odd = record(MUTTER, "current_state", vec![("monitors", s("none"))], MS);
        assert_eq!(described(&[odd]), Vec::new());
    }

    #[test]
    fn kscreens_map_is_read_by_its_keys() {
        let mode = |id: &str, width: i32, height: i32, rate: f64| {
            Native::Map(vec![
                ("id".to_owned(), s(id)),
                (
                    "size".to_owned(),
                    Native::Map(vec![
                        ("width".to_owned(), Native::I32(width)),
                        ("height".to_owned(), Native::I32(height)),
                    ]),
                ),
                ("refreshRate".to_owned(), Native::F64(rate)),
            ])
        };
        let output = Native::Map(vec![
            ("name".to_owned(), s("HDMI-A-1")),
            ("enabled".to_owned(), Native::Bool(true)),
            ("scale".to_owned(), Native::F64(1.25)),
            ("currentModeId".to_owned(), s("2")),
            (
                "modes".to_owned(),
                Native::List(vec![
                    mode("1", 1280, 720, 60.0),
                    mode("2", 1920, 1080, 74.97),
                ]),
            ),
        ]);
        let config = record(
            KSCREEN,
            "config",
            vec![("outputs", Native::List(vec![output]))],
            MS,
        );
        let outputs = described(&[config]);
        assert_eq!(outputs[0].name.as_deref(), Some("HDMI-A-1"));
        assert_eq!(
            (outputs[0].width, outputs[0].refresh_mhz),
            (Some(1920), Some(74_970))
        );
        assert_eq!(
            (outputs[0].scale, outputs[0].enabled),
            (Some(1.25), Some(true))
        );
    }

    #[test]
    fn kscreens_answer_is_read_tolerantly_and_another_shape_describes_nothing() {
        let mode = Native::Map(vec![
            ("id".to_owned(), Native::U32(7)),
            (
                "size".to_owned(),
                Native::Map(vec![
                    ("width".to_owned(), Native::U32(2560)),
                    ("height".to_owned(), Native::U32(1440)),
                ]),
            ),
            ("refreshRate".to_owned(), Native::F64(59.951)),
        ]);
        // Outputs and modes as maps by identifier, the mode in use named by a
        // number in one place and by text in the other.
        let keyed = Native::Map(vec![
            ("name".to_owned(), s("DP-2")),
            ("currentModeId".to_owned(), s("7")),
            (
                "modes".to_owned(),
                Native::Map(vec![("7".to_owned(), mode)]),
            ),
        ]);
        // An output that says almost nothing about itself is still listed.
        let bare = Native::Map(vec![("id".to_owned(), Native::U32(2))]);
        let config = record(
            KSCREEN,
            "config",
            vec![(
                "outputs",
                Native::Map(vec![("1".to_owned(), keyed), ("2".to_owned(), bare)]),
            )],
            MS,
        );
        let outputs = described(&[config]);
        assert_eq!(outputs.len(), 2);
        assert_eq!(outputs[0].name.as_deref(), Some("DP-2"));
        assert_eq!(
            (outputs[0].width, outputs[0].height, outputs[0].refresh_mhz),
            (Some(2560), Some(1440), Some(59_951))
        );
        assert_eq!((outputs[0].scale, outputs[0].enabled), (None, None));
        assert!(outputs[0].has_mode());
        assert_eq!(outputs[1].name, None);
        assert!(!outputs[1].has_mode());

        // An answer of another shape describes no output and breaks nothing.
        for odd in [
            vec![("outputs", s("none"))],
            vec![("outputs", Native::List(vec![s("DP-1"), Native::U32(3)]))],
            vec![("screen", Native::Map(Vec::new()))],
        ] {
            let outputs = described(&[record(KSCREEN, "config", odd, MS)]);
            assert!(outputs.iter().all(|output| !output.has_mode()));
        }
    }

    fn asked(member: &str, purpose: &str, number: u64, at: u64) -> Record {
        let mut record = record(
            SET,
            member,
            vec![
                ("configuration", Native::U64(number)),
                ("purpose", s(purpose)),
            ],
            at,
        );
        record.stamps = vec![Stamp {
            clock: ClockSource::InstrumentArrival,
            value_ns: at,
            role: "requested".to_owned(),
        }];
        record
    }

    fn answered(answer: &str, number: u64, at: u64) -> Record {
        record(
            SET,
            &format!("configuration.{answer}"),
            vec![("configuration", Native::U64(number))],
            at,
        )
    }

    /// A change that was tested at 10 ms, applied at 20 ms and put back at
    /// 100 ms.
    fn change() -> Vec<Record> {
        vec![
            record(
                SET,
                "action",
                vec![
                    ("output", s("DP-1")),
                    ("set", s("scale 2")),
                    ("test_only", Native::Bool(false)),
                ],
                5 * MS,
            ),
            asked("test", "test", 0, 10 * MS),
            answered("succeeded", 0, 12 * MS),
            asked("apply", "apply", 1, 20 * MS),
            answered("succeeded", 1, 31 * MS),
            record(SET, "head.scale", vec![("head", Native::U64(5))], 30 * MS),
            record(SET, "done", vec![("serial", Native::U32(4))], 30 * MS),
            asked("apply", "restore", 2, 100 * MS),
            record(SET, "head.scale", vec![("head", Native::U64(5))], 106 * MS),
            answered("succeeded", 2, 108 * MS),
            record(
                SET,
                "state_after",
                vec![
                    ("restored", Native::Bool(true)),
                    ("scale", Native::F64(1.0)),
                ],
                110 * MS,
            ),
        ]
    }

    fn median(series: &[Series], name: &str) -> Option<u64> {
        let found = series.iter().find(|s| s.name == name)?;
        Distribution::of_durations(&found.spans).map(|d| d.median_ns)
    }

    #[test]
    fn a_change_is_timed_to_its_answer_and_to_the_events_it_caused() {
        let series = change_series(&change());
        assert_eq!(median(&series, TEST_TO_ANSWERED), Some(2 * MS));
        assert_eq!(median(&series, APPLY_TO_ANSWERED), Some(11 * MS));
        assert_eq!(median(&series, RESTORE_TO_ANSWERED), Some(8 * MS));
        // The apply and the restore each caused a head event, and each is
        // timed from its own request.
        let head = series
            .iter()
            .find(|s| s.name == APPLY_TO_HEAD_EVENT)
            .unwrap();
        let lengths: Vec<Option<u64>> = head
            .spans
            .iter()
            .map(MeasuredDuration::elapsed_ns)
            .collect();
        assert_eq!(lengths, [Some(10 * MS), Some(6 * MS)]);
        assert_eq!(median(&series, APPLY_TO_DONE), Some(10 * MS));
        assert_eq!(median(&series, APPLY_TO_WL_OUTPUT), None);

        let summary = set_summary(&change());
        assert_eq!(summary.output.as_deref(), Some("DP-1"));
        let purposes: Vec<&str> = summary
            .configurations
            .iter()
            .map(|c| c.purpose.as_str())
            .collect();
        assert_eq!(purposes, ["test", "apply", "restore"]);
        assert_eq!(summary.restored, Some(true));
        let said = set_text(&summary);
        assert!(said.contains("apply: succeeded after 11.000 ms"), "{said}");
        assert!(said.contains("in the state it was in before"), "{said}");
        assert!(change_text(&change()).contains(APPLY_TO_ANSWERED));
    }

    #[test]
    fn what_a_watcher_and_a_capture_saw_meanwhile_is_timed_from_the_request() {
        let mut records = change();
        records.push(of_output(
            record(WAYLAND, "wl_output.mode", Vec::new(), 34 * MS),
            40,
        ));
        records.push(record(
            "portal-screencast",
            "param_changed",
            Vec::new(),
            45 * MS,
        ));
        let size = |width: i32, at: u64| {
            record(
                "wlr-screencopy",
                "buffer",
                vec![("width", Native::I32(width)), ("height", Native::I32(1080))],
                at,
            )
        };
        records.extend([size(1920, 15 * MS), size(1920, 25 * MS), size(960, 50 * MS)]);
        let series = change_series(&records);
        assert_eq!(median(&series, APPLY_TO_WL_OUTPUT), Some(14 * MS));
        assert_eq!(median(&series, APPLY_TO_CAST_FORMAT), Some(25 * MS));
        // The buffer of the old size at 25 ms is not a renegotiation.
        assert_eq!(median(&series, APPLY_TO_BUFFER_SIZE), Some(30 * MS));
    }

    #[test]
    fn a_change_that_was_refused_or_not_put_back_says_so() {
        let refused = vec![asked("test", "test", 0, MS), answered("failed", 0, 2 * MS)];
        let summary = set_summary(&refused);
        assert_eq!(summary.configurations[0].answer.as_deref(), Some("failed"));
        assert!(set_text(&summary).contains("test: failed"));

        let stuck = vec![
            asked("apply", "restore", 3, MS),
            record(
                SET,
                "state_after",
                vec![("restored", Native::Bool(false))],
                2 * MS,
            ),
        ];
        let summary = set_summary(&stuck);
        assert_eq!(summary.restored, Some(false));
        assert_eq!(summary.configurations[0].answer, None);
        let said = set_text(&summary);
        assert!(said.contains("NOT in the state"), "{said}");
        assert!(said.contains("gave no answer"), "{said}");
        assert!(!holds_set(&wayland_output()));
    }
    const GNOME_SET: &str = include_str!("../../tests/fixtures/captures/gnome-output-set.json");
    const KDE_SET: &str = include_str!("../../tests/fixtures/captures/kde-output-set.json");

    fn records_of(fixture: &str) -> Vec<Record> {
        crate::capture::parse(fixture, "fixture").unwrap().records
    }

    #[test]
    fn a_change_on_gnome_is_summarized_in_mutters_own_words() {
        let records = records_of(GNOME_SET);
        assert!(holds_set(&records));
        let summary = set_summary(&records);
        assert_eq!(summary.driver.as_deref(), Some(SET_MUTTER));
        assert_eq!(summary.output.as_deref(), Some("Virtual-1"));
        assert_eq!(summary.not_tested_because, None);
        let answers: Vec<(&str, Option<&str>)> = summary
            .configurations
            .iter()
            .map(|c| (c.purpose.as_str(), c.answer.as_deref()))
            .collect();
        assert_eq!(
            answers,
            [
                ("test", Some("returned")),
                ("apply", Some("returned")),
                ("restore", Some("returned"))
            ]
        );
        assert!(answers.iter().all(|(_, answer)| answer.is_some_and(took)));
        assert_eq!(summary.restored, Some(true));
        let said = set_text(&summary);
        assert!(
            said.contains("Before: 1280x800 at 74.994 Hz, scale 1"),
            "{said}"
        );
        assert!(said.contains("apply: returned after 41.800 ms"), "{said}");
        let figures = change_text(&records);
        assert!(figures.contains(APPLY_TO_MONITORS_CHANGED), "{figures}");
        assert!(!figures.contains(APPLY_TO_HEAD_EVENT), "{figures}");
    }

    #[test]
    fn a_change_on_kwin_says_that_it_was_not_tested_and_keeps_kwins_answers() {
        let records = records_of(KDE_SET);
        let summary = set_summary(&records);
        assert_eq!(summary.driver.as_deref(), Some(SET_KDE));
        assert!(
            summary
                .not_tested_because
                .as_deref()
                .is_some_and(|why| why.contains("no request that tests"))
        );
        let purposes: Vec<&str> = summary
            .configurations
            .iter()
            .map(|c| c.purpose.as_str())
            .collect();
        assert_eq!(purposes, ["apply", "restore"]);
        assert!(
            summary
                .configurations
                .iter()
                .all(|c| c.answer.as_deref() == Some("applied"))
        );
        let said = set_text(&summary);
        assert!(
            said.contains("Not tested first: kde_output_configuration_v2"),
            "{said}"
        );
        assert!(said.contains("in the state it was in before"), "{said}");

        // A reason KWin gave is said with the answer it came before, and is
        // not taken for the answer.
        let mut refused = records;
        let answer = refused
            .iter()
            .position(|r| r.member == "configuration.applied")
            .unwrap();
        "configuration.failed".clone_into(&mut refused[answer].member);
        let mut reason = refused[answer].clone();
        "configuration.failure_reason".clone_into(&mut reason.member);
        if let Native::Map(fields) = &mut reason.payload {
            fields.push(("reason".to_owned(), s("no such mode")));
        }
        refused.insert(answer, reason);
        let summary = set_summary(&refused);
        assert_eq!(summary.configurations[0].answer.as_deref(), Some("failed"));
        assert_eq!(
            summary.configurations[0].said.as_deref(),
            Some("no such mode")
        );
        assert!(set_text(&summary).contains("apply: failed (no such mode)"));
        assert!(!took("failed") && !took("error") && !took("cancelled"));
    }
}
