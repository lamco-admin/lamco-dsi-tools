//! The intervals between successive stamps, and the ones that stand out.
//!
//! Driver cycles and captured frames are both a series of times on one clock.
//! This turns such a series into the distribution of its intervals and a list
//! of gaps. A gap is defined, not judged: an interval longer than three times
//! the median. Whether a gap is a fault is for the reader.

use serde::Serialize;

use crate::timing::{Distribution, MeasuredDuration, Stamp};

/// An interval this many times the median or longer is listed as a gap.
const GAP_FACTOR: u64 = 3;

/// One interval that stands out from the rest of its series.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct Gap {
    /// The item the long interval followed, counted from zero.
    pub after_index: usize,
    /// From the first stamp of the series to the start of the interval.
    pub offset_ns: u64,
    pub interval_ns: u64,
    pub times_median: f64,
}

/// The intervals of one series of stamps.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct IntervalSeries {
    /// Absent when the series has fewer than two stamps.
    pub distribution: Option<Distribution>,
    /// Three times the median interval. Absent when there was no interval, in
    /// which case gaps were not looked for.
    pub gap_threshold_ns: Option<u64>,
    pub gaps: Vec<Gap>,
}

impl IntervalSeries {
    pub(crate) fn median_ns(&self) -> Option<u64> {
        self.distribution.as_ref().map(|d| d.median_ns)
    }

    /// One second divided by the median interval: how many items a second the
    /// series amounts to. An estimate, since it is derived from the median and
    /// not counted.
    pub(crate) fn estimated_rate_hz(&self) -> Option<f64> {
        self.median_ns()
            .filter(|median| *median > 0)
            .map(|median| 1e9 / median as f64)
    }
}

/// Each interval between one stamp and the next, in the order given, kept as
/// the two stamps it lies between.
pub(crate) fn successive(stamps: &[&Stamp]) -> Vec<MeasuredDuration> {
    stamps
        .windows(2)
        .map(|pair| MeasuredDuration::between(pair[0].clone(), pair[1].clone()))
        .collect()
}

/// As [`successive`], for a series in which some items have no stamp that
/// may be used: An interval is taken only between two neighbors that both
/// have one, so no interval reaches across an item that was left out.
pub(crate) fn successive_kept(stamps: &[Option<&Stamp>]) -> Vec<MeasuredDuration> {
    stamps
        .windows(2)
        .filter_map(|pair| {
            Some(MeasuredDuration::between(
                pair[0]?.clone(),
                pair[1]?.clone(),
            ))
        })
        .collect()
}

/// The intervals between successive stamps, in the order given. The stamps
/// have to be on one clock; a pair that is not, or that runs backwards, has no
/// length and is left out of the distribution and counted there.
pub(crate) fn between_successive(stamps: &[&Stamp]) -> IntervalSeries {
    let kept: Vec<Option<&Stamp>> = stamps.iter().copied().map(Some).collect();
    between_successive_kept(&kept)
}

/// As [`between_successive`], for a series in which some items have no
/// stamp that may be used. An interval is taken only between two neighbors
/// that both have one, and a gap's `after_index` counts every item.
pub(crate) fn between_successive_kept(stamps: &[Option<&Stamp>]) -> IntervalSeries {
    let intervals: Vec<(usize, MeasuredDuration)> = stamps
        .windows(2)
        .enumerate()
        .filter_map(|(index, pair)| {
            Some((
                index,
                MeasuredDuration::between(pair[0]?.clone(), pair[1]?.clone()),
            ))
        })
        .collect();
    let spans: Vec<MeasuredDuration> = intervals.iter().map(|(_, span)| span.clone()).collect();
    let distribution = Distribution::of_durations(&spans);
    let median_ns = distribution.as_ref().map(|d| d.median_ns);
    let gap_threshold_ns = median_ns.map(|median| median.saturating_mul(GAP_FACTOR));
    let first_ns = stamps.iter().flatten().next().map_or(0, |s| s.value_ns);

    let gaps = match (median_ns, gap_threshold_ns) {
        (Some(median), Some(threshold)) if median > 0 => intervals
            .iter()
            .filter_map(|(index, interval)| {
                let interval_ns = interval.elapsed_ns().filter(|ns| *ns > threshold)?;
                Some(Gap {
                    after_index: *index,
                    offset_ns: interval.start.value_ns.saturating_sub(first_ns),
                    interval_ns,
                    times_median: interval_ns as f64 / median as f64,
                })
            })
            .collect(),
        _ => Vec::new(),
    };

    IntervalSeries {
        distribution,
        gap_threshold_ns,
        gaps,
    }
}

