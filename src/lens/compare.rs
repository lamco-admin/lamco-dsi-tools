//! Two captures side by side: What differs between a baseline and a
//! candidate.
//!
//! The comparison reads each capture by itself, with the same lenses every
//! other command uses, and then sets the two readings beside each other: The
//! desktop and its versions, which dissectors ran, what the Wayland registry
//! and the portal advertise, the health states, the findings, and every
//! timing figure.
//!
//! Three things are held to. Nothing is said to be missing on a side that did
//! not look: A dissector that did not run leaves its section not compared. A
//! timing figure is a length measured inside one capture, so two figures can
//! be set side by side whatever machines they came from, and the comparison
//! says which they came from; what is never done is to subtract a stamp of
//! one capture from a stamp of the other, or to compare figures that are on
//! different clocks. And a difference is not a verdict: Which differences
//! count as regressions is a stated policy, listed apart from the
//! differences themselves.

use std::collections::BTreeMap;
use std::fmt::Write;

use serde::Serialize;

use super::desktop::Desktop;
use super::findings::Severity;
use super::health::{self, HealthSummary, State};
use super::timing_report::{self, Basis, DurationLine, TimingReport};
use crate::capture::{Capture, OutcomeStatus};
use crate::record::{Native, Record};
use crate::timing::ClockSource;

/// How the clocks of two captures stand to each other, from the machine and
/// boot each names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ClockRelation {
    /// One machine and one boot: The stamps of both are on one clock.
    OneMachineOneBoot,
    /// One machine, booted again in between.
    OneMachineTwoBoots,
    TwoMachines,
    /// A capture lacks an identifier, so nothing says which holds.
    NotKnown,
}

impl ClockRelation {
    pub(crate) fn between(baseline: &Capture, candidate: &Capture) -> Self {
        let (a, b) = (&baseline.clock, &candidate.clock);
        match (&a.machine_id, &b.machine_id) {
            (Some(one), Some(other)) if one != other => Self::TwoMachines,
            (Some(_), Some(_)) => match (&a.boot_id, &b.boot_id) {
                (Some(one), Some(other)) if one == other => Self::OneMachineOneBoot,
                (Some(_), Some(_)) => Self::OneMachineTwoBoots,
                _ => Self::NotKnown,
            },
            _ => Self::NotKnown,
        }
    }

    /// Where two figures set side by side came from, in a few words.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::OneMachineOneBoot => "one machine, one boot",
            Self::OneMachineTwoBoots => "one machine, two boots",
            Self::TwoMachines => "two machines",
            Self::NotKnown => "machines not known",
        }
    }

    /// What the relation allows, as a sentence for the report.
    pub(crate) fn statement(self) -> &'static str {
        match self {
            Self::OneMachineOneBoot => {
                "Both captures name one machine and one boot, so their stamps are on one clock."
            }
            Self::OneMachineTwoBoots => {
                "The captures name one machine and two boots. Every figure below is a length \
                 measured inside its own capture; no stamp of one is set against a stamp of the \
                 other."
            }
            Self::TwoMachines => {
                "The captures name two machines. Every figure below is a length measured inside \
                 its own capture, on its own machine's clock; no stamp of one is set against a \
                 stamp of the other, and a difference between two figures compares two machines \
                 as well as two desktops."
            }
            Self::NotKnown => {
                "A capture lacks a machine or boot identifier, so nothing says whether the two \
                 share a clock. Every figure below is a length measured inside its own capture; \
                 no stamp of one is set against a stamp of the other."
            }
        }
    }
}

/// One of the two captures.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Side {
    pub source: String,
    pub tool: String,
    pub tool_version: String,
    pub timestamp: Option<String>,
    pub records: usize,
    pub desktop: Desktop,
    /// The load the capture was taken under, from the readings of the
    /// machine's state it holds, or that it holds none.
    pub taken_under: String,
    /// The readings themselves, one at each end of the run.
    pub machine: Vec<super::soak::MachineState>,
}

/// One fact about the environment, as each capture holds it.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct FactRow {
    pub fact: &'static str,
    /// Absent when the capture does not record it.
    pub baseline: Option<String>,
    pub candidate: Option<String>,
    pub differs: bool,
}

/// How one dissector fared in a capture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Fared {
    pub status: OutcomeStatus,
    pub record_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct DissectorRow {
    pub mechanism: String,
    /// Absent when the capture does not list the dissector.
    pub baseline: Option<Fared>,
    pub candidate: Option<Fared>,
    pub differs: bool,
}

/// One interface as one capture shows it advertised.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Offer {
    /// The version, when it was read as a number.
    pub version: Option<u64>,
    /// Why the version was not read, when it was not.
    pub version_not_read: Option<String>,
    /// How many times it is advertised: Two outputs are two `wl_output`s.
    pub count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum OfferChange {
    Same,
    OnlyInBaseline,
    OnlyInCandidate,
    VersionRaised,
    VersionLowered,
    /// Advertised in both, a different number of times or with a version one
    /// side could not read.
    Changed,
    /// One capture did not look, so nothing is said about the difference.
    NotCompared,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct OfferRow {
    pub interface: String,
    pub baseline: Option<Offer>,
    pub candidate: Option<Offer>,
    pub change: OfferChange,
}

/// What one interface family advertises in each capture.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Advertised {
    pub what: &'static str,
    /// The dissector whose records this is read from.
    pub mechanism: &'static str,
    pub baseline_looked: bool,
    pub candidate_looked: bool,
    /// Why the section was not compared, when a side did not look.
    pub not_compared: Option<String>,
    pub rows: Vec<OfferRow>,
}

/// One property of a portal interface, as each capture holds it.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct CapabilityRow {
    pub interface: String,
    pub property: String,
    pub baseline: Option<String>,
    pub candidate: Option<String>,
    pub differs: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StateChange {
    Same,
    Better,
    Worse,
    /// Examined in the baseline and not in the candidate.
    LostCoverage,
    /// Examined in the candidate and not in the baseline.
    GainedCoverage,
    /// Examined in neither, for different reasons.
    Changed,
}

/// A function's state, or a route's, in each capture.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct StateRow {
    pub function: &'static str,
    /// Absent for the function itself. For a line that is looked for beside
    /// the functions, `function` is `also_looked_for` and this is the line.
    pub route: Option<&'static str>,
    pub name: &'static str,
    pub baseline: State,
    pub candidate: State,
    pub change: StateChange,
}

/// A finding one capture raises.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct FindingSeen {
    pub id: &'static str,
    pub severity: Severity,
    pub title: &'static str,
    /// What the capture that raises it shows, in one line.
    pub statement: String,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct FindingsDiff {
    /// Raised by the candidate and not by the baseline.
    pub gained: Vec<FindingSeen>,
    /// Raised by the baseline and not by the candidate.
    pub lost: Vec<FindingSeen>,
    pub in_both: Vec<&'static str>,
}

/// One capture's distribution under a timing name.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Figure {
    pub count: usize,
    pub min_ns: u64,
    pub median_ns: u64,
    pub p95_ns: u64,
    pub p99_ns: u64,
    pub max_ns: u64,
    pub jitter_ns: f64,
}

impl Figure {
    fn of(line: &DurationLine) -> Self {
        Self {
            count: line.count,
            min_ns: line.min_ns,
            median_ns: line.median_ns,
            p95_ns: line.p95_ns,
            p99_ns: line.p99_ns,
            max_ns: line.max_ns,
            jitter_ns: line.jitter_ns,
        }
    }
}

/// A nearest-rank 95th percentile of fewer values than this is their maximum,
/// so a difference between two of them says nothing about a tail.
pub(crate) const P95_NEEDS: usize = 20;
/// The same for the 99th percentile.
pub(crate) const P99_NEEDS: usize = 100;

/// One timing figure in each capture, with the difference where one may be
/// taken.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct TimingRow {
    pub name: String,
    /// The clock the figure is on. When the two captures have it on
    /// different clocks this is the baseline's, and the row is not compared.
    pub clock: ClockSource,
    pub basis: Basis,
    /// The check a capture's figure rests on, when its two stamps carry two
    /// clock names that were checked to be one clock. A figure that rests on
    /// one in one capture and not in the other, or on another clock id, is
    /// not compared.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub one_clock: Option<crate::timing::OneClock>,
    pub baseline: Option<Figure>,
    pub candidate: Option<Figure>,
    /// Where the two figures came from.
    pub across: ClockRelation,
    /// Why no difference was taken, when both captures have the figure and
    /// none was.
    pub not_compared: Option<String>,
    /// Candidate minus baseline.
    pub median_difference_ns: Option<i64>,
    /// Candidate divided by baseline.
    pub median_ratio: Option<f64>,
    /// Present only when both counts reach [`P95_NEEDS`].
    pub p95_difference_ns: Option<i64>,
    /// Present only when both counts reach [`P99_NEEDS`].
    pub p99_difference_ns: Option<i64>,
}

