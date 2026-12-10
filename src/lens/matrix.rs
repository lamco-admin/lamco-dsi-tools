//! Several captures side by side: One column for each, and a row for each
//! function, each route, each finding and each timing figure.
//!
//! The matrix is what comparing compositors and versions needs: The same
//! reading of every capture, in one table. Each cell comes from one capture
//! alone, read with the lenses every other command uses. Nothing is computed
//! across columns, so captures of different machines and boots stand beside
//! each other without any stamp of one meeting a stamp of another, and the
//! matrix says which columns share a clock.

use std::fmt::Write;

use serde::Serialize;

use super::compare::P95_NEEDS;
use super::desktop::{self, Desktop};
use super::findings::{self, Severity};
use super::health::{self, HealthSummary, State};
use super::timing_report::{self, DurationLine};
use crate::capture::Capture;
use crate::timing::ClockSource;

/// One capture, as the head of a column.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Column {
    /// The column's number, counted from one.
    pub number: usize,
    pub source: String,
    pub tool: String,
    pub tool_version: String,
    pub timestamp: Option<String>,
    pub desktop: Desktop,
    /// The desktop in one line, or that it is not recorded.
    pub label: String,
    /// Columns with the same number here name one machine and one boot. A
    /// capture that lacks either identifier has a number of its own.
    pub clock_group: usize,
}

/// A function's state, or a route's, in each capture.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct StateRow {
    pub function: &'static str,
    pub route: Option<&'static str>,
    pub name: &'static str,
    pub states: Vec<State>,
}

/// Which captures raise a finding.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct FindingRow {
    pub id: &'static str,
    pub severity: Severity,
    pub title: &'static str,
    pub raised: Vec<bool>,
}

/// One capture's figure under a timing name.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct TimingCell {
    pub count: usize,
    pub median_ns: u64,
    /// Absent below the count at which a 95th percentile is more than the
    /// maximum.
    pub p95_ns: Option<u64>,
    pub max_ns: u64,
    pub clock: ClockSource,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct TimingRow {
    pub name: String,
    /// The clock, when every capture that has the figure has it on the same
    /// one. Absent when they differ, and then the cells are not comparable.
    pub clock: Option<ClockSource>,
    /// The time is a person's, in at least one capture.
    pub waits_for_person: bool,
    /// Absent where a capture has no records for the figure.
    pub cells: Vec<Option<TimingCell>>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct Matrix {
    pub columns: Vec<Column>,
    pub health: Vec<StateRow>,
    pub findings: Vec<FindingRow>,
    pub timing: Vec<TimingRow>,
    /// Whether the figures about the instrument itself are among the rows.
    pub all_timings: bool,
}

/// The figures that are about the instrument's own run and not about the
/// desktop: How long the capture and each dissector took. They are left out
/// of the matrix unless they are asked for.
fn about_the_instrument(name: &str) -> bool {
    name == "capture.window" || name == "instrument.process_cpu" || name.starts_with("dissector.")
}

fn clock_groups(captures: &[(String, Capture)]) -> Vec<usize> {
    let mut known: Vec<(&str, &str)> = Vec::new();
    let mut next_lone = 0;
    let named = captures
        .iter()
        .filter(|(_, c)| c.clock.machine_id.is_some() && c.clock.boot_id.is_some())
        .count();
    captures
        .iter()
        .map(|(_, capture)| {
            let (Some(machine), Some(boot)) = (&capture.clock.machine_id, &capture.clock.boot_id)
            else {
                // A capture that does not name its clock shares one with
                // nothing, so it gets a number no other column has.
                next_lone += 1;
                return named + next_lone;
            };
            let key = (machine.as_str(), boot.as_str());
            let position = known.iter().position(|k| *k == key).unwrap_or_else(|| {
                known.push(key);
                known.len() - 1
            });
            position + 1
        })
        .collect()
}

fn timing_rows(reports: &[Vec<DurationLine>], all_timings: bool) -> Vec<TimingRow> {
    let mut names: Vec<&str> = Vec::new();
    for line in reports.iter().flatten() {
        if (all_timings || !about_the_instrument(&line.name))
            && !names.contains(&line.name.as_str())
        {
            names.push(&line.name);
        }
    }
    names
        .into_iter()
        .map(|name| {
            let lines: Vec<Option<&DurationLine>> = reports
                .iter()
                .map(|report| report.iter().find(|line| line.name == name))
                .collect();
            let mut clocks = lines.iter().flatten().map(|line| line.clock);
            let first = clocks.next();
            TimingRow {
                name: name.to_owned(),
                clock: first.filter(|clock| clocks.all(|other| other == *clock)),
                waits_for_person: lines.iter().flatten().any(|line| line.waits_for_person),
                cells: lines
                    .iter()
                    .map(|line| {
                        line.map(|line| TimingCell {
                            count: line.count,
                            median_ns: line.median_ns,
                            p95_ns: (line.count >= P95_NEEDS).then_some(line.p95_ns),
                            max_ns: line.max_ns,
                            clock: line.clock,
                        })
                    })
                    .collect(),
            }
        })
        .collect()
}

/// The row of a function, a route or an "also looked for" line, found by
/// what it is and added when it is new. A route's row goes under the rows its
/// function already has, and any other row at the end.
fn row_of<'a>(
    rows: &'a mut Vec<StateRow>,
    columns: usize,
    function: &'static str,
    route: Option<&'static str>,
    name: &'static str,
) -> &'a mut StateRow {
    if let Some(at) = rows
        .iter()
        .position(|row| row.function == function && row.route == route)
    {
        return &mut rows[at];
    }
    let at = route
        .and_then(|_| rows.iter().rposition(|row| row.function == function))
        .map_or(rows.len(), |last| last + 1);
    rows.insert(
        at,
        StateRow {
            function,
            route,
            name,
            // A reading that has no such line did not look at it.
            states: vec![State::NotExamined; columns],
        },
    );
    &mut rows[at]
}

