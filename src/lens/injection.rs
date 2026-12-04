//! What an injection capture holds, summed up from its records.
//!
//! `dsido` records what it asked for and every step it sent. This counts the
//! steps, says whose keymap decided what the keys produce, and gives the time
//! from each step being requested to its having been written, both on the
//! instrument's clock. It says nothing about what the desktop did with the
//! input: That is in a watcher's capture, and `closed_loop` pairs the two.

use std::collections::BTreeMap;
use std::fmt::Write;

use serde::Serialize;

use crate::record::{Native, Record};
use crate::timing::{Distribution, MeasuredDuration};

/// What every injector's mechanism identifier begins with.
pub(crate) const MECHANISM_PREFIX: &str = "inject-";

/// The members that are steps: Things sent on the wire.
pub(crate) const STEP_MEMBERS: [&str; 9] = [
    "key",
    "modifiers",
    "button",
    "motion_absolute",
    "motion",
    "scroll",
    "touch_down",
    "touch_motion",
    "touch_up",
];

/// The members that are steps of a touch.
pub(crate) const TOUCH_MEMBERS: [&str; 3] = ["touch_down", "touch_motion", "touch_up"];

/// The time from a step being requested to its having been written.
pub(crate) const REQUEST_TO_SENT: &str = "request_to_sent";

#[derive(Debug, Clone, Serialize)]
pub(crate) struct InjectionSummary {
    /// The injector's mechanism identifier. Absent when the records hold no
    /// injection.
    pub route: Option<String>,
    /// The word of the vocabulary that was asked for.
    pub action: Option<String>,
    /// Characters of a text whose key was planned, and those with no key.
    pub typed: Option<String>,
    pub skipped: Option<String>,
    /// The layout a text was typed on, when the command named one. Absent
    /// for the US layout the vocabulary types on without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<String>,
    /// Each character that was refused, with why the layout cannot type it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub refused: Vec<RefusedCharacter>,
    pub steps_planned: Option<u64>,
    pub steps_sent: usize,
    pub steps_by_member: BTreeMap<String, usize>,
    /// Whose keymap decides what the keys produce, in the route's own words.
    pub keymap: Option<String>,
    /// From each step being requested to its having been written.
    pub request_to_sent: Option<Distribution>,
    /// How long the permission dialog took, when the route showed one.
    pub dialog_wait_ns: Option<u64>,
    /// Whether the portal was not running and the command had D-Bus start it.
    /// Absent for a route that calls no portal.
    pub portal_started_by_this_command: Option<bool>,
    /// Present when the action was read from an earlier capture and sent
    /// again: The route that capture came through, the version that wrote it
    /// and when it was closed.
    pub replay_of: Option<String>,
    /// The wait for a witness window to have the keyboard focus, when the
    /// command was told to wait for one. It ended before the first step was
    /// requested, and is in no figure of a step.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub witness_wait: Option<WitnessWait>,
    /// The times of the device a route made for the action, when the
    /// capture holds them: The kernel route's uinput device.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<DeviceTimes>,
    /// Where the touch steps were sent on a device with regions, when the
    /// route says: The libei route's `in_region` of each step.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub touch_placing: Option<TouchPlacing>,
    /// The settle and the wait for the witness's touch that came before the
    /// first step, when the capture holds either. Each ended before that
    /// step was requested, and neither is in a figure of a step.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_first_step: Option<BeforeFirstStep>,
}

/// What came between a route's device being there and its first step: The
/// settle, and the wait for a witness's seat to have touch.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub(crate) struct BeforeFirstStep {
    pub settle_ms: Option<u64>,
    pub settled_ns: Option<u64>,
    pub touch_waited_ns: Option<u64>,
    pub touch_wait_limit_ms: Option<u64>,
    /// Whether a witness's note said a touch had somewhere to arrive when
    /// the wait ended. Absent when there was no such wait.
    pub touch: Option<bool>,
}

