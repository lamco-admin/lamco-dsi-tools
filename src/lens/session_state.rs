//! What a capture's watch of the display session says: When the session was
//! locked, idle, not the active one, or had an output switched off, and
//! which idle inhibitors were held meanwhile.
//!
//! A command that records for a window has the display session watched
//! beside it (`session-state` records): The session the compositor runs in,
//! which is another than the instrument's own when the command was started
//! from a remote shell. A capture of a build from before 2026-11-28 holds
//! the session of the instrument's own process instead (`own_session`), and
//! every wording here says which of the two a capture followed and how it
//! was found. A capture route delivers little from a locked
//! session with its display off, and a figure taken across such a time has a
//! stall and a rate that fell which are the session's and not the route's.
//! This lens turns the watch's records into spans of the instrument's clock,
//! which the lenses of a long run, of input to pixels and of health then set
//! their own evidence against.
//!
//! A span begins when the first of four things becomes so and ends when none
//! is so any more: logind's `LockedHint` is true, its `IdleHint` is true, its
//! `Active` is false, or an output's power object says `off`. Each is what
//! the session or the compositor said, at the time the instrument heard it;
//! a desktop that sets no hint has no span, and nothing is inferred from a
//! capture rate. A capture with no watch in it says nothing either way, and
//! is never read as a session that stayed unlocked.

use std::collections::BTreeSet;
use std::fmt::Write;

use serde::Serialize;

use crate::record::{Native, Record};

/// The mechanism of the watch's records.
pub(crate) const MECHANISM: &str = "session-state";
/// The session that was followed: The display session, and in a capture of
/// a build from before 2026-11-28 the session of the instrument's process.
const DISPLAY_SESSION: &str = "display_session";
const OWN_SESSION: &str = "own_session";
/// The instrument's own session, where it is another than the display's.
const INSTRUMENT_SESSION: &str = "instrument_session";
const CHANGED: &str = "session_changed";
const POWER_WATCH: &str = "output_power_watch";
const POWER_MODE: &str = "output_power_mode";

/// The members an idle inhibitor's driver writes, under whichever mechanism
/// held it.
const INHIBITOR: &str = "inhibitor";
const INHIBITOR_RELEASED: &str = "inhibitor_released";

/// Why a session was not showing the desktop to a person at it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Why {
    Locked,
    Idle,
    NotActive,
    OutputOff,
}

impl Why {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Locked => "locked (LockedHint)",
            Self::Idle => "idle (IdleHint)",
            Self::NotActive => "not the active session (Active false)",
            Self::OutputOff => "an output switched off (wlr-output-power-management)",
        }
    }
}

/// One span in which the session was locked, idle, not active or had an
/// output switched off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Away {
    /// On the instrument's clock: The arrival of the record that began it.
    pub from_ns: u64,
    /// Absent for a span that had not ended at the last record of the watch.
    pub until_ns: Option<u64>,
    /// As offsets from the start of the capture's window.
    pub from_offset_ns: u64,
    pub until_offset_ns: Option<u64>,
    /// Everything that was so at some time inside the span.
    pub why: Vec<Why>,
    /// The session was already so when the watch began.
    pub from_the_start: bool,
    /// The records that began, changed and ended it.
    pub records: Vec<usize>,
}

impl Away {
    /// Whether a length from `began_ns` to `ended_ns` reaches into the span.
    pub(crate) fn overlaps(&self, began_ns: u64, ended_ns: u64) -> bool {
        ended_ns >= self.from_ns && self.until_ns.is_none_or(|until| began_ns <= until)
    }

    pub(crate) fn holds(&self, at_ns: u64) -> bool {
        self.overlaps(at_ns, at_ns)
    }

    /// The span in words: Its bounds as offsets, and why.
    pub(crate) fn text(&self) -> String {
        let why: Vec<&str> = self.why.iter().map(|why| why.label()).collect();
        format!(
            "from {}{} to {}: {}",
            offset_text(self.from_offset_ns),
            if self.from_the_start {
                " (it was so when the watch began)"
            } else {
                ""
            },
            self.until_offset_ns
                .map_or_else(|| "the end of what was recorded".to_owned(), offset_text),
            why.join(", ")
        )
    }
}