/// The health table: One row for each function, each route and each "also
/// looked for" line, with its state in every reading.
///
/// A row is found by the function's key and the route's identifier, which
/// are what stays the same when a label is reworded, and never by the label
/// or by a place in a list. So a route is one row whatever it is called, and
/// two readings that list their routes in another order still meet on it.
/// The label shown is the one of the first reading that has the row, and
/// every reading here is this build's, so that is the label this build
/// gives: A capture's own stored reading, which may be an older build's with
/// older labels, is not read for the matrix.
fn health_rows(summaries: &[HealthSummary]) -> Vec<StateRow> {
    let columns = summaries.len();
    let mut rows = Vec::new();
    for (column, summary) in summaries.iter().enumerate() {
        for function in &summary.functions {
            let key = function.function.key();
            row_of(&mut rows, columns, key, None, function.name).states[column] = function.state;
            for route in &function.routes {
                row_of(&mut rows, columns, key, Some(route.id), route.name).states[column] =
                    route.state;
            }
        }
    }
    let mut also = Vec::new();
    for (column, summary) in summaries.iter().enumerate() {
        for line in &summary.also_looked_for {
            row_of(
                &mut also,
                columns,
                health::ALSO_LOOKED_FOR,
                Some(line.id),
                line.name,
            )
            .states[column] = line.state;
        }
    }
    rows.extend(also);
    rows
}

