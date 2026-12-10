//! The closed loop: An injected step paired with the event a watcher saw, and
//! the time between the two.
//!
//! `dsido` records each step it sent, numbered, with when it asked for it and
//! when it was written. `dsisee input witness` records each event a window
//! received, with when it arrived, and the frame it committed in answer. Both
//! read the same clock when they ran on one machine since one boot, which the
//! capture headers say, so the time from a step to its event is a duration on
//! one clock. That is checked before this is called: Two captures that do not
//! name the same machine and boot are not paired at all.
//!
//! A step is paired with the first event of its kind, with its key or button
//! and its state, that arrived after the step was requested and that no
//! earlier step was paired with. Nothing else ties the two: An event a person
//! produced at the same moment with the same key would be taken for the
//! step's. A step with no such event is listed as not seen, and is never
//! given a time.
//!
//! A touch is paired by its touch point too. The injector numbers its points
//! and the compositor gives each contact an id of its own in `wl_touch`, so
//! the event a `touch_down` step is paired with says which id the step's
//! point has at the window, and that point's motions and its lift are paired
//! only with events of that id, in the order they came.
//!
//! What is timed, each on the instrument's clock: From the step being
//! requested, and from its having been written, to the event arriving; and
//! from the event arriving to the frame callback and to the presentation
//! feedback of the commit that answered it, which are when the witness was
//! told, and so upper bounds. The time the compositor says the frame was
//! shown is on the compositor's clock, and the duration to it is asked for
//! and refused.

use std::collections::BTreeMap;
use std::fmt::Write;

use serde::Serialize;

use super::{glass, injection};
use crate::record::{Native, Record};
use crate::timing::{ClockIdentity, Distribution, MeasuredDuration, OneClock, Stamp};

/// The watcher's mechanism identifier.
pub(crate) const WITNESS: &str = "input-witness";

/// The names of the loop's figures.
pub(crate) const REQUESTED_TO_DELIVERED: &str = "loop.requested_to_delivered";
pub(crate) const SENT_TO_DELIVERED: &str = "loop.sent_to_delivered";
pub(crate) const DELIVERED_TO_FRAME_CALLBACK: &str = "loop.delivered_to_frame_callback";
pub(crate) const DELIVERED_TO_PRESENTED_TOLD: &str = "loop.delivered_to_presented_told";
pub(crate) const DELIVERED_TO_PRESENTED: &str = "loop.delivered_to_presented";

/// What a witness capture holds, summed up.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Witnessed {
    pub input_events: usize,
    pub events_by_member: BTreeMap<String, usize>,
    /// Times the compositor configured the window. Without a first configure
    /// a window is never shown at all.
    pub configures: usize,
    /// From the window being asked for to its first configure, on the
    /// instrument's clock. Absent when either was not recorded.
    pub first_configure_after_ns: Option<u64>,
    /// Times the window's surface entered an output. A compositor sends that
    /// once the surface is somewhere on a screen.
    pub surface_enters: usize,
    /// Whether a configure ever gave the window the `activated` state.
    pub activated: bool,
    /// Whether the window was given the keyboard focus at any time.
    pub had_keyboard_focus: bool,
    /// Times the keyboard focus was given and taken away.
    pub keyboard_enters: usize,
    pub keyboard_leaves: usize,
    /// Whether the pointer entered the window at any time.
    pub pointer_entered: bool,
    /// Whether the window's seat said it has a touch device, in its last
    /// word on what it has. Absent for a witness that recorded no
    /// capabilities. What the seat had while a touch was injected is
    /// `touch_reach` of the loop's report, and not this.
    pub seat_has_touch: Option<bool>,
    /// Times the seat gained the touch capability and lost it while the
    /// witness ran, and times the witness asked for `wl_touch` and gave it
    /// back. A witness of a build from before 2026-11-28 records none of the
    /// last two.
    pub seat_touch_gained: usize,
    pub seat_touch_lost: usize,
    pub wl_touch_bound: usize,
    pub wl_touch_released: usize,
    pub commits: usize,
    /// Commits whose frame carries a screen marker, which a witness taken
    /// with `--markers` makes of every commit.
    pub marked_commits: usize,
    pub frames_presented: usize,
    /// The clock the compositor named for presentation times. Absent when it
    /// named none.
    pub presentation_clock_id: Option<u64>,
    /// How the witness ended, in its own word.
    pub ended: Option<String>,
}

/// The members that are input events a window receives.
const WITNESS_INPUT: [&str; 7] = [
    "key",
    "button",
    "motion",
    "axis",
    "touch_down",
    "touch_motion",
    "touch_up",
];

fn of_witness(records: &[Record]) -> impl Iterator<Item = &Record> {
    records.iter().filter(|r| r.mechanism_id == WITNESS)
}

/// Whether a `seat_capabilities` record names the touch capability.
fn names_touch(record: &Record) -> Option<bool> {
    record
        .payload
        .at(&["capabilities", "names"])
        .and_then(Native::as_list)
        .map(|names| names.iter().any(|name| name.as_str() == Some("touch")))
}

/// What a witness's seat said of touch over time: When each
/// `seat_capabilities` record arrived and whether it named touch.
fn seat_touch_over_time(records: &[Record]) -> Vec<(u64, bool)> {
    of_witness(records)
        .filter(|r| r.member == "seat_capabilities")
        .filter_map(|r| Some((r.instrument_arrival_ns, names_touch(r)?)))
        .collect()
}

/// When the witness asked for `wl_touch` and gave it back, by the time each
/// request was made: The `seat_device` records of the touch device.
fn wl_touch_over_time(records: &[Record]) -> Vec<(u64, bool)> {
    of_witness(records)
        .filter(|r| r.member == "seat_device")
        .filter(|r| r.field("device").and_then(Native::as_str) == Some("touch"))
        .filter_map(|r| {
            let at = r
                .stamp("requested")
                .map_or(r.instrument_arrival_ns, |stamp| stamp.value_ns);
            match r.field("change").and_then(Native::as_str)? {
                "bound" => Some((at, true)),
                "released" => Some((at, false)),
                _ => None,
            }
        })
        .collect()
}

/// How often a series of yes and no turned to yes, and to no after a yes.
fn turns(series: &[(u64, bool)]) -> (usize, usize) {
    let (mut on, mut off, mut was) = (0, 0, false);
    for (_, is) in series {
        match (was, *is) {
            (false, true) => on += 1,
            (true, false) => off += 1,
            _ => {}
        }
        was = *is;
    }
    (on, off)
}

/// What the seat of a witness window had for touch.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SeatTouch {
    /// The witness recorded no capabilities of its seat.
    NotRecorded,
    /// From the first touch step to the last, no word of the seat's that it
    /// has the touch capability was in effect.
    NeverDuringTheInjection,
    /// The seat had the capability at some time between the two.
    DuringTheInjection,
}

/// Whether the witness held a `wl_touch` for the touch that was injected.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case", tag = "state")]
pub(crate) enum WlTouch {
    /// It had asked for one before the first touch step was requested, and
    /// had not given it back.
    Held { bound_ns: u64 },
    /// It asked for one only after the first touch step was requested: The
    /// seat said it has touch too late for the steps before that.
    BoundLate {
        bound_ns: u64,
        after_first_step_ns: u64,
    },
    /// It held none from the first touch step to the last.
    NotHeld,
    /// The witness is of a build that does not record what it asks its seat
    /// for (before 2026-11-28). Such a build asked for `wl_touch` the first
    /// time the seat had the capability and kept that object: When
    /// `capability_came_again` is true the seat lost the capability and
    /// gained it again before the injection, and the object the witness
    /// held was of the earlier time.
    NotRecorded { capability_came_again: bool },
}

/// What the witness's seat had for touch while a touch was injected, which
/// is what tells a touch the compositor made nothing of from one that went
/// to another surface, and from one the witness could not be sent.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct TouchReach {
    /// When the first touch step was requested and the last was written,
    /// on the instrument's clock.
    pub first_step_requested_ns: u64,
    pub last_step_sent_ns: u64,
    pub seat: SeatTouch,
    /// When the seat said it has touch, for the word that was in effect
    /// during the injection.
    pub capability_from_ns: Option<u64>,
    /// When the seat first said it has touch after the last touch step, for
    /// a seat that never had it during the injection: A device the
    /// compositor took up too late.
    pub capability_after_ns: Option<u64>,
    pub wl_touch: WlTouch,
}

/// The state a series of yes and no was in at a time, with when it came to
/// be so. Nothing before the first word.
fn in_effect(series: &[(u64, bool)], at_ns: u64) -> Option<(u64, bool)> {
    series.iter().rev().find(|(ns, _)| *ns <= at_ns).copied()
}

/// What the seat and the witness had for the touch steps of an injection.
/// Nothing for an injection with no touch step.
fn touch_reach(drive: &[Record], witness: &[Record]) -> Option<TouchReach> {
    let touched: Vec<&Record> = injection::steps(drive)
        .filter(|step| injection::TOUCH_MEMBERS.contains(&step.member.as_str()))
        .collect();
    let first = touched.first().and_then(|step| step.stamp("requested"))?;
    let (from, until) = (first.value_ns, went_out_ns(touched.last()?));
    let seat_said = seat_touch_over_time(witness);
    let during = |series: &[(u64, bool)]| {
        in_effect(series, from)
            .filter(|(_, yes)| *yes)
            .or_else(|| {
                series
                    .iter()
                    .find(|(ns, yes)| *yes && *ns > from && *ns <= until)
                    .copied()
            })
            .map(|(ns, _)| ns)
    };
    let capability_from_ns = during(&seat_said);
    let seat = match (seat_said.is_empty(), capability_from_ns) {
        (true, _) => SeatTouch::NotRecorded,
        (false, Some(_)) => SeatTouch::DuringTheInjection,
        (false, None) => SeatTouch::NeverDuringTheInjection,
    };
    let records_binding = of_witness(witness).any(|r| r.member == "seat_device");
    let bound = wl_touch_over_time(witness);
    let wl_touch = if records_binding {
        match (in_effect(&bound, from), during(&bound)) {
            (Some((bound_ns, true)), _) => WlTouch::Held { bound_ns },
            (_, Some(bound_ns)) => WlTouch::BoundLate {
                bound_ns,
                after_first_step_ns: bound_ns.saturating_sub(from),
            },
            _ => WlTouch::NotHeld,
        }
    } else {
        let before: Vec<(u64, bool)> = seat_said
            .iter()
            .filter(|(ns, _)| *ns <= until)
            .copied()
            .collect();
        WlTouch::NotRecorded {
            capability_came_again: turns(&before).0 > 1,
        }
    };
    Some(TouchReach {
        first_step_requested_ns: from,
        last_step_sent_ns: until,
        seat,
        capability_from_ns,
        capability_after_ns: (seat == SeatTouch::NeverDuringTheInjection)
            .then(|| {
                seat_said
                    .iter()
                    .find(|(ns, yes)| *yes && *ns > until)
                    .map(|(ns, _)| *ns)
            })
            .flatten(),
        wl_touch,
    })
}