/// The `Start` of one portal session in each capture, as it was timed with
/// the dialog and as it was timed with a restore token sent. What a restore
/// token is for is the difference between the two, so a baseline taken with
/// the dialog and a candidate taken with a token are set side by side here.
/// No difference is taken across the two kinds: One is a person's time.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct StartRow {
    /// What the session's steps are named under, as in `eis.open`.
    pub session: String,
    pub baseline_with_dialog: Option<Figure>,
    pub baseline_with_token: Option<Figure>,
    pub candidate_with_dialog: Option<Figure>,
    pub candidate_with_token: Option<Figure>,
    /// Candidate less baseline, when both sent a token and neither `Start`
    /// is a person's time.
    pub with_token_median_difference_ns: Option<i64>,
}

/// A figure a capture's own timing report refused to compute.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct RefusedFigure {
    pub name: String,
    /// `baseline`, `candidate` or `both`.
    pub capture: &'static str,
    pub reason: String,
}

/// A kind of difference that can be counted as a regression.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RegressionClass {
    /// The candidate raises a finding of severity notice or problem that the
    /// baseline does not.
    Findings,
    /// A function or a route is in a worse state in the candidate.
    Health,
    /// A function or a route the baseline examined is not examined in the
    /// candidate, or a dissector that ran in the baseline did not.
    Coverage,
    /// An interface the baseline advertises is absent from the candidate, or
    /// advertised at a lower version.
    Interfaces,
    /// A timing figure's median is longer in the candidate by more than the
    /// threshold.
    Timing,
}

impl RegressionClass {
    pub(crate) const ALL: [Self; 5] = [
        Self::Findings,
        Self::Health,
        Self::Coverage,
        Self::Interfaces,
        Self::Timing,
    ];

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Findings => "findings",
            Self::Health => "health",
            Self::Coverage => "coverage",
            Self::Interfaces => "interfaces",
            Self::Timing => "timing",
        }
    }

    pub(crate) fn of_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|class| class.key() == key)
    }
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct Regression {
    pub class: RegressionClass,
    pub what: String,
}

/// When a longer median counts as a timing regression. The numbers are the
/// caller's choice and are printed with every report, since a figure that
/// moved is an observation and "regressed" is a judgment about it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub(crate) struct TimingPolicy {
    /// The candidate's median has to exceed the baseline's by more than this
    /// many percent.
    pub threshold_percent: f64,
    /// Both figures have to rest on at least this many measured lengths.
    pub min_count: usize,
}

impl Default for TimingPolicy {
    fn default() -> Self {
        Self {
            threshold_percent: 25.0,
            min_count: 5,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct Comparison {
    pub baseline: Side,
    pub candidate: Side,
    pub clocks: ClockRelation,
    pub clocks_statement: &'static str,
    pub environment: Vec<FactRow>,
    pub dissectors: Vec<DissectorRow>,
    pub advertised: Vec<Advertised>,
    pub portal_capabilities: Vec<CapabilityRow>,
    pub health: Vec<StateRow>,
    pub findings: FindingsDiff,
    pub timing: Vec<TimingRow>,
    /// Sessions whose `Start` was timed with a restore token on either side.
    pub portal_start: Vec<StartRow>,
    pub timing_refused: Vec<RefusedFigure>,
    pub timing_policy: TimingPolicy,
    pub regressions: Vec<Regression>,
}

impl Comparison {
    /// The regressions of one class.
    pub(crate) fn regressions_of(&self, class: RegressionClass) -> Vec<&Regression> {
        self.regressions
            .iter()
            .filter(|regression| regression.class == class)
            .collect()
    }

    /// Whether the two captures gave the class anything to compare. A class
    /// with nothing under it is neither passed nor failed.
    pub(crate) fn compared_anything(&self, class: RegressionClass) -> bool {
        match class {
            RegressionClass::Findings | RegressionClass::Health | RegressionClass::Coverage => true,
            RegressionClass::Interfaces => self
                .advertised
                .iter()
                .any(|section| section.baseline_looked && section.candidate_looked),
            RegressionClass::Timing => self.timing.iter().any(|row| {
                row.median_difference_ns.is_some()
                    && row.baseline.as_ref().map_or(0, |f| f.count) >= self.timing_policy.min_count
                    && row.candidate.as_ref().map_or(0, |f| f.count) >= self.timing_policy.min_count
            }),
        }
    }
}

// ── Reading one capture ─────────────────────────────────────────────────────

const REGISTRY: &str = "wayland-registry";
const PORTAL: &str = "portal";
const LIBEI: &str = "libei-install";

/// Whether a dissector's records are a look at the machine: It is listed as
/// having run, or an older capture holds its records without listing it.
fn looked(capture: &Capture, mechanism: &str) -> bool {
    match capture.dissector(mechanism) {
        Some(outcome) => outcome.status == OutcomeStatus::Ran,
        None => capture.records.iter().any(|r| r.mechanism_id == mechanism),
    }
}

/// Why a capture's records of one interface family are no list of what the
/// desktop advertises, when they are none. The portal's dissector runs
/// whether or not the portal does, and reads the interfaces only of a
/// frontend that owns its name: A portal that was not running was not asked
/// what it exports, so nothing is missing from it.
fn did_not_look(capture: &Capture, mechanism: &str) -> Option<String> {
    if !looked(capture, mechanism) {
        return Some(format!("the `{mechanism}` dissector did not run"));
    }
    if mechanism != PORTAL {
        return None;
    }
    let frontend = members(capture, PORTAL, "frontend").last()?;
    if matches!(frontend.field("has_owner"), Some(Native::Bool(false))) {
        return Some(
            "the portal was not running, so the interfaces it would export were not read"
                .to_owned(),
        );
    }
    None
}

fn members<'a>(
    capture: &'a Capture,
    mechanism: &'static str,
    member: &'static str,
) -> impl Iterator<Item = &'a Record> {
    capture
        .records
        .iter()
        .filter(move |r| r.mechanism_id == mechanism && r.member == member)
}

fn text<'a>(record: &'a Record, key: &str) -> Option<&'a str> {
    record.field(key).and_then(Native::as_str)
}

fn side(source: &str, capture: &Capture) -> Side {
    let machine = super::soak::machine_states(&capture.records);
    Side {
        source: source.to_owned(),
        tool: capture.tool.clone(),
        tool_version: capture.tool_version.clone(),
        timestamp: capture.timestamp.clone(),
        records: capture.records.len(),
        desktop: Desktop::read(capture),
        taken_under: super::soak::taken_under(&machine),
        machine,
    }
}

/// The version of a library `libei-install` found at run time.
fn library_version(capture: &Capture, library: &str) -> Option<String> {
    members(capture, LIBEI, "runtime_library")
        .find(|r| text(r, "library") == Some(library))
        .and_then(|r| {
            r.field("library_version")
                .filter(|v| v.why_not_read().is_none())
                .or_else(|| r.field("soname_version"))
        })
        .map(Native::to_text)
}

fn portal_backends(capture: &Capture) -> Option<String> {
    let mut names: Vec<&str> = members(capture, PORTAL, "backend")
        .filter_map(|r| text(r, "bus_name"))
        .collect();
    if names.is_empty() {
        return None;
    }
    names.sort_unstable();
    names.dedup();
    Some(names.join(", "))
}

fn environment_facts(capture: &Capture) -> Vec<(&'static str, Option<String>)> {
    let desktop = Desktop::read(capture);
    let present = capture.environment.as_ref().map(|env| {
        let mut found: Vec<&str> = env.present.iter().map(|need| need.label()).collect();
        if found.is_empty() {
            found.push("none");
        }
        found.join(", ")
    });
    vec![
        (
            "tool",
            Some(format!("{} {}", capture.tool, capture.tool_version)),
        ),
        ("compositor", desktop.compositor),
        ("compositor version output", desktop.version_output),
        ("process on the Wayland socket", desktop.process),
        ("XDG_CURRENT_DESKTOP", desktop.xdg_current),
        ("XDG_SESSION_TYPE", desktop.session_type),
        ("transports found", present),
        ("libei at run time", library_version(capture, "libei")),
        ("libeis at run time", library_version(capture, "libeis")),
        ("portal backends on the bus", portal_backends(capture)),
    ]
}

