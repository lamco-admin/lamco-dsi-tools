//! What a capture holds about the clipboard: The selections a watcher saw and
//! the content it read, what a driver put there, and the two paired.
//!
//! Three watchers write the records read here, one for each route to the
//! clipboard: `ext-data-control`, `wlr-data-control` and `portal-clipboard`.
//! Their members differ where the routes differ, and this reads each in its
//! own terms. What they share is what a read of content is recorded as: Its
//! length, its SHA-256, and when it was asked for, when its first byte came
//! and when it ended.
//!
//! The pairing is the clipboard's closed loop. `dsido clipboard set` records
//! the fingerprint of the content it offered and when it made it the
//! selection; `dsisee clipboard observe --read` records the fingerprint of
//! what it read and when. A read whose fingerprint is the driver's is the
//! driver's content come back. Both read the same clock when they ran on one
//! machine since one boot, which is checked before this is called.

use std::collections::HashMap;
use std::fmt::Write;

use serde::Serialize;

use crate::record::{Native, Record};
use crate::timing::{Distribution, MeasuredDuration};

/// The watchers' mechanism identifiers, one for each route.
pub(crate) const EXT_WATCH: &str = "ext-data-control";
pub(crate) const WLR_WATCH: &str = "wlr-data-control";
pub(crate) const PORTAL_WATCH: &str = "portal-clipboard";
pub(crate) const WATCHERS: [&str; 3] = [EXT_WATCH, WLR_WATCH, PORTAL_WATCH];

/// The drivers' mechanism identifiers.
pub(crate) const EXT_SET: &str = "set-ext-data-control";
pub(crate) const WLR_SET: &str = "set-wlr-data-control";
pub(crate) const PORTAL_SET: &str = "set-portal-clipboard";
pub(crate) const SETTERS: [&str; 3] = [EXT_SET, WLR_SET, PORTAL_SET];

/// The names of the figures.
pub(crate) const SET_TO_SEEN: &str = "clipboard.set_to_seen";
pub(crate) const SEEN_TO_RECEIVED: &str = "clipboard.seen_to_received";
pub(crate) const SET_TO_RECEIVED: &str = "clipboard.set_to_received";
pub(crate) const READ_TO_FIRST_BYTE: &str = "clipboard.read_requested_to_first_byte";
pub(crate) const READ_TO_END: &str = "clipboard.read_requested_to_ended";
pub(crate) const READ_TO_SEND_ASKED: &str = "clipboard.read_requested_to_send_asked";
pub(crate) const SEND_ASKED_TO_WRITTEN: &str = "clipboard.send_asked_to_written";

const ABOUT_SET_TO_SEEN: &str =
    "from the selection being asked for to the watcher being told of it";
const ABOUT_SEEN_TO_RECEIVED: &str =
    "from the watcher being told of the selection to its content having arrived whole";
const ABOUT_SET_TO_RECEIVED: &str = "from the selection being asked for to its content having \
                                     arrived whole at the watcher: The round trip";
const ABOUT_READ_TO_SEND_ASKED: &str =
    "from the watcher asking for the content to the driver being asked for it";
const ABOUT_SEND_ASKED_TO_WRITTEN: &str =
    "from the driver being asked for the content to its having written it";
const ABOUT_READ_TO_FIRST_BYTE: &str =
    "from the watcher asking for content to its first byte arriving, for every read";
const ABOUT_READ_TO_END: &str =
    "from the watcher asking for content to the read ending, for every read";

/// The durations of one figure, as they were measured.
#[derive(Debug, Clone)]
pub(crate) struct Series {
    pub name: &'static str,
    pub about: &'static str,
    pub spans: Vec<MeasuredDuration>,
}

fn is_of(record: &Record, mechanisms: &[&str]) -> bool {
    mechanisms.contains(&record.mechanism_id.as_ref())
}

fn text<'a>(record: &'a Record, key: &str) -> Option<&'a str> {
    record.field(key).and_then(Native::as_str)
}

fn number(record: &Record, key: &str) -> Option<u64> {
    record.field(key).and_then(Native::as_u64)
}

fn strings(value: Option<&Native>) -> Vec<String> {
    value
        .and_then(Native::as_list)
        .unwrap_or_default()
        .iter()
        .filter_map(Native::as_str)
        .map(str::to_owned)
        .collect()
}

/// One time a watcher was told what a selection is.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct SelectionSeen {
    /// The record's index in the capture.
    pub record: usize,
    pub route: String,
    /// `selection`, or `primary_selection`.
    pub selection: String,
    /// The offer the selection points at, for a data-control route. Absent
    /// for the portal, which has no offers, and for a selection that was
    /// cleared.
    pub offer: Option<u64>,
    /// Whether the event says the selection is now empty. For the portal
    /// that is a signal whose options, as sent, have an empty `mime_types`
    /// or none.
    pub cleared: bool,
    pub mime_types: Vec<String>,
    /// Why the event's mime types are not known, where they are not: The
    /// portal sent them in a shape that was not read, or the capture does not
    /// hold the signal as sent. Such a selection is not called cleared.
    pub mime_types_unread: Option<String>,
    /// For the portal route, the D-Bus signature the signal's `mime_types`
    /// arrived with: `as`, or `(as)` from a desktop that wraps the array.
    /// Absent when the signal had no such option, and for a capture that
    /// does not hold the signal as sent.
    pub mime_types_signature: Option<String>,
    /// For the portal route, whether the watching session owns the selection.
    pub session_is_owner: Option<bool>,
    /// Whether the selection was already there when the watcher bound: The
    /// compositor sent it as the state it found, and the watcher did not see
    /// it become the selection.
    pub initial: bool,
    pub seen_ns: u64,
}

/// One read of a selection's content.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct ContentRead {
    pub record: usize,
    pub route: String,
    pub selection: String,
    pub offer: Option<u64>,
    pub mime_type: String,
    pub bytes: u64,
    pub sha256: String,
    /// Whether the read ended with the end of the data.
    pub complete: bool,
    /// How the read ended, in the watcher's word.
    pub ended: String,
    pub requested_ns: Option<u64>,
    pub first_byte_ns: Option<u64>,
    pub ended_ns: u64,
}

