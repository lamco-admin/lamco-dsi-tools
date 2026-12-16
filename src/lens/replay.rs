//! A capture read again: The records of a stored capture, interpreted by the
//! lenses of the build at hand.
//!
//! A capture holds what the machine said and no interpretation, so reading it
//! again with a newer build is the whole of a replay: The health summary, the
//! findings and the timing report are worked out afresh. Three things are
//! said beside them. Which build wrote the capture and which reads it. Which
//! of its records come from a mechanism this build has no lens for, since
//! those are passed over and a reader should know. And, when the file carries
//! a reading an earlier command stored in it, where that reading and this
//! build's differ.
//!
//! Nothing is run again. The stimulus of a capture is sent again by `dsido
//! replay`, which is another program because it changes the machine.

use std::fmt::Write;

use serde::Serialize;

use super::health::{self, HealthSummary};
use super::timing_report::{self, TimingReport};
use crate::capture::Capture;

/// Every mechanism a lens of this build reads, or lists by name: The
/// dissectors of `dsisee` and the injectors and drivers of `dsido`. A
/// capture's records under any other name were written by a build that knows
/// more than this one, and are passed over.
pub(crate) const KNOWN_MECHANISMS: [&str; 40] = [
    "compositor-identity",
    "libei-install",
    "kernel-input",
    "logind",
    "wayland-registry",
    "portal",
    "remote-desktop-interface",
    "pipewire-graph",
    "pipewire-profiler",
    "ext-image-copy",
    "wlr-screencopy",
    "portal-screencast",
    "eis",
    "input-witness",
    "input-capture",
    "ext-data-control",
    "wlr-data-control",
    "portal-clipboard",
    "wayland-outputs",
    "wlr-output-management",
    "kde-output-device",
    "mutter-display-config",
    "kscreen",
    "inject-eis",
    "inject-wlr",
    "inject-kernel",
    "set-ext-data-control",
    "set-wlr-data-control",
    "set-portal-clipboard",
    "set-wlr-output",
    "set-mutter-display-config",
    "set-kde-output",
    "audio-monitor-stream",
    "play-audio-marker",
    "animate-screen",
    "machine-state",
    "load-cpu",
    "load-memory",
    "session-state",
    "inhibit-idle",
];

/// How the build that wrote a capture stands to the one reading it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Age {
    /// Written by an older build than this one.
    Older,
    Same,
    /// Written by a newer build: It may hold members and mechanisms this
    /// build does not know.
    Newer,
    /// A version that is not numbers and dots, so nothing is said.
    NotComparable,
}

impl Age {
    fn of(written_by: &str, read_by: &str) -> Self {
        let numbers = |version: &str| -> Option<Vec<u64>> {
            version.split('.').map(|part| part.parse().ok()).collect()
        };
        match (numbers(written_by), numbers(read_by)) {
            (Some(written), Some(read)) => match written.cmp(&read) {
                std::cmp::Ordering::Less => Self::Older,
                std::cmp::Ordering::Equal => Self::Same,
                std::cmp::Ordering::Greater => Self::Newer,
            },
            _ => Self::NotComparable,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Older => "an older version",
            Self::Same => "the same version",
            Self::Newer => {
                "a newer version: Members and mechanisms this build does not know are passed over"
            }
            Self::NotComparable => "a version that cannot be ordered against this one",
        }
    }
}

/// The records of one mechanism, and whether a lens of this build reads them.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct MechanismRead {
    pub mechanism_id: String,
    pub records: usize,
    /// Whether the capture lists it among its dissectors.
    pub listed: bool,
    pub known_to_this_build: bool,
}

/// A state the file's stored reading and this build's reading give
/// differently.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ReadingChange {
    pub function: String,
    /// Absent for the function itself.
    pub route: Option<String>,
    pub stored: String,
    pub now: String,
}

/// Where a reading stored in the file differs from this build's.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct AgainstStored {
    /// The member of the file the stored reading is under.
    pub member: &'static str,
    pub state_changes: Vec<ReadingChange>,
    /// Functions or routes this build reports and the stored reading lacks.
    pub not_in_stored: Vec<String>,
    /// Raised now and not in the stored reading.
    pub findings_gained: Vec<String>,
    /// In the stored reading and not raised now.
    pub findings_lost: Vec<String>,
}

