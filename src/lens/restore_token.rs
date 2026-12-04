//! What a capture shows of a portal session's restore token: Whether one was
//! sent, how `Start` then went, and whether a new one was issued.
//!
//! A session that sends a restore token asks the portal to start without a
//! person. The portal's own description says what happens when it will not:
//! "this value is ignored and the user will be prompted normally". Either way
//! `Start` succeeds, so nothing in its answer says which happened, and the
//! instrument cannot see a dialog.
//!
//! What a capture does hold is how long `Start` took. Whether a dialog was
//! shown is therefore a judgment made here, from that length, against one
//! stated threshold: [`PERSON_NEEDS_NS`], the shortest time a person is
//! taken to need to answer a dialog. The threshold is an assumption of this
//! tool and is said to be one wherever the judgment is printed. Two cases
//! need no threshold: A `Start` that was not answered inside the dialog's
//! limit, and one that was cancelled, each of which only a dialog explains.
//!
//! The records read here are the request (`sources_requested` of a screen
//! cast, `devices_requested` of a `RemoteDesktop` session), the step
//! `portal_start`, the fault a session ended in, and `restore_token_issued`.
//! No record holds a token's text: A token is in a capture as its length and
//! its SHA-256.

#[cfg(any(test, feature = "eis", feature = "capture"))]
use std::fmt::Write;

use serde::Serialize;

use crate::record::{Native, Record};
use crate::timing::MeasuredDuration;

/// The mechanisms whose sessions take a restore token.
#[cfg(any(test, feature = "eis", feature = "capture"))]
pub(crate) const MECHANISMS: [&str; 3] = ["portal-screencast", "eis", "inject-eis"];

const REQUEST_MEMBERS: [&str; 2] = ["devices_requested", "sources_requested"];
const START_MEMBER: &str = "portal_start";
const ISSUED_MEMBER: &str = "restore_token_issued";
const FAULT_MEMBER: &str = "session_fault";

/// The shortest time a person is taken to need to answer a permission
/// dialog, from the call that shows it to its answer: One second. A `Start`
/// answered sooner is judged to have shown no dialog.
///
/// This is an assumption, not a measurement. A dialog has to be mapped, read
/// and answered, and a session that is restored without one is answered in
/// tens or hundreds of milliseconds, so one second lies between the two on
/// every desktop this was written against. A desktop that takes longer than
/// that to restore a session is judged to have shown a dialog and did not;
/// the judgment names the length it rests on so that a reader can tell.
pub(crate) const PERSON_NEEDS_NS: u64 = 1_000_000_000;

/// What every judgment by the threshold says of itself.
pub(crate) const ASSUMED: &str = "judged by time, on an assumption of this tool: A person is \
                                  taken to need at least 1000 ms to answer a dialog, and the \
                                  capture cannot see the dialog itself";

/// Whether the permission dialog was shown, as far as a capture can say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Dialog {
    /// No token was sent, so the dialog is how the session is opened.
    NoTokenSent,
    /// A token was sent and `Start` was answered sooner than a person is
    /// taken to need.
    JudgedSkipped,
    /// A token was sent and `Start` took as long as a person takes.
    JudgedShown,
    /// A token was sent and `Start` was not answered inside the dialog's
    /// limit: Something waited for a person.
    ShownAndNotAnswered,
    /// A token was sent and `Start` was cancelled, which is the portal's word
    /// for a dialog that was declined or closed.
    ShownAndDeclined,
    /// A token was sent and the capture does not hold how `Start` went.
    NotJudged,
}

impl Dialog {
    /// Whether the token did what it is for.
    pub(crate) fn token_accepted(self) -> bool {
        self == Self::JudgedSkipped
    }

    /// Whether a dialog was shown although a token was sent.
    pub(crate) fn token_refused(self) -> bool {
        matches!(
            self,
            Self::JudgedShown | Self::ShownAndNotAnswered | Self::ShownAndDeclined
        )
    }
}

/// A token as a capture holds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct TokenSeen {
    pub length: u64,
    pub sha256: String,
}

fn token_seen(value: Option<&Native>) -> Option<TokenSeen> {
    let value = value?;
    Some(TokenSeen {
        length: value.get("length").and_then(Native::as_u64)?,
        sha256: value.get("sha256").and_then(Native::as_str)?.to_owned(),
    })
}