/// Set the captures side by side. Each comes with the name it is reported
/// under.
pub(crate) fn matrix(captures: &[(String, Capture)], all_timings: bool) -> Matrix {
    let groups = clock_groups(captures);
    let columns = captures
        .iter()
        .zip(&groups)
        .enumerate()
        .map(|(index, ((source, capture), group))| {
            let desktop = Desktop::read(capture);
            Column {
                number: index + 1,
                source: source.clone(),
                tool: capture.tool.clone(),
                tool_version: capture.tool_version.clone(),
                timestamp: capture.timestamp.clone(),
                label: desktop.label().unwrap_or_else(|| desktop::unnamed(capture)),
                desktop,
                clock_group: *group,
            }
        })
        .collect();

    let summaries: Vec<_> = captures
        .iter()
        .map(|(_, capture)| health::interpret(capture))
        .collect();
    let health_rows = health_rows(&summaries);

    let finding_rows = findings::CATALOG
        .iter()
        .map(|kind| FindingRow {
            id: kind.id,
            severity: kind.severity,
            title: kind.title,
            raised: summaries
                .iter()
                .map(|s| s.findings.iter().any(|f| f.id == kind.id))
                .collect(),
        })
        .filter(|row| row.raised.contains(&true))
        .collect();

    // Each capture is timed by itself, and one capture is always its own
    // clock, so no report is refused.
    let reports: Vec<Vec<DurationLine>> = captures
        .iter()
        .map(|one| {
            timing_report::report(std::slice::from_ref(one))
                .map(|report| report.durations)
                .unwrap_or_default()
        })
        .collect();

    Matrix {
        columns,
        health: health_rows,
        findings: finding_rows,
        timing: timing_rows(&reports, all_timings),
        all_timings,
    }
}

// ── Text and Markdown ───────────────────────────────────────────────────────

fn timing_cell_text(cell: Option<&TimingCell>) -> String {
    cell.map_or_else(
        || "-".to_owned(),
        |cell| {
            format!(
                "{} (n={})",
                timing_report::readable(cell.median_ns as f64),
                cell.count
            )
        },
    )
}

fn timing_name(row: &TimingRow) -> String {
    let mut name = row.name.clone();
    if row.clock.is_none() {
        name.push_str(" [clocks differ]");
    }
    if row.waits_for_person {
        name.push_str(" [a person's time]");
    }
    name
}

fn state_name(row: &StateRow) -> String {
    if row.function == health::ALSO_LOOKED_FOR {
        format!("also looked for: {}", row.name)
    } else if row.route.is_some() {
        format!("  route: {}", row.name)
    } else {
        row.name.to_owned()
    }
}

/// The rows of every table as text: A label and one cell per column.
struct Tables {
    health: Vec<(String, Vec<String>)>,
    findings: Vec<(String, Vec<String>)>,
    timing: Vec<(String, Vec<String>)>,
}

fn tables(matrix: &Matrix) -> Tables {
    Tables {
        health: matrix
            .health
            .iter()
            .map(|row| {
                (
                    state_name(row),
                    row.states.iter().map(|s| s.label().to_owned()).collect(),
                )
            })
            .collect(),
        findings: matrix
            .findings
            .iter()
            .map(|row| {
                (
                    format!("{} {}", row.id, row.title),
                    row.raised
                        .iter()
                        .map(|raised| if *raised { "raised" } else { "-" }.to_owned())
                        .collect(),
                )
            })
            .collect(),
        timing: matrix
            .timing
            .iter()
            .map(|row| {
                (
                    timing_name(row),
                    row.cells
                        .iter()
                        .map(|c| timing_cell_text(c.as_ref()))
                        .collect(),
                )
            })
            .collect(),
    }
}

const NOTES: [&str; 3] = [
    "Each cell is read from its own capture. Nothing is computed across columns, and a timing \
     figure is a length measured inside one capture.",
    "Columns with the same clock number name one machine and one boot. Figures of columns with \
     different numbers come from different machines or boots.",
    "A timing cell is the median with the number of values under it. \"-\" means the capture has \
     no records for the figure, which is not a zero.",
];

fn write_table(
    out: &mut String,
    title: &str,
    head: &str,
    rows: &[(String, Vec<String>)],
    n: usize,
) {
    let label_width = rows
        .iter()
        .map(|(label, _)| label.chars().count())
        .max()
        .unwrap_or(0)
        .max(head.len());
    let widths: Vec<usize> = (0..n)
        .map(|column| {
            rows.iter()
                .map(|(_, cells)| cells[column].chars().count())
                .max()
                .unwrap_or(0)
                .max(3)
        })
        .collect();
    let _ = writeln!(out, "\n{title}");
    if rows.is_empty() {
        out.push_str("  (none)\n");
        return;
    }
    let _ = write!(out, "  {head:<label_width$}");
    for (column, width) in widths.iter().enumerate() {
        let _ = write!(out, "  {:<width$}", format!("[{}]", column + 1));
    }
    let trimmed = out.trim_end_matches(' ').len();
    out.truncate(trimmed);
    out.push('\n');
    for (label, cells) in rows {
        let _ = write!(out, "  {label:<label_width$}");
        for (cell, width) in cells.iter().zip(&widths) {
            let _ = write!(out, "  {cell:<width$}");
        }
        // The last cell is padded like the others, which a reader does not
        // need at the end of a line.
        let trimmed = out.trim_end_matches(' ').len();
        out.truncate(trimmed);
        out.push('\n');
    }
}