fn environment_rows(baseline: &Capture, candidate: &Capture) -> Vec<FactRow> {
    environment_facts(baseline)
        .into_iter()
        .zip(environment_facts(candidate))
        .map(|((fact, a), (_, b))| FactRow {
            fact,
            differs: a != b,
            baseline: a,
            candidate: b,
        })
        .collect()
}

fn dissector_rows(baseline: &Capture, candidate: &Capture) -> Vec<DissectorRow> {
    let fared = |capture: &Capture, mechanism: &str| {
        capture.dissector(mechanism).map(|outcome| Fared {
            status: outcome.status,
            record_count: outcome.record_count,
        })
    };
    let mut mechanisms: Vec<&str> = Vec::new();
    for outcome in baseline.dissectors.iter().chain(&candidate.dissectors) {
        if !mechanisms.contains(&outcome.mechanism_id.as_str()) {
            mechanisms.push(&outcome.mechanism_id);
        }
    }
    mechanisms
        .into_iter()
        .map(|mechanism| {
            let (a, b) = (fared(baseline, mechanism), fared(candidate, mechanism));
            DissectorRow {
                mechanism: mechanism.to_owned(),
                // A count that differs is not a difference in how it fared.
                differs: a.as_ref().map(|f| f.status) != b.as_ref().map(|f| f.status),
                baseline: a,
                candidate: b,
            }
        })
        .collect()
}

/// The interfaces a capture shows advertised, by name.
type Offers = BTreeMap<String, Offer>;

fn offer_of(record: &Record) -> Option<(String, Offer)> {
    let interface = text(record, "interface")?.to_owned();
    let version = record.field("version");
    Some((
        interface,
        Offer {
            version: version.and_then(Native::as_u64),
            version_not_read: version.and_then(Native::why_not_read).map(str::to_owned),
            count: 1,
        },
    ))
}

fn offers(capture: &Capture, mechanism: &'static str, member: &'static str) -> Offers {
    let mut found = Offers::new();
    for (interface, offer) in members(capture, mechanism, member).filter_map(offer_of) {
        found
            .entry(interface)
            .and_modify(|seen| {
                seen.count += 1;
                seen.version = seen.version.max(offer.version);
            })
            .or_insert(offer);
    }
    found
}

fn offer_change(baseline: Option<&Offer>, candidate: Option<&Offer>) -> OfferChange {
    match (baseline, candidate) {
        (Some(a), Some(b)) if a == b => OfferChange::Same,
        (Some(a), Some(b)) => match (a.version, b.version) {
            (Some(one), Some(other)) if other > one => OfferChange::VersionRaised,
            (Some(one), Some(other)) if other < one => OfferChange::VersionLowered,
            _ => OfferChange::Changed,
        },
        (Some(_), None) => OfferChange::OnlyInBaseline,
        (None, Some(_)) => OfferChange::OnlyInCandidate,
        (None, None) => OfferChange::Same,
    }
}

fn advertised(
    what: &'static str,
    (mechanism, member): (&'static str, &'static str),
    baseline: &Capture,
    candidate: &Capture,
) -> Advertised {
    let (a, b) = (
        offers(baseline, mechanism, member),
        offers(candidate, mechanism, member),
    );
    let (baseline_why, candidate_why) = (
        did_not_look(baseline, mechanism),
        did_not_look(candidate, mechanism),
    );
    let (baseline_looked, candidate_looked) = (baseline_why.is_none(), candidate_why.is_none());
    let not_compared = match (baseline_why, candidate_why) {
        (None, None) => None,
        (Some(why), None) => Some(format!("in the baseline {why}")),
        (None, Some(why)) => Some(format!("in the candidate {why}")),
        (Some(one), Some(other)) if one == other => Some(format!("in both captures {one}")),
        (Some(one), Some(other)) => Some(format!(
            "in the baseline {one}, and in the candidate {other}"
        )),
    };
    let names: std::collections::BTreeSet<&String> = a.keys().chain(b.keys()).collect();
    let rows = names
        .into_iter()
        .map(|name| {
            let (one, other) = (a.get(name), b.get(name));
            OfferRow {
                interface: name.clone(),
                change: if baseline_looked && candidate_looked {
                    offer_change(one, other)
                } else {
                    OfferChange::NotCompared
                },
                baseline: one.cloned(),
                candidate: other.cloned(),
            }
        })
        .collect();
    Advertised {
        what,
        mechanism,
        baseline_looked,
        candidate_looked,
        not_compared,
        rows,
    }
}

/// Every property of the portal interfaces a capture holds, as text. A
/// property the portal's own document defines as a set of bits is shown with
/// the names of the bits beside the number.
fn capabilities(capture: &Capture) -> BTreeMap<(String, String), String> {
    let mut found = BTreeMap::new();
    for record in members(capture, PORTAL, "properties") {
        let (Some(interface), Some(Native::Map(properties))) =
            (text(record, "interface"), record.field("properties"))
        else {
            continue;
        };
        for (name, value) in properties {
            let decoded = record
                .payload
                .at(&["bitmasks", name.as_str(), "names"])
                .and_then(Native::as_list)
                .map(|names| {
                    let names: Vec<&str> = names.iter().filter_map(Native::as_str).collect();
                    format!(" ({})", names.join(", "))
                })
                .unwrap_or_default();
            found.insert(
                (interface.to_owned(), name.clone()),
                format!("{}{decoded}", value.to_text()),
            );
        }
    }
    found
}

fn capability_rows(baseline: &Capture, candidate: &Capture) -> Vec<CapabilityRow> {
    let (a, b) = (capabilities(baseline), capabilities(candidate));
    let keys: std::collections::BTreeSet<&(String, String)> = a.keys().chain(b.keys()).collect();
    keys.into_iter()
        .map(|key| {
            let (one, other) = (a.get(key), b.get(key));
            CapabilityRow {
                interface: key.0.clone(),
                property: key.1.clone(),
                differs: one != other,
                baseline: one.cloned(),
                candidate: other.cloned(),
            }
        })
        .collect()
}

fn state_change(baseline: State, candidate: State) -> StateChange {
    if baseline == candidate {
        return StateChange::Same;
    }
    match (baseline.is_examined(), candidate.is_examined()) {
        (true, true) if candidate.badness() > baseline.badness() => StateChange::Worse,
        (true, true) => StateChange::Better,
        (true, false) => StateChange::LostCoverage,
        (false, true) => StateChange::GainedCoverage,
        (false, false) => StateChange::Changed,
    }
}

fn health_rows(baseline: &HealthSummary, candidate: &HealthSummary) -> Vec<StateRow> {
    let mut rows = Vec::new();
    // Both summaries come from this build's lens, so the functions and the
    // routes of each are the same lists in the same order.
    for (a, b) in baseline.functions.iter().zip(&candidate.functions) {
        rows.push(StateRow {
            function: a.function.key(),
            route: None,
            name: a.name,
            baseline: a.state,
            candidate: b.state,
            change: state_change(a.state, b.state),
        });
        for (one, other) in a.routes.iter().zip(&b.routes) {
            rows.push(StateRow {
                function: a.function.key(),
                route: Some(one.id),
                name: one.name,
                baseline: one.state,
                candidate: other.state,
                change: state_change(one.state, other.state),
            });
        }
    }
    // What is looked for beside the functions, under a name of its own.
    for (one, other) in baseline
        .also_looked_for
        .iter()
        .zip(&candidate.also_looked_for)
    {
        rows.push(StateRow {
            function: health::ALSO_LOOKED_FOR,
            route: Some(one.id),
            name: one.name,
            baseline: one.state,
            candidate: other.state,
            change: state_change(one.state, other.state),
        });
    }
    rows
}

fn findings_seen(summary: &HealthSummary) -> Vec<FindingSeen> {
    let mut seen: Vec<FindingSeen> = Vec::new();
    for finding in &summary.findings {
        if seen.iter().all(|known| known.id != finding.id) {
            seen.push(FindingSeen {
                id: finding.id,
                severity: finding.severity,
                title: finding.title,
                statement: finding.statement.clone(),
            });
        }
    }
    seen
}

fn findings_diff(baseline: &HealthSummary, candidate: &HealthSummary) -> FindingsDiff {
    let (a, b) = (findings_seen(baseline), findings_seen(candidate));
    let raises = |seen: &[FindingSeen], id: &str| seen.iter().any(|f| f.id == id);
    FindingsDiff {
        in_both: a
            .iter()
            .filter(|f| raises(&b, f.id))
            .map(|f| f.id)
            .collect(),
        gained: b.iter().filter(|f| !raises(&a, f.id)).cloned().collect(),
        lost: a.iter().filter(|f| !raises(&b, f.id)).cloned().collect(),
    }
}