/// An offset from the start of a capture, as minutes, seconds and
/// milliseconds.
pub(crate) fn offset_text(ns: u64) -> String {
    let ms = ns / 1_000_000;
    let (hours, minutes, seconds, millis) = (
        ms / 3_600_000,
        (ms / 60_000) % 60,
        (ms / 1000) % 60,
        ms % 1000,
    );
    if hours > 0 {
        format!("+{hours}:{minutes:02}:{seconds:02}.{millis:03}")
    } else {
        format!("+{minutes}:{seconds:02}.{millis:03}")
    }
}

/// Whether a capture holds a watch of the session, and what became of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "state", content = "reason")]
pub(crate) enum Watched {
    /// The session was found, read and followed.
    Followed,
    /// The watch began and could not find, read or follow the session.
    NotFollowed(String),
    /// The capture has no record of a watch: It was taken by a build from
    /// before the watch, or by a command that reads once.
    NotInCapture,
}

/// A session as a capture names it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Named {
    pub session_id: Option<String>,
    /// logind's `Type`: `wayland`, `x11`, `tty` and the like.
    pub kind: Option<String>,
    /// The seat's identifier. Empty for a session on no seat.
    pub seat: Option<String>,
    pub remote: Option<bool>,
}

impl Named {
    fn of(record: &Record) -> Self {
        let text = |key: &str| {
            record
                .field(key)
                .and_then(Native::as_str)
                .map(str::to_owned)
        };
        Self {
            session_id: text("session_id"),
            kind: text("type"),
            seat: text("seat"),
            remote: flag(record.field("remote")),
        }
    }

    /// The session in a few words: Its identifier, type and seat.
    pub(crate) fn text(&self) -> String {
        let mut said = self.session_id.clone().unwrap_or_else(|| "?".to_owned());
        let mut about = Vec::new();
        if let Some(kind) = &self.kind {
            about.push(format!("type {kind}"));
        }
        match self.seat.as_deref() {
            Some("") => about.push("on no seat".to_owned()),
            Some(seat) => about.push(format!("on {seat}")),
            None => {}
        }
        if self.remote == Some(true) {
            about.push("remote".to_owned());
        }
        if !about.is_empty() {
            let _ = write!(said, " ({})", about.join(", "));
        }
        said
    }
}

/// Which session a capture's watch followed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Which {
    /// The display session, found in one of the ways that name it.
    Display,
    /// The session of the instrument's own process: The last resort of a
    /// watch that was named no display session, and what a build from before
    /// 2026-11-28 asked for first. From a remote shell it is not the session
    /// the display is of.
    InstrumentsOwn,
}

/// Which session a start record says was followed. The older record,
/// `own_session`, named the display session only when it was found by the
/// user's `Display` property.
fn which_of(found_by: Option<&str>) -> Which {
    match found_by {
        Some("pid") => Which::InstrumentsOwn,
        _ => Which::Display,
    }
}

/// How a session was found, in words, from the record's `found_by`.
fn found_text(found_by: Option<&str>) -> &'static str {
    match found_by {
        Some("compositor_pid") => {
            "found as the session of the compositor's process, the other end of the Wayland \
             socket"
        }
        Some("display_session") => "found by the Display property of its user's object",
        Some("graphical_session_on_seat") => "found as a graphical session of the user on a seat",
        Some("pid") => "found by the instrument's own process",
        _ => "found in a way the capture does not say",
    }
}

/// An idle inhibitor a capture says was held: By this capture's own command,
/// or by another `dsido` that was running.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Inhibitor {
    /// `logind` or `screen_saver`.
    pub interface: String,
    /// Whether the call that takes it was answered with a lock.
    pub held: bool,
    /// On the instrument's clock, for one this capture's command took.
    pub from_ns: Option<u64>,
    pub until_ns: Option<u64>,
    /// What the service answered, in a line.
    pub answered: String,
    pub record: usize,
}

/// What a capture says of its session over the run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SessionSeen {
    pub watched: Watched,
    /// How the session that was followed was found, as its record says:
    /// `compositor_pid`, `display_session`, `graphical_session_on_seat` or
    /// `pid`.
    pub found_by: Option<String>,
    /// Which session that is, when one was found.
    pub which: Option<Which>,
    /// The session that was followed, as its record names it.
    pub followed: Option<Named>,
    /// The instrument's own session, where the capture says it was another
    /// than the one followed: The command was started from outside the
    /// display session.
    pub instrument_session: Option<Named>,
    pub away: Vec<Away>,
    /// Why the power of the outputs was not watched, when it was not.
    pub output_power_not_read: Option<String>,
    /// The inhibitors this capture's own command took or tried to take.
    pub inhibitors: Vec<Inhibitor>,
    /// The inhibitors other commands of the toolkit were holding when the
    /// watch began, each as its note words it.
    pub inhibitors_running: Vec<String>,
}

