//! Time, as every tool in the toolkit records it.
//!
//! Six things live here. The stamp: One reading of one named clock. The clock
//! identity: Which machine and which boot the instrument's clock belongs to,
//! and which POSIX clock it is, so two captures are only compared when they
//! share both. The measured duration: Two stamps, kept with their clocks,
//! which refuses to produce a number when the clocks differ. The one
//! exception to that refusal ([`OneClock`]): A time the compositor gave on a
//! clock it named by its POSIX id, set against an arrival the instrument
//! stamped with the clock of the same id on the same machine and boot. The
//! distribution: The summary of many
//! durations, because one value says nothing about a path that jitters. The
//! human wait: Time spent waiting for a person, which is kept out of a
//! command's working time.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

/// The clock a timestamp came from.
///
/// Two clocks can share units and still count from different starting points,
/// for example the compositor's `CLOCK_MONOTONIC` in a `presentation_time`
/// event and the instrument's own `CLOCK_MONOTONIC`. They stay distinct here,
/// because fusing them is the measurement error this type exists to prevent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ClockSource {
    ClientMonotonic,
    CompositorMonotonic,
    KernelMonotonic,
    Wall,
    /// The protocol gave no timestamp, so this is when the instrument saw it,
    /// read from the instrument's `CLOCK_MONOTONIC`.
    InstrumentArrival,
    /// CPU time the instrument's own process has used. A length on this clock
    /// is work done, and is not comparable with a length of elapsed time.
    ProcessCpuTime,
    None,
}

/// One timestamp with the clock it was read from.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Stamp {
    pub clock: ClockSource,
    pub value_ns: u64,
    /// What the timestamp means in the protocol's own words ("presentation",
    /// "observed", "start of capture").
    pub role: String,
}

impl ClockSource {
    /// The name the JSON form gives the clock.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::ClientMonotonic => "client_monotonic",
            Self::CompositorMonotonic => "compositor_monotonic",
            Self::KernelMonotonic => "kernel_monotonic",
            Self::Wall => "wall",
            Self::InstrumentArrival => "instrument_arrival",
            Self::ProcessCpuTime => "process_cpu_time",
            Self::None => "none",
        }
    }
}

impl Stamp {
    /// A reading of the instrument's own clock, taken now.
    pub(crate) fn instrument_now(role: &str) -> Self {
        Self {
            clock: ClockSource::InstrumentArrival,
            value_ns: monotonic_now_ns(),
            role: role.to_owned(),
        }
    }
}

/// The clock every `instrument_arrival` stamp is read from: `CLOCK_MONOTONIC`.
const INSTRUMENT_CLOCK: rustix::time::ClockId = rustix::time::ClockId::Monotonic;

/// The POSIX clock id of the instrument's clock, as `clock_gettime` takes it
/// on this system (1 on Linux). It is the number of the very clock
/// [`monotonic_now_ns`] reads, and is what a capture's header records, so
/// that a clock a protocol names by id is compared with it by id.
pub(crate) fn instrument_clock_id() -> u32 {
    INSTRUMENT_CLOCK as u32
}

/// The instrument's clock: `CLOCK_MONOTONIC`, in nanoseconds.
///
/// Every record's arrival time is read here, so arrival times from one boot of
/// one machine share a starting point, whichever tool or dissector wrote them.
pub(crate) fn monotonic_now_ns() -> u64 {
    let now = rustix::time::clock_gettime(INSTRUMENT_CLOCK);
    // CLOCK_MONOTONIC never reads negative, so the conversions cannot fail;
    // zero is the fallback only to keep this function total.
    let secs = u64::try_from(now.tv_sec).unwrap_or(0);
    let nanos = u64::try_from(now.tv_nsec).unwrap_or(0);
    secs.saturating_mul(1_000_000_000).saturating_add(nanos)
}

/// CPU time this process has used since it started, in nanoseconds, or nothing
/// when the kernel's reading does not fit.
pub(crate) fn process_cpu_ns() -> Option<u64> {
    let used = rustix::time::clock_gettime(rustix::time::ClockId::ProcessCPUTime);
    let secs = u64::try_from(used.tv_sec).ok()?;
    let nanos = u64::try_from(used.tv_nsec).ok()?;
    secs.checked_mul(1_000_000_000)?.checked_add(nanos)
}