/// What the watcher records of a capture hold.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Watched {
    /// The routes the capture's watcher records came through.
    pub routes: Vec<String>,
    pub selections: Vec<SelectionSeen>,
    pub reads: Vec<ContentRead>,
    /// Selections whose content was to be read and offered no wanted type.
    pub not_read: usize,
    /// For the portal route, the portal's answer about the clipboard.
    pub portal_clipboard_enabled: Option<bool>,
    pub read_requested_to_first_byte: Option<Distribution>,
    pub read_requested_to_ended: Option<Distribution>,
}

fn stamp_ns(record: &Record, role: &str) -> Option<u64> {
    record.stamp(role).map(|stamp| stamp.value_ns)
}

/// Two stamps of one record as a duration.
fn span(record: &Record, from: &str, to: &str) -> Option<MeasuredDuration> {
    Some(MeasuredDuration::between(
        record.stamp(from)?.clone(),
        record.stamp(to)?.clone(),
    ))
}

/// How long each read of content took, from the watcher records of a
/// capture: To its first byte, and to its end.
pub(crate) fn read_series(records: &[Record]) -> [Series; 2] {
    let reads = || {
        records
            .iter()
            .filter(|record| is_of(record, &WATCHERS) && record.member == "received")
    };
    [
        Series {
            name: READ_TO_FIRST_BYTE,
            about: ABOUT_READ_TO_FIRST_BYTE,
            spans: reads()
                .filter_map(|record| span(record, "requested", "first_byte"))
                .collect(),
        },
        Series {
            name: READ_TO_END,
            about: ABOUT_READ_TO_END,
            spans: reads()
                .filter_map(|record| span(record, "requested", "ended"))
                .collect(),
        },
    ]
}

/// How long the driver took to write its content each time it was asked,
/// from the driver records of a capture.
pub(crate) fn send_series(records: &[Record]) -> Series {
    Series {
        name: SEND_ASKED_TO_WRITTEN,
        about: ABOUT_SEND_ASKED_TO_WRITTEN,
        spans: records
            .iter()
            .filter(|record| is_set(record) && is_send(record))
            .filter_map(|record| {
                span(record, "observed", "written").or_else(|| span(record, "written", "answered"))
            })
            .collect(),
    }
}

/// Summarize the watcher records of a capture.
pub(crate) fn watched(records: &[Record]) -> Watched {
    let mut routes: Vec<String> = Vec::new();
    let mut selections = Vec::new();
    let mut reads = Vec::new();
    let mut not_read = 0;
    let mut enabled = None;
    // The mime types each offer has named since it was introduced. An
    // offer's number is used again once the offer is gone.
    let mut offers: HashMap<(String, u64), Vec<String>> = HashMap::new();
    let [first_byte, whole] = read_series(records);

    for (index, record) in records.iter().enumerate() {
        if !is_of(record, &WATCHERS) {
            continue;
        }
        let route = record.mechanism_id.to_string();
        if !routes.contains(&route) {
            routes.push(route.clone());
        }
        let offer = number(record, "offer");
        match record.member.as_str() {
            "data_offer" => {
                offers.insert((route, offer.unwrap_or_default()), Vec::new());
            }
            "offer" => {
                if let Some(mime_type) = text(record, "mime_type") {
                    offers
                        .entry((route, offer.unwrap_or_default()))
                        .or_default()
                        .push(mime_type.to_owned());
                }
            }
            "selection" | "primary_selection" => selections.push(SelectionSeen {
                record: index,
                selection: record.member.clone(),
                offer,
                cleared: offer.is_none(),
                mime_types: offer
                    .and_then(|offer| offers.get(&(route.clone(), offer)).cloned())
                    .unwrap_or_default(),
                mime_types_unread: None,
                mime_types_signature: None,
                session_is_owner: None,
                initial: matches!(record.field("initial"), Some(Native::Bool(true))),
                seen_ns: record.instrument_arrival_ns,
                route,
            }),
            "selection_owner_changed" => {
                let mime_types = strings(record.field("mime_types"));
                let mime_types_unread = owner_change_unread(record);
                selections.push(SelectionSeen {
                    record: index,
                    route,
                    selection: "selection".to_owned(),
                    offer: None,
                    cleared: mime_types.is_empty() && mime_types_unread.is_none(),
                    mime_types,
                    mime_types_unread,
                    mime_types_signature: sent_signature_of_types(record).map(str::to_owned),
                    session_is_owner: match record.field("session_is_owner") {
                        Some(Native::Bool(is_owner)) => Some(*is_owner),
                        _ => None,
                    },
                    // The portal has no signal for the selection as it is
                    // when the session starts, so every one is a change.
                    initial: false,
                    seen_ns: record.instrument_arrival_ns,
                });
            }
            "clipboard_enabled" => {
                enabled = match record.field("enabled") {
                    Some(Native::Bool(is_enabled)) => Some(*is_enabled),
                    _ => None,
                };
            }
            "content_not_read" => not_read += 1,
            "received" => {
                reads.push(ContentRead {
                    record: index,
                    route,
                    selection: text(record, "selection").unwrap_or("selection").to_owned(),
                    offer,
                    mime_type: text(record, "mime_type").unwrap_or_default().to_owned(),
                    bytes: number(record, "bytes").unwrap_or_default(),
                    sha256: text(record, "sha256").unwrap_or_default().to_owned(),
                    complete: matches!(record.field("complete"), Some(Native::Bool(true))),
                    ended: text(record, "ended").unwrap_or_default().to_owned(),
                    requested_ns: stamp_ns(record, "requested"),
                    first_byte_ns: stamp_ns(record, "first_byte"),
                    ended_ns: stamp_ns(record, "ended").unwrap_or(record.instrument_arrival_ns),
                });
            }
            _ => {}
        }
    }
    Watched {
        routes,
        selections,
        reads,
        not_read,
        portal_clipboard_enabled: enabled,
        read_requested_to_first_byte: Distribution::of_durations(&first_byte.spans),
        read_requested_to_ended: Distribution::of_durations(&whole.spans),
    }
}