/// Summarize the witness records of a capture.
pub(crate) fn witnessed(records: &[Record]) -> Witnessed {
    let mut events_by_member = BTreeMap::new();
    for event in of_witness(records).filter(|r| WITNESS_INPUT.contains(&r.member.as_str())) {
        *events_by_member.entry(event.member.clone()).or_insert(0) += 1;
    }
    let count = |member: &str| of_witness(records).filter(|r| r.member == member).count();
    let arrival_of = |member: &str| {
        of_witness(records)
            .find(|r| r.member == member)
            .map(|r| r.instrument_arrival_ns)
    };
    let (seat_touch_gained, seat_touch_lost) = turns(&seat_touch_over_time(records));
    let (wl_touch_bound, wl_touch_released) = turns(&wl_touch_over_time(records));
    let activated = of_witness(records)
        .filter(|r| r.member == "configured")
        .filter_map(|r| r.field("states").and_then(Native::as_list))
        .any(|states| states.iter().any(|s| s.as_str() == Some("activated")));
    Witnessed {
        input_events: events_by_member.values().sum(),
        events_by_member,
        configures: count("configured"),
        first_configure_after_ns: arrival_of("window_requested")
            .zip(arrival_of("configured"))
            .and_then(|(asked, configured)| configured.checked_sub(asked)),
        surface_enters: count("surface_enter"),
        activated,
        had_keyboard_focus: count("keyboard_enter") > 0,
        keyboard_enters: count("keyboard_enter"),
        keyboard_leaves: count("keyboard_leave"),
        pointer_entered: count("pointer_enter") > 0,
        // The seat's last word on what it has.
        seat_has_touch: seat_touch_over_time(records).last().map(|(_, yes)| *yes),
        seat_touch_gained,
        seat_touch_lost,
        wl_touch_bound,
        wl_touch_released,
        commits: count("commit"),
        marked_commits: of_witness(records)
            .filter(|r| r.member == "commit")
            .filter(|r| r.field("marker").and_then(Native::as_u64).is_some())
            .count(),
        frames_presented: count("presented"),
        presentation_clock_id: of_witness(records)
            .find(|r| r.member == "presentation_clock")
            .and_then(|r| r.field("clock_id"))
            .and_then(Native::as_u64),
        ended: of_witness(records)
            .find(|r| r.member == "witness_ended")
            .and_then(|r| r.field("how"))
            .and_then(Native::as_str)
            .map(str::to_owned),
    }
}

/// What a witness's seat had for touch over its run, in a line. Nothing for
/// a witness that recorded no capabilities of its seat.
#[cfg(any(test, feature = "input"))]
fn seat_touch_text(seen: &Witnessed) -> String {
    let Some(has_touch) = seen.seat_has_touch else {
        return String::new();
    };
    format!(
        "Touch at the seat: It gained the touch capability {} time(s) and lost it {}, and {} at \
         its last word. The witness asked for wl_touch {} time(s) and gave it back {}.\n",
        seen.seat_touch_gained,
        seen.seat_touch_lost,
        if has_touch { "had it" } else { "had none" },
        seen.wl_touch_bound,
        seen.wl_touch_released
    )
}

/// The witness summary as text for a person.
#[cfg(any(test, feature = "input"))]
pub(crate) fn witnessed_text(seen: &Witnessed) -> String {
    let mut out = String::new();
    let by_member: Vec<String> = seen
        .events_by_member
        .iter()
        .map(|(member, count)| format!("{member} {count}"))
        .collect();
    let _ = writeln!(
        out,
        "Input events recorded: {} ({})",
        seen.input_events,
        if by_member.is_empty() {
            "none".to_owned()
        } else {
            by_member.join(", ")
        }
    );
    let _ = writeln!(
        out,
        "Window: {}; {}; {}.",
        match (seen.configures, seen.first_configure_after_ns) {
            (0, _) => "Never configured by the compositor, so never shown".to_owned(),
            (_, Some(after_ns)) => format!(
                "Configured {:.1} ms after it was asked for",
                after_ns as f64 / 1e6
            ),
            (_, None) => "Configured".to_owned(),
        },
        if seen.surface_enters > 0 {
            "its surface entered an output"
        } else {
            "its surface entered no output"
        },
        if seen.activated {
            "the compositor marked it activated"
        } else {
            "the compositor never marked it activated"
        }
    );
    if !seen.had_keyboard_focus {
        let _ = writeln!(
            out,
            "The window never got the keyboard focus. Nothing typed or injected as a key can \
             have reached it: It may have been behind another window or a permission dialog, \
             or the compositor does not focus a new window."
        );
    }
    let _ = writeln!(
        out,
        "Keyboard focus: {}. Pointer over the window: {}.",
        if seen.had_keyboard_focus {
            "The window had it"
        } else {
            "The window never had it, so no key could reach it"
        },
        if seen.pointer_entered {
            "It entered"
        } else {
            "It never entered, so no pointer event could reach it"
        }
    );
    out.push_str(&seat_touch_text(seen));
    let _ = writeln!(
        out,
        "Commits in answer: {}; presentation feedback for {}{}",
        seen.commits,
        seen.frames_presented,
        seen.presentation_clock_id
            .map_or_else(String::new, |id| format!(
                " (the compositor's clock id {id})"
            ))
    );
    if let Some(ended) = &seen.ended {
        let _ = writeln!(out, "Ended: {ended}");
    }
    out.push_str(
        "Pair this capture with the capture `dsido` wrote, with `dsitell loop <dsido capture> \
         <this capture>`.\n",
    );
    if seen.marked_commits > 0 {
        let _ = writeln!(
            out,
            "Frames committed with a screen marker: {}. With a capture taken meanwhile with \
             `dsisee capture probe --read-markers`, `dsitell glass <dsido capture> <this \
             capture> <that capture>` follows each event to the captured buffer that shows its \
             frame.",
            seen.marked_commits
        );
    }
    out
}

/// One step and the event it was paired with.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Pair {
    /// The step's number in the injection.
    pub seq: u64,
    /// The step's member in the injection capture.
    pub step: String,
    /// The event's number in the witness capture.
    pub event: u64,
    pub requested_to_delivered_ns: Option<u64>,
    pub sent_to_delivered_ns: Option<u64>,
    /// To the witness being told the frame it committed in answer went out.
    pub delivered_to_frame_callback_ns: Option<u64>,
    /// To the witness being told that frame was presented.
    pub delivered_to_presented_told_ns: Option<u64>,
    /// To the time the compositor says that frame was presented. Present
    /// only when that time was checked to be on the instrument's clock.
    pub delivered_to_presented_ns: Option<u64>,
}

/// A step no event was found for.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct NotSeen {
    pub seq: u64,
    pub step: String,
    /// For a key step: Whether the witness window had the keyboard focus
    /// when the step was written. Absent for a step that is no key, which
    /// the keyboard focus does not decide.
    pub window_had_focus: Option<bool>,
}

/// How much of the time the key steps took the witness window had the
/// keyboard focus for.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FocusHeld {
    Throughout,
    /// For some of it: The focus came or went while keys were being sent.
    Partly,
    Never,
}

/// The witness window's keyboard focus over the time the key steps of an
/// injection took, from the first being requested to the last being written.
///
/// A compositor delivers a key to the window that has the keyboard focus
/// and to no other. So a key step the witness did not see while its window
/// was without the focus says nothing about the route the step was sent
/// through: It went to whatever had the focus, a permission dialog among
/// other things.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct KeyFocus {
    pub held: FocusHeld,
    /// When the first key step was requested and the last was written, on
    /// the instrument's clock.
    pub first_key_requested_ns: u64,
    pub last_key_sent_ns: u64,
    /// How long of that the window had the focus.
    pub focused_ns: u64,
    /// Key steps written while the window had the focus, and while it did
    /// not.
    pub key_steps_with_focus: usize,
    pub key_steps_without_focus: usize,
    /// When the window was first given the focus, if it ever was.
    pub first_focus_ns: Option<u64>,
}

/// A figure that was asked for and not computed.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct Refused {
    pub name: &'static str,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct LoopReport {
    /// The injector's mechanism identifier.
    pub route: Option<String>,
    /// What was injected, from the injection capture.
    pub injection: injection::InjectionSummary,
    /// Steps a window can see: Every step but the modifier state.
    pub steps: usize,
    pub paired: usize,
    pub not_seen: Vec<NotSeen>,
    pub pairs: Vec<Pair>,
    pub requested_to_delivered: Option<Distribution>,
    pub sent_to_delivered: Option<Distribution>,
    pub delivered_to_frame_callback: Option<Distribution>,
    pub delivered_to_presented_told: Option<Distribution>,
    /// From an event arriving to the time the compositor says the answering
    /// frame was presented. Computed only on the check `one_clock` holds,
    /// and listed in `not_computed` with the reason otherwise.
    pub delivered_to_presented: Option<Distribution>,
    /// The check `delivered_to_presented` rests on, and the same in words.
    pub one_clock: Option<OneClock>,
    pub rests_on: Option<String>,
    pub not_computed: Vec<Refused>,
    /// The window's keyboard focus while the key steps were sent. Absent
    /// when the injection had no key step.
    pub key_focus: Option<KeyFocus>,
    /// What the witness's seat had for touch while the touch steps were
    /// sent. Absent when the injection had no touch step.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub touch_reach: Option<TouchReach>,
    pub witness: Witnessed,
    /// When the injection's capture ended, on the instrument's clock, where
    /// the pairing was told. No event that arrived after it is paired.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub injection_ended_ns: Option<u64>,
    /// Events of the kinds the injection sent that the witness recorded
    /// after the injection's capture had ended, and that were therefore
    /// paired with no step.
    pub events_after_injection: usize,
    /// Pairs whose frame's presentation time `delivered_to_presented` left
    /// out, since it cannot be on the clock the compositor named
    /// (`timing::OneClock::NOT_AFTER_ARRIVAL`).
    pub presented_left_out: usize,
}

impl LoopReport {
    /// Whether every step a window can see was seen by the witness.
    pub(crate) fn closed(&self) -> bool {
        self.steps > 0 && self.not_seen.is_empty()
    }
}

/// How a step shows up at a window: The witness member it arrives as, and
/// the fields that have to agree, each as the step's field path and the
/// event's field.
struct Arrival {
    member: &'static str,
    agreeing: &'static [(&'static [&'static str], &'static str)],
}