/// Time a command spent waiting for a person to answer a permission dialog.
///
/// A command's time limit is a limit on its own work. How long somebody takes
/// to read a dialog and click says nothing about the command, so that time is
/// counted here and taken off before the limit is applied.
#[derive(Debug, Default)]
pub(crate) struct HumanWait {
    /// Total of the waits that have ended.
    finished_ns: AtomicU64,
    /// When the wait in progress began, or zero when none is.
    began_ns: AtomicU64,
}

impl HumanWait {
    /// Mark the start of a wait. It ends when the returned guard is dropped,
    /// which also covers a command that is cancelled while waiting.
    pub(crate) fn begin(&self) -> WaitInProgress<'_> {
        self.began_ns.store(monotonic_now_ns(), Ordering::Relaxed);
        WaitInProgress { wait: self }
    }

    pub(crate) fn in_progress(&self) -> bool {
        self.began_ns.load(Ordering::Relaxed) != 0
    }

    /// The time to leave out of a command's working time, as of `now_ns`.
    pub(crate) fn excluded_ns(&self, now_ns: u64) -> u64 {
        let began = self.began_ns.load(Ordering::Relaxed);
        let running = if began == 0 {
            0
        } else {
            now_ns.saturating_sub(began)
        };
        self.finished_ns.load(Ordering::Relaxed) + running
    }
}

/// A wait for a person that has begun and not yet ended.
pub(crate) struct WaitInProgress<'a> {
    wait: &'a HumanWait,
}

impl Drop for WaitInProgress<'_> {
    fn drop(&mut self) {
        let began = self.wait.began_ns.swap(0, Ordering::Relaxed);
        if began != 0 {
            let waited = monotonic_now_ns().saturating_sub(began);
            self.wait.finished_ns.fetch_add(waited, Ordering::Relaxed);
        }
    }
}

const MACHINE_ID_PATH: &str = "/etc/machine-id";
const BOOT_ID_PATH: &str = "/proc/sys/kernel/random/boot_id";

/// Which machine and which boot the instrument's clock belongs to.
///
/// `CLOCK_MONOTONIC` restarts at every boot and is private to one kernel, so
/// stamps from two captures line up only when both identifiers match. A value
/// that could not be read is recorded as absent and is never made up: an
/// invented identifier would let two unrelated captures look comparable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[expect(
    clippy::struct_field_names,
    reason = "the names are the capture header's members, and each of the three is an identifier"
)]
pub(crate) struct ClockIdentity {
    pub machine_id: Option<String>,
    pub boot_id: Option<String>,
    /// The POSIX clock id the instrument's stamps were read from. Absent in
    /// a capture written before the header recorded it, and then nothing
    /// says which clock an arrival is on beyond its name.
    #[serde(default)]
    pub instrument_clock_id: Option<u32>,
}

impl ClockIdentity {
    /// Read both identifiers from this machine.
    pub(crate) fn read() -> Self {
        Self::read_from(Path::new(MACHINE_ID_PATH), Path::new(BOOT_ID_PATH))
    }

    fn read_from(machine_id: &Path, boot_id: &Path) -> Self {
        Self {
            machine_id: read_identifier(machine_id),
            boot_id: read_identifier(boot_id),
            instrument_clock_id: Some(instrument_clock_id()),
        }
    }
}

/// An empty file counts as absent: systemd leaves `/etc/machine-id` empty on an
/// image that has not had its first boot.
fn read_identifier(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// The check that a time the compositor gave and an arrival the instrument
/// stamped are readings of one clock, and the clock id it was made on.
///
/// The one case in which a duration between a `kernel_monotonic` stamp and
/// an `instrument_arrival` stamp is computed (the owner's decision of
/// 2026-11-27, timing rule 2 of the build plan). It holds only when all of
/// this was recorded: The compositor named the clock of its presentation
/// times by POSIX id (`wp_presentation.clock_id`), the header of each capture
/// involved records the id of the clock the instrument stamps with, the ids
/// are the same number, and the captures name one machine and one boot. Ids
/// are compared, never names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct OneClock {
    /// The clock id the compositor named and the instrument stamps with.
    pub clock_id: u32,
}