impl AgainstStored {
    pub(crate) fn same(&self) -> bool {
        self.state_changes.is_empty()
            && self.findings_gained.is_empty()
            && self.findings_lost.is_empty()
    }
}

/// One capture, read again.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Replay {
    pub source: String,
    pub written_by_tool: String,
    pub written_by_version: String,
    pub read_by_version: &'static str,
    pub schema_version: String,
    pub written_by: Age,
    pub mechanisms: Vec<MechanismRead>,
    /// Absent when the file carries no stored reading.
    pub against_stored: Option<AgainstStored>,
    pub health: HealthSummary,
    pub timing: TimingReport,
}

impl Replay {
    /// The mechanisms no lens of this build reads.
    pub(crate) fn unknown_mechanisms(&self) -> Vec<&MechanismRead> {
        self.mechanisms
            .iter()
            .filter(|m| !m.known_to_this_build)
            .collect()
    }
}

fn mechanisms(capture: &Capture) -> Vec<MechanismRead> {
    let mut found: Vec<MechanismRead> = capture
        .dissectors
        .iter()
        .map(|outcome| MechanismRead {
            mechanism_id: outcome.mechanism_id.clone(),
            records: 0,
            listed: true,
            known_to_this_build: KNOWN_MECHANISMS.contains(&outcome.mechanism_id.as_str()),
        })
        .collect();
    for record in &capture.records {
        let id = record.mechanism_id.as_ref();
        if let Some(seen) = found.iter_mut().find(|m| m.mechanism_id == id) {
            seen.records += 1;
        } else {
            found.push(MechanismRead {
                mechanism_id: id.to_owned(),
                records: 1,
                listed: false,
                known_to_this_build: KNOWN_MECHANISMS.contains(&id),
            });
        }
    }
    found
}

/// A state as the JSON form spells it, which is what a stored reading holds.
fn spelled<T: Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// The states a stored reading holds, by function and route. A line the
/// stored reading has under "also looked for" is held as a route of
/// [`health::ALSO_LOOKED_FOR`], which is how `compare` and `matrix` name it.
fn stored_states(stored: &serde_json::Value) -> Vec<(String, Option<String>, String)> {
    let text = |value: &serde_json::Value, key: &str| {
        value.get(key).and_then(|v| v.as_str()).map(str::to_owned)
    };
    let mut states = Vec::new();
    let functions = stored.get("functions").and_then(|f| f.as_array());
    for function in functions.into_iter().flatten() {
        let (Some(key), Some(state)) = (text(function, "function"), text(function, "state")) else {
            continue;
        };
        states.push((key.clone(), None, state));
        let routes = function.get("routes").and_then(|r| r.as_array());
        for route in routes.into_iter().flatten() {
            if let (Some(id), Some(state)) = (text(route, "route"), text(route, "state")) {
                states.push((key.clone(), Some(id), state));
            }
        }
    }
    let also = stored
        .get(health::ALSO_LOOKED_FOR)
        .and_then(|lines| lines.as_array());
    for line in also.into_iter().flatten() {
        if let (Some(id), Some(state)) = (text(line, "id"), text(line, "state")) {
            states.push((health::ALSO_LOOKED_FOR.to_owned(), Some(id), state));
        }
    }
    states
}