fn column_line(column: &Column) -> String {
    format!(
        "[{}] {}: {}; {} {}; closed {}; clock {}",
        column.number,
        column.source,
        column.label,
        column.tool,
        column.tool_version,
        column
            .timestamp
            .as_deref()
            .unwrap_or("at a time not recorded"),
        column.clock_group
    )
}

fn timing_title(matrix: &Matrix) -> &'static str {
    if matrix.all_timings {
        "Timing (median and count), every figure"
    } else {
        "Timing (median and count), without the figures about the instrument's own run"
    }
}

/// The matrix as text for a person.
pub(crate) fn to_text(matrix: &Matrix) -> String {
    let mut out = String::with_capacity(4096);
    out.push_str("Columns:\n");
    for column in &matrix.columns {
        let _ = writeln!(out, "  {}", column_line(column));
    }
    let tables = tables(matrix);
    let n = matrix.columns.len();
    write_table(&mut out, "Health", "function or route", &tables.health, n);
    write_table(&mut out, "Findings", "finding", &tables.findings, n);
    write_table(&mut out, timing_title(matrix), "figure", &tables.timing, n);
    out.push('\n');
    for note in NOTES {
        let _ = writeln!(out, "{note}");
    }
    out
}

/// A cell of a Markdown table: A bar would end the cell.
fn markdown_cell(text: &str) -> String {
    text.trim_start().replace('|', "\\|")
}

fn write_markdown_table(
    out: &mut String,
    title: &str,
    head: &str,
    rows: &[(String, Vec<String>)],
    n: usize,
) {
    let _ = writeln!(out, "\n## {title}\n");
    if rows.is_empty() {
        out.push_str("None.\n");
        return;
    }
    let _ = write!(out, "| {head} |");
    for column in 1..=n {
        let _ = write!(out, " [{column}] |");
    }
    out.push_str("\n|---|");
    out.push_str(&"---|".repeat(n));
    out.push('\n');
    for (label, cells) in rows {
        // A route is told from its function by a mark, since Markdown drops
        // the indentation.
        let label = if label.starts_with("  ") {
            format!("↳ {}", markdown_cell(label))
        } else {
            markdown_cell(label)
        };
        let _ = write!(out, "| {label} |");
        for cell in cells {
            let _ = write!(out, " {} |", markdown_cell(cell));
        }
        out.push('\n');
    }
}