fn arrives_as(step: &Record) -> Option<Arrival> {
    let (member, agreeing): (_, &'static [(&'static [&'static str], &'static str)]) =
        match step.member.as_str() {
            "key" => ("key", &[(&["key", "raw"], "key"), (&["state"], "state")]),
            "button" => (
                "button",
                &[(&["button", "raw"], "button"), (&["state"], "state")],
            ),
            "motion_absolute" | "motion" => ("motion", &[]),
            "scroll" => ("axis", &[(&["axis"], "axis")]),
            // A touch arrives under its own member. Which touch point an
            // event is of is held to the step's by `TouchPoints`.
            "touch_down" => ("touch_down", &[]),
            "touch_motion" => ("touch_motion", &[]),
            "touch_up" => ("touch_up", &[]),
            _ => return None,
        };
    Some(Arrival { member, agreeing })
}

/// Two recorded values that say the same thing, whatever width a number was
/// recorded at.
fn agree(ours: Option<&Native>, theirs: Option<&Native>) -> bool {
    match (ours, theirs) {
        (Some(a), Some(b)) => match (a.as_u64(), b.as_u64()) {
            (Some(a), Some(b)) => a == b,
            _ => a.as_str().is_some() && a.as_str() == b.as_str(),
        },
        _ => false,
    }
}

/// Which of the compositor's touch points each of the injector's is, as
/// far as the pairing has learned it.
///
/// An injector numbers its touch points itself, and a compositor gives each
/// contact an id of its own in `wl_touch`: The two need not be one number.
/// So the first `touch_down` paired with a step's says which id the step's
/// point has at the window, and that point's motions and its lift are then
/// paired only with events of that id, in the order they came. A point
/// whose `touch_down` was not seen has no id at the window, and its later
/// steps are paired with nothing.
#[derive(Debug, Default)]
struct TouchPoints(BTreeMap<u64, i64>);

fn touch_id(value: Option<&Native>) -> Option<i64> {
    match value? {
        Native::I32(id) => Some(i64::from(*id)),
        Native::I64(id) => Some(*id),
        other => other.as_u64().and_then(|id| i64::try_from(id).ok()),
    }
}

impl TouchPoints {
    /// Whether an event may be the one a step arrived as, by its touch
    /// point. A step that is no touch is not held to any.
    fn allow(&self, step: &Record, event: &Record) -> bool {
        let Some(ours) = step.field("touch_id").and_then(Native::as_u64) else {
            return true;
        };
        let theirs = touch_id(event.field("id"));
        match (step.member.as_str(), self.0.get(&ours)) {
            // A finger going down opens a point, whatever id it is given.
            ("touch_down", _) => theirs.is_some(),
            (_, Some(known)) => theirs == Some(*known),
            (_, None) => false,
        }
    }

    /// Learn from a pair that was made.
    fn learn(&mut self, step: &Record, event: &Record) {
        let Some(ours) = step.field("touch_id").and_then(Native::as_u64) else {
            return;
        };
        match (step.member.as_str(), touch_id(event.field("id"))) {
            ("touch_down", Some(theirs)) => {
                self.0.insert(ours, theirs);
            }
            ("touch_up", _) => {
                self.0.remove(&ours);
            }
            _ => {}
        }
    }
}

fn span(start: Option<&Stamp>, end: Option<&Stamp>) -> Option<MeasuredDuration> {
    Some(MeasuredDuration::between(start?.clone(), end?.clone()))
}

/// Whether a record is an input event a witness window received.
pub(crate) fn is_input_event(record: &Record) -> bool {
    record.mechanism_id == WITNESS && WITNESS_INPUT.contains(&record.member.as_str())
}

/// The commit that answered an event: The first one made after it. One commit
/// answers several events when they arrive faster than frames go out.
pub(crate) fn answering_commit(witness: &[Record], event: u64) -> Option<&Record> {
    of_witness(witness).find(|r| {
        r.member == "commit"
            && r.field("after_event")
                .and_then(Native::as_u64)
                .is_some_and(|after| after >= event)
    })
}

fn of_commit<'a>(witness: &'a [Record], member: &str, commit: u64) -> Option<&'a Record> {
    of_witness(witness)
        .find(|r| r.member == member && r.field("commit").and_then(Native::as_u64) == Some(commit))
}

/// One step and its event, with the four spans between them and the frame
/// that answered: Requested to delivered, sent to delivered, delivered to the
/// frame callback, and delivered to the presentation feedback. The fifth,
/// to the compositor's own time for the frame, has a length only when that
/// time was checked to be on the clock the instrument stamps with
/// (`timing::OneClock`); otherwise it is asked for once, and listed as
/// refused with the reason.
fn timed_pair(
    step: &Record,
    seq: u64,
    event: &Record,
    (witness, clock): (&[Record], &ClockIdentity),
    not_computed: &mut Vec<Refused>,
) -> (Pair, [Option<MeasuredDuration>; 5], bool) {
    let number = event.field("event").and_then(Native::as_u64).unwrap_or(0);
    let delivered = event.stamp("observed");
    let commit = answering_commit(witness, number)
        .and_then(|commit| commit.field("commit"))
        .and_then(Native::as_u64);
    let told = |member: &str| {
        commit
            .and_then(|commit| of_commit(witness, member, commit))
            .and_then(|record| record.stamp("observed"))
    };
    // The compositor's own time for the frame is on the clock it named, and
    // is not used where it cannot be on it.
    let feedback = commit.and_then(|commit| of_commit(witness, "presented", commit));
    let left_out = feedback.is_some_and(glass::presented_after_arrival);
    let feedback = feedback.filter(|_| !left_out);
    let check = OneClock::check(
        feedback
            .and_then(|record| record.field("clock_id"))
            .and_then(Native::as_u64),
        clock,
        None,
    );
    let to_shown = delivered
        .zip(feedback.and_then(|record| record.stamp("presented")))
        .map(|(delivered, shown)| match &check {
            Ok(one) => MeasuredDuration::on_one_clock(delivered.clone(), shown.clone(), *one),
            Err(_) => MeasuredDuration::between(delivered.clone(), shown.clone()),
        });
    if let Some(across) = to_shown.as_ref().filter(|span| span.spans_two_clocks)
        && not_computed.is_empty()
    {
        let mut reason = format!(
            "the event's arrival is on the {} clock and the frame's presentation time on the {} \
             clock, and a duration across two clocks is not computed",
            across.start.clock.label(),
            across.end.clock.label()
        );
        if let Err(why) = &check {
            reason.push_str(&OneClock::not_taken(why));
        }
        not_computed.push(Refused {
            name: DELIVERED_TO_PRESENTED,
            reason,
        });
    }
    let measured = [
        span(step.stamp("requested"), delivered),
        span(step.stamp("sent"), delivered),
        span(delivered, told("frame_callback")),
        span(delivered, told("presented")),
        to_shown.filter(|span| !span.spans_two_clocks),
    ];
    let length = |index: usize| {
        measured[index]
            .as_ref()
            .and_then(MeasuredDuration::elapsed_ns)
    };
    let paired = Pair {
        seq,
        step: step.member.clone(),
        event: number,
        requested_to_delivered_ns: length(0),
        sent_to_delivered_ns: length(1),
        delivered_to_frame_callback_ns: length(2),
        delivered_to_presented_told_ns: length(3),
        delivered_to_presented_ns: length(4),
    };
    (paired, measured, left_out)
}

/// The times the witness window had the keyboard focus, each from the
/// `keyboard_enter` that gave it to the `keyboard_leave` that took it. A
/// focus that was never taken away is held until the witness's last record:
/// After that the capture says nothing, and nothing is supposed.
fn focus_intervals(witness: &[Record]) -> Vec<(u64, u64)> {
    let mut intervals = Vec::new();
    let mut since = None;
    let mut last = 0;
    for record in of_witness(witness) {
        last = last.max(record.instrument_arrival_ns);
        match record.member.as_str() {
            "keyboard_enter" if since.is_none() => since = Some(record.instrument_arrival_ns),
            "keyboard_leave" => {
                if let Some(from) = since.take() {
                    intervals.push((from, record.instrument_arrival_ns));
                }
            }
            _ => {}
        }
    }
    if let Some(from) = since {
        intervals.push((from, last));
    }
    intervals
}

fn focused_at(intervals: &[(u64, u64)], at_ns: u64) -> bool {
    intervals
        .iter()
        .any(|(from, to)| *from <= at_ns && at_ns <= *to)
}

/// When a step went out: When it was written, or when it was requested for
/// a step whose write was not stamped.
fn went_out_ns(step: &Record) -> u64 {
    step.stamp("sent")
        .or_else(|| step.stamp("requested"))
        .map_or(step.instrument_arrival_ns, |stamp| stamp.value_ns)
}

/// The window's focus over the key steps. Nothing when there is no key step.
fn key_focus(drive: &[Record], witness: &[Record]) -> Option<KeyFocus> {
    let keys: Vec<&Record> = injection::steps(drive)
        .filter(|step| step.member == "key")
        .collect();
    let first = keys
        .iter()
        .map(|step| {
            step.stamp("requested")
                .map_or_else(|| went_out_ns(step), |stamp| stamp.value_ns)
        })
        .min()?;
    let last = keys.iter().map(|step| went_out_ns(step)).max()?.max(first);
    let intervals = focus_intervals(witness);
    let focused_ns: u64 = intervals
        .iter()
        .map(|(from, to)| (*to).min(last).saturating_sub((*from).max(first)))
        .sum();
    let with_focus = keys
        .iter()
        .filter(|step| focused_at(&intervals, went_out_ns(step)))
        .count();
    let held = if with_focus == keys.len() && focused_ns == last - first {
        FocusHeld::Throughout
    } else if with_focus == 0 && focused_ns == 0 {
        FocusHeld::Never
    } else {
        FocusHeld::Partly
    };
    Some(KeyFocus {
        held,
        first_key_requested_ns: first,
        last_key_sent_ns: last,
        focused_ns,
        key_steps_with_focus: with_focus,
        key_steps_without_focus: keys.len() - with_focus,
        first_focus_ns: intervals.first().map(|(from, _)| *from),
    })
}