fn signed_difference(baseline: u64, candidate: u64) -> i64 {
    i64::try_from(candidate)
        .unwrap_or(i64::MAX)
        .saturating_sub(i64::try_from(baseline).unwrap_or(i64::MAX))
}

fn timing_row(
    name: &str,
    baseline: Option<&DurationLine>,
    candidate: Option<&DurationLine>,
    across: ClockRelation,
) -> Option<TimingRow> {
    let any = baseline.or(candidate)?;
    let mut row = TimingRow {
        name: name.to_owned(),
        clock: any.clock,
        basis: any.basis,
        one_clock: any.one_clock,
        baseline: baseline.map(Figure::of),
        candidate: candidate.map(Figure::of),
        across,
        not_compared: None,
        median_difference_ns: None,
        median_ratio: None,
        p95_difference_ns: None,
        p99_difference_ns: None,
    };
    let (Some(a), Some(b)) = (baseline, candidate) else {
        return Some(row);
    };
    if a.clock != b.clock {
        row.not_compared = Some(format!(
            "the baseline has it on the {} clock and the candidate on the {} clock, and figures \
             on two clocks are not compared",
            a.clock.label(),
            b.clock.label()
        ));
    } else if a.one_clock != b.one_clock {
        row.not_compared = Some(
            "one capture has it by a check that the compositor's clock is the instrument's and \
             the other does not, or has it by a check on another clock id"
                .to_owned(),
        );
    } else if a.waits_for_person || b.waits_for_person {
        row.not_compared = Some(
            "it is time a person took to answer a dialog, which says nothing about a desktop"
                .to_owned(),
        );
    } else {
        row.median_difference_ns = Some(signed_difference(a.median_ns, b.median_ns));
        row.median_ratio = (a.median_ns > 0).then(|| b.median_ns as f64 / a.median_ns as f64);
        let both_reach = |needed: usize| a.count >= needed && b.count >= needed;
        row.p95_difference_ns =
            both_reach(P95_NEEDS).then(|| signed_difference(a.p95_ns, b.p95_ns));
        row.p99_difference_ns =
            both_reach(P99_NEEDS).then(|| signed_difference(a.p99_ns, b.p99_ns));
    }
    Some(row)
}

fn timing_rows(
    baseline: &TimingReport,
    candidate: &TimingReport,
    across: ClockRelation,
) -> Vec<TimingRow> {
    let mut names: Vec<&str> = Vec::new();
    for line in baseline.durations.iter().chain(&candidate.durations) {
        if !names.contains(&line.name.as_str()) {
            names.push(&line.name);
        }
    }
    let line = |report: &'_ TimingReport, name: &str| -> Option<DurationLine> {
        report.durations.iter().find(|l| l.name == name).cloned()
    };
    names
        .into_iter()
        .filter_map(|name| {
            let (a, b) = (line(baseline, name), line(candidate, name));
            timing_row(name, a.as_ref(), b.as_ref(), across)
        })
        .collect()
}

/// The sessions either capture started with a restore token, each with the
/// `Start` of both kinds on both sides.
fn start_rows(baseline: &TimingReport, candidate: &TimingReport) -> Vec<StartRow> {
    let (a, b) = (
        timing_report::start_pairs(&baseline.durations),
        timing_report::start_pairs(&candidate.durations),
    );
    let mut sessions: Vec<&str> = Vec::new();
    for pair in a.iter().chain(&b) {
        if !sessions.contains(&pair.session) {
            sessions.push(pair.session);
        }
    }
    let line = |report: &'_ TimingReport, name: String| -> Option<DurationLine> {
        report.durations.iter().find(|l| l.name == name).cloned()
    };
    sessions
        .into_iter()
        .map(|session| {
            let dialog = |report| line(report, format!("{session}.start"));
            let token = |report| {
                line(
                    report,
                    format!("{session}.start{}", timing_report::WITH_TOKEN),
                )
            };
            let (token_a, token_b) = (token(baseline), token(candidate));
            let difference = match (&token_a, &token_b) {
                (Some(a), Some(b)) if !a.waits_for_person && !b.waits_for_person => {
                    Some(signed_difference(a.median_ns, b.median_ns))
                }
                _ => None,
            };
            StartRow {
                session: session.to_owned(),
                baseline_with_dialog: dialog(baseline).as_ref().map(Figure::of),
                baseline_with_token: token_a.as_ref().map(Figure::of),
                candidate_with_dialog: dialog(candidate).as_ref().map(Figure::of),
                candidate_with_token: token_b.as_ref().map(Figure::of),
                with_token_median_difference_ns: difference,
            }
        })
        .collect()
}

fn refused_figures(baseline: &TimingReport, candidate: &TimingReport) -> Vec<RefusedFigure> {
    let mut refused: Vec<RefusedFigure> = Vec::new();
    for (capture, report) in [("baseline", baseline), ("candidate", candidate)] {
        for refusal in &report.refused {
            // A figure both captures refused for the one reason is said once.
            if let Some(same) = refused
                .iter_mut()
                .find(|known| known.name == refusal.name && known.reason == refusal.reason)
            {
                same.capture = "both";
                continue;
            }
            refused.push(RefusedFigure {
                name: refusal.name.clone(),
                capture,
                reason: refusal.reason.clone(),
            });
        }
    }
    refused
}

// ── Regressions ─────────────────────────────────────────────────────────────

fn offer_regressions(sections: &[Advertised], found: &mut Vec<Regression>) {
    for section in sections {
        for row in &section.rows {
            let what = match row.change {
                OfferChange::OnlyInBaseline => format!(
                    "{}: {} is advertised in the baseline and not in the candidate",
                    section.what, row.interface
                ),
                OfferChange::VersionLowered => format!(
                    "{}: {} went from version {} to version {}",
                    section.what,
                    row.interface,
                    version_text(row.baseline.as_ref()),
                    version_text(row.candidate.as_ref())
                ),
                _ => continue,
            };
            found.push(Regression {
                class: RegressionClass::Interfaces,
                what,
            });
        }
    }
}

fn state_regressions(rows: &[StateRow], found: &mut Vec<Regression>) {
    for row in rows {
        let class = match row.change {
            StateChange::Worse => RegressionClass::Health,
            StateChange::LostCoverage => RegressionClass::Coverage,
            _ => continue,
        };
        let which = match row.route {
            Some(_) if row.function == health::ALSO_LOOKED_FOR => row.name.to_owned(),
            Some(route) => format!("route {route} of {}", row.function),
            None => format!("function {}", row.function),
        };
        found.push(Regression {
            class,
            what: format!(
                "{which}: {} in the baseline, {} in the candidate",
                row.baseline.label(),
                row.candidate.label()
            ),
        });
    }
}

fn timing_regressions(rows: &[TimingRow], policy: TimingPolicy, found: &mut Vec<Regression>) {
    for row in rows {
        let (Some(a), Some(b), Some(ratio)) = (&row.baseline, &row.candidate, row.median_ratio)
        else {
            continue;
        };
        if a.count < policy.min_count || b.count < policy.min_count {
            continue;
        }
        let percent = (ratio - 1.0) * 100.0;
        if percent > policy.threshold_percent {
            found.push(Regression {
                class: RegressionClass::Timing,
                what: format!(
                    "{}: The median went from {} (n={}) to {} (n={}), {percent:+.1}%, past the \
                     threshold of {}%",
                    row.name,
                    timing_report::readable(a.median_ns as f64),
                    a.count,
                    timing_report::readable(b.median_ns as f64),
                    b.count,
                    policy.threshold_percent
                ),
            });
        }
    }
}

fn regressions(comparison: &Comparison) -> Vec<Regression> {
    let mut found = Vec::new();
    for finding in &comparison.findings.gained {
        if finding.severity != Severity::Info {
            found.push(Regression {
                class: RegressionClass::Findings,
                what: format!(
                    "{} ({}): {}",
                    finding.id,
                    finding.severity.label(),
                    finding.statement
                ),
            });
        }
    }
    state_regressions(&comparison.health, &mut found);
    for row in &comparison.dissectors {
        let ran = |fared: &Option<Fared>| {
            fared
                .as_ref()
                .is_some_and(|f| f.status == OutcomeStatus::Ran)
        };
        if ran(&row.baseline) && !ran(&row.candidate) {
            let then = match row.candidate.as_ref().map(|fared| fared.status) {
                None => "is not listed",
                Some(OutcomeStatus::Skipped) => "was skipped",
                Some(OutcomeStatus::NotAvailable) => "was not available",
                Some(OutcomeStatus::Refused) => "was refused",
                Some(OutcomeStatus::Failed) => "failed",
                Some(OutcomeStatus::TimedOut) => "timed out",
                Some(OutcomeStatus::Ran) => "ran",
            };
            found.push(Regression {
                class: RegressionClass::Coverage,
                what: format!(
                    "{}: It ran in the baseline, and in the candidate it {then}",
                    row.mechanism
                ),
            });
        }
    }
    offer_regressions(&comparison.advertised, &mut found);
    timing_regressions(&comparison.timing, comparison.timing_policy, &mut found);
    found.sort_by_key(|regression| regression.class);
    found
}