fn flag(value: Option<&Native>) -> Option<bool> {
    match value {
        Some(Native::Bool(flag)) => Some(*flag),
        _ => None,
    }
}

/// A note of a running inhibitor, in a line.
fn note_label(note: &Native) -> String {
    let field = |key: &str| note.get(key).map(Native::to_text);
    format!(
        "{} held by {} (process {})",
        field("interfaces").unwrap_or_else(|| "an inhibitor".to_owned()),
        field("command").unwrap_or_else(|| "a dsido command".to_owned()),
        field("pid").unwrap_or_else(|| "?".to_owned())
    )
}

/// What logind last said of the session, as far as a span rests on it.
#[derive(Debug, Default, Clone, Copy)]
struct Hints {
    locked: bool,
    idle: bool,
    inactive: bool,
}

/// The watch's records followed one at a time, so that a stream is read
/// without being held.
#[derive(Debug, Default)]
pub(crate) struct Following {
    began: bool,
    not_followed: Option<String>,
    found_by: Option<String>,
    which: Option<Which>,
    followed: Option<Named>,
    instrument_session: Option<Named>,
    hints: Hints,
    outputs_off: BTreeSet<u64>,
    open: Option<Away>,
    spans: Vec<Away>,
    power_not_read: Option<String>,
    inhibitors: Vec<Inhibitor>,
    running: Vec<String>,
}

impl Following {
    fn reasons(&self) -> Vec<Why> {
        let mut why = Vec::new();
        if self.hints.locked {
            why.push(Why::Locked);
        }
        if self.hints.idle {
            why.push(Why::Idle);
        }
        if self.hints.inactive {
            why.push(Why::NotActive);
        }
        if !self.outputs_off.is_empty() {
            why.push(Why::OutputOff);
        }
        why
    }

    /// Open, extend or close the span after a record changed what is so.
    fn settle(&mut self, index: usize, at_ns: u64, from_the_start: bool) {
        let now = self.reasons();
        match (&mut self.open, now.is_empty()) {
            (None, true) => {}
            (None, false) => {
                self.open = Some(Away {
                    from_ns: at_ns,
                    until_ns: None,
                    from_offset_ns: 0,
                    until_offset_ns: None,
                    why: now,
                    from_the_start,
                    records: vec![index],
                });
            }
            (Some(open), false) => {
                let before = open.why.len();
                for why in now {
                    if !open.why.contains(&why) {
                        open.why.push(why);
                    }
                }
                open.why.sort_unstable();
                if open.why.len() != before && !open.records.contains(&index) {
                    open.records.push(index);
                }
            }
            (Some(_), true) => {
                if let Some(mut closed) = self.open.take() {
                    closed.until_ns = Some(at_ns);
                    closed.records.push(index);
                    self.spans.push(closed);
                }
            }
        }
    }

    fn own_session(&mut self, index: usize, record: &Record) {
        if record.field("when").and_then(Native::as_str) != Some("start") {
            // The end record reads what the signals already said, and is the
            // one word of a session whose signals could not be followed.
            self.apply(record, &["locked_hint", "idle_hint", "active"]);
            self.settle(index, record.instrument_arrival_ns, false);
            return;
        }
        self.began = true;
        self.found_by = record
            .field("found_by")
            .and_then(Native::as_str)
            .map(str::to_owned);
        let not_read = |key: &str| record.field(key).and_then(Native::why_not_read);
        self.not_followed = not_read("found_by")
            .or_else(|| not_read("watching"))
            .map(str::to_owned);
        if self.found_by.is_some() {
            self.which = Some(which_of(self.found_by.as_deref()));
            self.followed = Some(Named::of(record));
        }
        if let Some(running) = record.field("inhibitors_running").and_then(Native::as_list) {
            self.running = running.iter().map(note_label).collect();
        }
        self.apply(record, &["locked_hint", "idle_hint", "active"]);
        self.settle(index, record.instrument_arrival_ns, true);
    }