impl OneClock {
    /// Make the check. `named` is the clock id the compositor gave for the
    /// time, as the record that holds the time has it. `beside` is the
    /// header clock of the capture that holds the time, and `against` that
    /// of the capture that holds the arrival when it is another capture.
    /// The error is the reason the refusal is worded with.
    pub(crate) fn check(
        named: Option<u64>,
        beside: &ClockIdentity,
        against: Option<&ClockIdentity>,
    ) -> Result<Self, String> {
        let Some(named) = named else {
            return Err(
                "The clock id the compositor named for the time (wp_presentation's clock_id \
                 event) is not recorded"
                    .to_owned(),
            );
        };
        for header in std::iter::once(beside).chain(against) {
            let Some(stamps_with) = header.instrument_clock_id else {
                return Err(
                    "A capture's header does not record the id of the clock the instrument \
                     stamps with, as a capture of a build before that was recorded does not"
                        .to_owned(),
                );
            };
            if u64::from(stamps_with) != named {
                return Err(format!(
                    "The compositor named clock id {named} for the time and the instrument \
                     stamps with clock id {stamps_with}"
                ));
            }
        }
        if let Some(against) = against {
            let same =
                |ours: &Option<String>, theirs: &Option<String>| ours.is_some() && ours == theirs;
            if !same(&beside.machine_id, &against.machine_id)
                || !same(&beside.boot_id, &against.boot_id)
            {
                return Err("The two captures do not name one machine and one boot".to_owned());
            }
        }
        u32::try_from(named)
            .map(|clock_id| Self { clock_id })
            .map_err(|_| format!("The compositor named clock id {named}, which is no clock id"))
    }

    /// What a refusal adds when the check did not hold, after its own
    /// sentence.
    pub(crate) fn not_taken(why: &str) -> String {
        format!(". The two are not taken for one clock: {why}")
    }

    /// What a figure computed on this check says it rests on.
    pub(crate) fn basis(self) -> String {
        format!(
            "The compositor named clock id {id} for its presentation times \
             (wp_presentation.clock_id) and the instrument stamps with clock id {id}, on one \
             machine and boot, so the two stamps are readings of one clock",
            id = self.clock_id
        )
    }

    /// The rule a time said to be on `CLOCK_MONOTONIC` is held to before
    /// any figure uses it, in the words every output that applies it uses.
    ///
    /// The check above is of names: Which clock a peer said its times are
    /// on. This rule is of each time. A peer on the same machine sends a time
    /// and the instrument stamps the record that carried it when it arrives,
    /// from `CLOCK_MONOTONIC`, so a time on that clock is never later than
    /// that stamp. A time that is later was read from another clock, whatever
    /// the peer or its protocol named (one sent from the wall clock is about
    /// 1.8e9 seconds, against a stamp of seconds since boot). The rule can
    /// only refuse: A time that passes is not thereby shown to be on the
    /// clock.
    pub(crate) const NOT_AFTER_ARRIVAL: &'static str = "a time on CLOCK_MONOTONIC cannot be later \
         than the instrument's arrival stamp of the record that carried it, which is read from \
         CLOCK_MONOTONIC of the same machine after the time was sent";

    /// Whether a clock named by its id is the one [`Self::NOT_AFTER_ARRIVAL`]
    /// speaks of: The instrument's own, `CLOCK_MONOTONIC`, compared by id.
    pub(crate) fn names_monotonic(named: Option<u64>) -> bool {
        named == Some(u64::from(instrument_clock_id()))
    }

    /// Whether a time said to be on `CLOCK_MONOTONIC` can be on it, by
    /// [`Self::NOT_AFTER_ARRIVAL`]: Not when it is later than the arrival of
    /// the record that carried it.
    pub(crate) fn could_be_monotonic(time_ns: u64, arrival_ns: u64) -> bool {
        time_ns <= arrival_ns
    }

