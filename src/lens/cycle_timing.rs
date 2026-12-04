//! Driver cycle timing, worked out from profiler records.
//!
//! Every figure here is computed from the `signal`, `awake` and `finish`
//! stamps the profiler gave, through [`Distribution`]. The instrument's
//! arrival times are not used: they say when text left a pipe, not when a
//! cycle ran. A figure that is derived from another, and not measured, has
//! "estimated" in its name.

use std::collections::BTreeMap;

use serde::Serialize;

use super::intervals::{self, Gap};
use crate::record::{Native, Record};
use crate::timing::{Distribution, MeasuredDuration, Stamp};

const DRIVER_MEMBER: &str = "profiler.driver";
const FOLLOWER_MEMBER: &str = "profiler.follower";

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct NodeRef {
    pub id: u64,
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct FollowerTiming {
    pub id: u64,
    pub name: Option<String>,
    pub cycles: usize,
    /// From the follower being signaled to it waking.
    pub signal_to_awake: Option<Distribution>,
    /// From the follower waking to it finishing its work.
    pub awake_to_finish: Option<Distribution>,
    /// The profiler's own counter, as of the follower's last cycle.
    pub xrun_count: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct CycleTiming {
    /// The driver the figures are for: the one with the most cycles.
    pub driver: Option<NodeRef>,
    pub cycles: usize,
    /// The profiler's own counter, as of the driver's last cycle.
    pub xrun_count: Option<u64>,
    /// The time from one driver signal to the next.
    pub signal_interval: Option<Distribution>,
    /// One second divided by the median interval. An estimate, and a cycle
    /// rate of the graph: it is not a measured frame rate.
    pub estimated_cycles_per_second: Option<f64>,
    /// Three times the median interval. Absent when there was no interval.
    pub gap_threshold_ns: Option<u64>,
    pub gaps: Vec<Gap>,
    /// The follower with the most cycles.
    pub follower: Option<FollowerTiming>,
}

/// The records of the node that appears most often under `member`.
fn busiest<'a>(records: &'a [Record], member: &str) -> Option<(u64, Vec<&'a Record>)> {
    let mut by_id: BTreeMap<u64, Vec<&Record>> = BTreeMap::new();
    for record in records.iter().filter(|r| r.member == member) {
        if let Some(id) = record.field("id").and_then(Native::as_u64) {
            by_id.entry(id).or_default().push(record);
        }
    }
    // The lowest id wins a tie, so the choice does not depend on map order.
    by_id
        .into_iter()
        .max_by(|a, b| a.1.len().cmp(&b.1.len()).then(b.0.cmp(&a.0)))
}

fn name_of(records: &[&Record]) -> Option<String> {
    records
        .first()
        .and_then(|r| r.field("name"))
        .and_then(Native::as_str)
        .map(str::to_owned)
}

fn last_xrun_count(records: &[&Record]) -> Option<u64> {
    records
        .last()
        .and_then(|r| r.field("xrun_count"))
        .and_then(Native::as_u64)
}

/// The distribution of the time between two stamps of the same record.
fn within_record(records: &[&Record], from: &str, to: &str) -> Option<Distribution> {
    Distribution::of_durations(&spans_within(records, from, to))
}

/// The spans one record holds between two of its own stamps.
fn spans_within(records: &[&Record], from: &str, to: &str) -> Vec<MeasuredDuration> {
    records
        .iter()
        .filter_map(|r| {
            Some(MeasuredDuration::between(
                r.stamp(from)?.clone(),
                r.stamp(to)?.clone(),
            ))
        })
        .collect()
}

/// The durations behind the figures of [`summarize`], for a reader that pools
/// them with another capture's before summarizing.
pub(crate) struct CycleSeries {
    /// From one signal of the busiest driver to its next.
    pub driver_signal_interval: Vec<MeasuredDuration>,
    /// For the busiest follower: from being signaled to waking.
    pub follower_signal_to_awake: Vec<MeasuredDuration>,
    /// For the busiest follower: from waking to finishing.
    pub follower_awake_to_finish: Vec<MeasuredDuration>,
}

/// The cycle series in a set of records.
pub(crate) fn series(records: &[Record]) -> CycleSeries {
    let signals: Vec<&Stamp> = busiest(records, DRIVER_MEMBER)
        .map(|(_, cycles)| cycles.iter().filter_map(|r| r.stamp("signal")).collect())
        .unwrap_or_default();
    let follower = busiest(records, FOLLOWER_MEMBER).map(|(_, cycles)| cycles);
    let follower = follower.as_deref().unwrap_or_default();
    CycleSeries {
        driver_signal_interval: intervals::successive(&signals),
        follower_signal_to_awake: spans_within(follower, "signal", "awake"),
        follower_awake_to_finish: spans_within(follower, "awake", "finish"),
    }
}

/// Summarize the driver cycles in a set of profiler records. Records of any
/// other kind are ignored.
pub(crate) fn summarize(records: &[Record]) -> CycleTiming {
    let follower = busiest(records, FOLLOWER_MEMBER).map(|(id, cycles)| FollowerTiming {
        id,
        name: name_of(&cycles),
        cycles: cycles.len(),
        signal_to_awake: within_record(&cycles, "signal", "awake"),
        awake_to_finish: within_record(&cycles, "awake", "finish"),
        xrun_count: last_xrun_count(&cycles),
    });

    let Some((driver_id, all_cycles)) = busiest(records, DRIVER_MEMBER) else {
        return CycleTiming {
            driver: None,
            cycles: 0,
            xrun_count: None,
            signal_interval: None,
            estimated_cycles_per_second: None,
            gap_threshold_ns: None,
            gaps: Vec::new(),
            follower,
        };
    };
    // A cycle without a signal time did not run and has no place in a series
    // of intervals.
    let signals: Vec<&Stamp> = all_cycles
        .iter()
        .filter_map(|r| r.stamp("signal"))
        .collect();
    let series = intervals::between_successive(&signals);

    CycleTiming {
        driver: Some(NodeRef {
            id: driver_id,
            name: name_of(&all_cycles),
        }),
        cycles: signals.len(),
        xrun_count: last_xrun_count(&all_cycles),
        estimated_cycles_per_second: series.estimated_rate_hz(),
        signal_interval: series.distribution,
        gap_threshold_ns: series.gap_threshold_ns,
        gaps: series.gaps,
        follower,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dissect::capture::pipewire_profiler::entry_record;
    use crate::transport::pipewire::ProfilerEntry;

    fn cycle(kind: &str, id: u64, signal: u64, awake: u64, finish: u64, xruns: u64) -> Record {
        entry_record(&ProfilerEntry {
            arrival_ns: 0,
            object: serde_json::json!({
                "type": kind, "id": id, "name": format!("node-{id}"),
                "signal": signal, "awake": awake, "finish": finish, "xrun_count": xruns,
            }),
        })
    }

    /// Driver cycles at the given signal times.
    fn driver_at(signals_ns: &[u64]) -> Vec<Record> {
        signals_ns
            .iter()
            .map(|&s| cycle("driver", 52, s, s + 10, s + 20, 0))
            .collect()
    }

    #[test]
    fn intervals_come_from_the_signal_stamps_through_the_distribution() {
        // Five cycles 10 ms apart.
        let timing = summarize(&driver_at(&[
            1_000_000_000,
            1_010_000_000,
            1_020_000_000,
            1_030_000_000,
            1_040_000_000,
        ]));
        assert_eq!(timing.cycles, 5);
        assert_eq!(
            timing.driver,
            Some(NodeRef {
                id: 52,
                name: Some("node-52".to_owned())
            })
        );
        let interval = timing.signal_interval.unwrap();
        assert_eq!(interval.count, 4);
        assert_eq!(interval.min_ns, 10_000_000);
        assert_eq!(interval.median_ns, 10_000_000);
        assert_eq!(interval.max_ns, 10_000_000);
        assert!(interval.jitter_ns.abs() < f64::EPSILON);
        assert!((timing.estimated_cycles_per_second.unwrap() - 100.0).abs() < 1e-9);
        assert_eq!(timing.gap_threshold_ns, Some(30_000_000));
        assert_eq!(timing.gaps, []);
    }

    #[test]
    fn an_interval_over_three_medians_is_a_gap_with_its_place_and_size() {
        // 10 ms cycles with one 50 ms hole after the third.
        let timing = summarize(&driver_at(&[
            1, 10_000_001, 20_000_001, 70_000_001, 80_000_001, 90_000_001,
        ]));
        assert_eq!(timing.gaps.len(), 1);
        let gap = &timing.gaps[0];
        assert_eq!(gap.after_index, 2);
        assert_eq!(gap.offset_ns, 20_000_000);
        assert_eq!(gap.interval_ns, 50_000_000);
        assert!((gap.times_median - 5.0).abs() < 1e-9);
    }

    #[test]
    fn the_busiest_driver_and_follower_are_the_ones_summarized() {
        let mut records = driver_at(&[100, 200, 300]);
        records.push(cycle("driver", 7, 150, 160, 170, 0));
        records.push(cycle("follower", 70, 110, 140, 200, 2));
        records.push(cycle("follower", 70, 210, 250, 290, 3));
        records.push(cycle("follower", 71, 110, 120, 130, 0));

        let timing = summarize(&records);
        assert_eq!(timing.driver.as_ref().map(|d| d.id), Some(52));
        assert_eq!(timing.cycles, 3);

        let follower = timing.follower.unwrap();
        assert_eq!(follower.id, 70);
        assert_eq!(follower.cycles, 2);
        assert_eq!(follower.xrun_count, Some(3));
        let wake = follower.signal_to_awake.unwrap();
        assert_eq!((wake.min_ns, wake.max_ns), (30, 40));
        let process = follower.awake_to_finish.unwrap();
        assert_eq!((process.min_ns, process.max_ns), (40, 60));
    }

    #[test]
    fn no_driver_cycle_gives_no_figures_and_no_invented_gaps() {
        let timing = summarize(&[cycle("info", 0, 0, 0, 0, 0)]);
        assert_eq!(timing.cycles, 0);
        assert!(timing.driver.is_none());
        assert!(timing.signal_interval.is_none());
        assert!(timing.estimated_cycles_per_second.is_none());
        assert_eq!(timing.gap_threshold_ns, None);

        // One cycle has no interval, so gaps were not looked for.
        let one = summarize(&driver_at(&[100]));
        assert_eq!(one.cycles, 1);
        assert_eq!(one.gap_threshold_ns, None);
    }

    #[test]
    fn the_estimate_is_named_as_one_in_the_json() {
        let timing = summarize(&driver_at(&[1, 16_666_668, 33_333_335]));
        let json = serde_json::to_value(&timing).unwrap();
        assert!(json.get("estimated_cycles_per_second").is_some());
        assert!(json.get("fps").is_none());
        assert!(json.get("estimated_fps").is_none());
    }
}