/// What one session's records show of its restore token.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct TokenUse {
    /// The dissector or injector that opened the session.
    pub mechanism: String,
    /// The `persist_mode` that was sent, by the portal's name for it.
    pub persist_mode: Option<String>,
    pub sent: bool,
    pub sent_token: Option<TokenSeen>,
    /// From `Start` being called to its answer.
    pub start: Option<MeasuredDuration>,
    pub dialog: Dialog,
    /// Whether `Start` answered with a token. Absent when the capture does
    /// not say.
    pub issued: Option<bool>,
    pub issued_token: Option<TokenSeen>,
    pub issued_same_as_sent: Option<bool>,
    /// Whether the issued token is in the file the user named.
    pub stored: Option<bool>,
    /// Why it is not, when it is not.
    pub not_stored_because: Option<String>,
    /// The records this rests on: The request, the step and what was issued.
    pub records: Vec<usize>,
}

impl TokenUse {
    /// Whether the session asked the portal for anything about persistence.
    /// One that did not is a session opened the way every session was before
    /// the flags existed, and there is nothing to say of it.
    pub(crate) fn asked_anything(&self) -> bool {
        self.sent
            || self.issued.is_some()
            || self
                .persist_mode
                .as_deref()
                .is_some_and(|mode| mode != "do_not_persist")
    }

    fn start_ms(&self) -> Option<f64> {
        self.start
            .as_ref()
            .and_then(MeasuredDuration::elapsed_ns)
            .map(|ns| ns as f64 / 1e6)
    }

    /// The judgment in a sentence, with what it rests on.
    pub(crate) fn dialog_text(&self) -> String {
        let took = self
            .start_ms()
            .map_or_else(String::new, |ms| format!(" after {ms:.1} ms"));
        match self.dialog {
            Dialog::NoTokenSent => {
                "no restore token was sent, so the permission dialog is how the session was opened"
                    .to_owned()
            }
            Dialog::JudgedSkipped => format!(
                "a restore token was sent and Start was answered{took}: No dialog was shown \
                 ({ASSUMED})"
            ),
            Dialog::JudgedShown => format!(
                "a restore token was sent and Start was answered{took}, which is as long as a \
                 person takes: The token was not taken and the dialog was shown ({ASSUMED})"
            ),
            Dialog::ShownAndNotAnswered => format!(
                "a restore token was sent and Start was not answered{took}, when the wait for a \
                 person ran out: The token was not taken, and a dialog waited for somebody"
            ),
            Dialog::ShownAndDeclined => format!(
                "a restore token was sent and Start was cancelled{took}, which is what the portal \
                 reports when a dialog is declined or closed: The token was not taken"
            ),
            Dialog::NotJudged => {
                "a restore token was sent, and the capture does not hold how Start then went"
                    .to_owned()
            }
        }
    }
}

fn text<'a>(record: &'a Record, key: &str) -> Option<&'a str> {
    record.field(key).and_then(Native::as_str)
}

fn flag(record: &Record, key: &str) -> Option<bool> {
    match record.field(key)? {
        Native::Bool(value) => Some(*value),
        _ => None,
    }
}

/// How `Start` went, from the step's record and the fault the session ended
/// in: The step that failed is the last one recorded before the fault.
fn judge(sent: bool, start_ns: Option<u64>, start_failed_as: Option<&str>) -> Dialog {
    if !sent {
        return Dialog::NoTokenSent;
    }
    match (start_failed_as, start_ns) {
        (Some("timed_out"), _) => Dialog::ShownAndNotAnswered,
        (Some("refused"), _) => Dialog::ShownAndDeclined,
        // Any other fault of the step says nothing about a dialog.
        (Some(_), _) | (None, None) => Dialog::NotJudged,
        (None, Some(ns)) if ns < PERSON_NEEDS_NS => Dialog::JudgedSkipped,
        (None, Some(_)) => Dialog::JudgedShown,
    }
}