    /// What an output says of the times it left out by the rule.
    pub(crate) fn left_out(count: usize) -> String {
        format!(
            "{count} time(s) left out, since {}",
            Self::NOT_AFTER_ARRIVAL
        )
    }
}

/// A duration, kept as the two stamps it was measured between.
///
/// The length is only computed when both stamps come from the same clock. When
/// they don't, `spans_two_clocks` says so and [`Self::elapsed_ns`] returns
/// nothing, because subtracting across clocks gives a number that looks like a
/// measurement and isn't one. Two stamps under two names that were checked to
/// be readings of one clock ([`Self::on_one_clock`]) do not span two clocks,
/// and the duration keeps the check it rests on.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct MeasuredDuration {
    pub start: Stamp,
    pub end: Stamp,
    pub spans_two_clocks: bool,
    /// How far off the length may be, when that is known. Absent means it was
    /// not estimated, which is different from zero.
    pub uncertainty_ns: Option<u64>,
    /// The check by which two stamps under two clock names are one clock.
    /// Absent for every duration whose stamps carry one name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub one_clock: Option<OneClock>,
}

impl MeasuredDuration {
    pub(crate) fn between(start: Stamp, end: Stamp) -> Self {
        let spans_two_clocks = start.clock != end.clock;
        Self {
            start,
            end,
            spans_two_clocks,
            uncertainty_ns: None,
            one_clock: None,
        }
    }

    /// A duration between a time on the kernel's monotonic clock and an
    /// arrival on the instrument's, in either order, which `check` showed to
    /// be one clock. Stamps on any other pair of clocks are not covered by
    /// the check, and the duration is then what [`Self::between`] makes it.
    pub(crate) fn on_one_clock(start: Stamp, end: Stamp, check: OneClock) -> Self {
        let covered = matches!(
            (start.clock, end.clock),
            (ClockSource::KernelMonotonic, ClockSource::InstrumentArrival)
                | (ClockSource::InstrumentArrival, ClockSource::KernelMonotonic)
        );
        let mut duration = Self::between(start, end);
        if covered {
            duration.spans_two_clocks = false;
            duration.one_clock = Some(check);
        }
        duration
    }

    /// The length in nanoseconds, or nothing when the stamps are on two clocks
    /// or on no clock at all.
    pub(crate) fn elapsed_ns(&self) -> Option<u64> {
        if self.spans_two_clocks || self.start.clock == ClockSource::None {
            return None;
        }
        self.end.value_ns.checked_sub(self.start.value_ns)
    }
}

/// A length of time as a command line gives it: A number with `s`, `m` or
/// `h`, or a bare number of seconds.
pub(crate) fn parse_span(text: &str) -> Result<std::time::Duration, String> {
    let text = text.trim();
    let (digits, unit) = match text.char_indices().find(|(_, c)| !c.is_ascii_digit()) {
        Some((at, _)) => text.split_at(at),
        None => (text, "s"),
    };
    let count: u64 = digits
        .parse()
        .map_err(|_| format!("`{text}` is not a length of time: Give it as 90s, 30m or 2h"))?;
    let seconds = match unit {
        "s" => Some(count),
        "m" => count.checked_mul(60),
        "h" => count.checked_mul(3600),
        "ms" => return Ok(std::time::Duration::from_millis(count)),
        _ => {
            return Err(format!(
                "`{text}` has the unit `{unit}`: The units are ms, s, m and h"
            ));
        }
    };
    seconds
        .map(std::time::Duration::from_secs)
        .ok_or_else(|| format!("`{text}` is too long a time"))
}

/// The summary of a set of durations.
///
/// Percentiles use the nearest-rank method: the p-th percentile is the smallest
/// value with at least p percent of the values at or below it. Jitter is the
/// population standard deviation, the definition the `PipeWire` timing command
/// already reports under that name.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Distribution {
    pub count: usize,
    pub min_ns: u64,
    pub median_ns: u64,
    pub p95_ns: u64,
    pub p99_ns: u64,
    pub max_ns: u64,
    pub jitter_ns: f64,
    /// Durations left out because they span two clocks and so have no length.
    pub excluded_two_clock: usize,
}