/// Why a `selection_owner_changed` record does not say what the selection's
/// mime types are, when it does not.
///
/// A record that holds the signal's options shows what the portal sent: A
/// list, empty or not, or no `mime_types` at all, and both of those are
/// known. A record without them was written by a build that kept only the
/// list its portal library handed it, and that library handed on an empty
/// list for a value it could not read, so an empty list there shows nothing.
fn owner_change_unread(record: &Record) -> Option<String> {
    if let Some(why) = record.field("mime_types").and_then(Native::why_not_read) {
        return Some(why.to_owned());
    }
    let listed = record
        .field("mime_types")
        .and_then(Native::as_list)
        .is_some_and(|types| !types.is_empty());
    (record.field("options").is_none() && !listed).then(|| {
        "the capture does not hold the signal as sent, so an empty list here may be a list that \
         was not read"
            .to_owned()
    })
}

/// The signature the portal sent a signal's `mime_types` with, from the
/// options the record holds.
fn sent_signature_of_types(record: &Record) -> Option<&str> {
    record
        .field("options")
        .and_then(Native::as_list)?
        .iter()
        .find(|option| option.get("key").and_then(Native::as_str) == Some("mime_types"))?
        .get("signature")
        .and_then(Native::as_str)
}

fn ms(ns: u64) -> f64 {
    ns as f64 / 1e6
}

fn types_text(mime_types: &[String]) -> String {
    if mime_types.is_empty() {
        "no mime type".to_owned()
    } else {
        mime_types.join(", ")
    }
}

/// The watcher summary as text for a person.
#[cfg(any(test, feature = "clipboard"))]
pub(crate) fn watched_text(seen: &Watched) -> String {
    let mut out = String::new();
    if seen.routes.is_empty() {
        out.push_str("The capture holds no clipboard records.\n");
        return out;
    }
    let _ = writeln!(out, "Route: {}", seen.routes.join(", "));
    if let Some(enabled) = seen.portal_clipboard_enabled {
        let _ = writeln!(
            out,
            "The portal started the session with the clipboard {}.",
            if enabled { "enabled" } else { "not enabled" }
        );
    }
    let _ = writeln!(out, "Selections seen: {}", seen.selections.len());
    for selection in &seen.selections {
        let sent_as = selection
            .mime_types_signature
            .as_ref()
            .map_or_else(String::new, |signature| {
                format!(" (mime_types sent as `{signature}`)")
            });
        let what = if selection.cleared {
            format!("cleared{sent_as}")
        } else if let Some(why) = &selection.mime_types_unread {
            format!("mime types not read ({why})")
        } else {
            format!("{}{sent_as}", types_text(&selection.mime_types))
        };
        let owner = match selection.session_is_owner {
            Some(true) => " (owned by this session)",
            Some(false) => " (owned by another client)",
            None => "",
        };
        let found = if selection.initial {
            " (initial: already there when the watcher bound)"
        } else {
            ""
        };
        let _ = writeln!(
            out,
            "  [record {}] {}: {what}{owner}{found}",
            selection.record, selection.selection
        );
    }
    if seen.reads.is_empty() {
        out.push_str(
            "No content was read. A selection's content is read only with --read, and what is \
             recorded of it is its length and its SHA-256.\n",
        );
    }
    for read in &seen.reads {
        let took = read
            .requested_ns
            .and_then(|asked| read.ended_ns.checked_sub(asked))
            .map_or_else(String::new, |ns| format!(" in {:.3} ms", ms(ns)));
        let _ = writeln!(
            out,
            "  [record {}] read {} as {}: {} bytes{took}, {}, sha256 {}",
            read.record,
            read.selection,
            read.mime_type,
            read.bytes,
            if read.complete {
                "whole".to_owned()
            } else {
                format!("not whole ({})", read.ended)
            },
            read.sha256
        );
    }
    if seen.not_read > 0 {
        let _ = writeln!(
            out,
            "Selections that offered no mime type that was asked for: {}",
            seen.not_read
        );
    }
    out
}

/// What a driver capture holds: The content it offered and how often it was
/// asked for.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct SetSummary {
    pub route: Option<String>,
    /// The index of the `action` record.
    pub record: Option<usize>,
    pub selection: Option<String>,
    pub mime_types: Vec<String>,
    pub bytes: Option<u64>,
    pub sha256: Option<String>,
    /// When the selection was asked for, on the instrument's clock.
    pub set_requested_ns: Option<u64>,
    /// Whether the request to make the content the selection went through.
    pub set: bool,
    /// Times the content was asked for and written.
    pub sends: usize,
    /// Sends whose content could not be written.
    pub sends_failed: usize,
    /// Whether another client took the selection while it was held.
    pub cancelled: bool,
    /// How the selection was given up, in the driver's word.
    pub released: Option<String>,
    pub send_asked_to_written: Option<Distribution>,
}

/// Whether a record is one a clipboard driver wrote.
pub(crate) fn is_set(record: &Record) -> bool {
    is_of(record, &SETTERS)
}

/// The members a transfer of the driver's content is recorded under: `send`
/// on the data-control routes, `selection_write_done` through the portal.
fn is_send(record: &Record) -> bool {
    matches!(record.member.as_str(), "send" | "selection_write_done")
}

/// Summarize the driver records of a capture.
pub(crate) fn set_summary(records: &[Record]) -> SetSummary {
    let of_driver = || {
        records
            .iter()
            .enumerate()
            .filter(|(_, record)| is_set(record))
    };
    let action = of_driver().find(|(_, record)| record.member == "action");
    let set_call = of_driver().find(|(_, record)| {
        matches!(
            record.member.as_str(),
            "set_selection" | "set_primary_selection"
        )
    });
    let sends: Vec<&Record> = of_driver()
        .map(|(_, record)| record)
        .filter(|record| is_send(record))
        .collect();
    let failed = |record: &&&Record| {
        record
            .field("bytes_written")
            .is_some_and(|written| written.why_not_read().is_some())
    };
    SetSummary {
        route: of_driver()
            .next()
            .map(|(_, record)| record.mechanism_id.to_string()),
        record: action.map(|(index, _)| index),
        selection: action
            .and_then(|(_, record)| text(record, "selection"))
            .map(str::to_owned),
        mime_types: strings(action.and_then(|(_, record)| record.field("mime_types"))),
        bytes: action.and_then(|(_, record)| number(record, "bytes")),
        sha256: action
            .and_then(|(_, record)| text(record, "sha256"))
            .map(str::to_owned),
        set_requested_ns: set_call.and_then(|(_, record)| stamp_ns(record, "requested")),
        set: set_call.is_some_and(|(_, record)| {
            record
                .field("answer")
                .is_none_or(|answer| answer.why_not_read().is_none())
        }),
        sends: sends.len(),
        sends_failed: sends.iter().filter(failed).count(),
        cancelled: of_driver().any(|(_, record)| record.member == "cancelled"),
        released: of_driver()
            .find(|(_, record)| record.member == "selection_released")
            .and_then(|(_, record)| text(record, "how"))
            .map(str::to_owned),
        send_asked_to_written: Distribution::of_durations(&send_series(records).spans),
    }
}