/// What the records of one mechanism show of a restore token. Nothing when
/// they hold no request that says whether one was sent, which is every
/// capture of a session that never reached its request.
pub(crate) fn token_use(records: &[Record], mechanism: &str) -> Option<TokenUse> {
    let own = || {
        records
            .iter()
            .enumerate()
            .filter(|(_, r)| r.mechanism_id == mechanism)
    };
    // On a session with both, the devices carry the persistence.
    let (request_index, request) = REQUEST_MEMBERS.iter().find_map(|member| {
        own().find(|(_, r)| r.member == *member && r.field("restore_token_sent").is_some())
    })?;
    let sent = flag(request, "restore_token_sent")?;
    let mut rests_on = vec![request_index];

    let step = own().find(|(_, r)| r.member == START_MEMBER);
    let start = step.and_then(|(index, r)| {
        rests_on.push(index);
        Some(MeasuredDuration::between(
            r.stamp("phase_start")?.clone(),
            r.stamp("phase_end")?.clone(),
        ))
    });
    // The fault belongs to `Start` when no later step was recorded.
    let last_step = own()
        .filter(|(_, r)| r.member.starts_with("portal_"))
        .map(|(_, r)| r.member.as_str())
        .next_back();
    let fault = own().find(|(_, r)| r.member == FAULT_MEMBER);
    let start_failed_as =
        fault
            .filter(|_| last_step == Some(START_MEMBER))
            .and_then(|(index, r)| {
                rests_on.push(index);
                text(r, "kind")
            });

    let issued = own().find(|(_, r)| r.member == ISSUED_MEMBER);
    if let Some((index, _)) = issued {
        rests_on.push(index);
    }
    let issued = issued.map(|(_, r)| r);
    let stored_field = issued.and_then(|r| r.field("stored"));
    Some(TokenUse {
        mechanism: mechanism.to_owned(),
        persist_mode: request
            .payload
            .at(&["persist_mode", "name"])
            .and_then(Native::as_str)
            .map(str::to_owned),
        sent,
        sent_token: token_seen(request.field("restore_token")),
        dialog: judge(
            sent,
            start.as_ref().and_then(MeasuredDuration::elapsed_ns),
            start_failed_as,
        ),
        start,
        issued: issued.and_then(|r| flag(r, "issued")),
        issued_token: issued.and_then(|r| token_seen(r.field("restore_token"))),
        issued_same_as_sent: issued.and_then(|r| flag(r, "same_as_sent")),
        stored: match stored_field {
            Some(Native::Bool(stored)) => Some(*stored),
            Some(_) => Some(false),
            None => None,
        },
        not_stored_because: stored_field
            .and_then(Native::why_not_read)
            .map(str::to_owned),
        records: rests_on,
    })
}

/// Every session of a capture that asked the portal anything about
/// persistence.
#[cfg(any(test, feature = "eis", feature = "capture"))]
pub(crate) fn sessions(records: &[Record]) -> Vec<TokenUse> {
    MECHANISMS
        .iter()
        .filter_map(|mechanism| token_use(records, mechanism))
        .filter(TokenUse::asked_anything)
        .collect()
}

#[cfg(any(test, feature = "eis", feature = "capture"))]
fn seen_text(token: Option<&TokenSeen>) -> String {
    token.map_or_else(String::new, |token| {
        format!(
            " ({} bytes, SHA-256 {}...)",
            token.length,
            token.sha256.get(..12).unwrap_or(&token.sha256)
        )
    })
}

/// What one session did with its token, as text for a person. No token's
/// text is in it.
#[cfg(any(test, feature = "eis", feature = "capture"))]
pub(crate) fn to_text(token: &TokenUse) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Restore token: {}{}; persist mode {}",
        if token.sent { "sent" } else { "none sent" },
        seen_text(token.sent_token.as_ref()),
        token.persist_mode.as_deref().unwrap_or("not recorded")
    );
    let said = token.dialog_text();
    let mut letters = said.chars();
    if let Some(first) = letters.next() {
        let _ = writeln!(out, "  {}{}", first.to_uppercase(), letters.as_str());
    }
    match token.issued {
        Some(true) => {
            let same = match token.issued_same_as_sent {
                Some(true) => ", the same as the one sent",
                Some(false) => ", another than the one sent",
                None => "",
            };
            let kept = match (token.stored, &token.not_stored_because) {
                (Some(true), _) => {
                    "written to the file named with --restore-token, mode 0600".to_owned()
                }
                (_, Some(why)) => format!("NOT kept: {why}"),
                _ => "whether it was kept is not recorded".to_owned(),
            };
            let _ = writeln!(
                out,
                "  New token issued{}{same}; {kept}",
                seen_text(token.issued_token.as_ref())
            );
        }
        Some(false) => out.push_str(
            "  No new token was issued: The portal's answer to Start held none. A token that was \
             sent is used up.\n",
        ),
        None => {}
    }
    out
}