/// A series as text: its distribution in milliseconds, then its gaps. `what`
/// names the items ("driver signals", "ready events").
pub(crate) fn print(series: &IntervalSeries, what: &str) {
    let ms = |ns: u64| ns as f64 / 1e6;
    match &series.distribution {
        None => println!("Interval between {what}: not computed (fewer than two)"),
        Some(d) => {
            println!("Interval between {what} ({} intervals):", d.count);
            println!(
                "  min {:.3} ms  median {:.3} ms  p95 {:.3} ms  p99 {:.3} ms  max {:.3} ms",
                ms(d.min_ns),
                ms(d.median_ns),
                ms(d.p95_ns),
                ms(d.p99_ns),
                ms(d.max_ns)
            );
            println!("  jitter (standard deviation): {:.3} ms", d.jitter_ns / 1e6);
        }
    }
    match series.gap_threshold_ns {
        None => println!("Gaps: not looked for (there was no interval to compare)"),
        Some(threshold) if series.gaps.is_empty() => println!(
            "Gaps: none (no interval was longer than {:.3} ms, three times the median)",
            ms(threshold)
        ),
        Some(threshold) => {
            println!(
                "Gaps (intervals longer than {:.3} ms, three times the median): {}",
                ms(threshold),
                series.gaps.len()
            );
            for gap in &series.gaps {
                println!(
                    "  after item {} at +{:.1} ms: {:.3} ms ({:.1} times the median)",
                    gap.after_index,
                    ms(gap.offset_ns),
                    ms(gap.interval_ns),
                    gap.times_median
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timing::ClockSource;

    fn stamps(clock: ClockSource, values_ns: &[u64]) -> Vec<Stamp> {
        values_ns
            .iter()
            .map(|&value_ns| Stamp {
                clock,
                value_ns,
                role: "ready".to_owned(),
            })
            .collect()
    }

    fn series(values_ns: &[u64]) -> IntervalSeries {
        let owned = stamps(ClockSource::InstrumentArrival, values_ns);
        between_successive(&owned.iter().collect::<Vec<_>>())
    }

    #[test]
    fn evenly_spaced_stamps_have_one_interval_and_no_gap() {
        let s = series(&[1_000, 11_000, 21_000, 31_000]);
        let d = s.distribution.as_ref().unwrap();
        assert_eq!(
            (d.count, d.min_ns, d.median_ns, d.max_ns),
            (3, 10_000, 10_000, 10_000)
        );
        assert_eq!(s.gap_threshold_ns, Some(30_000));
        assert_eq!(s.gaps, []);
        assert!((s.estimated_rate_hz().unwrap() - 100_000.0).abs() < 1e-6);
    }

    #[test]
    fn a_long_interval_is_a_gap_with_its_place_offset_and_size() {
        let s = series(&[1, 10_001, 20_001, 70_001, 80_001, 90_001]);
        assert_eq!(
            s.gaps,
            [Gap {
                after_index: 2,
                offset_ns: 20_000,
                interval_ns: 50_000,
                times_median: 5.0,
            }]
        );
    }

    #[test]
    fn an_interval_of_exactly_three_medians_is_not_a_gap() {
        let s = series(&[0, 10, 20, 50, 60, 70]);
        assert_eq!(s.gap_threshold_ns, Some(30));
        assert_eq!(s.gaps, []);
    }

    #[test]
    fn fewer_than_two_stamps_means_gaps_were_not_looked_for() {
        for values in [&[][..], &[5][..]] {
            let s = series(values);
            assert!(s.distribution.is_none());
            assert_eq!(s.gap_threshold_ns, None);
            assert_eq!(s.gaps, []);
            assert_eq!(s.estimated_rate_hz(), None);
        }
    }

    #[test]
    fn no_interval_reaches_across_an_item_left_out() {
        let owned = stamps(ClockSource::CompositorMonotonic, &[0, 10, 20, 30, 40, 50]);
        let kept: Vec<Option<&Stamp>> = owned
            .iter()
            .enumerate()
            .map(|(index, stamp)| (index != 2).then_some(stamp))
            .collect();
        // 0-10, then 30-40 and 40-50: Neither 10-30 nor anything through 20.
        assert_eq!(successive_kept(&kept).len(), 3);
        let s = between_successive_kept(&kept);
        let d = s.distribution.unwrap();
        assert_eq!((d.count, d.min_ns, d.max_ns), (3, 10, 10));
        assert!(
            between_successive_kept(&[None, None])
                .distribution
                .is_none()
        );
    }

    #[test]
    fn stamps_on_two_clocks_give_no_interval() {
        let mut mixed = stamps(ClockSource::InstrumentArrival, &[0, 10]);
        mixed.extend(stamps(ClockSource::CompositorMonotonic, &[20]));
        let s = between_successive(&mixed.iter().collect::<Vec<_>>());
        let d = s.distribution.unwrap();
        assert_eq!(d.count, 1);
        assert_eq!(d.excluded_two_clock, 1);
    }
}