/// The driver summary as text for a person.
pub(crate) fn set_text(set: &SetSummary) -> String {
    let mut out = String::new();
    let Some(route) = &set.route else {
        out.push_str("The capture holds no clipboard set.\n");
        return out;
    };
    let _ = writeln!(out, "Route: {route}");
    let _ = writeln!(
        out,
        "Offered as the {}: {} bytes, sha256 {}, as {}",
        set.selection.as_deref().unwrap_or("selection"),
        set.bytes.map_or_else(|| "?".to_owned(), |b| b.to_string()),
        set.sha256.as_deref().unwrap_or("not recorded"),
        types_text(&set.mime_types)
    );
    if !set.set {
        out.push_str("The content was not made the selection.\n");
    }
    let _ = writeln!(
        out,
        "Asked for by a reader {} time{}{}{}",
        set.sends,
        if set.sends == 1 { "" } else { "s" },
        if set.sends_failed > 0 {
            format!(", {} of them not written", set.sends_failed)
        } else {
            String::new()
        },
        if set.cancelled {
            "; another client then took the selection"
        } else {
            ""
        }
    );
    if let Some(how) = &set.released {
        let _ = writeln!(out, "Given up: {how}");
    }
    out
}

/// The driver's content, read back by the watcher.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct ReadBack {
    /// The index of the watcher's `received` record.
    pub read_record: usize,
    pub mime_type: String,
    pub bytes: u64,
    /// Whether the selection this read answers was already there when the
    /// watcher bound. The watcher then did not see it being set, and the two
    /// figures that start at the set are left out for this read.
    pub selection_initial: bool,
    /// From the selection being asked for to the watcher being told of it.
    /// Absent for a selection the watcher found already there.
    pub set_to_seen: Option<MeasuredDuration>,
    /// From the watcher being told of the selection to the content having
    /// arrived whole.
    pub seen_to_received: Option<MeasuredDuration>,
    /// From the selection being asked for to the content having arrived
    /// whole at the watcher: The round trip. Absent for a selection the
    /// watcher found already there.
    pub set_to_received: Option<MeasuredDuration>,
    /// From the watcher asking for the content to the driver being asked for
    /// it.
    pub read_requested_to_send_asked: Option<MeasuredDuration>,
}

/// The clipboard loop: What was set, what was watched, and the pairs.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct ClipboardLoop {
    pub set: SetSummary,
    pub watch: Watched,
    /// The reads whose fingerprint is the driver's.
    pub read_back: Vec<ReadBack>,
    /// Reads of the same selection after the set whose fingerprint differs:
    /// The record indexes.
    pub different_content: Vec<usize>,
    /// How many of `read_back` answer a selection the watcher found already
    /// there, and so have no figure that starts at the set.
    pub found_already_set: usize,
    pub set_to_seen: Option<Distribution>,
    pub seen_to_received: Option<Distribution>,
    pub set_to_received: Option<Distribution>,
    pub read_requested_to_send_asked: Option<Distribution>,
}

impl ClipboardLoop {
    /// Whether the content that was set came back whole to the watcher.
    pub(crate) fn closed(&self) -> bool {
        !self.read_back.is_empty()
    }
}

fn between(from_ns: u64, to_ns: u64) -> MeasuredDuration {
    use crate::timing::{ClockSource, Stamp};
    let at = |role: &str, value_ns: u64| Stamp {
        clock: ClockSource::InstrumentArrival,
        value_ns,
        role: role.to_owned(),
    };
    MeasuredDuration::between(at("from", from_ns), at("to", to_ns))
}

/// Pair a driver capture's records with a watcher capture's.
pub(crate) fn pair(drive: &[Record], watch: &[Record]) -> ClipboardLoop {
    let set = set_summary(drive);
    let seen = watched(watch);
    let which = set.selection.as_deref().unwrap_or("selection");
    // When the driver was asked for the content, in order.
    let sends: Vec<u64> = drive
        .iter()
        .filter(|record| is_set(record))
        .filter(|record| matches!(record.member.as_str(), "send" | "selection_transfer"))
        .map(|record| record.instrument_arrival_ns)
        .collect();

    let mut read_back = Vec::new();
    let mut different = Vec::new();
    let after_set = |ns: u64| set.set_requested_ns.is_some_and(|asked| ns >= asked);
    for read in seen
        .reads
        .iter()
        .filter(|read| read.selection == which && after_set(read.ended_ns))
    {
        if !read.complete || Some(&read.sha256) != set.sha256.as_ref() {
            different.push(read.record);
            continue;
        }
        let asked = set.set_requested_ns.unwrap_or_default();
        // The selection event the read answers: The last one for this
        // selection, and for this offer where the route has offers, that the
        // watcher was told of before it asked for the content.
        let told_by = seen.selections.iter().rfind(|selection| {
            selection.selection == read.selection
                && !selection.cleared
                && selection.seen_ns >= asked
                && read
                    .requested_ns
                    .is_none_or(|requested| selection.seen_ns <= requested)
                && (read.offer.is_none() || selection.offer == read.offer)
        });
        let told = told_by.map(|selection| selection.seen_ns);
        // A selection the watcher found when it bound was set before the
        // watcher looked. When it was told of it is when it connected, so a
        // length from the set to that moment measures how much later the
        // watcher was started, and nothing about the desktop.
        let initial = told_by.is_some_and(|selection| selection.initial);
        let from_set = |to_ns: Option<u64>| {
            to_ns
                .filter(|_| !initial)
                .map(|to_ns| between(asked, to_ns))
        };
        // The first time the driver was asked for the content after the
        // watcher asked for it.
        let send_asked = read.requested_ns.and_then(|requested| {
            sends
                .iter()
                .find(|at| **at >= requested)
                .map(|at| (requested, *at))
        });
        read_back.push(ReadBack {
            read_record: read.record,
            mime_type: read.mime_type.clone(),
            bytes: read.bytes,
            selection_initial: initial,
            set_to_seen: from_set(told),
            seen_to_received: told.map(|told| between(told, read.ended_ns)),
            set_to_received: from_set(Some(read.ended_ns)),
            read_requested_to_send_asked: send_asked.map(|(from, to)| between(from, to)),
        });
    }

    let mut report = ClipboardLoop {
        found_already_set: read_back
            .iter()
            .filter(|back| back.selection_initial)
            .count(),
        set_to_seen: None,
        seen_to_received: None,
        set_to_received: None,
        read_requested_to_send_asked: None,
        set,
        watch: seen,
        read_back,
        different_content: different,
    };
    let [to_seen, to_received, round_trip, to_send] =
        loop_series(&report).map(|series| Distribution::of_durations(&series.spans));
    report.set_to_seen = to_seen;
    report.seen_to_received = to_received;
    report.set_to_received = round_trip;
    report.read_requested_to_send_asked = to_send;
    report
}