/// What a step line says of a step that is marked as awaiting a person.
#[cfg(any(test, feature = "eis", feature = "capture"))]
const WAITED_FOR_PERSON: &str = "waited for a person; not part of the command's working time";

/// What the line of a step marked `awaits_person` says of it, by what
/// happened. The record marks `Start` so whether or not a token went, and a
/// `Start` that a token answered in milliseconds waited for nobody: Its line
/// says what the judgment of this lens is, and that it is one.
///
/// `step` is the step's record. Only `Start` of a session that sent a token
/// is judged; every other marked step waited for a person.
#[cfg(any(test, feature = "eis", feature = "capture"))]
pub(crate) fn person_step_note(records: &[Record], step: &Record) -> String {
    let judged = Some(step)
        .filter(|step| step.member == START_MEMBER)
        .and_then(|step| token_use(records, &step.mechanism_id))
        .filter(|token| token.sent);
    let Some(token) = judged else {
        return WAITED_FOR_PERSON.to_owned();
    };
    match token.dialog {
        Dialog::NoTokenSent => WAITED_FOR_PERSON.to_owned(),
        Dialog::JudgedSkipped => "a restore token was sent and no dialog was shown, judged by \
                                  time; timed apart as start_with_token"
            .to_owned(),
        Dialog::JudgedShown => format!(
            "a restore token was sent and the dialog was shown all the same, judged by time; \
             {WAITED_FOR_PERSON}"
        ),
        Dialog::ShownAndNotAnswered | Dialog::ShownAndDeclined => {
            format!(
                "a restore token was sent and a dialog was shown all the same; {WAITED_FOR_PERSON}"
            )
        }
        Dialog::NotJudged => {
            "a restore token was sent; whether a dialog was shown is not judged".to_owned()
        }
    }
}