impl Distribution {
    /// Summarize the durations that have a length. Nothing comes back when
    /// none of them does, since a distribution of no values has no minimum.
    pub(crate) fn of_durations(durations: &[MeasuredDuration]) -> Option<Self> {
        let lengths: Vec<u64> = durations
            .iter()
            .filter_map(MeasuredDuration::elapsed_ns)
            .collect();
        let mut summary = Self::of_lengths(&lengths)?;
        summary.excluded_two_clock = durations.len() - lengths.len();
        Some(summary)
    }

    pub(crate) fn of_lengths(lengths_ns: &[u64]) -> Option<Self> {
        let mut sorted = lengths_ns.to_vec();
        sorted.sort_unstable();
        let (&min_ns, &max_ns) = (sorted.first()?, sorted.last()?);

        let count = sorted.len();
        let mean = sorted.iter().map(|&v| v as f64).sum::<f64>() / count as f64;
        let variance = sorted
            .iter()
            .map(|&v| (v as f64 - mean).powi(2))
            .sum::<f64>()
            / count as f64;

        Some(Self {
            count,
            min_ns,
            median_ns: nearest_rank(&sorted, 50),
            p95_ns: nearest_rank(&sorted, 95),
            p99_ns: nearest_rank(&sorted, 99),
            max_ns,
            jitter_ns: variance.sqrt(),
            excluded_two_clock: 0,
        })
    }
}