/// The matrix as a Markdown document.
pub(crate) fn to_markdown(matrix: &Matrix) -> String {
    let mut out = String::with_capacity(4096);
    out.push_str("# Capture matrix\n\n");
    for column in &matrix.columns {
        let _ = writeln!(out, "- {}", markdown_cell(&column_line(column)));
    }
    let tables = tables(matrix);
    let n = matrix.columns.len();
    write_markdown_table(&mut out, "Health", "Function or route", &tables.health, n);
    write_markdown_table(&mut out, "Findings", "Finding", &tables.findings, n);
    write_markdown_table(&mut out, timing_title(matrix), "Figure", &tables.timing, n);
    out.push('\n');
    for note in NOTES {
        let _ = writeln!(out, "{note}\n");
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
    const BEFORE: &str = include_str!("../../tests/fixtures/captures/pair-sway-before.json");
    const NO_WAYLAND: &str = include_str!("../../tests/fixtures/captures/no-wayland.json");

    fn named(texts: &[(&str, &str)]) -> Vec<(String, Capture)> {
        texts
            .iter()
            .map(|(name, text)| ((*name).to_owned(), capture::parse(text, name).unwrap()))
            .collect()
    }

    #[test]
    fn frames_of_two_kinds_of_buffer_are_two_rows() {
        const SHM: &str = include_str!("../../tests/fixtures/captures/cosmic-window-capture.json");
        const DMABUF: &str =
            include_str!("../../tests/fixtures/captures/cosmic-capture-dmabuf.json");
        let both = matrix(&named(&[("shm.json", SHM), ("dmabuf.json", DMABUF)]), false);
        let row = |name: &str| {
            both.timing
                .iter()
                .find(|row| row.name == name)
                .unwrap_or_else(|| panic!("no row {name}"))
        };
        let shm = row("ext_image_copy.request_to_ready");
        assert!(shm.cells[0].is_some() && shm.cells[1].is_none());
        let dmabuf = row("ext_image_copy.dmabuf.request_to_ready");
        assert!(dmabuf.cells[0].is_none() && dmabuf.cells[1].is_some());
    }

    fn three() -> Matrix {
        matrix(
            &named(&[
                ("sway.json", SWAY),
                ("gnome.json", GNOME),
                ("kde.json", KDE),
            ]),
            false,
        )
    }

    #[test]
    fn each_capture_is_a_column_named_after_its_desktop() {
        let matrix = three();
        assert_eq!(matrix.columns.len(), 3);
        assert_eq!(matrix.columns[0].label, "Sway (sway version 1.11)");
        assert_eq!(
            matrix.columns.iter().map(|c| c.number).collect::<Vec<_>>(),
            [1, 2, 3]
        );
        // Three machines, so three clocks.
        assert_eq!(
            matrix
                .columns
                .iter()
                .map(|c| c.clock_group)
                .collect::<Vec<_>>(),
            [1, 2, 3]
        );
        for row in &matrix.health {
            assert_eq!(row.states.len(), 3, "{}", row.name);
        }
    }

    #[test]
    fn a_route_reads_differently_on_different_desktops() {
        let matrix = three();
        let ext = matrix
            .health
            .iter()
            .find(|row| row.route == Some("ext_image_copy_capture"))
            .unwrap();
        // Sway captured through the protocol; GNOME and KDE do not offer it.
        assert_eq!(ext.states[0], State::Working);
        assert_eq!(ext.states[1], State::Absent);
        assert_eq!(ext.states[2], State::Absent);
        let function = matrix
            .health
            .iter()
            .find(|row| row.function == "capture" && row.route.is_none())
            .unwrap();
        assert_ne!(function.states[1], State::Broken);
    }

    #[test]
    fn a_portal_nobody_had_started_reads_not_examined_beside_one_that_ran() {
        const KWIN_IDLE: &str = include_str!("../../tests/fixtures/captures/kde-portal-idle.json");
        let matrix = matrix(
            &named(&[("kde.json", KDE), ("idle.json", KWIN_IDLE)]),
            false,
        );
        for wanted in [None, Some("screen_cast_portal"), Some("libei_portal")] {
            let row = matrix
                .health
                .iter()
                .find(|row| match wanted {
                    None => row.function == "portal" && row.route.is_none(),
                    route => row.route == route,
                })
                .unwrap();
            assert_ne!(row.states[0], State::NotExamined, "{}", row.name);
            assert_eq!(row.states[1], State::NotExamined, "{}", row.name);
        }
        // The idle portal is a row of the findings, raised by that column
        // only, and the finding for a portal nothing would start is no row.
        let said = to_text(&matrix);
        assert!(said.contains("PORTAL-008"), "{said}");
        assert!(!said.contains("PORTAL-001"), "{said}");
    }

    #[test]
    fn a_figure_a_capture_does_not_have_is_an_empty_cell() {
        let matrix = three();
        let ready = matrix
            .timing
            .iter()
            .find(|row| row.name == "ext_image_copy.request_to_ready")
            .unwrap();
        assert!(ready.cells[0].is_some());
        assert!(ready.cells[1].is_none() && ready.cells[2].is_none());
        assert_eq!(ready.clock, Some(ClockSource::InstrumentArrival));
        // Three frames give a median and no 95th percentile.
        assert_eq!(ready.cells[0].as_ref().unwrap().p95_ns, None);
        // The figures about the instrument's own run are left out.
        assert!(!matrix.timing.iter().any(|row| row.name == "capture.window"));
        assert!(to_text(&matrix).contains("  -"));
    }

    #[test]
    fn the_instruments_own_figures_are_there_when_asked_for() {
        let all = matrix(&named(&[("sway.json", SWAY)]), true);
        assert!(all.timing.iter().any(|row| row.name == "capture.window"));
        assert!(
            all.timing
                .iter()
                .any(|row| row.name.starts_with("dissector."))
        );
    }

    #[test]
    fn captures_of_one_boot_share_a_clock_number_and_one_without_an_identifier_shares_none() {
        let mut captures = named(&[
            ("a.json", SWAY),
            ("b.json", BEFORE),
            ("c.json", SWAY),
            ("d.json", NO_WAYLAND),
        ]);
        captures[3].1.clock.boot_id = None;
        let groups: Vec<usize> = matrix(&captures, false)
            .columns
            .iter()
            .map(|c| c.clock_group)
            .collect();
        assert_eq!(groups[0], groups[2]);
        assert_eq!(
            groups[0], groups[1],
            "the pair's baseline is of the same boot"
        );
        assert!(!groups[..3].contains(&groups[3]));
    }

    #[test]
    fn only_findings_some_capture_raises_are_rows() {
        let matrix = three();
        assert!(!matrix.findings.is_empty());
        for row in &matrix.findings {
            assert!(row.raised.contains(&true), "{}", row.id);
        }
    }

    #[test]
    fn the_markdown_form_is_tables_with_one_column_per_capture() {
        let text = to_markdown(&three());
        assert!(text.starts_with("# Capture matrix"));
        assert!(text.contains("| Function or route | [1] | [2] | [3] |"));
        assert!(text.contains("|---|---|---|---|"));
        assert!(text.contains("| ↳ "));
        for line in text.lines().filter(|l| l.starts_with("| ")) {
            assert_eq!(
                line.matches(" | ").count() + 1,
                4,
                "a row with the wrong number of cells: {line}"
            );
        }
    }

    const KWIN_GLOBALS: &str =
        include_str!("../../tests/fixtures/captures/kde-device-globals.json");
    const KWIN_REGISTRY: &str =
        include_str!("../../tests/fixtures/captures/kde-device-registry.json");

    fn summary_of(text: &str) -> HealthSummary {
        health::interpret(&capture::parse(text, "fixture").unwrap())
    }

    fn row_keys(rows: &[StateRow]) -> Vec<(&'static str, Option<&'static str>)> {
        rows.iter().map(|row| (row.function, row.route)).collect()
    }

    #[test]
    fn every_function_and_route_of_every_capture_is_on_exactly_one_row() {
        let captures = named(&[
            ("sway.json", SWAY),
            ("gnome.json", GNOME),
            ("kde.json", KDE),
            ("globals.json", KWIN_GLOBALS),
            ("registry.json", KWIN_REGISTRY),
            ("none.json", NO_WAYLAND),
        ]);
        let matrix = matrix(&captures, false);
        let keys = row_keys(&matrix.health);
        for (place, key) in keys.iter().enumerate() {
            assert!(!keys[place + 1..].contains(key), "two rows for {key:?}");
        }
        for (column, (_, capture)) in captures.iter().enumerate() {
            let summary = health::interpret(capture);
            let mut listed = 0;
            for function in &summary.functions {
                let key = function.function.key();
                let on = |route: Option<&'static str>| -> Vec<&StateRow> {
                    matrix
                        .health
                        .iter()
                        .filter(|row| row.function == key && row.route == route)
                        .collect()
                };
                let rows = on(None);
                assert_eq!(rows.len(), 1, "{key}");
                assert_eq!(rows[0].states[column], function.state);
                listed += 1;
                for route in &function.routes {
                    let rows = on(Some(route.id));
                    assert_eq!(rows.len(), 1, "{}", route.id);
                    assert_eq!(rows[0].states[column], route.state, "{}", route.id);
                    assert_eq!(rows[0].name, route.name);
                    listed += 1;
                }
            }
            assert_eq!(listed + summary.also_looked_for.len(), matrix.health.len());
        }

        // As text and as Markdown, each route's label is on one line.
        let routes: Vec<&StateRow> = matrix
            .health
            .iter()
            .filter(|row| row.route.is_some() && row.function != health::ALSO_LOOKED_FOR)
            .collect();
        for text in [to_text(&matrix), to_markdown(&matrix)] {
            let lines: Vec<&str> = text
                .lines()
                .filter(|line| line.contains("route: "))
                .collect();
            assert_eq!(lines.len(), routes.len(), "{text}");
            for row in &routes {
                let label = format!("route: {} ", row.name);
                assert_eq!(
                    lines.iter().filter(|line| line.contains(&label)).count(),
                    1,
                    "{label}"
                );
            }
        }
    }

    #[test]
    fn a_route_is_one_row_by_its_identifier_whatever_its_label_and_place() {
        let current = summary_of(KWIN_GLOBALS);
        // A reading as another build would give it: The outputs' routes in
        // another order, and the route of KWin's devices under another label.
        let mut other = summary_of(KWIN_REGISTRY);
        let outputs = other
            .functions
            .iter_mut()
            .find(|function| function.function.key() == "outputs")
            .unwrap();
        outputs.routes.reverse();
        let renamed = outputs
            .routes
            .iter_mut()
            .find(|route| route.id == "kde_output_device")
            .unwrap();
        let label = renamed.name;
        renamed.name = "the label of an earlier build";
        renamed.state = State::Present;

        for (summaries, working_first) in [
            ([current.clone(), other.clone()], true),
            ([other, current], false),
        ] {
            let rows = health_rows(&summaries);
            let keys = row_keys(&rows);
            for (place, key) in keys.iter().enumerate() {
                assert!(!keys[place + 1..].contains(key), "two rows for {key:?}");
            }
            let devices: Vec<&StateRow> = rows
                .iter()
                .filter(|row| row.route == Some("kde_output_device"))
                .collect();
            assert_eq!(devices.len(), 1);
            let expected = if working_first {
                [State::Working, State::Present]
            } else {
                [State::Present, State::Working]
            };
            assert_eq!(devices[0].states, expected);
            // The label is the first reading's, which in a matrix is always
            // this build's.
            assert_eq!(
                devices[0].name == label,
                working_first,
                "{}",
                devices[0].name
            );
            // Every route stays under its function, in whatever order the
            // readings list them.
            let outputs_at = rows
                .iter()
                .position(|row| row.function == "outputs" && row.route.is_none())
                .unwrap();
            let routes = summaries[0]
                .functions
                .iter()
                .find(|function| function.function.key() == "outputs")
                .unwrap()
                .routes
                .len();
            assert!(
                rows[outputs_at + 1..=outputs_at + routes]
                    .iter()
                    .all(|row| row.function == "outputs" && row.route.is_some())
            );
        }
    }

    #[test]
    fn a_route_one_reading_does_not_list_is_one_row_and_not_examined_there() {
        let whole = summary_of(KWIN_GLOBALS);
        let mut without = summary_of(KWIN_REGISTRY);
        without
            .functions
            .iter_mut()
            .find(|function| function.function.key() == "outputs")
            .unwrap()
            .routes
            .retain(|route| route.id != "kde_output_device");
        let rows = health_rows(&[without, whole]);
        let devices: Vec<&StateRow> = rows
            .iter()
            .filter(|row| row.route == Some("kde_output_device"))
            .collect();
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].states, [State::NotExamined, State::Working]);
        // It is listed with the outputs, not after the last function.
        let at = rows
            .iter()
            .position(|row| row.route == Some("kde_output_device"))
            .unwrap();
        assert_eq!(rows[at - 1].function, "outputs");
        assert_eq!(rows.last().unwrap().function, health::ALSO_LOOKED_FOR);
    }

    #[test]
    fn no_capture_at_all_is_an_empty_matrix() {
        let empty = matrix(&[], false);
        assert!(empty.columns.is_empty() && empty.health.is_empty());
        assert!(to_text(&empty).contains("(none)"));
    }
}