/// Compare a baseline with a candidate. Each comes with the name it is
/// reported under.
pub(crate) fn compare(
    baseline: &(String, Capture),
    candidate: &(String, Capture),
    timing_policy: TimingPolicy,
) -> Comparison {
    let (a, b) = (&baseline.1, &candidate.1);
    let clocks = ClockRelation::between(a, b);
    let (health_a, health_b) = (health::interpret(a), health::interpret(b));
    // Each capture is timed by itself. One capture is always its own clock,
    // so neither report can be refused.
    let timing_of = |one: &(String, Capture)| {
        timing_report::report(std::slice::from_ref(one)).unwrap_or_else(|_| TimingReport {
            clock: one.1.clock.clone(),
            captures: Vec::new(),
            durations: Vec::new(),
            rates: Vec::new(),
            refused: Vec::new(),
            machine: Vec::new(),
            streams: Vec::new(),
        })
    };
    let (timing_a, timing_b) = (timing_of(baseline), timing_of(candidate));
    let mut comparison = Comparison {
        baseline: side(&baseline.0, a),
        candidate: side(&candidate.0, b),
        clocks,
        clocks_statement: clocks.statement(),
        environment: environment_rows(a, b),
        dissectors: dissector_rows(a, b),
        advertised: vec![
            advertised("Wayland globals", (REGISTRY, "wl_registry.global"), a, b),
            advertised("Portal interfaces", (PORTAL, "interface"), a, b),
        ],
        portal_capabilities: capability_rows(a, b),
        health: health_rows(&health_a, &health_b),
        findings: findings_diff(&health_a, &health_b),
        timing: timing_rows(&timing_a, &timing_b, clocks),
        portal_start: start_rows(&timing_a, &timing_b),
        timing_refused: refused_figures(&timing_a, &timing_b),
        timing_policy,
        regressions: Vec::new(),
    };
    comparison.regressions = regressions(&comparison);
    comparison
}

// ── Text ────────────────────────────────────────────────────────────────────

fn or_absent(value: Option<&String>) -> &str {
    value.map_or("not recorded", String::as_str)
}

fn version_text(offer: Option<&Offer>) -> String {
    match offer {
        None => "absent".to_owned(),
        Some(offer) => {
            let version = match (&offer.version, &offer.version_not_read) {
                (Some(version), _) => version.to_string(),
                (None, Some(reason)) => format!("not read ({reason})"),
                (None, None) => "no version".to_owned(),
            };
            if offer.count > 1 {
                format!("{version} x{}", offer.count)
            } else {
                version
            }
        }
    }
}

fn signed_readable(ns: i64) -> String {
    let sign = if ns < 0 { '-' } else { '+' };
    format!(
        "{sign}{}",
        timing_report::readable(ns.unsigned_abs() as f64)
    )
}

fn figure_text(figure: Option<&Figure>) -> String {
    figure.map_or_else(
        || "-".to_owned(),
        |f| {
            format!(
                "{} (n={})",
                timing_report::readable(f.median_ns as f64),
                f.count
            )
        },
    )
}

fn write_sides(out: &mut String, comparison: &Comparison) {
    for (role, side) in [
        ("Baseline: ", &comparison.baseline),
        ("Candidate:", &comparison.candidate),
    ] {
        let _ = writeln!(
            out,
            "{role} {} ({} {}, closed {}, {} records)",
            side.source,
            side.tool,
            side.tool_version,
            side.timestamp
                .as_deref()
                .unwrap_or("at a time not recorded"),
            side.records
        );
        let _ = writeln!(
            out,
            "           {}",
            side.desktop
                .label()
                .unwrap_or_else(|| "the desktop is not recorded".to_owned())
        );
        let mut letters = side.taken_under.chars();
        if let Some(first) = letters.next() {
            let _ = writeln!(
                out,
                "           Taken under: {}{}",
                first.to_uppercase(),
                letters.as_str()
            );
        }
    }
    let _ = writeln!(out, "\n{}", comparison.clocks_statement);
}

fn write_environment(out: &mut String, comparison: &Comparison) {
    out.push_str("\nEnvironment and versions:\n");
    for row in &comparison.environment {
        if row.differs {
            let _ = writeln!(
                out,
                "  {:<30} {}  ->  {}",
                row.fact,
                or_absent(row.baseline.as_ref()),
                or_absent(row.candidate.as_ref())
            );
        }
    }
    let same = comparison.environment.iter().filter(|r| !r.differs).count();
    let _ = writeln!(
        out,
        "  ({same} of {} facts read the same)",
        comparison.environment.len()
    );

    out.push_str("\nDissectors:\n");
    let fared = |fared: &Option<Fared>| {
        fared.as_ref().map_or_else(
            || "not listed".to_owned(),
            |f| format!("{} ({} records)", f.status.label(), f.record_count),
        )
    };
    for row in comparison.dissectors.iter().filter(|r| r.differs) {
        let _ = writeln!(
            out,
            "  {:<30} {}  ->  {}",
            row.mechanism,
            fared(&row.baseline),
            fared(&row.candidate)
        );
    }
    let same = comparison.dissectors.iter().filter(|r| !r.differs).count();
    let _ = writeln!(
        out,
        "  ({same} of {} fared the same)",
        comparison.dissectors.len()
    );
}

fn write_advertised(out: &mut String, comparison: &Comparison) {
    for section in &comparison.advertised {
        let _ = writeln!(out, "\n{}:", section.what);
        if let Some(why) = &section.not_compared {
            let _ = writeln!(
                out,
                "  not compared: {}{}. Nothing is said about what is missing there",
                why[..1].to_uppercase(),
                &why[1..]
            );
            continue;
        }
        for row in section
            .rows
            .iter()
            .filter(|r| r.change != OfferChange::Same)
        {
            let _ = writeln!(
                out,
                "  {:<52} {}  ->  {}",
                row.interface,
                version_text(row.baseline.as_ref()),
                version_text(row.candidate.as_ref())
            );
        }
        let same = section
            .rows
            .iter()
            .filter(|r| r.change == OfferChange::Same)
            .count();
        let _ = writeln!(
            out,
            "  ({same} of {} advertised the same)",
            section.rows.len()
        );
    }

    out.push_str("\nPortal capabilities (the properties of the session interfaces):\n");
    // A property is absent only from a portal that was asked. Where a side
    // did not read the portal's interfaces, it is not read there.
    let portal = comparison
        .advertised
        .iter()
        .find(|section| section.mechanism == PORTAL);
    let missing = |looked: bool| if looked { "absent" } else { "not read" };
    let (in_baseline, in_candidate) = portal.map_or(("absent", "absent"), |section| {
        (
            missing(section.baseline_looked),
            missing(section.candidate_looked),
        )
    });
    for row in comparison.portal_capabilities.iter().filter(|r| r.differs) {
        let _ = writeln!(
            out,
            "  {}.{}: {}  ->  {}",
            row.interface,
            row.property,
            row.baseline.as_deref().unwrap_or(in_baseline),
            row.candidate.as_deref().unwrap_or(in_candidate)
        );
    }
    let same = comparison
        .portal_capabilities
        .iter()
        .filter(|r| !r.differs)
        .count();
    let _ = writeln!(
        out,
        "  ({same} of {} properties read the same)",
        comparison.portal_capabilities.len()
    );
}