    /// Take the three hints from a map that names them in one of two ways.
    fn apply(&mut self, record: &Record, [locked, idle, active]: &[&str; 3]) {
        self.take(
            record.field(locked),
            record.field(idle),
            record.field(active),
        );
    }

    fn take(&mut self, locked: Option<&Native>, idle: Option<&Native>, active: Option<&Native>) {
        if let Some(locked) = flag(locked) {
            self.hints.locked = locked;
        }
        if let Some(idle) = flag(idle) {
            self.hints.idle = idle;
        }
        if let Some(active) = flag(active) {
            self.hints.inactive = !active;
        }
    }

    fn inhibitor(&mut self, index: usize, record: &Record) {
        let text = |key: &str| record.field(key).map(Native::to_text);
        let held = flag(record.field("held")) == Some(true);
        self.inhibitors.push(Inhibitor {
            interface: text("interface").unwrap_or_default(),
            held,
            from_ns: held.then_some(record.instrument_arrival_ns),
            until_ns: None,
            answered: text("answered").unwrap_or_default(),
            record: index,
        });
    }

    pub(crate) fn feed(&mut self, index: usize, record: &Record) {
        // An inhibitor's records are under the mechanism of whichever
        // command held it.
        match record.member.as_str() {
            INHIBITOR => return self.inhibitor(index, record),
            INHIBITOR_RELEASED => {
                let interface = record.field("interface").map(Native::to_text);
                if let Some(held) = self
                    .inhibitors
                    .iter_mut()
                    .find(|held| Some(&held.interface) == interface.as_ref() && held.held)
                {
                    held.until_ns = Some(record.instrument_arrival_ns);
                }
                return;
            }
            _ => {}
        }
        if record.mechanism_id != MECHANISM {
            return;
        }
        let at_ns = record.instrument_arrival_ns;
        match record.member.as_str() {
            DISPLAY_SESSION | OWN_SESSION => self.own_session(index, record),
            // Read and named, and never set against a figure: What the
            // display did is the display session's to say.
            INSTRUMENT_SESSION => {
                if self.instrument_session.is_none() {
                    self.instrument_session = Some(Named::of(record));
                }
            }
            CHANGED => {
                // A value the signal carried, or one read after a signal that
                // named the property without it.
                let of = |name: &str| {
                    record
                        .payload
                        .at(&["changed", name])
                        .or_else(|| record.payload.at(&["read_after", name]))
                };
                self.take(of("LockedHint"), of("IdleHint"), of("Active"));
                self.settle(index, at_ns, false);
            }
            POWER_WATCH => {
                self.power_not_read = record
                    .field("outputs_watched")
                    .and_then(Native::why_not_read)
                    .map(str::to_owned);
            }
            POWER_MODE => {
                let global = record.field("global").and_then(Native::as_u64).unwrap_or(0);
                match record
                    .payload
                    .at(&["mode", "name"])
                    .and_then(Native::as_str)
                {
                    Some("off") => {
                        self.outputs_off.insert(global);
                    }
                    Some("on") => {
                        self.outputs_off.remove(&global);
                    }
                    _ => {}
                }
                self.settle(index, at_ns, false);
            }
            _ => {}
        }
    }

    /// Close the following. `start_ns` is the start of the capture's window,
    /// which the offsets count from.
    pub(crate) fn seen(mut self, start_ns: u64) -> SessionSeen {
        self.spans.extend(self.open.take());
        for span in &mut self.spans {
            span.from_offset_ns = span.from_ns.saturating_sub(start_ns);
            span.until_offset_ns = span.until_ns.map(|until| until.saturating_sub(start_ns));
        }
        SessionSeen {
            watched: match (self.began, self.not_followed) {
                (false, _) => Watched::NotInCapture,
                (true, Some(why)) => Watched::NotFollowed(why),
                (true, None) => Watched::Followed,
            },
            found_by: self.found_by,
            which: self.which,
            followed: self.followed,
            instrument_session: self.instrument_session,
            away: self.spans,
            output_power_not_read: self.power_not_read,
            inhibitors: self.inhibitors,
            inhibitors_running: self.running,
        }
    }
}

impl SessionSeen {
    /// What the records of a capture say of its session.
    pub(crate) fn of(records: &[Record], start_ns: u64) -> Self {
        let mut following = Following::default();
        for (index, record) in records.iter().enumerate() {
            following.feed(index, record);
        }
        following.seen(start_ns)
    }