fn before_first_step(records: &[Record]) -> Option<BeforeFirstStep> {
    let of = |member: &str| {
        records
            .iter()
            .find(|r| is_injection(r) && r.member == member)
    };
    let (settle, wait) = (of("settle"), of("touch_wait"));
    if settle.is_none() && wait.is_none() {
        return None;
    }
    let between = |record: Option<&Record>, (from, until): (&str, &str)| {
        let record = record?;
        record
            .stamp(until)?
            .value_ns
            .checked_sub(record.stamp(from)?.value_ns)
    };
    let field = |record: Option<&Record>, key: &str| record?.field(key).and_then(Native::as_u64);
    Some(BeforeFirstStep {
        settle_ms: field(settle, "settle_ms"),
        settled_ns: between(settle, ("settle_started", "settle_ended")),
        touch_waited_ns: between(wait, ("wait_started", "observed")),
        touch_wait_limit_ms: field(wait, "limit_ms"),
        touch: wait.map(|wait| matches!(wait.field("touch"), Some(Native::Bool(true)))),
    })
}

/// The wait for a witness window to have the keyboard focus, in a line.
fn witness_wait_text(wait: &WitnessWait) -> String {
    format!(
        "Waited for a witness window to have the keyboard focus: {} of at most {}, and {}. The \
         wait ended before the first step was requested, and is in no figure of a step.\n",
        wait.waited_ns.map_or_else(
            || "a time not recorded".to_owned(),
            |ns| format!("{:.1} ms", ns as f64 / 1e6)
        ),
        wait.limit_ms.map_or_else(
            || "a limit not recorded".to_owned(),
            |ms| format!("{ms} ms")
        ),
        if wait.focused {
            "one had it"
        } else {
            "none had it, so nothing was sent"
        }
    )
}

/// What came before the first step, in a line.
fn before_first_step_text(before: &BeforeFirstStep) -> String {
    let ms = |ns: u64| format!("{:.1} ms", ns as f64 / 1e6);
    let mut parts = Vec::new();
    if let Some(settled) = before.settled_ns {
        parts.push(format!(
            "a settle of {} ({} asked for)",
            ms(settled),
            before.settle_ms.map_or_else(
                || "how long not recorded".to_owned(),
                |asked| format!("{asked} ms")
            )
        ));
    }
    if let Some(waited) = before.touch_waited_ns {
        parts.push(format!(
            "a wait of {} of at most {} for a witness's seat to have touch and the witness a \
             wl_touch, which {}",
            ms(waited),
            before.touch_wait_limit_ms.map_or_else(
                || "a limit not recorded".to_owned(),
                |limit| format!("{limit} ms")
            ),
            if before.touch == Some(true) {
                "a note said"
            } else {
                "no note said by its end, and the steps were sent all the same"
            }
        ));
    }
    format!(
        "Before the first step: {}. Each ended before that step was requested, and is in no \
         figure of a step.\n",
        parts.join(", then ")
    )
}

/// How many touch positions were sent inside a region of the device they
/// went through, and how many inside none, which the protocol has discarded.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct TouchPlacing {
    pub in_a_region: usize,
    pub in_no_region: usize,
    /// How a position was laid over the regions, in the route's own words.
    pub placed: Option<String>,
}

fn touch_placing(sent: &[&Record]) -> Option<TouchPlacing> {
    let said: Vec<(&Record, bool)> = sent
        .iter()
        .filter_map(|step| match step.field("in_region") {
            Some(Native::Bool(inside)) => Some((*step, *inside)),
            _ => None,
        })
        .collect();
    let (first, _) = said.first()?;
    Some(TouchPlacing {
        in_a_region: said.iter().filter(|(_, inside)| *inside).count(),
        in_no_region: said.iter().filter(|(_, inside)| !*inside).count(),
        placed: text_of(first, "placed"),
    })
}

/// How long a reader of a device the injector made had: To find the device
/// before its first event, and to take its last event before it was removed.
/// All of it is on the instrument's clock, from the stamps of
/// `device_created` and `device_destroyed`.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub(crate) struct DeviceTimes {
    /// From the device being there to its first frame of events. Absent
    /// when either stamp is.
    pub created_to_first_event_ns: Option<u64>,
    /// From its last frame to its being let go.
    pub last_event_to_destroy_requested_ns: Option<u64>,
    pub frames_written: Option<u64>,
}