/// What the report says of the keyboard focus, when a key step was not seen
/// or the window was without the focus for any of the key steps.
fn key_focus_text(report: &LoopReport) -> Option<String> {
    let focus = report.key_focus.as_ref()?;
    let unseen_keys: Vec<&NotSeen> = report
        .not_seen
        .iter()
        .filter(|missed| missed.window_had_focus.is_some())
        .collect();
    let unseen_without_focus = unseen_keys
        .iter()
        .filter(|missed| missed.window_had_focus == Some(false))
        .count();
    let ms = |ns: u64| ns as f64 / 1e6;
    let took = ms(focus.last_key_sent_ns - focus.first_key_requested_ns);
    let attributed = "A compositor delivers a key only to the window that has the keyboard focus, \
                      so these steps went to whatever had it, a permission dialog or another \
                      window. That they were not seen is down to the focus and says nothing about \
                      the route they were sent through.";
    match focus.held {
        FocusHeld::Never => {
            let when = match focus.first_focus_ns {
                None => "It was never given the focus while the witness ran.".to_owned(),
                Some(at) if at > focus.last_key_sent_ns => format!(
                    "It was first given the focus {:.1} ms after the last key step was written.",
                    ms(at - focus.last_key_sent_ns)
                ),
                Some(_) => {
                    "It had the focus before, and had lost it by the first key step.".to_owned()
                }
            };
            Some(format!(
                "  Keyboard focus: The witness window did not have the keyboard focus at any \
                 time while the key steps were sent (from the first being requested to the last \
                 being written, {took:.1} ms). {when}\n  {unseen_without_focus} key step(s) not \
                 seen were written while it was without the focus. {attributed}\n  Give the \
                 witness window the focus, wait for any dialog to be answered, and inject again \
                 before concluding anything about the route.\n"
            ))
        }
        FocusHeld::Partly => Some(format!(
            "  Keyboard focus: The witness window had the keyboard focus for {:.1} of the \
             {took:.1} ms the key steps took: {} key step(s) were written while it had the \
             focus and {} while it did not.\n  {unseen_without_focus} of the {} key step(s) not \
             seen were written while it was without the focus. {attributed}\n",
            ms(focus.focused_ns),
            focus.key_steps_with_focus,
            focus.key_steps_without_focus,
            unseen_keys.len()
        )),
        FocusHeld::Throughout if !unseen_keys.is_empty() => Some(
            "  Keyboard focus: The witness window had the keyboard focus for all of the time \
             the key steps were sent, so the focus does not explain the key steps that were not \
             seen.\n"
                .to_owned(),
        ),
        FocusHeld::Throughout => None,
    }
}

/// Pair the steps of an injection with the events of a witness. The two sets
/// of records have to be on one clock, which the caller has checked. `clock`
/// is the clock the witness capture's header names, which the compositor's
/// time for a frame is checked against.
pub(crate) fn pair(drive: &[Record], witness: &[Record], clock: &ClockIdentity) -> LoopReport {
    pair_within(drive, witness, clock, None)
}

/// The same, with no event paired that arrived after `injection_ended_ns`,
/// the end of the injection capture's window.
///
/// A witness often runs across several commands, and a step whose own event
/// never came would otherwise be paired with the first event of its kind
/// after it, which may be the next command's: A tap whose events never came
/// would read as seconds from requested to delivered, which is when the
/// steps of a drag sent after it arrived. Every route has handed its last step to the compositor before its
/// window ends: The wlroots route ends on a round trip, the libei route
/// flushes and then closes the portal session, and the kernel route keeps
/// its device `--settle-after-ms` after the last step before it removes it.
pub(crate) fn pair_within(
    drive: &[Record],
    witness: &[Record],
    clock: &ClockIdentity,
    injection_ended_ns: Option<u64>,
) -> LoopReport {
    let in_time = |event: &&Record| {
        injection_ended_ns.is_none_or(|ended| event.instrument_arrival_ns <= ended)
    };
    let (events, after): (Vec<&Record>, Vec<&Record>) = of_witness(witness)
        .filter(|r| WITNESS_INPUT.contains(&r.member.as_str()))
        .partition(in_time);
    let sent_kinds: Vec<&str> = injection::steps(drive)
        .filter_map(arrives_as)
        .map(|arrival| arrival.member)
        .collect();
    let events_after_injection = after
        .iter()
        .filter(|event| sent_kinds.contains(&event.member.as_str()))
        .count();
    let mut taken = vec![false; events.len()];
    let mut pairs = Vec::new();
    let mut not_seen = Vec::new();
    let mut spans: [Vec<MeasuredDuration>; 5] = Default::default();
    let mut not_computed: Vec<Refused> = Vec::new();
    let mut presented_left_out = 0usize;
    let mut steps = 0;
    let focus = focus_intervals(witness);
    let mut touch_points = TouchPoints::default();

    for step in injection::steps(drive) {
        let Some(arrival) = arrives_as(step) else {
            continue;
        };
        steps += 1;
        let seq = step.field("seq").and_then(Native::as_u64).unwrap_or(0);
        let requested_ns = step.stamp("requested").map_or(0, |stamp| stamp.value_ns);
        let found = events.iter().enumerate().position(|(index, event)| {
            !taken[index]
                && event.member == arrival.member
                && event.instrument_arrival_ns >= requested_ns
                && touch_points.allow(step, event)
                && arrival
                    .agreeing
                    .iter()
                    .all(|(ours, theirs)| agree(step.payload.at(ours), event.field(theirs)))
        });
        let Some(index) = found else {
            not_seen.push(NotSeen {
                seq,
                step: step.member.clone(),
                window_had_focus: (step.member == "key")
                    .then(|| focused_at(&focus, went_out_ns(step))),
            });
            continue;
        };
        taken[index] = true;
        touch_points.learn(step, events[index]);
        let (paired, measured, left_out) = timed_pair(
            step,
            seq,
            events[index],
            (witness, clock),
            &mut not_computed,
        );
        pairs.push(paired);
        presented_left_out += usize::from(left_out);
        for (series, one) in spans.iter_mut().zip(measured) {
            series.extend(one);
        }
    }

    let one_clock = spans[4].first().and_then(|span| span.one_clock);
    LoopReport {
        route: drive
            .iter()
            .find(|r| injection::is_injection(r))
            .map(|r| r.mechanism_id.to_string()),
        injection: injection::summarize(drive),
        steps,
        paired: pairs.len(),
        not_seen,
        pairs,
        requested_to_delivered: Distribution::of_durations(&spans[0]),
        sent_to_delivered: Distribution::of_durations(&spans[1]),
        delivered_to_frame_callback: Distribution::of_durations(&spans[2]),
        delivered_to_presented_told: Distribution::of_durations(&spans[3]),
        delivered_to_presented: Distribution::of_durations(&spans[4]),
        one_clock,
        rests_on: one_clock.map(OneClock::basis),
        not_computed,
        key_focus: key_focus(drive, witness),
        touch_reach: touch_reach(drive, witness),
        witness: witnessed(witness),
        injection_ended_ns,
        events_after_injection,
        presented_left_out,
    }
}

/// What the report says of the events that came after the injection ended,
/// when a step went unseen and such an event could have been taken for it.
fn after_injection_text(report: &LoopReport) -> String {
    if report.events_after_injection == 0 || report.not_seen.is_empty() {
        return String::new();
    }
    format!(
        "  {} event(s) of the kinds this injection sent arrived after its capture had ended, and          none is paired with a step: Such an event is of later input, as the next command's          steps are.\n",
        report.events_after_injection
    )
}

fn line(out: &mut String, name: &str, about: &str, figures: Option<&Distribution>) {
    match figures {
        Some(d) => {
            let ms = |ns: u64| ns as f64 / 1e6;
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
                "  {name}\n    {about}\n    Not computed: No pair has both stamps"
            );
        }
    }
}

/// What the report says of the steps the witness did not see: Which they
/// were, and what of the window or its seat explains a pointer step or a
/// touch that did not arrive. Nothing when every step was seen.
fn not_seen_text(report: &LoopReport) -> String {
    let mut out = String::new();
    if !report.not_seen.is_empty() {
        let which: Vec<String> = report
            .not_seen
            .iter()
            .map(|missed| format!("{} (step {})", missed.step, missed.seq))
            .collect();
        let _ = writeln!(out, "Not seen by the witness: {}", which.join(", "));
        let witness = &report.witness;
        let missed = |members: &[&str]| {
            report
                .not_seen
                .iter()
                .any(|missed| members.contains(&missed.step.as_str()))
        };
        if !witness.pointer_entered && missed(&["button", "motion", "motion_absolute", "scroll"]) {
            out.push_str(
                "  The pointer never entered the witness window, so no pointer event could \
                 reach it.\n",
            );
        }
    }
    out
}

fn ms_between(from_ns: u64, until_ns: u64) -> String {
    format!("{:.1} ms", until_ns.saturating_sub(from_ns) as f64 / 1e6)
}

/// What the report says of the seat and of the witness's `wl_touch` while a
/// touch was injected. It is said whether or not a step went unseen, and
/// nothing is said for an injection with no touch step.
fn touch_reach_text(report: &LoopReport) -> String {
    let Some(reach) = &report.touch_reach else {
        return String::new();
    };
    let from = reach.first_step_requested_ns;
    let mut out = String::new();
    match reach.seat {
        SeatTouch::NotRecorded => out.push_str(
            "Touch: The witness recorded no capabilities of its seat, so nothing says whether \
             the seat had a touch device while the touch was sent.\n",
        ),
        SeatTouch::NeverDuringTheInjection => {
            out.push_str(
                "Touch: The witness window's seat never had the touch capability during the \
                 injection: From the first touch step being requested to the last being \
                 written, no seat_capabilities record that names touch was in effect. No touch \
                 could reach the window, whichever surface it went down on. The compositor \
                 made no touchscreen of what was sent, made it on another seat, or made it \
                 after the steps.\n",
            );
            if let Some(after) = reach.capability_after_ns {
                let _ = writeln!(
                    out,
                    "  The seat said it has touch {} after the last touch step was written: \
                     The device was taken up too late. Give it longer before its first event \
                     (--settle-ms on the kernel route).",
                    ms_between(reach.last_step_sent_ns, after)
                );
            }
            return out;
        }
        SeatTouch::DuringTheInjection => {
            let since = reach.capability_from_ns.unwrap_or(from);
            let _ = writeln!(
                out,
                "Touch: The witness window's seat had the touch capability during the \
                 injection, {}.",
                if since <= from {
                    format!(
                        "from {} before the first touch step was requested",
                        ms_between(since, from)
                    )
                } else {
                    format!(
                        "but only from {} after the first touch step was requested, so the \
                         steps before that had no touch device to arrive through",
                        ms_between(from, since)
                    )
                }
            );
        }
    }
    match reach.wl_touch {
        WlTouch::Held { bound_ns } => {
            let _ = writeln!(
                out,
                "  The witness held a wl_touch it had asked for {} before the first touch \
                 step. A touch reaches the surface under the position it goes down at, so one \
                 that went down outside the window went to whatever is there; a touch point \
                 whose down was not seen has no id at the window, and its motions and its lift \
                 are then paired with nothing.",
                ms_between(bound_ns, from)
            );
        }
        WlTouch::BoundLate {
            after_first_step_ns,
            ..
        } => {
            let _ = writeln!(
                out,
                "  The witness asked for wl_touch only {:.1} ms after the first touch step was \
                 requested, when its seat said it has touch: A touch that went down before \
                 that could not be sent to it. Give the device longer before its first event \
                 (--settle-ms on the kernel route).",
                after_first_step_ns as f64 / 1e6
            );
        }
        WlTouch::NotHeld => out.push_str(
            "  The witness held no wl_touch from the first touch step to the last, so no touch \
             event could be sent to it.\n",
        ),
        WlTouch::NotRecorded {
            capability_came_again: true,
        } => out.push_str(
            "  This witness is of a build from before 2026-11-28, which asked for wl_touch the \
             first time its seat had the capability and kept that object. The seat lost the \
             capability and gained it again before this injection, as it does when the device \
             of one `dsido kernel inject` is removed and the next is made, and the protocol \
             has a compositor send no event on an object of version 5 or later that was asked \
             for before the capability last came: The witness could not be sent this touch. A witness of this build asks \
             again.\n",
        ),
        WlTouch::NotRecorded {
            capability_came_again: false,
        } => out.push_str(
            "  This witness is of a build that does not record when it asked for wl_touch \
             (before 2026-11-28). A touch reaches the surface under the position it goes down \
             at, so one that went down outside the window went to whatever is there.\n",
        ),
    }
    out
}