fn against_stored(stored: &serde_json::Value, now: &HealthSummary) -> AgainstStored {
    let stored_states = stored_states(stored);
    let stored_state = |function: &str, route: Option<&str>| {
        stored_states
            .iter()
            .find(|(f, r, _)| f == function && r.as_deref() == route)
            .map(|(_, _, state)| state.as_str())
    };
    let mut state_changes = Vec::new();
    let mut not_in_stored = Vec::new();
    let mut see =
        |function: &str, route: Option<&str>, state: String| match stored_state(function, route) {
            Some(stored) if stored == state => {}
            Some(stored) => state_changes.push(ReadingChange {
                function: function.to_owned(),
                route: route.map(str::to_owned),
                stored: stored.to_owned(),
                now: state,
            }),
            None => not_in_stored.push(match route {
                Some(route) => format!("{function}/{route}"),
                None => function.to_owned(),
            }),
        };
    for function in &now.functions {
        let key = function.function.key();
        see(key, None, spelled(&function.state));
        for route in &function.routes {
            see(key, Some(route.id), spelled(&route.state));
        }
    }
    // What is looked for beside the functions is a reading too, and a build
    // that reads it otherwise, or a stored reading from before the line
    // existed, is said as for a route.
    for line in &now.also_looked_for {
        see(health::ALSO_LOOKED_FOR, Some(line.id), spelled(&line.state));
    }

    let stored_findings: Vec<&str> = stored
        .get("findings")
        .and_then(|f| f.as_array())
        .into_iter()
        .flatten()
        .filter_map(|finding| finding.get("id").and_then(|id| id.as_str()))
        .collect();
    let mut now_findings: Vec<&str> = now.findings.iter().map(|f| f.id).collect();
    now_findings.dedup();
    let mut findings_lost: Vec<String> = stored_findings
        .iter()
        .filter(|id| !now_findings.contains(id))
        .map(|id| (*id).to_owned())
        .collect();
    findings_lost.dedup();
    AgainstStored {
        member: "health",
        state_changes,
        not_in_stored,
        findings_gained: now_findings
            .iter()
            .filter(|id| !stored_findings.contains(id))
            .map(|id| (*id).to_owned())
            .collect(),
        findings_lost,
    }
}

/// Read one capture again. `stored_health` is the `health` member of the
/// file, when it has one: The reading `dsisee check` or `dsitell bundle` left
/// in it.
pub(crate) fn replay(
    named: &(String, Capture),
    stored_health: Option<&serde_json::Value>,
) -> Replay {
    let (source, capture) = named;
    let read_by_version = env!("CARGO_PKG_VERSION");
    let health = health::interpret(capture);
    // One capture is always its own clock, so its report cannot be refused.
    let timing =
        timing_report::report(std::slice::from_ref(named)).unwrap_or_else(|_| TimingReport {
            clock: capture.clock.clone(),
            captures: Vec::new(),
            durations: Vec::new(),
            rates: Vec::new(),
            refused: Vec::new(),
            machine: Vec::new(),
            streams: Vec::new(),
        });
    Replay {
        source: source.clone(),
        written_by_tool: capture.tool.clone(),
        written_by_version: capture.tool_version.clone(),
        read_by_version,
        schema_version: capture.schema_version.clone(),
        written_by: Age::of(&capture.tool_version, read_by_version),
        mechanisms: mechanisms(capture),
        against_stored: stored_health.map(|stored| against_stored(stored, &health)),
        health,
        timing,
    }
}

fn write_against_stored(out: &mut String, against: &AgainstStored) {
    if against.same() {
        let _ = writeln!(
            out,
            "The reading stored in the file (its `{}` member) and this build's give the same \
             states and the same findings.",
            against.member
        );
    } else {
        let _ = writeln!(
            out,
            "The reading stored in the file (its `{}` member) and this build's differ:",
            against.member
        );
    }
    for change in &against.state_changes {
        let which = match &change.route {
            Some(line) if change.function == health::ALSO_LOOKED_FOR => {
                format!("also looked for, {line}")
            }
            Some(route) => format!("route {route} of {}", change.function),
            None => format!("function {}", change.function),
        };
        let _ = writeln!(
            out,
            "  {which}: stored `{}`, now `{}`",
            change.stored, change.now
        );
    }
    for (what, ids) in [
        ("raised now and not stored", &against.findings_gained),
        ("stored and not raised now", &against.findings_lost),
    ] {
        if !ids.is_empty() {
            let _ = writeln!(out, "  findings {what}: {}", ids.join(", "));
        }
    }
    if !against.not_in_stored.is_empty() {
        let _ = writeln!(
            out,
            "  this build reports what the stored reading does not have: {}",
            against.not_in_stored.join(", ")
        );
    }
}