    /// Whether the capture says anything of the session at all.
    pub(crate) fn in_capture(&self) -> bool {
        self.watched != Watched::NotInCapture
    }

    /// The span a length from `began_ns` to `ended_ns` reaches into.
    pub(crate) fn away_during(&self, began_ns: u64, ended_ns: u64) -> Option<&Away> {
        self.away
            .iter()
            .find(|span| span.overlaps(began_ns, ended_ns))
    }

    pub(crate) fn away_at(&self, at_ns: u64) -> Option<&Away> {
        self.away.iter().find(|span| span.holds(at_ns))
    }

    /// The inhibitors this capture's command held that were held when a
    /// span of `Locked` or `Idle` began.
    pub(crate) fn held_when_it_went_away(&self) -> Vec<(&Inhibitor, &Away)> {
        self.inhibitors
            .iter()
            .filter(|held| held.held)
            .filter_map(|held| {
                let from = held.from_ns?;
                self.away
                    .iter()
                    .find(|span| {
                        !span.from_the_start
                            && span.from_ns >= from
                            && held.until_ns.is_none_or(|until| span.from_ns <= until)
                            && span
                                .why
                                .iter()
                                .any(|why| matches!(why, Why::Locked | Why::Idle | Why::OutputOff))
                    })
                    .map(|span| (held, span))
            })
            .collect()
    }

    /// Which session was followed and how it was found, as the subject of a
    /// sentence.
    pub(crate) fn followed_text(&self) -> String {
        let named = self
            .followed
            .as_ref()
            .map_or_else(|| "?".to_owned(), Named::text);
        let found = found_text(self.found_by.as_deref());
        match self.which {
            Some(Which::InstrumentsOwn) => format!(
                "The session of the instrument's own process, {named}, {found}, which is the \
                 display session only when the command was started inside it"
            ),
            _ => format!("The display session, {named}, {found}"),
        }
    }