fn write_health(out: &mut String, comparison: &Comparison) {
    out.push_str("\nHealth (function, then its routes):\n");
    for row in &comparison.health {
        let marker = match row.change {
            StateChange::Same => continue,
            StateChange::Better => "better",
            StateChange::Worse => "WORSE",
            StateChange::LostCoverage => "no longer examined",
            StateChange::GainedCoverage => "newly examined",
            StateChange::Changed => "changed",
        };
        let indent = if row.route.is_some() { "    " } else { "  " };
        let _ = writeln!(
            out,
            "{indent}{:<52} {}  ->  {}  ({marker})",
            row.name,
            row.baseline.label(),
            row.candidate.label()
        );
    }
    let same = comparison
        .health
        .iter()
        .filter(|r| r.change == StateChange::Same)
        .count();
    let _ = writeln!(
        out,
        "  ({same} of {} states are the same)",
        comparison.health.len()
    );

    let findings = &comparison.findings;
    let _ = writeln!(
        out,
        "\nFindings: {} gained, {} lost, {} in both",
        findings.gained.len(),
        findings.lost.len(),
        findings.in_both.len()
    );
    for (sign, list) in [("+", &findings.gained), ("-", &findings.lost)] {
        for finding in list {
            let _ = writeln!(
                out,
                "  {sign} {}  {}  {}\n      {}",
                finding.id,
                finding.severity.label(),
                finding.title,
                finding.statement
            );
        }
    }
}

/// The `Start` of each session that sent a restore token on either side:
/// With the dialog and with a token, in each capture.
fn write_portal_start(out: &mut String, comparison: &Comparison) {
    if comparison.portal_start.is_empty() {
        return;
    }
    out.push_str("\nStart of a portal session, with the dialog and with a restore token:\n");
    let said = |figure: Option<&Figure>| figure_text(figure);
    for row in &comparison.portal_start {
        let _ = writeln!(out, "  {}", row.session);
        let _ = writeln!(
            out,
            "    with the dialog        baseline {:>20}   candidate {:>20}",
            said(row.baseline_with_dialog.as_ref()),
            said(row.candidate_with_dialog.as_ref())
        );
        let _ = writeln!(
            out,
            "    with a restore token   baseline {:>20}   candidate {:>20}{}",
            said(row.baseline_with_token.as_ref()),
            said(row.candidate_with_token.as_ref()),
            row.with_token_median_difference_ns
                .map_or_else(String::new, |ns| format!("   {}", signed_readable(ns)))
        );
    }
    out.push_str(
        "  A Start through the dialog is a person's time, so no difference is taken between \
         the two kinds. They are side by side because the gap is what a restore token saves.\n",
    );
}

fn write_timing(out: &mut String, comparison: &Comparison) {
    let _ = writeln!(
        out,
        "\nTiming (medians; every figure is from {}):",
        comparison.clocks.label()
    );
    if comparison.timing.is_empty() {
        out.push_str("  (neither capture supports a duration)\n");
    }
    let width = comparison
        .timing
        .iter()
        .map(|row| row.name.len())
        .max()
        .unwrap_or(4);
    for row in &comparison.timing {
        let difference = match (&row.median_difference_ns, &row.not_compared) {
            (Some(ns), _) => {
                let ratio = row
                    .median_ratio
                    .map_or_else(String::new, |r| format!(" ({:+.1}%)", (r - 1.0) * 100.0));
                format!("{}{ratio}", signed_readable(*ns))
            }
            (None, Some(_)) => "not compared".to_owned(),
            (None, None) => "in one capture only".to_owned(),
        };
        let _ = writeln!(
            out,
            "  {:<width$}  {:>20}  {:>20}  {difference}{}",
            row.name,
            figure_text(row.baseline.as_ref()),
            figure_text(row.candidate.as_ref()),
            row.one_clock.map_or_else(String::new, |one| format!(
                "  [one clock by check: Clock id {}]",
                one.clock_id
            ))
        );
        if let Some(ns) = row.p95_difference_ns {
            let _ = writeln!(
                out,
                "  {:<width$}  p95 difference {}",
                "",
                signed_readable(ns)
            );
        }
    }
    write_portal_start(out, comparison);
    let not_compared: Vec<&TimingRow> = comparison
        .timing
        .iter()
        .filter(|row| row.not_compared.is_some())
        .collect();
    if !(not_compared.is_empty() && comparison.timing_refused.is_empty()) {
        out.push_str("\nNot compared, and not computed:\n");
    }
    for row in not_compared {
        let _ = writeln!(
            out,
            "  {}: {}",
            row.name,
            row.not_compared.as_deref().unwrap_or_default()
        );
    }
    for refused in &comparison.timing_refused {
        let _ = writeln!(
            out,
            "  {} ({}): {}",
            refused.name, refused.capture, refused.reason
        );
    }
    let _ = writeln!(
        out,
        "\nA difference is the candidate's median less the baseline's. A 95th percentile is \
         compared only when both figures have {P95_NEEDS} values or more, and a 99th with \
         {P99_NEEDS}: With fewer, the nearest-rank percentile is the maximum."
    );
}