/// The report as text for a person.
pub(crate) fn to_text(report: &LoopReport) -> String {
    let mut out = injection::facts_text(&report.injection);
    let _ = writeln!(
        out,
        "Steps a window can see: {}. Paired with an event the witness recorded: {}.",
        report.steps, report.paired
    );
    out.push_str(&not_seen_text(report));
    out.push_str(&after_injection_text(report));
    out.push_str(&touch_reach_text(report));
    // Said whether or not a step went unseen: A window without the focus
    // for some of the keys is worth knowing of also when every key arrived.
    if let Some(focus) = key_focus_text(report) {
        out.push_str(&focus);
    }
    out.push_str("\nMeasured, on the instrument's clock:\n");
    line(
        &mut out,
        REQUESTED_TO_DELIVERED,
        "from a step being requested to its event arriving at the witness: The stack's response \
         time",
        report.requested_to_delivered.as_ref(),
    );
    line(
        &mut out,
        SENT_TO_DELIVERED,
        "from a step having been written to its event arriving",
        report.sent_to_delivered.as_ref(),
    );
    line(
        &mut out,
        DELIVERED_TO_FRAME_CALLBACK,
        "from the event arriving to the witness being told its answering frame went out (an \
         upper bound)",
        report.delivered_to_frame_callback.as_ref(),
    );
    line(
        &mut out,
        DELIVERED_TO_PRESENTED_TOLD,
        "from the event arriving to the witness being told that frame was presented (an upper \
         bound)",
        report.delivered_to_presented_told.as_ref(),
    );
    if let (Some(figures), Some(one), Some(basis)) = (
        report.delivered_to_presented.as_ref(),
        report.one_clock,
        report.rests_on.as_ref(),
    ) {
        let _ = writeln!(
            out,
            "\nComputed on a check (one clock by check: Clock id {}):",
            one.clock_id
        );
        line(
            &mut out,
            DELIVERED_TO_PRESENTED,
            &format!(
                "from the event arriving to the time the compositor says that frame was \
                 presented\n    Rests on the check: {basis}"
            ),
            Some(figures),
        );
    }
    if report.presented_left_out > 0 {
        let _ = writeln!(
            out,
            "\n{DELIVERED_TO_PRESENTED}: The answering frame's presentation time was not used \
             for {} pair(s): {}.",
            report.presented_left_out,
            OneClock::left_out(report.presented_left_out)
        );
    }
    if !report.not_computed.is_empty() {
        out.push_str("\nNot computed:\n");
        for refused in &report.not_computed {
            let _ = writeln!(out, "  {}: {}", refused.name, refused.reason);
        }
    }
    let _ = writeln!(
        out,
        "\nA step is paired with the first event of its kind, key or button, and state that \
         arrived after it was requested{}. An event a person produced at that moment would be \
         taken for it. A touch is paired by its touch point as well: The id the compositor gave \
         the contact when it went down is the id its motions and its lift are then held to.",
        if report.injection_ended_ns.is_some() {
            " and before the injection's capture ended"
        } else {
            ""
        }
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::{Initiative, Kind};
    use crate::timing::ClockSource;

    const MS: u64 = 1_000_000;

    fn stamp(clock: ClockSource, role: &str, value_ns: u64) -> Stamp {
        Stamp {
            clock,
            value_ns,
            role: role.to_owned(),
        }
    }

    fn instrument(role: &str, value_ns: u64) -> Stamp {
        stamp(ClockSource::InstrumentArrival, role, value_ns)
    }

    /// The header clock of a capture from a build that did not record which
    /// clock the instrument stamps with.
    const NO_CLOCK_ID: ClockIdentity = ClockIdentity {
        machine_id: None,
        boot_id: None,
        instrument_clock_id: None,
    };

    /// The header clock of a capture that records it.
    const STAMPS_WITH_1: ClockIdentity = ClockIdentity {
        machine_id: None,
        boot_id: None,
        instrument_clock_id: Some(1),
    };

    fn key_step(seq: u64, code: u32, pressed: bool, requested_ns: u64) -> Record {
        let mut record = Record::observed_at(
            ("inject-wlr", "input.inject_wlr"),
            "key",
            Kind::Op {
                initiative: Initiative::ProtocolPush,
            },
            Native::Map(vec![
                ("seq".to_owned(), Native::U64(seq)),
                (
                    "key".to_owned(),
                    Native::Map(vec![("raw".to_owned(), Native::U32(code))]),
                ),
                (
                    "state".to_owned(),
                    Native::Str(if pressed { "pressed" } else { "released" }.to_owned()),
                ),
            ]),
            requested_ns + 50_000,
        );
        record.stamps = vec![
            instrument("requested", requested_ns),
            instrument("sent", requested_ns + 50_000),
        ];
        record
    }

    fn witness_record(member: &str, fields: Vec<(String, Native)>, arrival_ns: u64) -> Record {
        Record::observed_at(
            (WITNESS, "input.witness"),
            member,
            Kind::Event,
            Native::Map(fields),
            arrival_ns,
        )
    }

    fn key_event(number: u64, code: u32, pressed: bool, arrival_ns: u64) -> Record {
        witness_record(
            "key",
            vec![
                ("event".to_owned(), Native::U64(number)),
                ("key".to_owned(), Native::U32(code)),
                (
                    "state".to_owned(),
                    Native::Str(if pressed { "pressed" } else { "released" }.to_owned()),
                ),
            ],
            arrival_ns,
        )
    }

    /// The commit that answered `after_event`, its frame callback and its
    /// presentation feedback.
    fn answer(commit: u64, after_event: u64, at_ns: u64) -> Vec<Record> {
        let commit_fields = |extra: Vec<(String, Native)>| {
            let mut fields = vec![("commit".to_owned(), Native::U64(commit))];
            fields.extend(extra);
            fields
        };
        let mut presented = witness_record(
            "presented",
            commit_fields(vec![("clock_id".to_owned(), Native::U32(1))]),
            at_ns + 9 * MS,
        );
        presented.stamps.insert(
            0,
            stamp(ClockSource::KernelMonotonic, "presented", at_ns + 8 * MS),
        );
        vec![
            witness_record(
                "commit",
                commit_fields(vec![("after_event".to_owned(), Native::U64(after_event))]),
                at_ns,
            ),
            witness_record("frame_callback", commit_fields(Vec::new()), at_ns + 6 * MS),
            presented,
        ]
    }

    #[test]
    fn a_step_is_paired_with_its_event_and_timed_on_one_clock() {
        let drive = vec![
            key_step(0, 30, true, 100 * MS),
            key_step(1, 30, false, 130 * MS),
        ];
        let mut witness = vec![
            witness_record("keyboard_enter", Vec::new(), 10 * MS),
            key_event(0, 30, true, 104 * MS),
        ];
        witness.extend(answer(1, 0, 105 * MS));
        witness.push(key_event(1, 30, false, 133 * MS));

        let report = pair(&drive, &witness, &NO_CLOCK_ID);
        assert_eq!((report.steps, report.paired), (2, 2));
        assert!(report.closed());
        assert_eq!(report.route.as_deref(), Some("inject-wlr"));
        let first = &report.pairs[0];
        assert_eq!((first.seq, first.event), (0, 0));
        assert_eq!(first.requested_to_delivered_ns, Some(4 * MS));
        assert_eq!(first.sent_to_delivered_ns, Some(4 * MS - 50_000));
        // The frame callback came 6 ms after the commit, which was 1 ms after
        // the event.
        assert_eq!(first.delivered_to_frame_callback_ns, Some(7 * MS));
        assert_eq!(first.delivered_to_presented_told_ns, Some(10 * MS));
        // The release had no commit after it.
        assert_eq!(report.pairs[1].delivered_to_frame_callback_ns, None);

        let response = report.requested_to_delivered.unwrap();
        assert_eq!(
            (response.count, response.min_ns, response.max_ns),
            (2, 3 * MS, 4 * MS)
        );
        assert_eq!(report.delivered_to_frame_callback.unwrap().count, 1);
    }

    #[test]
    fn the_compositors_time_for_the_frame_is_asked_for_and_refused() {
        let drive = vec![key_step(0, 30, true, 100 * MS)];
        let mut witness = vec![key_event(0, 30, true, 104 * MS)];
        witness.extend(answer(1, 0, 105 * MS));
        let report = pair(&drive, &witness, &NO_CLOCK_ID);
        assert_eq!(report.not_computed.len(), 1);
        assert_eq!(report.not_computed[0].name, DELIVERED_TO_PRESENTED);
        assert!(report.not_computed[0].reason.contains("kernel_monotonic"));
        assert!(report.not_computed[0].reason.contains("instrument_arrival"));
        assert!(
            report.not_computed[0]
                .reason
                .contains("does not record the id of the clock the instrument stamps with")
        );
        assert!(report.delivered_to_presented.is_none());
        assert_eq!(report.pairs[0].delivered_to_presented_ns, None);
        assert!(to_text(&report).contains("Not computed"));
    }

    #[test]
    fn the_compositors_time_is_used_when_it_is_on_the_clock_the_instrument_stamps_with() {
        let drive = vec![key_step(0, 30, true, 100 * MS)];
        let mut witness = vec![key_event(0, 30, true, 104 * MS)];
        witness.extend(answer(1, 0, 105 * MS));
        let report = pair(&drive, &witness, &STAMPS_WITH_1);
        assert_eq!(report.not_computed, Vec::new());
        // Presented 8 ms after the commit, which was 1 ms after the event.
        assert_eq!(report.pairs[0].delivered_to_presented_ns, Some(9 * MS));
        assert_eq!(report.delivered_to_presented.as_ref().unwrap().count, 1);
        assert_eq!(report.one_clock, Some(OneClock { clock_id: 1 }));
        let said = to_text(&report);
        assert!(said.contains("one clock by check: Clock id 1"), "{said}");
        assert!(said.contains("Rests on the check: The compositor named clock id 1"));
        assert!(!said.contains("Not computed:"));

        // Another clock id, or none recorded, and the refusal stands.
        for clock_id in [Some(Native::U32(4)), None] {
            let mut other = witness.clone();
            for record in other.iter_mut().filter(|r| r.member == "presented") {
                let Native::Map(fields) = &mut record.payload else {
                    panic!("a presented record is a map");
                };
                fields.retain(|(key, _)| key != "clock_id");
                fields.extend(clock_id.clone().map(|id| ("clock_id".to_owned(), id)));
            }
            let report = pair(&drive, &other, &STAMPS_WITH_1);
            assert_eq!(report.not_computed.len(), 1, "{clock_id:?}");
            assert!(report.delivered_to_presented.is_none());
            assert!(
                report.not_computed[0]
                    .reason
                    .contains("not taken for one clock")
            );
        }
    }

    #[test]
    fn a_presentation_time_later_than_its_arrival_is_left_out_of_the_check_and_counted() {
        let drive = vec![key_step(0, 30, true, 100 * MS)];
        let mut witness = vec![key_event(0, 30, true, 104 * MS)];
        witness.extend(answer(1, 0, 105 * MS));
        for record in witness.iter_mut().filter(|r| r.member == "presented") {
            // Read from the wall clock, and later than the record's arrival.
            record.stamps[0].value_ns = 1_796_406_660_841_460_830;
        }
        let report = pair(&drive, &witness, &STAMPS_WITH_1);
        assert_eq!(report.presented_left_out, 1);
        assert!(report.delivered_to_presented.is_none());
        assert_eq!(report.pairs[0].delivered_to_presented_ns, None);
        // Not refused as two clocks: The time was not used at all.
        assert_eq!(report.not_computed, Vec::new());
        // The witness being told is the instrument's own stamp, and stays.
        assert!(report.pairs[0].delivered_to_presented_told_ns.is_some());
        let said = to_text(&report);
        assert!(said.contains("was not used for 1 pair(s)"), "{said}");
        assert!(said.contains(OneClock::NOT_AFTER_ARRIVAL), "{said}");
    }

    #[test]
    fn an_event_before_the_step_or_of_another_key_is_not_the_steps() {
        let drive = vec![key_step(0, 30, true, 100 * MS)];
        // The same key arriving before the step was requested, and another
        // key after it.
        let witness = vec![
            key_event(0, 30, true, 90 * MS),
            key_event(1, 31, true, 104 * MS),
            key_event(2, 30, false, 105 * MS),
        ];
        let report = pair(&drive, &witness, &NO_CLOCK_ID);
        assert_eq!(report.paired, 0);
        assert!(!report.closed());
        assert_eq!(
            report.not_seen,
            [NotSeen {
                seq: 0,
                step: "key".to_owned(),
                window_had_focus: Some(false),
            }]
        );
        assert!(report.requested_to_delivered.is_none());
        let said = to_text(&report);
        assert!(
            said.contains("Not seen by the witness: key (step 0)"),
            "{said}"
        );
        assert!(
            said.contains("did not have the keyboard focus at any time"),
            "{said}"
        );
    }

    /// Four key steps, 10 ms apart from 100 ms, and what the witness saw of
    /// them: The events for the first `seen` steps.
    fn four_keys(seen: u64) -> (Vec<Record>, Vec<Record>) {
        let drive = (0..4)
            .map(|seq| key_step(seq, 30 + seq as u32, true, (100 + 10 * seq) * MS))
            .collect();
        let events = (0..seen)
            .map(|seq| key_event(seq, 30 + seq as u32, true, (101 + 10 * seq) * MS))
            .collect();
        (drive, events)
    }

    #[test]
    fn steps_not_seen_while_the_window_was_without_focus_are_put_down_to_the_focus() {
        // As on GNOME with a portal dialog up: The window was configured and
        // on screen, and the dialog had the keyboard. The focus came only
        // once the dialog was answered, after the last key.
        let (drive, _) = four_keys(0);
        let witness = vec![
            witness_record("window_requested", Vec::new(), 5 * MS),
            witness_record("configured", Vec::new(), 9 * MS),
            witness_record("surface_enter", Vec::new(), 12 * MS),
            witness_record("keyboard_enter", Vec::new(), 400 * MS),
            witness_record("witness_ended", Vec::new(), 900 * MS),
        ];
        let report = pair(&drive, &witness, &NO_CLOCK_ID);
        assert_eq!((report.steps, report.paired), (4, 0));
        let focus = report.key_focus.clone().unwrap();
        assert_eq!(focus.held, FocusHeld::Never);
        assert_eq!(
            (focus.first_key_requested_ns, focus.last_key_sent_ns),
            (100 * MS, 130 * MS + 50_000)
        );
        assert_eq!(focus.focused_ns, 0);
        assert_eq!(
            (focus.key_steps_with_focus, focus.key_steps_without_focus),
            (0, 4)
        );
        assert_eq!(focus.first_focus_ns, Some(400 * MS));
        assert!(
            report
                .not_seen
                .iter()
                .all(|missed| missed.window_had_focus == Some(false))
        );
        // The window did get the focus during the capture, so the summary of
        // the witness alone would not have said any of this.
        assert!(report.witness.had_keyboard_focus);

        let said = to_text(&report);
        assert!(
            said.contains(
                "did not have the keyboard focus at any time while the key steps were sent"
            ),
            "{said}"
        );
        assert!(
            said.contains("first given the focus 269.9 ms after the last key step was written"),
            "{said}"
        );
        assert!(
            said.contains("4 key step(s) not seen were written while it was without the focus")
        );
        assert!(
            said.contains("down to the focus and says nothing about the route"),
            "{said}"
        );
    }

    #[test]
    fn a_focus_that_came_or_went_between_keys_is_said_with_how_many_steps_it_covers() {
        // The focus was taken away after the second key.
        let (drive, mut witness) = four_keys(2);
        witness.insert(0, witness_record("keyboard_enter", Vec::new(), 10 * MS));
        witness.push(witness_record("keyboard_leave", Vec::new(), 115 * MS));
        witness.push(witness_record("witness_ended", Vec::new(), 500 * MS));
        let report = pair(&drive, &witness, &NO_CLOCK_ID);
        assert_eq!((report.paired, report.not_seen.len()), (2, 2));
        let focus = report.key_focus.clone().unwrap();
        assert_eq!(focus.held, FocusHeld::Partly);
        assert_eq!(focus.focused_ns, 15 * MS);
        assert_eq!(
            (focus.key_steps_with_focus, focus.key_steps_without_focus),
            (2, 2)
        );
        let said = to_text(&report);
        assert!(
            said.contains(
                "2 key step(s) were written while it had the focus and 2 while it did not"
            ),
            "{said}"
        );
        assert!(
            said.contains(
                "2 of the 2 key step(s) not seen were written while it was without the focus"
            ),
            "{said}"
        );
    }

    #[test]
    fn steps_lost_while_the_window_had_the_focus_are_not_put_down_to_it() {
        let (drive, mut witness) = four_keys(2);
        witness.insert(0, witness_record("keyboard_enter", Vec::new(), 10 * MS));
        witness.push(witness_record("witness_ended", Vec::new(), 500 * MS));
        let report = pair(&drive, &witness, &NO_CLOCK_ID);
        let focus = report.key_focus.clone().unwrap();
        assert_eq!(focus.held, FocusHeld::Throughout);
        assert_eq!(focus.key_steps_without_focus, 0);
        assert!(
            report
                .not_seen
                .iter()
                .all(|missed| missed.window_had_focus == Some(true))
        );
        let said = to_text(&report);
        assert!(
            said.contains("so the focus does not explain the key steps that were not seen"),
            "{said}"
        );
        assert!(!said.contains("says nothing about the route"), "{said}");

        // With every key seen and the focus held throughout, nothing is said
        // of the focus at all.
        let (drive, mut witness) = four_keys(4);
        witness.insert(0, witness_record("keyboard_enter", Vec::new(), 10 * MS));
        let closed = pair(&drive, &witness, &NO_CLOCK_ID);
        assert!(closed.closed());
        assert!(!to_text(&closed).contains("Keyboard focus"));
    }

    #[test]
    fn an_injection_with_no_key_step_has_no_keyboard_focus_to_report() {
        let mut motion = key_step(0, 0, true, 100 * MS);
        motion.member = "motion".to_owned();
        let report = pair(&[motion], &[], &NO_CLOCK_ID);
        assert_eq!(report.key_focus, None);
        assert_eq!(report.not_seen[0].window_had_focus, None);
        assert!(!to_text(&report).contains("Keyboard focus"));
    }

    #[test]
    fn one_event_is_never_paired_with_two_steps() {
        let drive = vec![
            key_step(0, 30, true, 100 * MS),
            key_step(1, 30, true, 101 * MS),
        ];
        let witness = vec![key_event(0, 30, true, 104 * MS)];
        let report = pair(&drive, &witness, &NO_CLOCK_ID);
        assert_eq!((report.paired, report.not_seen.len()), (1, 1));
        assert_eq!(report.not_seen[0].seq, 1);
    }

    #[test]
    fn the_modifier_state_is_not_something_a_window_is_asked_to_have_seen() {
        let mut modifiers = key_step(1, 0, true, 100 * MS);
        modifiers.member = "modifiers".to_owned();
        let report = pair(&[modifiers], &[], &NO_CLOCK_ID);
        assert_eq!(report.steps, 0);
        // Nothing to see is not a closed loop.
        assert!(!report.closed());
    }

    #[test]
    fn pointer_steps_arrive_as_motion_button_and_axis() {
        let step = |member: &str, fields: Vec<(String, Native)>, at: u64| {
            let mut record = key_step(0, 0, true, at);
            record.member = member.to_owned();
            record.payload = Native::Map(fields);
            record
        };
        let named = |raw: u32| Native::Map(vec![("raw".to_owned(), Native::U32(raw))]);
        let drive = vec![
            step(
                "motion_absolute",
                vec![("seq".to_owned(), Native::U64(0))],
                10 * MS,
            ),
            step(
                "button",
                vec![
                    ("seq".to_owned(), Native::U64(1)),
                    ("button".to_owned(), named(0x110)),
                    ("state".to_owned(), Native::Str("pressed".to_owned())),
                ],
                20 * MS,
            ),
            step(
                "scroll",
                vec![
                    ("seq".to_owned(), Native::U64(2)),
                    ("axis".to_owned(), Native::Str("vertical".to_owned())),
                ],
                30 * MS,
            ),
        ];
        let event = |member: &str, number: u64, fields: Vec<(String, Native)>, at: u64| {
            let mut all = vec![("event".to_owned(), Native::U64(number))];
            all.extend(fields);
            witness_record(member, all, at)
        };
        let witness = vec![
            witness_record("pointer_enter", Vec::new(), 11 * MS),
            event("motion", 0, Vec::new(), 12 * MS),
            event(
                "button",
                1,
                vec![
                    ("button".to_owned(), Native::U32(0x110)),
                    ("state".to_owned(), Native::Str("pressed".to_owned())),
                ],
                23 * MS,
            ),
            event(
                "axis",
                2,
                vec![("axis".to_owned(), Native::Str("vertical".to_owned()))],
                31 * MS,
            ),
        ];
        let report = pair(&drive, &witness, &NO_CLOCK_ID);
        assert_eq!((report.steps, report.paired), (3, 3));
        assert!(report.witness.pointer_entered);
        assert_eq!(report.witness.input_events, 3);
    }

    #[test]
    fn a_witness_capture_is_summed_up_by_what_reached_the_window() {
        let mut records = vec![
            witness_record("keyboard_enter", Vec::new(), 1),
            witness_record(
                "presentation_clock",
                vec![("clock_id".to_owned(), Native::U32(1))],
                2,
            ),
            key_event(0, 30, true, 3),
            witness_record(
                "witness_ended",
                vec![("how".to_owned(), Native::Str("duration_elapsed".to_owned()))],
                9,
            ),
        ];
        records.extend(answer(1, 0, 4));
        let seen = witnessed(&records);
        assert_eq!(seen.input_events, 1);
        assert!(seen.had_keyboard_focus && !seen.pointer_entered);
        assert_eq!((seen.commits, seen.frames_presented), (1, 1));
        // A witness taken without --markers commits frames that carry none.
        assert_eq!(seen.marked_commits, 0);
        assert!(!witnessed_text(&seen).contains("dsitell glass"));
        let mut marked = records.clone();
        for commit in marked.iter_mut().filter(|r| r.member == "commit") {
            if let Native::Map(fields) = &mut commit.payload {
                fields.push(("marker".to_owned(), Native::U64(1)));
            }
        }
        let with_markers = witnessed(&marked);
        assert_eq!(with_markers.marked_commits, 1);
        assert!(witnessed_text(&with_markers).contains("dsitell glass"));
        assert_eq!(seen.presentation_clock_id, Some(1));
        assert_eq!(seen.ended.as_deref(), Some("duration_elapsed"));
        let said = witnessed_text(&seen);
        assert!(said.contains("Input events recorded: 1 (key 1)"), "{said}");
        assert!(said.contains("never entered"), "{said}");
        assert!(said.contains("dsitell loop"), "{said}");
    }

    #[test]
    fn a_window_that_was_covered_is_said_to_have_had_no_focus() {
        // GNOME, with a portal dialog up for the whole run: The window was
        // configured and nothing else happened to it.
        let covered = vec![
            witness_record("window_requested", Vec::new(), 1_000_000),
            witness_record(
                "configured",
                vec![
                    ("first".to_owned(), Native::Bool(true)),
                    ("states".to_owned(), Native::List(Vec::new())),
                ],
                4_500_000,
            ),
            witness_record("focus_awaited", Vec::new(), 3_000_000_000),
        ];
        let seen = witnessed(&covered);
        assert_eq!(seen.configures, 1);
        assert_eq!(seen.first_configure_after_ns, Some(3_500_000));
        assert_eq!(seen.surface_enters, 0);
        assert!(!seen.activated && !seen.had_keyboard_focus);
        let said = witnessed_text(&seen);
        assert!(
            said.contains("Configured 3.5 ms after it was asked for"),
            "{said}"
        );
        assert!(said.contains("its surface entered no output"), "{said}");
        assert!(
            said.contains("The window never got the keyboard focus"),
            "{said}"
        );

        // One that was shown, activated and focused has no such line.
        let shown = vec![
            witness_record("window_requested", Vec::new(), 1),
            witness_record(
                "configured",
                vec![(
                    "states".to_owned(),
                    Native::List(vec![Native::Str("activated".to_owned())]),
                )],
                2,
            ),
            witness_record("surface_enter", Vec::new(), 3),
            witness_record("keyboard_enter", Vec::new(), 4),
            witness_record("keyboard_leave", Vec::new(), 5),
        ];
        let seen = witnessed(&shown);
        assert!(seen.activated && seen.had_keyboard_focus);
        assert_eq!((seen.keyboard_enters, seen.keyboard_leaves), (1, 1));
        let said = witnessed_text(&seen);
        assert!(!said.contains("never got the keyboard focus"), "{said}");
        assert!(
            said.contains("the compositor marked it activated"),
            "{said}"
        );

        // A window the compositor never configured was never there at all.
        let never = witnessed_text(&witnessed(&[]));
        assert!(never.contains("Never configured"), "{never}");
    }

    fn touch_step(seq: u64, member: &str, id: u32, requested_ns: u64) -> Record {
        let mut record = Record::observed_at(
            ("inject-kernel", "input.inject_kernel"),
            member,
            Kind::Op {
                initiative: Initiative::ProtocolPush,
            },
            Native::Map(vec![
                ("seq".to_owned(), Native::U64(seq)),
                ("touch_id".to_owned(), Native::U32(id)),
            ]),
            requested_ns + 50_000,
        );
        record.stamps = vec![
            instrument("requested", requested_ns),
            instrument("sent", requested_ns + 50_000),
        ];
        record
    }

    fn touch_event(number: u64, member: &str, id: i32, arrival_ns: u64) -> Record {
        witness_record(
            member,
            vec![
                ("event".to_owned(), Native::U64(number)),
                ("id".to_owned(), Native::I32(id)),
            ],
            arrival_ns,
        )
    }

    fn seat(names: &[&str]) -> Record {
        seat_at(names, MS)
    }

    fn seat_at(names: &[&str], arrival_ns: u64) -> Record {
        witness_record(
            "seat_capabilities",
            vec![(
                "capabilities".to_owned(),
                Native::Map(vec![(
                    "names".to_owned(),
                    Native::List(names.iter().map(|n| Native::Str((*n).to_owned())).collect()),
                )]),
            )],
            arrival_ns,
        )
    }

    /// The witness asking its seat for `wl_touch`, or giving it back.
    fn wl_touch(change: &str, requested_ns: u64) -> Record {
        let mut record = witness_record(
            "seat_device",
            vec![
                ("device".to_owned(), Native::Str("touch".to_owned())),
                ("change".to_owned(), Native::Str(change.to_owned())),
            ],
            requested_ns - 20_000,
        );
        record.stamps.push(instrument("requested", requested_ns));
        record
    }

    const WITHOUT: [&str; 2] = ["pointer", "keyboard"];
    const WITH: [&str; 3] = ["pointer", "keyboard", "touch"];

    fn drag_at(first_ns: u64) -> Vec<Record> {
        vec![
            touch_step(0, "touch_down", 0, first_ns),
            touch_step(1, "touch_motion", 0, first_ns + 40 * MS),
            touch_step(2, "touch_up", 0, first_ns + 60 * MS),
        ]
    }

    /// The run of 2026-11-28 on Sway: A tap's device came and went, the
    /// drag's device came, and the witness of that build held the `wl_touch`
    /// of the first. Nothing of the drag was seen.
    #[test]
    fn a_drag_after_a_taps_device_went_is_put_to_the_wl_touch_an_older_witness_kept() {
        let witness = vec![
            seat_at(&WITHOUT, MS),
            seat_at(&WITH, 1000 * MS),
            touch_event(0, "touch_down", 0, 1510 * MS),
            touch_event(1, "touch_up", 0, 1540 * MS),
            seat_at(&WITHOUT, 1700 * MS),
            seat_at(&WITH, 3000 * MS),
        ];
        let report = pair(&drag_at(3500 * MS), &witness, &NO_CLOCK_ID);
        assert_eq!((report.steps, report.paired), (3, 0));
        let reach = report.touch_reach.as_ref().unwrap();
        assert_eq!(reach.seat, SeatTouch::DuringTheInjection);
        assert_eq!(reach.capability_from_ns, Some(3000 * MS));
        assert_eq!(
            reach.wl_touch,
            WlTouch::NotRecorded {
                capability_came_again: true
            }
        );
        assert_eq!(
            (
                report.witness.seat_touch_gained,
                report.witness.seat_touch_lost
            ),
            (2, 1)
        );
        let said = to_text(&report);
        assert!(
            said.contains("had the touch capability during the injection, from 500.0 ms before"),
            "{said}"
        );
        assert!(
            said.contains("kept that object") && said.contains("gained it again"),
            "{said}"
        );
        // The tap of the same run, sent while the first device was there, is
        // not put to it: The capability had come once.
        let tap = vec![
            touch_step(0, "touch_down", 0, 1505 * MS),
            touch_step(1, "touch_up", 0, 1535 * MS),
        ];
        let report = pair(&tap, &witness, &NO_CLOCK_ID);
        assert_eq!(report.paired, 2);
        assert_eq!(
            report.touch_reach.as_ref().unwrap().wl_touch,
            WlTouch::NotRecorded {
                capability_came_again: false
            }
        );
    }

    #[test]
    fn a_witness_that_asked_again_is_said_to_have_held_wl_touch() {
        let witness = vec![
            seat_at(&WITHOUT, MS),
            seat_at(&WITH, 1000 * MS),
            wl_touch("bound", 1000 * MS + 30_000),
            seat_at(&WITHOUT, 1700 * MS),
            wl_touch("released", 1700 * MS + 30_000),
            seat_at(&WITH, 3000 * MS),
            wl_touch("bound", 3000 * MS + 30_000),
            touch_event(0, "touch_down", 4, 3503 * MS),
            touch_event(1, "touch_motion", 4, 3543 * MS),
            touch_event(2, "touch_up", 4, 3563 * MS),
        ];
        let report = pair(&drag_at(3500 * MS), &witness, &NO_CLOCK_ID);
        assert!(report.closed());
        let reach = report.touch_reach.as_ref().unwrap();
        assert_eq!(
            reach.wl_touch,
            WlTouch::Held {
                bound_ns: 3000 * MS + 30_000
            }
        );
        assert_eq!(
            (
                report.witness.wl_touch_bound,
                report.witness.wl_touch_released
            ),
            (2, 1)
        );
        // It is said also when every step was seen.
        let said = to_text(&report);
        assert!(
            said.contains("The witness held a wl_touch it had asked for"),
            "{said}"
        );
        assert!(!said.contains("Not seen by the witness"), "{said}");
    }

    #[test]
    fn a_seat_that_never_had_touch_during_the_injection_is_said_and_one_that_got_it_late() {
        // No touch capability at all.
        let report = pair(&drag_at(3500 * MS), &[seat_at(&WITHOUT, MS)], &NO_CLOCK_ID);
        let reach = report.touch_reach.as_ref().unwrap();
        assert_eq!(reach.seat, SeatTouch::NeverDuringTheInjection);
        assert_eq!(reach.capability_after_ns, None);
        let said = to_text(&report);
        assert!(
            said.contains("seat never had the touch capability during the injection"),
            "{said}"
        );
        assert!(!said.contains("too late"), "{said}");

        // It had it for an earlier device, and not for this one.
        let earlier = vec![seat_at(&WITH, 1000 * MS), seat_at(&WITHOUT, 1700 * MS)];
        let report = pair(&drag_at(3500 * MS), &earlier, &NO_CLOCK_ID);
        assert_eq!(
            report.touch_reach.as_ref().unwrap().seat,
            SeatTouch::NeverDuringTheInjection
        );

        // The device was taken up after the steps had been written.
        let late = vec![
            seat_at(&WITHOUT, MS),
            seat_at(&WITH, 3700 * MS),
            wl_touch("bound", 3700 * MS + 30_000),
        ];
        let report = pair(&drag_at(3500 * MS), &late, &NO_CLOCK_ID);
        let reach = report.touch_reach.as_ref().unwrap();
        assert_eq!(reach.seat, SeatTouch::NeverDuringTheInjection);
        assert_eq!(reach.capability_after_ns, Some(3700 * MS));
        let said = to_text(&report);
        assert!(
            said.contains("139.9 ms after the last touch step was written"),
            "{said}"
        );
        assert!(said.contains("--settle-ms"), "{said}");
    }

    #[test]
    fn a_wl_touch_asked_for_after_the_first_step_is_said_to_be_late() {
        let witness = vec![
            seat_at(&WITHOUT, MS),
            seat_at(&WITH, 3520 * MS),
            wl_touch("bound", 3521 * MS),
            touch_event(0, "touch_motion", 0, 3543 * MS),
        ];
        let report = pair(&drag_at(3500 * MS), &witness, &NO_CLOCK_ID);
        let reach = report.touch_reach.as_ref().unwrap();
        assert_eq!(reach.seat, SeatTouch::DuringTheInjection);
        assert_eq!(
            reach.wl_touch,
            WlTouch::BoundLate {
                bound_ns: 3521 * MS,
                after_first_step_ns: 21 * MS
            }
        );
        let said = to_text(&report);
        assert!(
            said.contains("but only from 20.0 ms after the first touch step was requested"),
            "{said}"
        );
        assert!(
            said.contains("asked for wl_touch only 21.0 ms after the first touch step"),
            "{said}"
        );

        // A witness that gave its wl_touch back and asked for none again
        // held none.
        let gone = vec![
            seat_at(&WITH, MS),
            wl_touch("bound", 2 * MS),
            wl_touch("released", 3 * MS),
        ];
        let report = pair(&drag_at(3500 * MS), &gone, &NO_CLOCK_ID);
        assert_eq!(
            report.touch_reach.as_ref().unwrap().wl_touch,
            WlTouch::NotHeld
        );
    }

    const DRAG: &str = include_str!("../../tests/fixtures/captures/sway-inject-touch.json");
    const WITNESS_OF_THIS_BUILD: &str =
        include_str!("../../tests/fixtures/captures/sway-witness-touch.json");
    const WITNESS_BEFORE: &str =
        include_str!("../../tests/fixtures/captures/sway-witness-touch-before.json");

    fn records_of(text: &str) -> Vec<Record> {
        crate::capture::parse(text, "fixture").unwrap().records
    }

    /// The drag of the stored pair, set against the witness of this build
    /// and against the one of the build before it: The same steps, the same
    /// seat, and what differs is whether the witness asked for `wl_touch`
    /// when the capability came again.
    #[test]
    fn the_stored_drag_is_seen_by_a_witness_that_asks_again_and_not_by_one_that_kept() {
        let drag = records_of(DRAG);
        let now = pair(&drag, &records_of(WITNESS_OF_THIS_BUILD), &NO_CLOCK_ID);
        assert_eq!((now.steps, now.paired), (6, 6));
        let reach = now.touch_reach.as_ref().unwrap();
        assert_eq!(reach.seat, SeatTouch::DuringTheInjection);
        assert!(matches!(reach.wl_touch, WlTouch::Held { .. }), "{reach:?}");
        assert_eq!(
            (
                now.witness.seat_touch_gained,
                now.witness.seat_touch_lost,
                now.witness.wl_touch_bound,
                now.witness.wl_touch_released
            ),
            (1, 1, 1, 1)
        );
        // The injection's device, from the same capture.
        let device = now.injection.device.unwrap();
        assert!(
            device
                .created_to_first_event_ns
                .is_some_and(|ns| ns > 700 * MS)
        );
        assert_eq!(device.frames_written, Some(6));
        let summary = witnessed_text(&now.witness);
        assert!(
            summary.contains(
                "It gained the touch capability 1 time(s) and lost it 1, and had none at its \
                 last word. The witness asked for wl_touch 1 time(s) and gave it back 1."
            ),
            "{summary}"
        );

        let before = pair(&drag, &records_of(WITNESS_BEFORE), &NO_CLOCK_ID);
        assert_eq!((before.steps, before.paired), (6, 0));
        let reach = before.touch_reach.as_ref().unwrap();
        assert_eq!(reach.seat, SeatTouch::DuringTheInjection);
        assert_eq!(
            reach.wl_touch,
            WlTouch::NotRecorded {
                capability_came_again: true
            }
        );
        let said = to_text(&before);
        assert!(said.contains("Not seen by the witness"), "{said}");
        assert!(said.contains("kept that object"), "{said}");
    }

    #[test]
    fn an_injection_with_no_touch_says_nothing_of_the_seats_touch() {
        let report = pair(&[], &[seat(&WITH)], &NO_CLOCK_ID);
        assert_eq!(report.touch_reach, None);
        assert!(!to_text(&report).contains("Touch:"));
    }

    #[test]
    fn a_touch_is_paired_by_the_id_its_down_was_given_and_in_the_order_it_came() {
        // The injector's point 0 is the compositor's 5 at the window.
        let drive = vec![
            touch_step(0, "touch_down", 0, 100 * MS),
            touch_step(1, "touch_motion", 0, 140 * MS),
            touch_step(2, "touch_motion", 0, 150 * MS),
            touch_step(3, "touch_up", 0, 160 * MS),
        ];
        let witness = vec![
            seat(&["pointer", "keyboard", "touch"]),
            touch_event(0, "touch_down", 5, 103 * MS),
            // Another contact's motion, which is none of this point's.
            touch_event(1, "touch_motion", 9, 141 * MS),
            touch_event(2, "touch_motion", 5, 142 * MS),
            touch_event(3, "touch_motion", 5, 152 * MS),
            touch_event(4, "touch_up", 5, 163 * MS),
        ];
        let report = pair(&drive, &witness, &NO_CLOCK_ID);
        assert_eq!((report.steps, report.paired), (4, 4));
        assert!(report.closed());
        let events: Vec<u64> = report.pairs.iter().map(|pair| pair.event).collect();
        assert_eq!(events, [0, 2, 3, 4]);
        assert_eq!(report.pairs[0].step, "touch_down");
        assert_eq!(report.pairs[0].requested_to_delivered_ns, Some(3 * MS));
        assert_eq!(report.witness.seat_has_touch, Some(true));
        assert_eq!(report.witness.events_by_member["touch_motion"], 3);
        assert!(is_input_event(&witness[1]));
    }

    #[test]
    fn a_touch_whose_down_was_not_seen_has_no_id_at_the_window_and_pairs_with_nothing() {
        let drive = vec![
            touch_step(0, "touch_down", 0, 100 * MS),
            touch_step(1, "touch_motion", 0, 140 * MS),
            touch_step(2, "touch_up", 0, 160 * MS),
        ];
        // A motion and a lift of some contact arrive, and no down.
        let witness = vec![
            seat(&["pointer", "keyboard"]),
            touch_event(0, "touch_motion", 5, 142 * MS),
            touch_event(1, "touch_up", 5, 163 * MS),
        ];
        let report = pair(&drive, &witness, &NO_CLOCK_ID);
        assert_eq!((report.steps, report.paired), (3, 0));
        assert_eq!(report.not_seen.len(), 3);
        assert!(report.not_seen.iter().all(|m| m.window_had_focus.is_none()));
        let said = to_text(&report);
        assert!(
            said.contains("seat never had the touch capability during the injection"),
            "{said}"
        );
        // The pointer is not what a touch that was not seen is put to.
        assert!(!said.contains("The pointer never entered"), "{said}");

        // A point that came up may be given another id when it goes down
        // again.
        let again = vec![
            touch_step(0, "touch_down", 0, 100 * MS),
            touch_step(1, "touch_up", 0, 110 * MS),
            touch_step(2, "touch_down", 0, 200 * MS),
            touch_step(3, "touch_up", 0, 210 * MS),
        ];
        let seen = vec![
            touch_event(0, "touch_down", 3, 101 * MS),
            touch_event(1, "touch_up", 3, 111 * MS),
            touch_event(2, "touch_down", 4, 201 * MS),
            touch_event(3, "touch_up", 4, 211 * MS),
        ];
        assert_eq!(pair(&again, &seen, &NO_CLOCK_ID).paired, 4);
    }

    /// A tap whose own events never came, and a drag sent after it through
    /// a device of its own, seen by the same witness about 2.9 s later.
    /// Unbounded, the tap's two steps are paired with the drag's down and
    /// up, and read as 2.9 and 3.2 s from requested to delivered.
    #[test]
    fn an_event_after_the_injection_ended_is_of_later_input_and_paired_with_no_step() {
        let tap = vec![
            touch_step(0, "touch_down", 0, 2_000 * MS),
            touch_step(1, "touch_up", 0, 2_030 * MS),
        ];
        let tap_ended = 2_300 * MS;
        let drag_came = vec![
            touch_event(0, "touch_down", 5, 4_900 * MS),
            touch_event(1, "touch_motion", 5, 5_000 * MS),
            touch_event(2, "touch_up", 5, 5_230 * MS),
        ];

        let unbounded = pair(&tap, &drag_came, &NO_CLOCK_ID);
        assert_eq!(unbounded.paired, 2);
        assert_eq!(
            unbounded.pairs[0].requested_to_delivered_ns,
            Some(2_900 * MS)
        );
        assert_eq!(
            unbounded.pairs[1].requested_to_delivered_ns,
            Some(3_200 * MS)
        );

        let bounded = pair_within(&tap, &drag_came, &NO_CLOCK_ID, Some(tap_ended));
        assert_eq!((bounded.steps, bounded.paired), (2, 0));
        assert!(bounded.requested_to_delivered.is_none());
        // The motion is no kind the tap sent.
        assert_eq!(bounded.events_after_injection, 2);
        let said = to_text(&bounded);
        assert!(
            said.contains("2 event(s) of the kinds this injection sent arrived after its capture"),
            "{said}"
        );
        assert!(
            said.contains("before the injection's capture ended"),
            "{said}"
        );

        // The tap's own events, which came before its capture ended, are
        // paired as before.
        let mut both = vec![
            touch_event(7, "touch_down", 2, 2_004 * MS),
            touch_event(8, "touch_up", 2, 2_034 * MS),
        ];
        both.extend(drag_came);
        let own = pair_within(&tap, &both, &NO_CLOCK_ID, Some(tap_ended));
        assert_eq!(own.paired, 2);
        assert_eq!(own.pairs[0].requested_to_delivered_ns, Some(4 * MS));
        // Nothing went unseen, so the later events are not talked of.
        assert!(!to_text(&own).contains("arrived after its capture"));
    }
}