/// Why a figure that starts at the set is left out for a selection the
/// watcher found already there.
pub(crate) const WHY_NOT_FROM_SET: &str = "the selection was already there when the watcher \
                                           bound, so the watcher did not see it being set: When \
                                           it was told of it is when it connected";

fn line(out: &mut String, name: &str, about: &str, figures: Option<&Distribution>) {
    line_or(out, name, about, figures, "No read has both stamps");
}

/// A figure's line, with why it was not computed when it was not.
fn line_or(
    out: &mut String,
    name: &str,
    about: &str,
    figures: Option<&Distribution>,
    why_not: &str,
) {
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
            let _ = writeln!(out, "  {name}\n    {about}\n    Not computed: {why_not}");
        }
    }
}

fn capitalized(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// The durations of a clipboard loop's pairs, by figure, for the timing
/// report.
pub(crate) fn loop_series(report: &ClipboardLoop) -> [Series; 4] {
    let all = |pick: fn(&ReadBack) -> Option<&MeasuredDuration>| -> Vec<MeasuredDuration> {
        report.read_back.iter().filter_map(pick).cloned().collect()
    };
    [
        Series {
            name: SET_TO_SEEN,
            about: ABOUT_SET_TO_SEEN,
            spans: all(|pair| pair.set_to_seen.as_ref()),
        },
        Series {
            name: SEEN_TO_RECEIVED,
            about: ABOUT_SEEN_TO_RECEIVED,
            spans: all(|pair| pair.seen_to_received.as_ref()),
        },
        Series {
            name: SET_TO_RECEIVED,
            about: ABOUT_SET_TO_RECEIVED,
            spans: all(|pair| pair.set_to_received.as_ref()),
        },
        Series {
            name: READ_TO_SEND_ASKED,
            about: ABOUT_READ_TO_SEND_ASKED,
            spans: all(|pair| pair.read_requested_to_send_asked.as_ref()),
        },
    ]
}

/// The loop's figures as text, with why a figure has nothing under it.
fn measured_text(report: &ClipboardLoop) -> String {
    let mut out = String::new();
    out.push_str("\nMeasured, on the instrument's clock:\n");
    // With every read answering a selection that was found already set,
    // the two figures from the set have nothing under them, and the reason
    // is that one and no missing stamp.
    let from_set_missing = if report.found_already_set > 0 {
        capitalized(WHY_NOT_FROM_SET)
    } else {
        "No read has both stamps".to_owned()
    };
    if report.found_already_set > 0 {
        let _ = writeln!(
            out,
            "  {} of the {} read(s) answered a selection marked `initial`. {SET_TO_SEEN} and \
             {SET_TO_RECEIVED} leave such a read out, because {WHY_NOT_FROM_SET}. The figures of \
             the read itself stand.",
            report.found_already_set,
            report.read_back.len(),
        );
    }
    line_or(
        &mut out,
        SET_TO_SEEN,
        ABOUT_SET_TO_SEEN,
        report.set_to_seen.as_ref(),
        &from_set_missing,
    );
    line(
        &mut out,
        SEEN_TO_RECEIVED,
        ABOUT_SEEN_TO_RECEIVED,
        report.seen_to_received.as_ref(),
    );
    line_or(
        &mut out,
        SET_TO_RECEIVED,
        ABOUT_SET_TO_RECEIVED,
        report.set_to_received.as_ref(),
        &from_set_missing,
    );
    line(
        &mut out,
        READ_TO_SEND_ASKED,
        ABOUT_READ_TO_SEND_ASKED,
        report.read_requested_to_send_asked.as_ref(),
    );
    line(
        &mut out,
        SEND_ASKED_TO_WRITTEN,
        ABOUT_SEND_ASKED_TO_WRITTEN,
        report.set.send_asked_to_written.as_ref(),
    );
    line(
        &mut out,
        READ_TO_FIRST_BYTE,
        ABOUT_READ_TO_FIRST_BYTE,
        report.watch.read_requested_to_first_byte.as_ref(),
    );
    line(
        &mut out,
        READ_TO_END,
        ABOUT_READ_TO_END,
        report.watch.read_requested_to_ended.as_ref(),
    );
    out
}

/// The loop as text for a person.
pub(crate) fn loop_text(report: &ClipboardLoop) -> String {
    let mut out = String::from("Set:\n");
    for text_line in set_text(&report.set).lines() {
        let _ = writeln!(out, "  {text_line}");
    }
    let _ = writeln!(
        out,
        "Watched: {} selection event{}, {} read{} of content, through {}",
        report.watch.selections.len(),
        if report.watch.selections.len() == 1 {
            ""
        } else {
            "s"
        },
        report.watch.reads.len(),
        if report.watch.reads.len() == 1 {
            ""
        } else {
            "s"
        },
        if report.watch.routes.is_empty() {
            "no route".to_owned()
        } else {
            report.watch.routes.join(", ")
        }
    );
    if report.closed() {
        let _ = writeln!(
            out,
            "The content that was set came back whole, with the same fingerprint, in {} read{}.",
            report.read_back.len(),
            if report.read_back.len() == 1 { "" } else { "s" }
        );
    } else {
        out.push_str("The content that was set was not read back by the watcher.\n");
        if report.watch.reads.is_empty() {
            out.push_str(
                "  The watcher read no content. It reads only with --read, and only a selection \
                 it is told of while it runs.\n",
            );
        }
    }
    if !report.different_content.is_empty() {
        let records: Vec<String> = report
            .different_content
            .iter()
            .map(ToString::to_string)
            .collect();
        let _ = writeln!(
            out,
            "Reads after the set that are not the content that was set, or are not whole: \
             record{} {}",
            if records.len() == 1 { "" } else { "s" },
            records.join(", ")
        );
    }
    out.push_str(&measured_text(report));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::Kind;
    use crate::timing::{ClockSource, Stamp};

    const MS: u64 = 1_000_000;
    const HASH: &str = "aa11";

    fn record(
        mechanism: &'static str,
        member: &str,
        fields: Vec<(&str, Native)>,
        at: u64,
    ) -> Record {
        Record::observed_at(
            (mechanism, "clipboard.test"),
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

    fn stamped(mut record: Record, stamps: &[(&str, u64)]) -> Record {
        record.stamps = stamps
            .iter()
            .map(|(role, value_ns)| Stamp {
                clock: ClockSource::InstrumentArrival,
                value_ns: *value_ns,
                role: (*role).to_owned(),
            })
            .collect();
        record
    }

    fn s(text: &str) -> Native {
        Native::Str(text.to_owned())
    }

    /// A watcher on a data-control route that saw one selection and read it.
    fn watched_selection(mechanism: &'static str, hash: &str, complete: bool) -> Vec<Record> {
        vec![
            record(
                mechanism,
                "data_offer",
                vec![("offer", Native::U64(7))],
                19 * MS,
            ),
            record(
                mechanism,
                "offer",
                vec![("offer", Native::U64(7)), ("mime_type", s("text/plain"))],
                19 * MS,
            ),
            record(
                mechanism,
                "selection",
                vec![("seat_global", Native::U32(9)), ("offer", Native::U64(7))],
                20 * MS,
            ),
            stamped(
                record(
                    mechanism,
                    "received",
                    vec![
                        ("read", Native::U64(0)),
                        ("offer", Native::U64(7)),
                        ("selection", s("selection")),
                        ("mime_type", s("text/plain")),
                        ("bytes", Native::U64(42)),
                        ("sha256", s(hash)),
                        ("complete", Native::Bool(complete)),
                        (
                            "ended",
                            s(if complete { "end_of_data" } else { "timed_out" }),
                        ),
                    ],
                    26 * MS,
                ),
                &[
                    ("requested", 21 * MS),
                    ("first_byte", 24 * MS),
                    ("ended", 26 * MS),
                ],
            ),
        ]
    }

    /// A driver that set content with the fingerprint [`HASH`] at 10 ms and
    /// was asked for it at 22 ms.
    fn driven(mechanism: &'static str) -> Vec<Record> {
        vec![
            record(
                mechanism,
                "action",
                vec![
                    ("action", s("set_selection")),
                    ("selection", s("selection")),
                    ("mime_types", Native::List(vec![s("text/plain")])),
                    ("bytes", Native::U64(42)),
                    ("sha256", s(HASH)),
                ],
                9 * MS,
            ),
            stamped(
                record(mechanism, "set_selection", Vec::new(), 11 * MS),
                &[("requested", 10 * MS), ("sent", 11 * MS)],
            ),
            stamped(
                record(
                    mechanism,
                    "send",
                    vec![
                        ("mime_type", s("text/plain")),
                        ("bytes_written", Native::U64(42)),
                    ],
                    22 * MS,
                ),
                &[("observed", 22 * MS), ("written", 23 * MS)],
            ),
            record(
                mechanism,
                "selection_released",
                vec![("how", s("hold_elapsed")), ("sends", Native::U64(1))],
                90 * MS,
            ),
        ]
    }

    #[test]
    fn a_watch_lists_each_selection_with_the_types_its_offer_named() {
        let seen = watched(&watched_selection(EXT_WATCH, HASH, true));
        assert_eq!(seen.routes, [EXT_WATCH]);
        assert_eq!(seen.selections.len(), 1);
        assert_eq!(seen.selections[0].mime_types, ["text/plain"]);
        assert_eq!(seen.selections[0].offer, Some(7));
        assert_eq!(seen.selections[0].record, 2);
        assert_eq!(seen.reads.len(), 1);
        let read = &seen.reads[0];
        assert_eq!((read.bytes, read.complete), (42, true));
        assert_eq!(
            seen.read_requested_to_first_byte
                .as_ref()
                .unwrap()
                .median_ns,
            3 * MS
        );
        assert_eq!(
            seen.read_requested_to_ended.as_ref().unwrap().median_ns,
            5 * MS
        );
        let said = watched_text(&seen);
        assert!(said.contains("selection: text/plain"), "{said}");
        assert!(said.contains("42 bytes in 5.000 ms, whole"), "{said}");
    }

    #[test]
    fn an_offer_number_that_is_used_again_starts_with_no_types() {
        let mut records = watched_selection(WLR_WATCH, HASH, true);
        records.push(record(
            WLR_WATCH,
            "data_offer",
            vec![("offer", Native::U64(7))],
            30 * MS,
        ));
        records.push(record(
            WLR_WATCH,
            "offer",
            vec![("offer", Native::U64(7)), ("mime_type", s("image/png"))],
            30 * MS,
        ));
        records.push(record(
            WLR_WATCH,
            "primary_selection",
            vec![("seat_global", Native::U32(9)), ("offer", Native::U64(7))],
            31 * MS,
        ));
        records.push(record(
            WLR_WATCH,
            "selection",
            vec![("seat_global", Native::U32(9)), ("offer", Native::Null)],
            32 * MS,
        ));
        let seen = watched(&records);
        assert_eq!(seen.selections[1].selection, "primary_selection");
        assert_eq!(seen.selections[1].mime_types, ["image/png"]);
        assert!(seen.selections[2].cleared);
        assert!(watched_text(&seen).contains("selection: cleared"));
    }

    #[test]
    fn the_portals_signals_are_read_in_their_own_terms() {
        let records = vec![
            record(
                PORTAL_WATCH,
                "clipboard_enabled",
                vec![("enabled", Native::Bool(true))],
                MS,
            ),
            record(
                PORTAL_WATCH,
                "selection_owner_changed",
                vec![
                    (
                        "mime_types",
                        Native::List(vec![s("text/plain"), s("text/html")]),
                    ),
                    ("session_is_owner", Native::Bool(false)),
                ],
                2 * MS,
            ),
            record(PORTAL_WATCH, "content_not_read", Vec::new(), 3 * MS),
        ];
        let seen = watched(&records);
        assert_eq!(seen.portal_clipboard_enabled, Some(true));
        assert_eq!(seen.selections[0].mime_types.len(), 2);
        assert_eq!(seen.selections[0].session_is_owner, Some(false));
        assert_eq!(seen.selections[0].offer, None);
        assert_eq!(seen.not_read, 1);
        let said = watched_text(&seen);
        assert!(said.contains("clipboard enabled"), "{said}");
        assert!(said.contains("owned by another client"), "{said}");
        assert!(said.contains("No content was read"), "{said}");
    }

    /// A `selection_owner_changed` record as a build that keeps the signal
    /// writes it: The options as sent, and what was read of them.
    fn owner_changed(options: Vec<(&str, &str, Native)>, read: Vec<(&str, Native)>) -> Record {
        let sent = options
            .into_iter()
            .map(|(key, signature, value)| {
                Native::Map(vec![
                    ("key".to_owned(), s(key)),
                    ("signature".to_owned(), s(signature)),
                    ("value".to_owned(), value),
                ])
            })
            .collect();
        let mut fields = vec![
            ("body_signature", s("oa{sv}")),
            ("options", Native::List(sent)),
        ];
        fields.extend(read);
        record(PORTAL_WATCH, "selection_owner_changed", fields, 2 * MS)
    }

    #[test]
    fn a_portal_selection_is_cleared_only_when_the_signal_as_sent_names_no_type() {
        let types = || Native::List(vec![s("UTF8_STRING"), s("text/plain")]);
        let records = vec![
            // As GNOME Shell 48.7 sends it: The array inside a structure.
            owner_changed(
                vec![("mime_types", "(as)", Native::List(vec![types()]))],
                vec![("mime_types", types())],
            ),
            // As the interface describes it, from the session itself.
            owner_changed(
                vec![
                    ("mime_types", "as", types()),
                    ("session_is_owner", "b", Native::Bool(true)),
                ],
                vec![
                    ("mime_types", types()),
                    ("session_is_owner", Native::Bool(true)),
                ],
            ),
            // Sent and empty.
            owner_changed(
                vec![("mime_types", "as", Native::List(Vec::new()))],
                vec![("mime_types", Native::List(Vec::new()))],
            ),
            // Not sent at all.
            owner_changed(Vec::new(), Vec::new()),
            // Sent in a shape that was not read.
            owner_changed(
                vec![("mime_types", "s", s("text/plain"))],
                vec![(
                    "mime_types",
                    Native::not_read("`mime_types` arrived as `s`"),
                )],
            ),
            // A capture of a build that kept only the list it was handed.
            record(
                PORTAL_WATCH,
                "selection_owner_changed",
                vec![("mime_types", Native::List(Vec::new()))],
                3 * MS,
            ),
        ];
        let seen = watched(&records);
        let cleared: Vec<bool> = seen.selections.iter().map(|s| s.cleared).collect();
        assert_eq!(cleared, [false, false, true, true, false, false]);
        assert_eq!(seen.selections[0].mime_types, ["UTF8_STRING", "text/plain"]);
        assert_eq!(
            seen.selections[0].mime_types_signature.as_deref(),
            Some("(as)")
        );
        assert_eq!(seen.selections[1].session_is_owner, Some(true));
        assert_eq!(seen.selections[3].mime_types_signature, None);
        assert!(seen.selections[4].mime_types_unread.is_some());
        assert!(seen.selections[5].mime_types_unread.is_some());

        let said = watched_text(&seen);
        let lines: Vec<&str> = said.lines().filter(|l| l.contains("selection: ")).collect();
        assert_eq!(lines.len(), 6, "{said}");
        assert!(
            lines[0].ends_with("selection: UTF8_STRING, text/plain (mime_types sent as `(as)`)"),
            "{}",
            lines[0]
        );
        assert!(
            lines[1].ends_with("(mime_types sent as `as`) (owned by this session)"),
            "{}",
            lines[1]
        );
        assert!(
            lines[2].ends_with("selection: cleared (mime_types sent as `as`)"),
            "{}",
            lines[2]
        );
        assert!(lines[3].ends_with("selection: cleared"), "{}", lines[3]);
        assert_eq!(said.matches("cleared").count(), 2, "{said}");
        assert!(lines[4].contains("mime types not read (`mime_types` arrived as `s`)"));
        assert!(
            lines[5].contains("mime types not read (the capture does not hold the signal as sent"),
            "{}",
            lines[5]
        );
    }

    #[test]
    fn content_that_comes_back_with_the_drivers_fingerprint_closes_the_loop() {
        let report = pair(&driven(EXT_SET), &watched_selection(EXT_WATCH, HASH, true));
        assert!(report.closed());
        assert_eq!(report.set.route.as_deref(), Some(EXT_SET));
        assert_eq!(report.set.sends, 1);
        assert_eq!(report.set.released.as_deref(), Some("hold_elapsed"));
        let back = &report.read_back[0];
        assert_eq!(back.read_record, 3);
        assert_eq!(
            back.set_to_seen.as_ref().unwrap().elapsed_ns(),
            Some(10 * MS)
        );
        assert_eq!(
            back.seen_to_received.as_ref().unwrap().elapsed_ns(),
            Some(6 * MS)
        );
        assert_eq!(
            back.set_to_received.as_ref().unwrap().elapsed_ns(),
            Some(16 * MS)
        );
        assert_eq!(
            back.read_requested_to_send_asked
                .as_ref()
                .unwrap()
                .elapsed_ns(),
            Some(MS)
        );
        assert_eq!(
            report.set.send_asked_to_written.as_ref().unwrap().median_ns,
            MS
        );
        assert!(
            loop_series(&report)
                .iter()
                .all(|series| series.spans.len() == 1)
        );
        let said = loop_text(&report);
        assert!(said.contains("came back whole"), "{said}");
        assert!(said.contains(SET_TO_RECEIVED), "{said}");
    }

    /// The watcher was started after the driver had set the selection, and
    /// found it as the state the compositor sent when it bound, 2 s later.
    fn found_already_set() -> Vec<Record> {
        const LATE: u64 = 2_050 * MS;
        let mut records = watched_selection(EXT_WATCH, HASH, true);
        for record in &mut records {
            record.instrument_arrival_ns += LATE;
            for stamp in &mut record.stamps {
                stamp.value_ns += LATE;
            }
            if matches!(record.member.as_str(), "data_offer" | "offer" | "selection") {
                let Native::Map(fields) = &mut record.payload else {
                    panic!("the payload is a map");
                };
                fields.push(("initial".to_owned(), Native::Bool(true)));
            }
        }
        records
    }

    #[test]
    fn a_selection_that_was_already_there_is_not_seen_after_the_set() {
        let report = pair(&driven(EXT_SET), &found_already_set());
        // The content is the driver's and came back whole: The loop closed.
        assert!(report.closed());
        assert_eq!(report.found_already_set, 1);
        assert!(report.watch.selections[0].initial);
        let back = &report.read_back[0];
        assert!(back.selection_initial);
        // Both figures that start at the set would hold the two seconds the
        // watcher was started late, and are left out.
        assert!(back.set_to_seen.is_none());
        assert!(back.set_to_received.is_none());
        assert!(report.set_to_seen.is_none());
        assert!(report.set_to_received.is_none());
        // What the read itself took is measured inside the watch, and stands.
        assert_eq!(
            back.seen_to_received.as_ref().unwrap().elapsed_ns(),
            Some(6 * MS)
        );
        assert_eq!(
            report
                .watch
                .read_requested_to_ended
                .as_ref()
                .unwrap()
                .median_ns,
            5 * MS
        );
        assert_eq!(
            report
                .watch
                .read_requested_to_first_byte
                .as_ref()
                .unwrap()
                .median_ns,
            3 * MS
        );
        let [to_seen, to_received, round_trip, _] = loop_series(&report);
        assert!(to_seen.spans.is_empty());
        assert_eq!(to_received.spans.len(), 1);
        assert!(round_trip.spans.is_empty());

        let said = loop_text(&report);
        assert!(
            said.contains("1 of the 1 read(s) answered a selection marked `initial`"),
            "{said}"
        );
        assert!(
            said.contains("Not computed: The selection was already there when the watcher bound"),
            "{said}"
        );
        let watch = watched_text(&report.watch);
        assert!(
            watch.contains("initial: already there when the watcher bound"),
            "{watch}"
        );
    }

    #[test]
    fn a_selection_the_watcher_saw_change_is_timed_from_the_set() {
        // The same records without the mark, as a watcher that was running
        // when the selection was set writes them.
        let report = pair(&driven(EXT_SET), &watched_selection(EXT_WATCH, HASH, true));
        assert_eq!(report.found_already_set, 0);
        assert!(!report.read_back[0].selection_initial);
        assert!(report.set_to_seen.is_some());
        assert!(!loop_text(&report).contains("initial"));
    }

    #[test]
    fn other_content_or_a_read_that_is_not_whole_does_not_close_it() {
        let other = pair(
            &driven(WLR_SET),
            &watched_selection(WLR_WATCH, "bb22", true),
        );
        assert!(!other.closed());
        assert_eq!(other.different_content, [3]);
        let cut = pair(&driven(WLR_SET), &watched_selection(WLR_WATCH, HASH, false));
        assert!(!cut.closed());
        let said = loop_text(&cut);
        assert!(said.contains("was not read back"), "{said}");
        assert!(said.contains("Not computed"), "{said}");

        // A read that ended before the content was set is not the driver's.
        let mut early = watched_selection(EXT_WATCH, HASH, true);
        for record in &mut early {
            record.instrument_arrival_ns = MS;
            for stamp in &mut record.stamps {
                stamp.value_ns = MS;
            }
        }
        assert!(!pair(&driven(EXT_SET), &early).closed());

        // Nothing watched at all says so.
        let nothing = loop_text(&pair(&driven(EXT_SET), &[]));
        assert!(nothing.contains("The watcher read no content"), "{nothing}");
    }

    #[test]
    fn a_set_through_the_portal_counts_its_transfers() {
        let records = vec![
            record(PORTAL_SET, "action", vec![("sha256", s(HASH))], MS),
            stamped(
                record(
                    PORTAL_SET,
                    "set_selection",
                    vec![("answer", s("ok"))],
                    3 * MS,
                ),
                &[("requested", 2 * MS), ("answered", 3 * MS)],
            ),
            record(
                PORTAL_SET,
                "selection_transfer",
                vec![("serial", Native::U32(1))],
                5 * MS,
            ),
            stamped(
                record(
                    PORTAL_SET,
                    "selection_write_done",
                    vec![
                        ("bytes_written", Native::not_read("EPIPE")),
                        ("success", Native::Bool(false)),
                    ],
                    7 * MS,
                ),
                &[
                    ("written", 6 * MS),
                    ("requested", 6 * MS),
                    ("answered", 7 * MS),
                ],
            ),
        ];
        let set = set_summary(&records);
        assert!(set.set);
        assert_eq!((set.sends, set.sends_failed), (1, 1));
        assert_eq!(set.set_requested_ns, Some(2 * MS));
        assert!(set_text(&set).contains("1 of them not written"));

        let refused = vec![record(
            PORTAL_SET,
            "set_selection",
            vec![("answer", Native::not_read("denied"))],
            MS,
        )];
        assert!(!set_summary(&refused).set);
        assert!(set_text(&set_summary(&[])).contains("no clipboard set"));
    }
}