/// The comparison as text for a person. Rows that read the same on both sides
/// are counted and not listed; the JSON form has every row.
pub(crate) fn to_text(comparison: &Comparison) -> String {
    let mut out = String::with_capacity(4096);
    write_sides(&mut out, comparison);
    write_environment(&mut out, comparison);
    write_advertised(&mut out, comparison);
    write_health(&mut out, comparison);
    write_timing(&mut out, comparison);

    let policy = comparison.timing_policy;
    let _ = writeln!(
        out,
        "\nRegressions: {} (a timing figure counts when both medians rest on {} values or more \
         and the candidate's is more than {}% longer)",
        comparison.regressions.len(),
        policy.min_count,
        policy.threshold_percent
    );
    for regression in &comparison.regressions {
        let _ = writeln!(out, "  [{}] {}", regression.class.key(), regression.what);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture;

    const SWAY: &str = include_str!("../../tests/fixtures/captures/wlroots-sway.json");
    const GNOME: &str = include_str!("../../tests/fixtures/captures/gnome.json");
    const KDE: &str = include_str!("../../tests/fixtures/captures/kde.json");
    const NO_WAYLAND: &str = include_str!("../../tests/fixtures/captures/no-wayland.json");
    const BEFORE: &str = include_str!("../../tests/fixtures/captures/pair-sway-before.json");
    const AFTER: &str = include_str!("../../tests/fixtures/captures/pair-sway-after.json");
    const GNOME_CAST: &str = include_str!("../../tests/fixtures/captures/gnome-screencast.json");
    const KDE_CAST: &str = include_str!("../../tests/fixtures/captures/kde-screencast.json");

    fn named(name: &str, text: &str) -> (String, Capture) {
        (name.to_owned(), capture::parse(text, name).unwrap())
    }

    fn compared(baseline: &str, candidate: &str) -> Comparison {
        compare(
            &named("baseline.json", baseline),
            &named("candidate.json", candidate),
            TimingPolicy::default(),
        )
    }

    fn offer<'a>(comparison: &'a Comparison, section: &str, interface: &str) -> &'a OfferRow {
        comparison
            .advertised
            .iter()
            .find(|s| s.what == section)
            .unwrap()
            .rows
            .iter()
            .find(|r| r.interface == interface)
            .unwrap_or_else(|| panic!("no row for {interface}"))
    }

    fn timing<'a>(comparison: &'a Comparison, name: &str) -> &'a TimingRow {
        comparison
            .timing
            .iter()
            .find(|r| r.name == name)
            .unwrap_or_else(|| panic!("no timing row {name}"))
    }

    const SHM_WINDOW: &str =
        include_str!("../../tests/fixtures/captures/cosmic-window-capture.json");
    const DMABUF: &str = include_str!("../../tests/fixtures/captures/cosmic-capture-dmabuf.json");

    /// Frames copied into shared memory and frames copied into DMA-BUFs are
    /// two figures, each on its own row, and no difference is taken between
    /// them: A compositor may treat the two kinds of client differently.
    #[test]
    fn a_figure_of_dmabufs_is_never_set_beside_one_of_shared_memory() {
        let comparison = compared(SHM_WINDOW, DMABUF);
        let shm = timing(&comparison, "ext_image_copy.request_to_ready");
        assert!(shm.baseline.is_some() && shm.candidate.is_none());
        assert_eq!(shm.median_difference_ns, None);
        let dmabuf = timing(&comparison, "ext_image_copy.dmabuf.request_to_ready");
        assert!(dmabuf.baseline.is_none() && dmabuf.candidate.is_some());
        assert_eq!(dmabuf.median_difference_ns, None);
        // Two captures of DMA-BUFs are compared as ever.
        let same = compared(DMABUF, DMABUF);
        assert_eq!(
            timing(&same, "ext_image_copy.dmabuf.request_to_ready").median_difference_ns,
            Some(0)
        );
    }

    #[test]
    fn a_capture_compared_with_itself_differs_in_nothing() {
        let same = compared(SWAY, SWAY);
        assert_eq!(same.clocks, ClockRelation::OneMachineOneBoot);
        assert!(same.environment.iter().all(|r| !r.differs));
        assert!(same.dissectors.iter().all(|r| !r.differs));
        assert!(
            same.advertised
                .iter()
                .flat_map(|s| &s.rows)
                .all(|r| r.change == OfferChange::Same)
        );
        assert!(same.health.iter().all(|r| r.change == StateChange::Same));
        assert!(same.findings.gained.is_empty() && same.findings.lost.is_empty());
        assert!(
            same.timing
                .iter()
                .all(|r| r.median_difference_ns.is_none_or(|ns| ns == 0))
        );
        assert!(same.regressions.is_empty());
    }

    #[test]
    fn the_pair_shows_what_an_upgrade_changed() {
        let changed = compared(BEFORE, AFTER);
        assert_eq!(changed.clocks, ClockRelation::OneMachineTwoBoots);

        let version = changed
            .environment
            .iter()
            .find(|r| r.fact == "compositor version output")
            .unwrap();
        assert!(version.differs);
        assert_eq!(version.baseline.as_deref(), Some("1.11"));
        // The running compositor gave no answer in the candidate, so what the
        // installed program printed is what names the version.
        assert_eq!(version.candidate.as_deref(), Some("sway version 1.12"));
        assert_eq!(
            changed
                .findings
                .gained
                .iter()
                .map(|f| f.id)
                .collect::<Vec<_>>(),
            ["ENV-001", "INPUT-001"]
        );
        assert!(changed.findings.lost.is_empty());
        assert!(changed.findings.in_both.contains(&"PORTAL-002"));

        // A global that is gone, one whose version went down, one that came.
        assert_eq!(
            offer(
                &changed,
                "Wayland globals",
                "zwlr_virtual_pointer_manager_v1"
            )
            .change,
            OfferChange::OnlyInBaseline
        );
        assert_eq!(
            offer(&changed, "Wayland globals", "zwlr_layer_shell_v1").change,
            OfferChange::VersionLowered
        );
        assert_eq!(
            offer(&changed, "Wayland globals", "wp_color_manager_v1").change,
            OfferChange::OnlyInCandidate
        );
        assert_eq!(
            offer(
                &changed,
                "Portal interfaces",
                "org.freedesktop.portal.ScreenCast"
            )
            .change,
            OfferChange::VersionRaised
        );

        // The decoded capability is shown with the names of its bits.
        let sources = changed
            .portal_capabilities
            .iter()
            .find(|r| r.property == "AvailableSourceTypes")
            .unwrap();
        assert!(sources.differs);
        assert_eq!(sources.baseline.as_deref(), Some("1 (monitor)"));
        assert_eq!(sources.candidate.as_deref(), Some("3 (monitor, window)"));
    }

    #[test]
    fn a_slower_median_is_a_regression_only_past_the_threshold_and_with_enough_values() {
        let changed = compared(BEFORE, AFTER);
        let ready = timing(&changed, "ext_image_copy.request_to_ready");
        let (a, b) = (
            ready.baseline.as_ref().unwrap(),
            ready.candidate.as_ref().unwrap(),
        );
        assert_eq!((a.count, b.count), (8, 8));
        assert!(b.median_ns > a.median_ns);
        assert_eq!(
            ready.median_difference_ns,
            Some(signed_difference(a.median_ns, b.median_ns))
        );
        assert!(ready.median_ratio.unwrap() > 1.25);
        // Eight values say nothing about a tail.
        assert_eq!(ready.p95_difference_ns, None);
        assert_eq!(ready.across, ClockRelation::OneMachineTwoBoots);

        let timing_regressions = changed.regressions_of(RegressionClass::Timing);
        assert!(
            timing_regressions
                .iter()
                .any(|r| r.what.starts_with("ext_image_copy.request_to_ready")),
            "{timing_regressions:?}"
        );
        // The whole capture's length has one value and is never a regression.
        assert!(
            !timing_regressions
                .iter()
                .any(|r| r.what.starts_with("capture.window"))
        );

        // A policy that asks for more values than there are finds none.
        let strict = compare(
            &named("a", BEFORE),
            &named("b", AFTER),
            TimingPolicy {
                threshold_percent: 25.0,
                min_count: 9,
            },
        );
        assert!(strict.regressions_of(RegressionClass::Timing).is_empty());
        assert!(!strict.compared_anything(RegressionClass::Timing));
        assert!(changed.compared_anything(RegressionClass::Timing));
    }

    #[test]
    fn regressions_are_classed_and_improvements_are_not_regressions() {
        let changed = compared(BEFORE, AFTER);
        let of = |class| -> Vec<String> {
            changed
                .regressions_of(class)
                .into_iter()
                .map(|r| r.what.clone())
                .collect()
        };
        let interfaces = of(RegressionClass::Interfaces);
        assert!(
            interfaces
                .iter()
                .any(|w| w.contains("zwlr_virtual_pointer_manager_v1"))
        );
        assert!(
            interfaces
                .iter()
                .any(|w| w.contains("zwlr_layer_shell_v1 went from version 4 to version 3"))
        );
        // A version that went up and an interface that came are differences
        // and nothing more.
        assert!(!interfaces.iter().any(|w| w.contains("ScreenCast")));
        assert!(!interfaces.iter().any(|w| w.contains("wp_color_manager_v1")));

        let health = of(RegressionClass::Health);
        assert!(
            health
                .iter()
                .any(|w| w.starts_with("route wlr_virtual_input of input: present in")),
            "{health:?}"
        );
        let coverage = of(RegressionClass::Coverage);
        assert!(
            coverage
                .iter()
                .any(|w| w.starts_with("pipewire-profiler") && w.ends_with("was not available")),
            "{coverage:?}"
        );
        let findings = of(RegressionClass::Findings);
        assert!(findings.iter().any(|w| w.starts_with("ENV-001 (notice)")));

        // The other way round the same differences are improvements.
        let reversed = compared(AFTER, BEFORE);
        assert!(reversed.regressions_of(RegressionClass::Timing).is_empty());
        assert!(
            !reversed
                .regressions_of(RegressionClass::Interfaces)
                .iter()
                .any(|r| r.what.contains("zwlr_virtual_pointer_manager_v1"))
        );
        assert_eq!(reversed.findings.lost.len(), changed.findings.gained.len());
    }

    #[test]
    fn two_machines_are_said_and_their_figures_are_still_set_side_by_side() {
        let desktops = compared(GNOME, KDE);
        assert_eq!(desktops.clocks, ClockRelation::TwoMachines);
        assert!(desktops.clocks_statement.contains("two machines"));
        assert!(
            desktops
                .timing
                .iter()
                .all(|r| r.across == ClockRelation::TwoMachines)
        );
        let window = timing(&desktops, "capture.window");
        assert!(window.median_difference_ns.is_some());
        let text = to_text(&desktops);
        assert!(text.contains("every figure is from two machines"));
        assert!(
            text.contains("GNOME Shell") || text.contains("gnome"),
            "{text}"
        );
    }

    #[test]
    fn a_side_that_did_not_look_leaves_its_section_not_compared() {
        // The capture without a Wayland session has no registry.
        let lopsided = compared(SWAY, NO_WAYLAND);
        let globals = &lopsided.advertised[0];
        assert!(globals.baseline_looked && !globals.candidate_looked);
        assert!(
            globals
                .rows
                .iter()
                .all(|r| r.change == OfferChange::NotCompared)
        );
        // Nothing is called missing on the side that did not look.
        assert!(
            !lopsided
                .regressions_of(RegressionClass::Interfaces)
                .iter()
                .any(|r| r.what.starts_with("Wayland globals"))
        );
        assert!(to_text(&lopsided).contains(
            "not compared: In the candidate the `wayland-registry` dissector did not run"
        ));
        // What stopped being examined is coverage, and is said as that.
        assert!(
            !lopsided
                .regressions_of(RegressionClass::Coverage)
                .is_empty()
        );
    }

    /// The KDE fixture as it reads before anything has called the portal:
    /// The name has no owner, the bus lists it as activatable, and so no
    /// interface and no property of the portal was read.
    fn kde_with_the_portal_idle() -> (String, Capture) {
        let (name, mut capture) = named("candidate.json", KDE);
        capture.records.retain(|r| {
            r.mechanism_id != PORTAL || !matches!(r.member.as_str(), "interface" | "properties")
        });
        let frontend = capture
            .records
            .iter_mut()
            .find(|r| r.mechanism_id == PORTAL && r.member == "frontend")
            .unwrap();
        frontend.payload = Native::Map(vec![
            (
                "bus_name".to_owned(),
                Native::Str("org.freedesktop.portal.Desktop".to_owned()),
            ),
            ("has_owner".to_owned(), Native::Bool(false)),
            ("owner".to_owned(), Native::Null),
            ("activatable".to_owned(), Native::Bool(true)),
        ]);
        (name, capture)
    }

    #[test]
    fn a_portal_that_went_from_running_to_idle_is_coverage_and_no_health_regression() {
        let running = named("baseline.json", KDE);
        let idle = kde_with_the_portal_idle();
        let changed = compare(&running, &idle, TimingPolicy::default());

        // The portal and each route through it: Present where it ran, not
        // examined where nobody had started it.
        let rows: Vec<&StateRow> = changed
            .health
            .iter()
            .filter(|row| {
                (row.function == "portal" && row.route.is_none())
                    || matches!(
                        row.route,
                        Some(
                            "screen_cast_portal"
                                | "libei_portal"
                                | "input_capture_portal"
                                | "portal_clipboard"
                        )
                    )
            })
            .collect();
        assert_eq!(rows.len(), 5);
        for row in &rows {
            assert_eq!(row.candidate, State::NotExamined, "{}", row.name);
            assert_eq!(row.change, StateChange::LostCoverage, "{}", row.name);
        }
        assert!(
            changed.regressions_of(RegressionClass::Health).is_empty(),
            "{:?}",
            changed.regressions_of(RegressionClass::Health)
        );
        let coverage = changed.regressions_of(RegressionClass::Coverage);
        assert!(
            coverage.iter().any(|r| r.what
                == "function portal: present in the baseline, not examined in \
                                the candidate"),
            "{coverage:?}"
        );

        // The statement that the portal was idle is of level info, so it is
        // gained and is no regression of the findings class.
        assert!(changed.findings.gained.iter().any(|f| f.id == "PORTAL-008"));
        assert!(
            !changed
                .regressions_of(RegressionClass::Findings)
                .iter()
                .any(|r| r.what.starts_with("PORTAL-"))
        );

        // No interface of a portal that was not asked is called missing.
        let portal = &changed.advertised[1];
        assert!(portal.baseline_looked && !portal.candidate_looked);
        assert!(
            portal
                .rows
                .iter()
                .all(|r| r.change == OfferChange::NotCompared)
        );
        assert!(
            changed
                .regressions_of(RegressionClass::Interfaces)
                .is_empty()
        );
        let said = to_text(&changed);
        assert!(
            said.contains(
                "not compared: In the candidate the portal was not running, so the interfaces \
                 it would export were not read"
            ),
            "{said}"
        );
        assert!(!said.contains("->  absent"), "{said}");

        // The other way round the same rows are coverage gained.
        let reversed = compare(&idle, &running, TimingPolicy::default());
        assert!(
            reversed.regressions.is_empty(),
            "{:?}",
            reversed.regressions
        );
        assert!(reversed.findings.lost.iter().any(|f| f.id == "PORTAL-008"));
    }

    #[test]
    fn time_a_person_took_is_shown_and_never_compared() {
        let casts = compared(GNOME_CAST, KDE_CAST);
        let waited: Vec<&TimingRow> = casts
            .timing
            .iter()
            .filter(|r| {
                r.not_compared
                    .as_deref()
                    .is_some_and(|why| why.contains("a person"))
            })
            .collect();
        assert!(!waited.is_empty());
        for row in waited {
            assert!(row.baseline.is_some() && row.candidate.is_some());
            assert_eq!(row.median_difference_ns, None);
        }
        // What each capture's own report refused is carried over, with which.
        assert!(
            casts
                .timing_refused
                .iter()
                .any(|r| r.capture == "both" && r.reason.contains("two clocks"))
        );
    }

    #[test]
    fn figures_on_two_clocks_are_not_compared() {
        let line = |clock| DurationLine {
            name: "x".to_owned(),
            count: 30,
            min_ns: 1,
            median_ns: 10,
            p95_ns: 20,
            p99_ns: 30,
            max_ns: 40,
            jitter_ns: 1.0,
            clock,
            basis: Basis::Measured,
            waits_for_person: false,
            about: "test",
            one_clock: None,
            rests_on: None,
            left_out: None,
        };
        let checked = |clock_id| DurationLine {
            one_clock: Some(crate::timing::OneClock { clock_id }),
            ..line(ClockSource::KernelMonotonic)
        };
        let both = timing_row(
            "x",
            Some(&checked(1)),
            Some(&checked(1)),
            ClockRelation::OneMachineOneBoot,
        )
        .unwrap();
        assert_eq!(both.not_compared, None);
        assert_eq!(both.one_clock.unwrap().clock_id, 1);
        let one_side = timing_row(
            "x",
            Some(&checked(1)),
            Some(&line(ClockSource::KernelMonotonic)),
            ClockRelation::OneMachineOneBoot,
        )
        .unwrap();
        assert!(one_side.not_compared.unwrap().contains("by a check"));
        let apart = timing_row(
            "x",
            Some(&line(ClockSource::InstrumentArrival)),
            Some(&line(ClockSource::CompositorMonotonic)),
            ClockRelation::OneMachineOneBoot,
        )
        .unwrap();
        assert!(apart.not_compared.unwrap().contains("two clocks"));
        assert_eq!(apart.median_difference_ns, None);

        let together = timing_row(
            "x",
            Some(&line(ClockSource::InstrumentArrival)),
            Some(&line(ClockSource::InstrumentArrival)),
            ClockRelation::TwoMachines,
        )
        .unwrap();
        assert_eq!(together.median_difference_ns, Some(0));
        // Thirty values reach the 95th percentile's gate and not the 99th's.
        assert_eq!(together.p95_difference_ns, Some(0));
        assert_eq!(together.p99_difference_ns, None);
    }

    #[test]
    fn a_missing_identifier_leaves_the_relation_not_known() {
        let mut a = capture::parse(SWAY, "a").unwrap();
        let b = capture::parse(SWAY, "b").unwrap();
        a.clock.boot_id = None;
        assert_eq!(ClockRelation::between(&a, &b), ClockRelation::NotKnown);
        a.clock.machine_id = None;
        assert_eq!(ClockRelation::between(&a, &b), ClockRelation::NotKnown);
    }

    #[test]
    fn every_class_has_a_key_that_reads_back() {
        for class in RegressionClass::ALL {
            assert_eq!(RegressionClass::of_key(class.key()), Some(class));
        }
        assert_eq!(RegressionClass::of_key("everything"), None);
    }
    const VIRTUAL: &str = include_str!("../../tests/fixtures/captures/gnome-virtual-monitor.json");
    const VIRTUAL_RESTORED: &str =
        include_str!("../../tests/fixtures/captures/gnome-virtual-monitor-restored.json");

    #[test]
    fn a_start_through_the_dialog_and_one_with_a_token_are_set_side_by_side() {
        let comparison = compared(VIRTUAL, VIRTUAL_RESTORED);
        assert_eq!(comparison.portal_start.len(), 1);
        let row = &comparison.portal_start[0];
        assert_eq!(row.session, "portal_screencast.open");
        assert_eq!(
            row.baseline_with_dialog.as_ref().map(|f| f.median_ns),
            Some(6_240_000_000)
        );
        assert!(row.baseline_with_token.is_none());
        assert!(row.candidate_with_dialog.is_none());
        assert_eq!(
            row.candidate_with_token.as_ref().map(|f| f.median_ns),
            Some(212_000_000)
        );
        // One is a person's time, so nothing is subtracted across the two.
        assert_eq!(row.with_token_median_difference_ns, None);
        let said = to_text(&comparison);
        assert!(
            said.contains("Start of a portal session, with the dialog and with a restore token:"),
            "{said}"
        );
        assert!(said.contains("no difference is taken between"), "{said}");
        // The plain timing rows hold each figure on the one side that has it.
        let dialog = timing(&comparison, "portal_screencast.open.start");
        assert!(dialog.baseline.is_some() && dialog.candidate.is_none());
        let token = timing(&comparison, "portal_screencast.open.start_with_token");
        assert!(token.baseline.is_none() && token.candidate.is_some());

        // Two runs with a token are compared as two lengths the stack took.
        let both = compared(VIRTUAL_RESTORED, VIRTUAL_RESTORED);
        assert_eq!(
            both.portal_start[0].with_token_median_difference_ns,
            Some(0)
        );
        // Two captures that sent no token have no such section.
        let neither = compared(VIRTUAL, VIRTUAL);
        assert!(neither.portal_start.is_empty());
        assert!(!to_text(&neither).contains("with a restore token"));
    }
}