/// The replay as text for a person: What was read and by which build, then
/// the health summary and the timing report as every other command prints
/// them.
pub(crate) fn to_text(replay: &Replay) -> String {
    let mut out = String::with_capacity(4096);
    let _ = writeln!(
        out,
        "Written by {} {} in capture format {}. Read again by dsitell {}, and the capture is of \
         {}.",
        replay.written_by_tool,
        replay.written_by_version,
        replay.schema_version,
        replay.read_by_version,
        replay.written_by.label()
    );
    let records: usize = replay.mechanisms.iter().map(|m| m.records).sum();
    let unknown = replay.unknown_mechanisms();
    if unknown.is_empty() {
        let _ = writeln!(
            out,
            "{records} records under {} mechanisms, every one of which this build knows.",
            replay.mechanisms.len()
        );
    } else {
        let _ = writeln!(
            out,
            "{records} records under {} mechanisms. This build has no lens for {}, whose records \
             are in the capture and were passed over:",
            replay.mechanisms.len(),
            unknown.len()
        );
        for mechanism in unknown {
            let _ = writeln!(
                out,
                "  {} ({} records)",
                mechanism.mechanism_id, mechanism.records
            );
        }
    }
    match &replay.against_stored {
        Some(against) => write_against_stored(&mut out, against),
        None => out.push_str(
            "The file carries no stored reading, so there is none to set this build's against.\n",
        ),
    }
    out.push_str("\nHealth, as this build reads the records:\n\n");
    out.push_str(&health::to_text(&replay.health));
    out.push_str("\nTiming, as this build reads the records:\n");
    out.push_str(&timing_report::to_text(&replay.timing));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture;

    const SWAY: &str = include_str!("../../tests/fixtures/captures/wlroots-sway.json");

    fn sway() -> (String, Capture) {
        (
            "sway.json".to_owned(),
            capture::parse(SWAY, "sway").unwrap(),
        )
    }

    #[test]
    fn a_capture_is_read_again_and_says_who_wrote_it() {
        let replayed = replay(&sway(), None);
        assert_eq!(replayed.written_by_tool, "dsisee");
        assert_eq!(replayed.schema_version, "v1");
        assert_eq!(replayed.read_by_version, env!("CARGO_PKG_VERSION"));
        assert!(replayed.unknown_mechanisms().is_empty());
        assert!(replayed.against_stored.is_none());
        assert_eq!(replayed.health.functions.len(), 8);
        assert!(!replayed.timing.durations.is_empty());
        let text = to_text(&replayed);
        assert!(text.contains("every one of which this build knows"));
        assert!(text.contains("carries no stored reading"));
        assert!(text.contains("Overall:"));
    }

    #[test]
    fn versions_are_ordered_by_their_numbers() {
        assert_eq!(Age::of("0.1.0", "0.1.0"), Age::Same);
        assert_eq!(Age::of("0.1.0", "0.2.0"), Age::Older);
        assert_eq!(Age::of("0.10.0", "0.9.9"), Age::Newer);
        assert_eq!(Age::of("1.0.0-rc1", "1.0.0"), Age::NotComparable);
        assert_eq!(Age::of("test", "0.1.0"), Age::NotComparable);
    }

    #[test]
    fn records_of_a_mechanism_this_build_does_not_know_are_counted_and_named() {
        let mut named = sway();
        let mut foreign = named.1.records[0].clone();
        foreign.mechanism_id = "from-a-later-build".into();
        named.1.records.push(foreign.clone());
        named.1.records.push(foreign);
        named.1.tool_version = "99.0.0".to_owned();
        let replayed = replay(&named, None);
        assert_eq!(replayed.written_by, Age::Newer);
        let unknown = replayed.unknown_mechanisms();
        assert_eq!(unknown.len(), 1);
        assert_eq!(unknown[0].mechanism_id, "from-a-later-build");
        assert_eq!(unknown[0].records, 2);
        assert!(!unknown[0].listed);
        assert!(to_text(&replayed).contains("from-a-later-build (2 records)"));
    }

    #[test]
    fn a_stored_reading_that_agrees_is_said_to_and_one_that_differs_is_listed() {
        let named = sway();
        let now = health::interpret(&named.1);
        let stored = serde_json::to_value(&now).unwrap();
        let same = replay(&named, Some(&stored));
        let against = same.against_stored.as_ref().unwrap();
        assert!(against.same(), "{against:?}");
        assert_eq!(against.not_in_stored, Vec::<String>::new());
        assert!(to_text(&same).contains("give the same states"));

        // An older build's reading: One function read otherwise, one route it
        // did not have, one finding it raised and one it did not.
        let mut older = stored.clone();
        older["functions"][0]["state"] = "broken".into();
        let routes = older["functions"][3]["routes"].as_array_mut().unwrap();
        let dropped = routes.remove(0);
        let first_finding = now.findings.first().map(|f| f.id);
        older["findings"] = serde_json::json!([{ "id": "RETIRED-001" }]);
        let differs = replay(&named, Some(&older));
        let against = differs.against_stored.as_ref().unwrap();
        assert!(!against.same());
        assert_eq!(
            against.state_changes,
            [ReadingChange {
                function: "session".to_owned(),
                route: None,
                stored: "broken".to_owned(),
                now: spelled(&now.functions[0].state),
            }]
        );
        assert_eq!(
            against.not_in_stored,
            [format!("capture/{}", dropped["route"].as_str().unwrap())]
        );
        assert_eq!(against.findings_lost, ["RETIRED-001"]);
        assert_eq!(
            against.findings_gained.first().map(String::as_str),
            first_finding
        );
        let text = to_text(&differs);
        assert!(text.contains("function session: stored `broken`"));
        assert!(text.contains("stored and not raised now: RETIRED-001"));
    }

    const AS_DRAFTED: &str =
        include_str!("../../tests/fixtures/captures/remote-desktop-interface-as-drafted.json");

    #[test]
    fn the_stored_also_looked_for_line_is_set_against_this_builds() {
        let named = (
            "drafted.json".to_owned(),
            capture::parse(AS_DRAFTED, "drafted").unwrap(),
        );
        let now = health::interpret(&named.1);
        let line = &now.also_looked_for[0];
        assert_eq!(spelled(&line.state), "present");
        let stored = serde_json::to_value(&now).unwrap();
        assert_eq!(stored["also_looked_for"][0]["id"], line.id);

        // The same reading: The line is among what agrees.
        let same = replay(&named, Some(&stored));
        let against = same.against_stored.as_ref().unwrap();
        assert!(against.same(), "{against:?}");
        assert_eq!(against.not_in_stored, Vec::<String>::new());

        // A stored reading that gave the line another state.
        let mut read_otherwise = stored.clone();
        read_otherwise["also_looked_for"][0]["state"] = "absent".into();
        let differs = replay(&named, Some(&read_otherwise));
        let against = differs.against_stored.as_ref().unwrap();
        assert!(!against.same());
        assert_eq!(
            against.state_changes,
            [ReadingChange {
                function: "also_looked_for".to_owned(),
                route: Some(line.id.to_owned()),
                stored: "absent".to_owned(),
                now: "present".to_owned(),
            }]
        );
        let text = to_text(&differs);
        assert!(
            text.contains(&format!(
                "also looked for, {}: stored `absent`, now `present`",
                line.id
            )),
            "{text}"
        );
        assert!(!text.contains("of also_looked_for"), "{text}");

        // A reading stored by a build from before the line existed: It is
        // named as what the stored reading does not have, and is no change.
        let mut before_the_line = stored.clone();
        before_the_line
            .as_object_mut()
            .unwrap()
            .remove("also_looked_for");
        let older = replay(&named, Some(&before_the_line));
        let against = older.against_stored.as_ref().unwrap();
        assert!(against.same());
        assert_eq!(
            against.not_in_stored,
            [format!("also_looked_for/{}", line.id)]
        );
        assert!(to_text(&older).contains(&format!("also_looked_for/{}", line.id)));
    }

    #[test]
    fn every_mechanism_in_the_fixtures_is_known() {
        let directory =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/captures");
        let mut read = 0;
        for entry in std::fs::read_dir(directory).unwrap().flatten() {
            let capture = capture::read(&entry.path()).unwrap();
            for mechanism in mechanisms(&capture) {
                assert!(
                    mechanism.known_to_this_build,
                    "{} in {}",
                    mechanism.mechanism_id,
                    entry.path().display()
                );
            }
            read += 1;
        }
        assert!(read >= 14, "only {read} fixtures were read");
    }
}