    /// What a report says of the session, as lines. Nothing for a capture
    /// with no watch in it.
    pub(crate) fn to_text(&self) -> String {
        let mut out = String::new();
        match &self.watched {
            Watched::NotInCapture => return out,
            Watched::NotFollowed(why) => {
                let _ = writeln!(
                    out,
                    "Session: Not followed during the run ({why}). Nothing says whether it was \
                     locked or idle."
                );
            }
            Watched::Followed if self.away.is_empty() => {
                let _ = writeln!(
                    out,
                    "Session: Followed during the run: {}. It was never said to be locked, idle \
                     or not active.",
                    self.followed_text()
                );
            }
            Watched::Followed => {
                let _ = writeln!(
                    out,
                    "Session: Followed during the run: {}. It was locked, idle, not active or \
                     had an output switched off in {} span(s) of the capture:",
                    self.followed_text(),
                    self.away.len()
                );
            }
        }
        for span in &self.away {
            let _ = writeln!(out, "  {}", span.text());
        }
        if let Some(own) = &self.instrument_session {
            let _ = writeln!(
                out,
                "  The instrument ran in another session, {}: The command was started from \
                 outside the display session, and that session's state was read and not followed.",
                own.text()
            );
        }
        if let Some(why) = &self.output_power_not_read {
            let _ = writeln!(out, "  The power of the outputs was not read: {why}");
        }
        for held in &self.inhibitors {
            let _ = writeln!(
                out,
                "  Idle inhibitor through {}: {} ({})",
                held.interface,
                if held.held { "held" } else { "not taken" },
                held.answered
            );
        }
        for running in &self.inhibitors_running {
            let _ = writeln!(out, "  Taken under an idle inhibitor: {running}");
        }
        out
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::record::Kind;

    const WATCH: (&str, &str) = ("session-state", "session.state");

    fn record(member: &str, fields: Vec<(&str, Native)>, at_ns: u64) -> Record {
        Record::observed_at(
            WATCH,
            member,
            Kind::Event,
            Native::Map(
                fields
                    .into_iter()
                    .map(|(key, value)| (key.to_owned(), value))
                    .collect(),
            ),
            at_ns,
        )
    }

    /// The first record of a watch that found its session unlocked.
    pub(crate) fn began(at_ns: u64) -> Record {
        record(
            OWN_SESSION,
            vec![
                ("when", Native::Str("start".to_owned())),
                ("found_by", Native::Str("display_session".to_owned())),
                ("locked_hint", Native::Bool(false)),
                ("idle_hint", Native::Bool(false)),
                ("active", Native::Bool(true)),
                ("watching", Native::Bool(true)),
                ("inhibitors_running", Native::List(Vec::new())),
            ],
            at_ns,
        )
    }

    /// The first record of a watch of this build: The display session, with
    /// how it was found and what it is.
    fn display_began(found_by: &str, id: &str, kind: &str, seat: &str, locked: bool) -> Record {
        record(
            DISPLAY_SESSION,
            vec![
                ("when", Native::Str("start".to_owned())),
                ("found_by", Native::Str(found_by.to_owned())),
                ("session_id", Native::Str(id.to_owned())),
                ("type", Native::Str(kind.to_owned())),
                ("seat", Native::Str(seat.to_owned())),
                ("remote", Native::Bool(seat.is_empty())),
                ("locked_hint", Native::Bool(locked)),
                ("idle_hint", Native::Bool(false)),
                ("active", Native::Bool(true)),
                ("watching", Native::Bool(true)),
            ],
            S,
        )
    }

    /// The run of 2026-11-28 as this build records it: Started from an SSH
    /// login, the graphical session on seat0 is followed and is locked, and
    /// the SSH session is named apart.
    #[test]
    fn from_a_remote_shell_the_display_session_is_followed_and_the_shells_own_is_named() {
        let own = record(
            INSTRUMENT_SESSION,
            vec![
                ("when", Native::Str("start".to_owned())),
                ("session_id", Native::Str("7".to_owned())),
                ("type", Native::Str("tty".to_owned())),
                ("seat", Native::Str(String::new())),
                ("remote", Native::Bool(true)),
                // The shell's own session is not locked, and opens no span.
                ("locked_hint", Native::Bool(false)),
            ],
            S,
        );
        let records = vec![
            display_began("display_session", "1", "wayland", "seat0", false),
            own,
            changed("LockedHint", true, 300 * S),
        ];
        let seen = SessionSeen::of(&records, S);
        assert_eq!(seen.which, Some(Which::Display));
        assert_eq!(seen.away.len(), 1);
        assert_eq!(seen.away[0].why, [Why::Locked]);
        let own = seen.instrument_session.as_ref().unwrap();
        assert_eq!(own.kind.as_deref(), Some("tty"));
        let said = seen.to_text();
        assert!(
            said.contains(
                "Followed during the run: The display session, 1 (type wayland, on seat0), \
                 found by the Display property of its user's object."
            ),
            "{said}"
        );
        assert!(
            said.contains(
                "The instrument ran in another session, 7 (type tty, on no seat, remote)"
            ),
            "{said}"
        );
        assert!(!said.contains("never said to be locked"), "{said}");
    }

    /// The instrument's own session, were it locked, opens no span: Only the
    /// display session's hints do.
    #[test]
    fn the_instruments_own_session_never_opens_a_span() {
        let own = record(
            INSTRUMENT_SESSION,
            vec![
                ("when", Native::Str("start".to_owned())),
                ("session_id", Native::Str("7".to_owned())),
                ("locked_hint", Native::Bool(true)),
                ("active", Native::Bool(false)),
            ],
            S,
        );
        let records = vec![
            display_began("compositor_pid", "1", "wayland", "seat0", false),
            own,
        ];
        assert_eq!(SessionSeen::of(&records, S).away, []);
    }

    #[test]
    fn each_way_a_session_was_found_is_worded_and_the_last_resort_says_what_it_is() {
        let by = |found_by: &str| {
            SessionSeen::of(
                &[display_began(found_by, "1", "wayland", "seat0", false)],
                S,
            )
            .to_text()
        };
        assert!(by("compositor_pid").contains("the compositor's process"));
        assert!(by("graphical_session_on_seat").contains("a graphical session of the user"));
        let own = SessionSeen::of(&[display_began("pid", "7", "tty", "", false)], S);
        assert_eq!(own.which, Some(Which::InstrumentsOwn));
        let said = own.to_text();
        assert!(
            said.contains("The session of the instrument's own process, 7 (type tty")
                && said.contains("only when the command was started inside it"),
            "{said}"
        );
    }

    /// A capture of a build from before the display session was looked for
    /// is read as what it is: The instrument's own session when it was found
    /// by the process.
    #[test]
    fn an_older_capture_says_which_session_its_watch_followed() {
        let mut by_pid = began(S);
        if let Native::Map(fields) = &mut by_pid.payload {
            for (name, value) in fields.iter_mut() {
                if name == "found_by" {
                    *value = Native::Str("pid".to_owned());
                }
            }
            fields.push(("type".to_owned(), Native::Str("tty".to_owned())));
        }
        let seen = SessionSeen::of(&[by_pid], S);
        assert_eq!(seen.watched, Watched::Followed);
        assert_eq!(seen.which, Some(Which::InstrumentsOwn));
        assert!(
            seen.to_text()
                .contains("The session of the instrument's own process, ? (type tty)"),
            "{}",
            seen.to_text()
        );
        assert_eq!(SessionSeen::of(&[began(S)], S).which, Some(Which::Display));
    }

    /// A `PropertiesChanged` signal that names one property.
    pub(crate) fn changed(property: &str, value: bool, at_ns: u64) -> Record {
        record(
            CHANGED,
            vec![(
                "changed",
                Native::Map(vec![(property.to_owned(), Native::Bool(value))]),
            )],
            at_ns,
        )
    }

    fn power(global: u32, mode: &str, at_ns: u64) -> Record {
        record(
            POWER_MODE,
            vec![
                ("global", Native::U32(global)),
                (
                    "mode",
                    Native::Map(vec![("name".to_owned(), Native::Str(mode.to_owned()))]),
                ),
            ],
            at_ns,
        )
    }

    const S: u64 = 1_000_000_000;

    #[test]
    fn a_span_runs_from_the_first_thing_that_became_so_to_the_last_that_ended() {
        let records = vec![
            began(10 * S),
            changed("IdleHint", true, 300 * S),
            changed("LockedHint", true, 301 * S),
            power(47, "off", 302 * S),
            changed("IdleHint", false, 500 * S),
            power(47, "on", 501 * S),
            changed("LockedHint", false, 510 * S),
        ];
        let seen = SessionSeen::of(&records, 10 * S);
        assert_eq!(seen.watched, Watched::Followed);
        assert_eq!(seen.found_by.as_deref(), Some("display_session"));
        assert_eq!(seen.away.len(), 1);
        let span = &seen.away[0];
        assert_eq!((span.from_ns, span.until_ns), (300 * S, Some(510 * S)));
        assert_eq!(
            (span.from_offset_ns, span.until_offset_ns),
            (290 * S, Some(500 * S))
        );
        assert_eq!(span.why, [Why::Locked, Why::Idle, Why::OutputOff]);
        assert!(!span.from_the_start);
        assert_eq!(span.records, [1, 2, 3, 6]);
        let said = seen.to_text();
        assert!(said.contains("from +4:50.000 to +8:20.000"), "{said}");
        assert!(said.contains("locked (LockedHint)"), "{said}");
    }

    #[test]
    fn a_span_that_had_not_ended_is_open_and_one_from_the_start_says_so() {
        let mut locked = began(S);
        if let Native::Map(fields) = &mut locked.payload {
            for (name, value) in fields.iter_mut() {
                if name == "locked_hint" {
                    *value = Native::Bool(true);
                }
            }
        }
        let seen = SessionSeen::of(&[locked], S);
        assert_eq!(seen.away.len(), 1);
        assert!(seen.away[0].from_the_start);
        assert_eq!(seen.away[0].until_ns, None);
        assert!(seen.away[0].overlaps(900 * S, 901 * S));
        assert!(
            seen.to_text().contains("to the end of what was recorded"),
            "{}",
            seen.to_text()
        );
    }

    #[test]
    fn a_length_is_set_against_a_span_by_whether_it_reaches_into_it() {
        let seen = SessionSeen::of(
            &[
                began(0),
                changed("LockedHint", true, 100 * S),
                changed("LockedHint", false, 200 * S),
            ],
            0,
        );
        assert!(seen.away_during(90 * S, 99 * S).is_none());
        assert!(seen.away_during(99 * S, 101 * S).is_some());
        assert!(seen.away_during(150 * S, 151 * S).is_some());
        assert!(seen.away_during(199 * S, 230 * S).is_some());
        assert!(seen.away_during(201 * S, 230 * S).is_none());
        assert!(seen.away_at(100 * S).is_some());
        assert!(seen.away_at(201 * S).is_none());
    }

    #[test]
    fn a_capture_with_no_watch_says_nothing_and_one_that_could_not_follow_says_why() {
        let none = SessionSeen::of(&[], 0);
        assert_eq!(none.watched, Watched::NotInCapture);
        assert!(!none.in_capture());
        assert_eq!(none.to_text(), "");

        let no_bus = record(
            OWN_SESSION,
            vec![
                ("when", Native::Str("start".to_owned())),
                ("found_by", Native::not_read("not available: no system bus")),
            ],
            5,
        );
        let seen = SessionSeen::of(&[no_bus], 0);
        assert_eq!(
            seen.watched,
            Watched::NotFollowed("not available: no system bus".to_owned())
        );
        assert_eq!(seen.away, []);
        assert!(
            seen.to_text()
                .contains("Nothing says whether it was locked"),
            "{}",
            seen.to_text()
        );
    }

    #[test]
    fn a_hint_that_could_not_be_read_opens_no_span() {
        let unread = record(
            OWN_SESSION,
            vec![
                ("when", Native::Str("start".to_owned())),
                ("found_by", Native::Str("pid".to_owned())),
                ("locked_hint", Native::not_read("denied")),
                ("active", Native::not_read("denied")),
                ("watching", Native::Bool(true)),
            ],
            5,
        );
        assert_eq!(SessionSeen::of(&[unread], 0).away, []);
    }

    #[test]
    fn a_property_named_without_its_value_is_taken_from_the_read_that_followed() {
        let invalidated = record(
            CHANGED,
            vec![
                ("changed", Native::Map(Vec::new())),
                (
                    "read_after",
                    Native::Map(vec![("Active".to_owned(), Native::Bool(false))]),
                ),
            ],
            50,
        );
        let seen = SessionSeen::of(&[began(1), invalidated], 0);
        assert_eq!(seen.away[0].why, [Why::NotActive]);
    }

    fn inhibitor(interface: &str, held: bool, at_ns: u64) -> Record {
        let mut record = record(
            INHIBITOR,
            vec![
                ("interface", Native::Str(interface.to_owned())),
                ("held", Native::Bool(held)),
                ("answered", Native::Str("a lock".to_owned())),
            ],
            at_ns,
        );
        record.mechanism_id = "inhibit-idle".into();
        record
    }

    #[test]
    fn an_inhibitor_that_was_held_when_the_session_locked_is_found() {
        let mut released = record(
            INHIBITOR_RELEASED,
            vec![("interface", Native::Str("logind".to_owned()))],
            400 * S,
        );
        released.mechanism_id = "inhibit-idle".into();
        let records = vec![
            began(0),
            inhibitor("logind", true, S),
            inhibitor("screen_saver", false, S),
            changed("LockedHint", true, 300 * S),
            released,
        ];
        let seen = SessionSeen::of(&records, 0);
        assert_eq!(seen.inhibitors.len(), 2);
        assert_eq!(seen.inhibitors[0].until_ns, Some(400 * S));
        let despite = seen.held_when_it_went_away();
        assert_eq!(despite.len(), 1);
        assert_eq!(despite[0].0.interface, "logind");
        assert!(
            seen.to_text()
                .contains("Idle inhibitor through logind: held")
        );

        // A lock after the inhibitor was released is not despite it.
        let mut early = record(
            INHIBITOR_RELEASED,
            vec![("interface", Native::Str("logind".to_owned()))],
            200 * S,
        );
        early.mechanism_id = "inhibit-idle".into();
        let records = vec![
            began(0),
            inhibitor("logind", true, S),
            early,
            changed("LockedHint", true, 300 * S),
        ];
        assert_eq!(SessionSeen::of(&records, 0).held_when_it_went_away(), []);
    }

    #[test]
    fn the_inhibitors_other_commands_held_are_named_from_their_notes() {
        let mut start = began(0);
        if let Native::Map(fields) = &mut start.payload {
            fields.retain(|(name, _)| name != "inhibitors_running");
            fields.push((
                "inhibitors_running".to_owned(),
                Native::List(vec![Native::Map(vec![
                    (
                        "command".to_owned(),
                        Native::Str("session inhibit".to_owned()),
                    ),
                    ("interfaces".to_owned(), Native::Str("logind".to_owned())),
                    ("pid".to_owned(), Native::U64(4242)),
                ])]),
            ));
        }
        let seen = SessionSeen::of(&[start], 0);
        assert_eq!(
            seen.inhibitors_running,
            ["logind held by session inhibit (process 4242)"]
        );
    }
}