fn device_times(records: &[Record]) -> Option<DeviceTimes> {
    let of = |member: &str| {
        records
            .iter()
            .find(|r| is_injection(r) && r.member == member)
    };
    let (created, destroyed) = (of("device_created"), of("device_destroyed"));
    let at = |record: Option<&Record>, role: &str| {
        record
            .and_then(|record| record.stamp(role))
            .map(|stamp| stamp.value_ns)
    };
    let between = |from: Option<u64>, until: Option<u64>| {
        from.zip(until)
            .and_then(|(from, until)| until.checked_sub(from))
    };
    let times = DeviceTimes {
        created_to_first_event_ns: between(at(created, "created"), at(destroyed, "first_event")),
        last_event_to_destroy_requested_ns: between(
            at(destroyed, "last_event"),
            at(destroyed, "destroy_requested"),
        ),
        frames_written: destroyed
            .and_then(|record| record.field("frames_written"))
            .and_then(Native::as_u64),
    };
    // A capture from before the device's end held its times says nothing.
    (times.created_to_first_event_ns.is_some()
        || times.last_event_to_destroy_requested_ns.is_some())
    .then_some(times)
}

/// A character of a text that the layout's table could not type.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct RefusedCharacter {
    pub character: String,
    pub code_point: String,
    pub reason: String,
}