/// What every session of the records did with its token, as text. Empty
/// when no session asked the portal anything about persistence.
#[cfg(any(test, feature = "eis", feature = "capture"))]
pub(crate) fn sessions_text(records: &[Record]) -> String {
    sessions(records).iter().map(to_text).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::Kind;
    use crate::timing::{ClockSource, Stamp};

    const MS: u64 = 1_000_000;

    fn record(mechanism: &'static str, member: &str, fields: Vec<(&str, Native)>) -> Record {
        Record::observed_at(
            (mechanism, "test"),
            member,
            Kind::Snapshot,
            Native::Map(
                fields
                    .into_iter()
                    .map(|(key, value)| (key.to_owned(), value))
                    .collect(),
            ),
            MS,
        )
    }

    fn s(text: &str) -> Native {
        Native::Str(text.to_owned())
    }

    fn mode(raw: u32, name: &str) -> Native {
        Native::Map(vec![
            ("raw".to_owned(), Native::U32(raw)),
            ("name".to_owned(), s(name)),
        ])
    }

    fn token(length: u64, hash: &str) -> Native {
        Native::Map(vec![
            ("length".to_owned(), Native::U64(length)),
            ("sha256".to_owned(), s(hash)),
        ])
    }

    fn request(mechanism: &'static str, member: &str, sent: bool) -> Record {
        let mut fields = vec![
            ("persist_mode", mode(2, "until_revoked")),
            ("restore_token_sent", Native::Bool(sent)),
        ];
        if sent {
            fields.push(("restore_token", token(36, "aabbccddeeff00112233")));
        }
        record(mechanism, member, fields)
    }

    fn step(mechanism: &'static str, phase: &str, start: u64, end: u64) -> Record {
        let mut step = record(
            mechanism,
            &format!("portal_{phase}"),
            vec![("phase", s(phase)), ("awaits_person", Native::Bool(true))],
        );
        let at = |role: &str, value_ns: u64| Stamp {
            clock: ClockSource::InstrumentArrival,
            value_ns,
            role: role.to_owned(),
        };
        step.stamps = vec![at("phase_start", start), at("phase_end", end)];
        step
    }

    fn fault(mechanism: &'static str, kind: &str) -> Record {
        record(mechanism, "session_fault", vec![("kind", s(kind))])
    }

    #[test]
    fn a_session_that_sent_no_token_opened_through_the_dialog() {
        let records = vec![
            request("portal-screencast", "sources_requested", false),
            step("portal-screencast", "start", 0, 4_000 * MS),
        ];
        let seen = token_use(&records, "portal-screencast").unwrap();
        assert!(!seen.sent);
        assert_eq!(seen.dialog, Dialog::NoTokenSent);
        assert_eq!(seen.persist_mode.as_deref(), Some("until_revoked"));
        assert!(seen.asked_anything(), "persistence was asked for");
        assert!(to_text(&seen).contains("none sent"));

        // What every capture before the flags holds: Nothing was asked.
        let plain = vec![record(
            "portal-screencast",
            "sources_requested",
            vec![
                ("persist_mode", mode(0, "do_not_persist")),
                ("restore_token_sent", Native::Bool(false)),
            ],
        )];
        assert!(
            !token_use(&plain, "portal-screencast")
                .unwrap()
                .asked_anything()
        );
        assert!(sessions(&plain).is_empty());
        assert_eq!(sessions_text(&plain), "");
        assert!(token_use(&plain, "eis").is_none());
    }

    #[test]
    fn a_start_step_is_labeled_by_what_happened_and_not_by_its_mark() {
        // Start with a token, answered in 44 ms: Nobody was waited for.
        let restored = vec![
            request("portal-screencast", "sources_requested", true),
            step("portal-screencast", "start", 10 * MS, 54 * MS),
        ];
        let said = person_step_note(&restored, &restored[1]);
        assert!(
            said.contains("no dialog was shown, judged by time"),
            "{said}"
        );
        assert!(said.contains("start_with_token"), "{said}");
        assert!(!said.contains("waited for a person"), "{said}");

        // The same step with no token is the dialog's.
        let asked = vec![
            request("portal-screencast", "sources_requested", false),
            step("portal-screencast", "start", 10 * MS, 54 * MS),
        ];
        assert_eq!(person_step_note(&asked, &asked[1]), WAITED_FOR_PERSON);

        // A token and a Start as long as a person takes.
        let shown = vec![
            request("eis", "devices_requested", true),
            step("eis", "start", 0, 6_000 * MS),
        ];
        let said = person_step_note(&shown, &shown[1]);
        assert!(
            said.contains("shown all the same, judged by time"),
            "{said}"
        );
        assert!(said.contains(WAITED_FOR_PERSON), "{said}");

        // A marked step that is not Start is never judged by a token.
        let earlier = vec![
            request("eis", "devices_requested", true),
            step("eis", "create_session", 0, 30 * MS),
        ];
        assert_eq!(person_step_note(&earlier, &earlier[1]), WAITED_FOR_PERSON);

        // A session of a mechanism that takes no token.
        let other = vec![step("input-capture", "start", 0, 30 * MS)];
        assert_eq!(person_step_note(&other, &other[0]), WAITED_FOR_PERSON);
    }

    #[test]
    fn start_is_judged_by_its_length_against_the_stated_threshold() {
        let quick = vec![
            request("eis", "devices_requested", true),
            step("eis", "start", 10 * MS, 222 * MS),
            step("eis", "connect_to_eis", 223 * MS, 225 * MS),
        ];
        let seen = token_use(&quick, "eis").unwrap();
        assert_eq!(seen.dialog, Dialog::JudgedSkipped);
        assert!(seen.dialog.token_accepted() && !seen.dialog.token_refused());
        let said = seen.dialog_text();
        assert!(said.contains("after 212.0 ms"), "{said}");
        assert!(said.contains("assumption of this tool"), "{said}");
        assert_eq!(seen.records, [0, 1]);

        let slow = vec![
            request("eis", "devices_requested", true),
            step("eis", "start", 0, 6_300 * MS),
        ];
        let seen = token_use(&slow, "eis").unwrap();
        assert_eq!(seen.dialog, Dialog::JudgedShown);
        assert!(seen.dialog.token_refused());
        assert!(seen.dialog_text().contains("assumption of this tool"));

        // The threshold itself is the line.
        assert_eq!(
            judge(true, Some(PERSON_NEEDS_NS - 1), None),
            Dialog::JudgedSkipped
        );
        assert_eq!(
            judge(true, Some(PERSON_NEEDS_NS), None),
            Dialog::JudgedShown
        );
        assert_eq!(judge(false, Some(1), None), Dialog::NoTokenSent);
    }

    #[test]
    fn a_start_that_fell_short_is_read_from_the_fault_and_needs_no_threshold() {
        let unanswered = vec![
            request("portal-screencast", "sources_requested", true),
            step("portal-screencast", "start", 0, 120_000 * MS),
            fault("portal-screencast", "timed_out"),
        ];
        let seen = token_use(&unanswered, "portal-screencast").unwrap();
        assert_eq!(seen.dialog, Dialog::ShownAndNotAnswered);
        assert!(seen.dialog.token_refused());
        assert!(!seen.dialog_text().contains("assumption"));

        let declined = vec![
            request("portal-screencast", "sources_requested", true),
            step("portal-screencast", "start", 0, 300 * MS),
            fault("portal-screencast", "refused"),
        ];
        assert_eq!(
            token_use(&declined, "portal-screencast").unwrap().dialog,
            Dialog::ShownAndDeclined
        );

        // A fault of a later step leaves Start answered, and judged by time.
        let later = vec![
            request("eis", "devices_requested", true),
            step("eis", "start", 0, 90 * MS),
            step("eis", "connect_to_eis", 91 * MS, 95 * MS),
            fault("eis", "failed"),
        ];
        assert_eq!(
            token_use(&later, "eis").unwrap().dialog,
            Dialog::JudgedSkipped
        );
        // A fault of Start that says nothing of a dialog decides nothing.
        let broken = vec![
            request("eis", "devices_requested", true),
            step("eis", "start", 0, 90 * MS),
            fault("eis", "failed"),
        ];
        assert_eq!(token_use(&broken, "eis").unwrap().dialog, Dialog::NotJudged);
        let unstarted = vec![request("eis", "devices_requested", true)];
        assert_eq!(
            token_use(&unstarted, "eis").unwrap().dialog,
            Dialog::NotJudged
        );
    }

    #[test]
    fn an_issued_token_is_reported_by_length_and_hash_and_where_it_went() {
        let mut records = vec![
            request("inject-eis", "devices_requested", true),
            step("inject-eis", "start", 0, 180 * MS),
            record(
                "inject-eis",
                "restore_token_issued",
                vec![
                    ("issued", Native::Bool(true)),
                    ("restore_token", token(36, "ffeeddccbbaa99887766")),
                    ("same_as_sent", Native::Bool(false)),
                    ("stored", Native::Bool(true)),
                ],
            ),
        ];
        let seen = token_use(&records, "inject-eis").unwrap();
        assert_eq!(seen.issued, Some(true));
        assert_eq!(seen.issued_same_as_sent, Some(false));
        assert_eq!(seen.stored, Some(true));
        assert_eq!(seen.records, [0, 1, 2]);
        let said = to_text(&seen);
        assert!(said.contains("Restore token: sent (36 bytes, SHA-256 aabbccddeeff...)"));
        assert!(said.contains("New token issued (36 bytes, SHA-256 ffeeddccbbaa...)"));
        assert!(said.contains("another than the one sent"), "{said}");
        assert!(said.contains("mode 0600"), "{said}");
        assert_eq!(sessions(&records).len(), 1);

        // A token that could not be kept says why.
        records[2] = record(
            "inject-eis",
            "restore_token_issued",
            vec![
                ("issued", Native::Bool(true)),
                ("stored", Native::not_read("the file could not be written")),
            ],
        );
        let lost = token_use(&records, "inject-eis").unwrap();
        assert_eq!(lost.stored, Some(false));
        assert!(to_text(&lost).contains("NOT kept: the file could not be written"));

        records[2] = record(
            "inject-eis",
            "restore_token_issued",
            vec![("issued", Native::Bool(false))],
        );
        let none = token_use(&records, "inject-eis").unwrap();
        assert_eq!(none.issued, Some(false));
        assert!(to_text(&none).contains("No new token was issued"));
    }

    #[test]
    fn on_a_session_with_devices_and_sources_the_devices_carry_the_token() {
        let records = vec![
            request("portal-screencast", "devices_requested", true),
            record(
                "portal-screencast",
                "sources_requested",
                vec![("multiple", Native::Bool(false))],
            ),
            step("portal-screencast", "start", 0, 150 * MS),
        ];
        let seen = token_use(&records, "portal-screencast").unwrap();
        assert!(seen.sent);
        assert_eq!(seen.records[0], 0);
        assert_eq!(seen.dialog, Dialog::JudgedSkipped);
    }
}