/// Nearest-rank percentile of an ascending, non-empty list.
fn nearest_rank(sorted: &[u64], percent: usize) -> u64 {
    let rank = (sorted.len() * percent).div_ceil(100).max(1);
    sorted[rank - 1]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp(clock: ClockSource, value_ns: u64) -> Stamp {
        Stamp {
            clock,
            value_ns,
            role: "test".to_owned(),
        }
    }

    fn same_clock(start_ns: u64, end_ns: u64) -> MeasuredDuration {
        MeasuredDuration::between(
            stamp(ClockSource::InstrumentArrival, start_ns),
            stamp(ClockSource::InstrumentArrival, end_ns),
        )
    }

    #[test]
    fn distribution_of_a_known_list() {
        // 1..=100 in a scrambled order, so the nearest-rank percentiles are the
        // percent values themselves and sorting is exercised.
        let lengths: Vec<u64> = (1..=100u64).map(|i| (i * 37) % 101).collect();
        let d = Distribution::of_lengths(&lengths).unwrap();

        assert_eq!(d.count, 100);
        assert_eq!(d.min_ns, 1);
        assert_eq!(d.median_ns, 50);
        assert_eq!(d.p95_ns, 95);
        assert_eq!(d.p99_ns, 99);
        assert_eq!(d.max_ns, 100);
        // Population standard deviation of 1..=100 is sqrt((100^2 - 1) / 12).
        assert!((d.jitter_ns - 833.25_f64.sqrt()).abs() < 1e-9);
        assert_eq!(d.excluded_two_clock, 0);
    }

    #[test]
    fn distribution_of_one_value_and_of_none() {
        let d = Distribution::of_lengths(&[7]).unwrap();
        assert_eq!(
            (d.min_ns, d.median_ns, d.p95_ns, d.p99_ns, d.max_ns),
            (7, 7, 7, 7, 7)
        );
        assert!(d.jitter_ns.abs() < f64::EPSILON);

        assert!(Distribution::of_lengths(&[]).is_none());
    }

    #[test]
    fn a_duration_on_one_clock_has_a_length() {
        let d = same_clock(1_000, 4_500);
        assert!(!d.spans_two_clocks);
        assert_eq!(d.elapsed_ns(), Some(3_500));
    }

    #[test]
    fn a_duration_across_two_clocks_is_flagged_and_has_no_length() {
        let d = MeasuredDuration::between(
            stamp(ClockSource::CompositorMonotonic, 1_000),
            stamp(ClockSource::InstrumentArrival, 4_500),
        );
        assert!(d.spans_two_clocks);
        assert_eq!(d.elapsed_ns(), None);

        let json = serde_json::to_value(&d).unwrap();
        assert_eq!(json["spans_two_clocks"], true);
        assert_eq!(json["start"]["clock"], "compositor_monotonic");
        assert_eq!(json["end"]["clock"], "instrument_arrival");
    }

    #[test]
    fn a_distribution_leaves_out_two_clock_durations_and_counts_them() {
        let durations = [
            same_clock(0, 10),
            MeasuredDuration::between(
                stamp(ClockSource::CompositorMonotonic, 0),
                stamp(ClockSource::InstrumentArrival, 1_000_000),
            ),
            same_clock(100, 130),
        ];
        let d = Distribution::of_durations(&durations).unwrap();
        assert_eq!(d.count, 2);
        assert_eq!(d.max_ns, 30);
        assert_eq!(d.excluded_two_clock, 1);
    }

    fn identity(machine: &str, boot: &str, clock_id: Option<u32>) -> ClockIdentity {
        ClockIdentity {
            machine_id: Some(machine.to_owned()),
            boot_id: Some(boot.to_owned()),
            instrument_clock_id: clock_id,
        }
    }

    #[test]
    fn the_instrument_clock_is_clock_monotonic_by_id() {
        // CLOCK_MONOTONIC is 1 in the Linux ABI, which is also the number
        // wp_presentation.clock_id carries for it.
        assert_eq!(instrument_clock_id(), 1);
        assert_eq!(
            ClockIdentity::read().instrument_clock_id,
            Some(instrument_clock_id())
        );
    }

    #[test]
    fn one_clock_holds_only_when_every_id_is_recorded_and_agrees() {
        let here = identity("m", "b", Some(1));
        assert_eq!(
            OneClock::check(Some(1), &here, None),
            Ok(OneClock { clock_id: 1 })
        );
        assert_eq!(
            OneClock::check(Some(1), &here, Some(&here.clone())),
            Ok(OneClock { clock_id: 1 })
        );

        let refused = |named, beside: &ClockIdentity, against: Option<&ClockIdentity>| {
            OneClock::check(named, beside, against).unwrap_err()
        };
        assert!(refused(None, &here, None).contains("is not recorded"));
        // CLOCK_MONOTONIC_RAW is another clock, whatever it is called.
        assert!(refused(Some(4), &here, None).contains("clock id 4"));
        let older = identity("m", "b", None);
        assert!(refused(Some(1), &older, None).contains("does not record the id"));
        assert!(refused(Some(1), &here, Some(&older)).contains("does not record the id"));
        let other_id = identity("m", "b", Some(7));
        assert!(refused(Some(1), &here, Some(&other_id)).contains("stamps with clock id 7"));
        for elsewhere in [
            identity("other", "b", Some(1)),
            identity("m", "later", Some(1)),
        ] {
            assert!(refused(Some(1), &here, Some(&elsewhere)).contains("one machine and one boot"));
        }
        // An identifier that is absent on both sides names no machine.
        let mut unnamed = here.clone();
        unnamed.machine_id = None;
        assert!(
            refused(Some(1), &unnamed, Some(&unnamed.clone())).contains("one machine and one boot")
        );
    }

    #[test]
    fn a_time_on_the_monotonic_clock_is_never_later_than_its_arrival() {
        // A time sent before the record arrived, and one sent in the same
        // nanosecond, can be on the clock.
        assert!(OneClock::could_be_monotonic(72_851_843_000, 72_877_848_414));
        assert!(OneClock::could_be_monotonic(5, 5));
        // cosmic-comp 1.0.0 of 2026-12-04: A frame with no damage carried
        // the wall clock, against an arrival of seconds since boot.
        assert!(!OneClock::could_be_monotonic(
            1_796_406_661_841_460_830,
            90_254_724_569
        ));
        assert!(OneClock::names_monotonic(Some(1)));
        for other in [None, Some(0), Some(4)] {
            assert!(!OneClock::names_monotonic(other), "{other:?}");
        }
        let said = OneClock::left_out(3);
        assert!(said.starts_with("3 time(s) left out"), "{said}");
        assert!(said.contains(OneClock::NOT_AFTER_ARRIVAL), "{said}");
    }

    #[test]
    fn a_checked_duration_has_a_length_and_keeps_its_check() {
        let check = OneClock { clock_id: 1 };
        let d = MeasuredDuration::on_one_clock(
            stamp(ClockSource::KernelMonotonic, 1_000),
            stamp(ClockSource::InstrumentArrival, 4_500),
            check,
        );
        assert!(!d.spans_two_clocks);
        assert_eq!(d.elapsed_ns(), Some(3_500));
        let json = serde_json::to_value(&d).unwrap();
        assert_eq!(json["one_clock"]["clock_id"], 1);
        assert_eq!(json["start"]["clock"], "kernel_monotonic");

        // The check covers the kernel's clock and no other.
        let other = MeasuredDuration::on_one_clock(
            stamp(ClockSource::CompositorMonotonic, 1_000),
            stamp(ClockSource::InstrumentArrival, 4_500),
            check,
        );
        assert!(other.spans_two_clocks);
        assert_eq!(other.one_clock, None);
        assert_eq!(other.elapsed_ns(), None);

        // A duration with no check does not write the member.
        let plain = serde_json::to_value(same_clock(0, 1)).unwrap();
        assert!(plain.get("one_clock").is_none());
    }

    #[test]
    fn a_duration_that_ends_before_it_starts_has_no_length() {
        assert_eq!(same_clock(10, 5).elapsed_ns(), None);
    }

    #[test]
    fn clock_identity_tolerates_a_missing_file() {
        // The kernel's boot identifier is a real, readable file on any Linux
        // test host, and /dev/null reads as an empty one.
        let absent = Path::new("/nonexistent/dsi-tools/machine-id");
        let boot = Path::new(BOOT_ID_PATH);

        let missing_machine = ClockIdentity::read_from(absent, boot);
        assert_eq!(missing_machine.machine_id, None);
        let boot_id = missing_machine.boot_id.as_deref().unwrap();
        assert_ne!(boot_id, "");
        assert_eq!(boot_id, boot_id.trim());

        let neither = ClockIdentity::read_from(Path::new("/dev/null"), absent);
        assert_eq!(neither.machine_id, None);
        assert_eq!(neither.boot_id, None);

        let json = serde_json::to_value(&missing_machine).unwrap();
        assert!(json["machine_id"].is_null());
        assert_eq!(json["boot_id"], boot_id);
    }

    #[test]
    fn a_human_wait_is_counted_while_it_runs_and_after_it_ends() {
        let wait = HumanWait::default();
        assert!(!wait.in_progress());
        assert_eq!(wait.excluded_ns(monotonic_now_ns()), 0);

        let guard = wait.begin();
        assert!(wait.in_progress());
        std::thread::sleep(std::time::Duration::from_millis(20));
        let during = wait.excluded_ns(monotonic_now_ns());
        assert!(during >= 20_000_000, "{during}");

        drop(guard);
        assert!(!wait.in_progress());
        let after = wait.excluded_ns(monotonic_now_ns());
        assert!(after >= during);
        // Once the wait has ended the total stops growing.
        std::thread::sleep(std::time::Duration::from_millis(5));
        assert_eq!(wait.excluded_ns(monotonic_now_ns()), after);
    }

    #[test]
    fn the_instrument_clock_does_not_go_backwards() {
        let first = monotonic_now_ns();
        let second = monotonic_now_ns();
        assert!(first > 0);
        assert!(second >= first);
    }

    #[test]
    fn a_span_is_read_with_its_unit_and_a_bare_number_is_seconds() {
        assert_eq!(
            parse_span("90s").unwrap(),
            std::time::Duration::from_secs(90)
        );
        assert_eq!(
            parse_span("30m").unwrap(),
            std::time::Duration::from_secs(1800)
        );
        assert_eq!(
            parse_span("2h").unwrap(),
            std::time::Duration::from_secs(7200)
        );
        assert_eq!(
            parse_span("45").unwrap(),
            std::time::Duration::from_secs(45)
        );
        assert_eq!(
            parse_span("250ms").unwrap(),
            std::time::Duration::from_millis(250)
        );
        assert!(parse_span("2d").unwrap_err().contains("ms, s, m and h"));
        assert!(parse_span("soon").unwrap_err().contains("not a length"));
        assert!(parse_span("").is_err());
    }
}