/// The characters an action's record says were refused.
pub(crate) fn refused_characters(action: &Record) -> Vec<RefusedCharacter> {
    let said = |entry: &Native, key: &str| {
        entry
            .get(key)
            .and_then(Native::as_str)
            .unwrap_or("")
            .to_owned()
    };
    action
        .field("refused")
        .and_then(Native::as_list)
        .map(|listed| {
            listed
                .iter()
                .map(|entry| RefusedCharacter {
                    character: said(entry, "character"),
                    code_point: said(entry, "code_point"),
                    reason: said(entry, "reason"),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// How long an injector waited for a witness window, and what for.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct WitnessWait {
    /// Whether a witness said it had the keyboard focus before the wait
    /// ended. Nothing was sent when none did.
    pub focused: bool,
    pub waited_ns: Option<u64>,
    pub limit_ms: Option<u64>,
}

/// The member an injector writes its wait for a witness under.
const WITNESS_WAIT: &str = "witness_wait";

fn witness_wait(records: &[Record]) -> Option<WitnessWait> {
    let wait = records
        .iter()
        .find(|r| is_injection(r) && r.member == WITNESS_WAIT)?;
    let stamp_ns = |role: &str| wait.stamp(role).map(|stamp| stamp.value_ns);
    Some(WitnessWait {
        focused: matches!(wait.field("focused"), Some(Native::Bool(true))),
        waited_ns: stamp_ns("observed")
            .zip(stamp_ns("wait_started"))
            .and_then(|(ended, began)| ended.checked_sub(began)),
        limit_ms: wait.field("limit_ms").and_then(Native::as_u64),
    })
}

/// Whether a record is an injector's.
pub(crate) fn is_injection(record: &Record) -> bool {
    record.mechanism_id.starts_with(MECHANISM_PREFIX)
}

/// The steps among a set of records, in the order they were sent.
pub(crate) fn steps(records: &[Record]) -> impl Iterator<Item = &Record> {
    records
        .iter()
        .filter(|r| is_injection(r) && STEP_MEMBERS.contains(&r.member.as_str()))
}

/// The span of one step, from `requested` to `sent`.
pub(crate) fn request_to_sent(step: &Record) -> Option<MeasuredDuration> {
    Some(MeasuredDuration::between(
        step.stamp("requested")?.clone(),
        step.stamp("sent")?.clone(),
    ))
}

fn text_of(record: &Record, key: &str) -> Option<String> {
    record
        .field(key)
        .and_then(Native::as_str)
        .map(str::to_owned)
}

fn keymap_statement(records: &[Record]) -> Option<String> {
    let keymap = records
        .iter()
        .find(|r| is_injection(r) && r.member == "keymap")?;
    let whose = text_of(keymap, "whose").unwrap_or_else(|| "not recorded".to_owned());
    let layout = keymap
        .field("layout")
        .map_or_else(|| "not recorded".to_owned(), Native::to_text);
    Some(format!("{whose}; layout: {layout}"))
}

fn dialog_wait_ns(records: &[Record]) -> Option<u64> {
    let start = records
        .iter()
        .find(|r| is_injection(r) && r.member == "portal_start")?;
    start
        .stamp("phase_end")?
        .value_ns
        .checked_sub(start.stamp("phase_start")?.value_ns)
}

/// Summarize the injection in a set of capture records.
pub(crate) fn summarize(records: &[Record]) -> InjectionSummary {
    let action = records
        .iter()
        .find(|r| is_injection(r) && r.member == "action");
    let sent: Vec<&Record> = steps(records).collect();
    let mut steps_by_member = BTreeMap::new();
    for step in &sent {
        *steps_by_member.entry(step.member.clone()).or_insert(0) += 1;
    }
    let spans: Vec<MeasuredDuration> = sent.iter().filter_map(|s| request_to_sent(s)).collect();
    InjectionSummary {
        route: records
            .iter()
            .find(|r| is_injection(r))
            .map(|r| r.mechanism_id.to_string()),
        action: action.and_then(|a| text_of(a, "action")),
        typed: action.and_then(|a| text_of(a, "typed")),
        skipped: action.and_then(|a| text_of(a, "skipped")),
        layout: action.and_then(|a| text_of(a, "layout")),
        refused: action.map(refused_characters).unwrap_or_default(),
        steps_planned: action
            .and_then(|a| a.field("steps_planned"))
            .and_then(Native::as_u64),
        steps_sent: sent.len(),
        steps_by_member,
        keymap: keymap_statement(records),
        request_to_sent: Distribution::of_durations(&spans),
        dialog_wait_ns: dialog_wait_ns(records),
        portal_started_by_this_command: records
            .iter()
            .find(|r| is_injection(r) && r.member == "frontend_before")
            .map(|found| matches!(found.field("start_requested"), Some(Native::Bool(true)))),
        replay_of: action.and_then(|a| a.field("replay_of")).map(|source| {
            let said = |key: &str| {
                source
                    .get(key)
                    .and_then(Native::as_str)
                    .unwrap_or("not recorded")
            };
            format!(
                "a capture of {} written by version {}, closed {}",
                said("route"),
                said("tool_version"),
                said("closed")
            )
        }),
        witness_wait: witness_wait(records),
        device: device_times(records),
        touch_placing: touch_placing(&sent),
        before_first_step: before_first_step(records),
    }
}

/// The summary as text for a person, with what the command did not do.
#[cfg(any(test, feature = "eis", feature = "input", feature = "kernel"))]
pub(crate) fn to_text(summary: &InjectionSummary) -> String {
    let mut out = facts_text(summary);
    if summary.route.is_some() {
        out.push_str(
            "Each step is in the capture with both times. Whether the desktop acted on it was \
             not checked: `dsisee input witness` records what a window received, and `dsitell \
             loop` pairs the two captures.\n",
        );
    }
    out
}

/// The times of a device the injector made, in a line.
fn device_text(device: &DeviceTimes) -> String {
    let ms = |ns: Option<u64>| {
        ns.map_or_else(
            || "a time not recorded".to_owned(),
            |ns| format!("{:.1} ms", ns as f64 / 1e6),
        )
    };
    format!(
        "Device: Its first event was written {} after it was created, and it was removed {} \
         after its last. A reader had the first to find the device and the second to take what \
         was written.\n",
        ms(device.created_to_first_event_ns),
        ms(device.last_event_to_destroy_requested_ns)
    )
}

/// Where the touch positions were sent on a device with regions, in a line.
fn touch_placing_text(placing: &TouchPlacing) -> String {
    format!(
        "Touch positions: {} sent inside a region of the device, {} inside none{} ({}).\n",
        placing.in_a_region,
        placing.in_no_region,
        if placing.in_no_region > 0 {
            ", which libei's protocol has discarded with the later motions of the touch"
        } else {
            ""
        },
        placing.placed.as_deref().unwrap_or("how is not recorded")
    )
}

/// What was injected, as lines of text.
pub(crate) fn facts_text(summary: &InjectionSummary) -> String {
    let mut out = String::new();
    let Some(route) = &summary.route else {
        out.push_str("No injection is recorded.\n");
        return out;
    };
    let _ = writeln!(out, "Route: {route}");
    if let Some(wait) = &summary.witness_wait {
        out.push_str(&witness_wait_text(wait));
    }
    if let Some(source) = &summary.replay_of {
        let _ = writeln!(out, "Replay of: {source}");
    }
    if let Some(action) = &summary.action {
        let _ = writeln!(out, "Action: {action}");
    }
    if let Some(typed) = &summary.typed {
        let _ = writeln!(out, "Typed: \"{typed}\"");
    }
    if let Some(skipped) = summary.skipped.as_deref().filter(|s| !s.is_empty()) {
        let _ = writeln!(
            out,
            "Not typed (refused by the table of the {} layout): \"{skipped}\"",
            summary.layout.as_deref().unwrap_or("US")
        );
        for refused in &summary.refused {
            let _ = writeln!(
                out,
                "  {} ({}): {}",
                refused.character, refused.code_point, refused.reason
            );
        }
    }
    if let Some(keymap) = &summary.keymap {
        let _ = writeln!(out, "Keymap: {keymap}");
    }
    if summary.portal_started_by_this_command == Some(true) {
        out.push_str(
            "Portal: It was not running before this command, which asked D-Bus to start it \
             (the step activate_portal).\n",
        );
    }
    if let Some(waited_ns) = summary.dialog_wait_ns {
        let _ = writeln!(
            out,
            "Permission dialog: Answered after {:.1} s (not part of the command's working time)",
            waited_ns as f64 / 1e9
        );
    }
    let by_member: Vec<String> = summary
        .steps_by_member
        .iter()
        .map(|(member, count)| format!("{member} {count}"))
        .collect();
    let _ = writeln!(
        out,
        "Steps sent: {}{} ({})",
        summary.steps_sent,
        summary
            .steps_planned
            .map_or_else(String::new, |planned| format!(" of {planned} planned")),
        if by_member.is_empty() {
            "none".to_owned()
        } else {
            by_member.join(", ")
        }
    );
    if let Some(spans) = &summary.request_to_sent {
        let _ = writeln!(
            out,
            "Requested to sent, per step: Median {:.3} ms, maximum {:.3} ms",
            spans.median_ns as f64 / 1e6,
            spans.max_ns as f64 / 1e6
        );
    }
    if let Some(device) = &summary.device {
        out.push_str(&device_text(device));
    }
    if let Some(before) = &summary.before_first_step {
        out.push_str(&before_first_step_text(before));
    }
    if let Some(placing) = &summary.touch_placing {
        out.push_str(&touch_placing_text(placing));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::{Initiative, Kind};
    use crate::timing::{ClockSource, Stamp};

    fn stamp(role: &str, value_ns: u64) -> Stamp {
        Stamp {
            clock: ClockSource::InstrumentArrival,
            value_ns,
            role: role.to_owned(),
        }
    }

    fn step(member: &str, requested_ns: u64, sent_ns: u64) -> Record {
        let mut record = Record::observed_at(
            ("inject-wlr", "input.inject_wlr"),
            member,
            Kind::Op {
                initiative: Initiative::ProtocolPush,
            },
            Native::Map(vec![("seq".to_owned(), Native::U64(0))]),
            sent_ns,
        );
        record.stamps = vec![stamp("requested", requested_ns), stamp("sent", sent_ns)];
        record
    }

    fn of_device(member: &str, stamps: Vec<Stamp>, fields: Vec<(String, Native)>) -> Record {
        let mut record = Record::observed_at(
            ("inject-kernel", "input.inject_kernel"),
            member,
            Kind::Op {
                initiative: Initiative::ProtocolPush,
            },
            Native::Map(fields),
            stamps.last().map_or(0, |stamp| stamp.value_ns),
        );
        record.stamps = stamps;
        record
    }

    #[test]
    fn the_devices_times_are_read_from_the_stamps_of_its_two_records() {
        const MS: u64 = 1_000_000;
        let created = of_device(
            "device_created",
            vec![stamp("requested", 10 * MS), stamp("created", 12 * MS)],
            Vec::new(),
        );
        let destroyed = of_device(
            "device_destroyed",
            vec![
                stamp("first_event", 512 * MS),
                stamp("last_event", 760 * MS),
                stamp("destroy_requested", 1010 * MS),
                stamp("destroyed", 1011 * MS),
            ],
            vec![("frames_written".to_owned(), Native::U64(22))],
        );
        let summary = summarize(&[created.clone(), destroyed]);
        assert_eq!(
            summary.device,
            Some(DeviceTimes {
                created_to_first_event_ns: Some(500 * MS),
                last_event_to_destroy_requested_ns: Some(250 * MS),
                frames_written: Some(22),
            })
        );
        let said = facts_text(&summary);
        assert!(
            said.contains(
                "Device: Its first event was written 500.0 ms after it was created, and it \
                 was removed 250.0 ms after its last."
            ),
            "{said}"
        );

        // A capture from before the end of the device held its times, whose
        // record has the one stamp of its arrival, says nothing of them.
        let before = of_device(
            "device_destroyed",
            vec![stamp("observed", 900 * MS)],
            Vec::new(),
        );
        let summary = summarize(&[created, before]);
        assert_eq!(summary.device, None);
        assert!(!facts_text(&summary).contains("Device:"));
        // And a route that makes no device has none.
        assert_eq!(summarize(&injected()).device, None);
    }

    #[test]
    fn touch_positions_outside_every_region_are_counted_and_said_to_be_discarded() {
        let placed = |member: &str, inside: bool| {
            let mut record = step(member, 10, 20);
            if let Native::Map(fields) = &mut record.payload {
                fields.push(("in_region".to_owned(), Native::Bool(inside)));
                fields.push((
                    "placed".to_owned(),
                    Native::Str("scaled from the extent".to_owned()),
                ));
            }
            record
        };
        let records = [
            placed("touch_down", true),
            placed("touch_motion", false),
            // A lift has no position, and says nothing of a region.
            step("touch_up", 30, 40),
        ];
        let summary = summarize(&records);
        assert_eq!(
            summary.touch_placing,
            Some(TouchPlacing {
                in_a_region: 1,
                in_no_region: 1,
                placed: Some("scaled from the extent".to_owned()),
            })
        );
        let said = facts_text(&summary);
        assert!(
            said.contains("Touch positions: 1 sent inside a region of the device, 1 inside none")
                && said.contains("discarded"),
            "{said}"
        );
        // A route that says nothing of regions has no such line.
        assert_eq!(summarize(&injected()).touch_placing, None);
    }

    fn injected() -> Vec<Record> {
        let action = Record::observed_at(
            ("inject-wlr", "input.inject_wlr"),
            "action",
            Kind::Op {
                initiative: Initiative::ProtocolPush,
            },
            Native::Map(vec![
                ("action".to_owned(), Native::Str("text".to_owned())),
                ("typed".to_owned(), Native::Str("A".to_owned())),
                ("skipped".to_owned(), Native::Str("é".to_owned())),
                ("steps_planned".to_owned(), Native::U64(6)),
            ]),
            10,
        );
        let keymap = Record::observed_at(
            ("inject-wlr", "input.inject_wlr"),
            "keymap",
            Kind::Snapshot,
            Native::Map(vec![
                (
                    "whose".to_owned(),
                    Native::Str("uploaded by the instrument".to_owned()),
                ),
                ("layout".to_owned(), Native::Str("us".to_owned())),
            ]),
            20,
        );
        vec![
            action,
            keymap,
            step("key", 100, 150),
            step("modifiers", 200, 230),
            step("key", 300, 400),
        ]
    }

    #[test]
    fn the_steps_are_counted_by_what_was_sent_and_timed_on_one_clock() {
        let summary = summarize(&injected());
        assert_eq!(summary.route.as_deref(), Some("inject-wlr"));
        assert_eq!(summary.action.as_deref(), Some("text"));
        assert_eq!((summary.steps_sent, summary.steps_planned), (3, Some(6)));
        assert_eq!(summary.steps_by_member.get("key"), Some(&2));
        assert_eq!(summary.steps_by_member.get("modifiers"), Some(&1));
        let spans = summary.request_to_sent.unwrap();
        assert_eq!((spans.count, spans.min_ns, spans.max_ns), (3, 30, 100));
        assert_eq!(spans.excluded_two_clock, 0);
        assert_eq!(
            summary.keymap.as_deref(),
            Some("uploaded by the instrument; layout: us")
        );
        // A route with no portal says nothing about one.
        assert_eq!(summary.portal_started_by_this_command, None);
        assert_eq!(summary.dialog_wait_ns, None);
    }

    #[test]
    fn the_text_says_what_was_not_typed_and_that_nothing_was_checked() {
        let said = to_text(&summarize(&injected()));
        assert!(said.contains("Typed: \"A\""), "{said}");
        assert!(said.contains("Not typed"), "{said}");
        assert!(said.contains("Steps sent: 3 of 6 planned"), "{said}");
        assert!(said.contains("key 2"), "{said}");
        assert!(said.contains("was not checked"), "{said}");
    }

    #[test]
    fn records_of_a_watcher_are_not_an_injection() {
        let mut foreign = step("key", 1, 2);
        foreign.mechanism_id = "input-witness".into();
        let summary = summarize(&[foreign]);
        assert_eq!(summary.route, None);
        assert_eq!(summary.steps_sent, 0);
        assert!(to_text(&summary).contains("No injection"));
    }
}
