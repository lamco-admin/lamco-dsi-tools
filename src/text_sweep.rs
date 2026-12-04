//! What each command prints, rendered over every stored capture, and held
//! to one rule: No section header and no route is printed twice.
//!
//! A command's text is put together from several parts, a lens's summary
//! and then a function of the health summary, say. A part added to two of
//! them, or a route listed by two, prints one thing twice and no other test
//! would notice. Each rendering below is the function the command itself
//! calls on a capture, so what is checked is what a person reads.
//!
//! The `dsitell` commands are checked as programs, in
//! `tests/stored_captures.rs`.

use std::path::Path;

use crate::capture::{self, Capture};
use crate::dissect;
use crate::lens::health::{self, Function, FunctionHealth, HealthSummary};
use crate::lens::{
    audio, audio_loop, clipboard, closed_loop, cycle_timing, injection, outputs, protocol_classes,
    remote_desktop_interface,
};
use crate::record::Record;
use crate::stdout::capture::captured;

/// The lines of a text that head a block: A section header (`=== ... ===`),
/// a route of the health summary, and a line that begins at the margin and
/// ends with a colon, which is how every list in the text output is headed.
fn headers(text: &str) -> Vec<&str> {
    text.lines()
        .filter(|line| {
            line.starts_with("=== ")
                || line.trim_start().starts_with("route: ")
                || (line.ends_with(':') && !line.starts_with(' '))
        })
        .map(str::trim)
        .collect()
}

/// The headers a text has more than once.
pub(crate) fn repeated_headers(text: &str) -> Vec<&str> {
    let all = headers(text);
    let mut repeated: Vec<&str> = all
        .iter()
        .enumerate()
        .filter(|(place, header)| all[..*place].contains(header))
        .map(|(_, header)| *header)
        .collect();
    repeated.dedup();
    repeated
}

/// Every stored capture, with its file's name.
fn fixtures() -> Vec<(String, Capture)> {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/captures");
    let mut found: Vec<(String, Capture)> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .map(|path| {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let text = std::fs::read_to_string(&path).unwrap();
            let capture = capture::parse(&text, &name).unwrap();
            (name, capture)
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    assert!(found.len() >= 20, "the fixtures were not found");
    found
}

fn of(capture: &Capture, mechanism: &str) -> Vec<Record> {
    capture
        .records
        .iter()
        .filter(|record| record.mechanism_id == mechanism)
        .cloned()
        .collect()
}

fn function(summary: &HealthSummary, which: Function) -> &FunctionHealth {
    summary
        .functions
        .iter()
        .find(|function| function.function == which)
        .unwrap()
}

/// What the commands that read one capture print of it, each under the
/// command's name. A command that runs one dissector is given that
/// dissector's records, as it has when it runs.
fn renderings(capture: &Capture) -> Said {
    let summary = health::interpret(capture);
    let mut said = of_the_summary(capture, &summary);
    said.extend(of_a_lens(&capture.records, &summary));
    said.extend(of_one_dissector(capture));
    #[cfg(feature = "capture")]
    said.extend(of_screen_capture(&capture.records));
    #[cfg(feature = "eis")]
    said.extend(of_libei(capture));
    said
}

type Said = Vec<(&'static str, String)>;

/// The commands that print a function of the health summary, with what they
/// print before it.
fn of_the_summary(capture: &Capture, summary: &HealthSummary) -> Said {
    let records = &capture.records;
    vec![
        (
            "dsisee observe",
            captured(|| crate::observe::print_summary(capture)),
        ),
        (
            "dsisee check",
            captured(|| crate::observe::print_checked(capture, summary)),
        ),
        ("dsitell health", health::to_text(summary)),
        (
            "dsisee output observe",
            captured(|| {
                dissect::output::observe::print_observed(
                    &outputs::described(records),
                    function(summary, Function::Outputs),
                );
            }),
        ),
        (
            "dsisee audio observe",
            captured(|| {
                dissect::audio::print_observed(
                    &audio::described(records),
                    cycle_timing::summarize(records).xrun_count,
                    function(summary, Function::Audio),
                );
            }),
        ),
        (
            "dsisee input routes",
            captured(|| dissect::input::routes::print_routes(function(summary, Function::Input))),
        ),
        (
            "dsisee clipboard routes",
            captured(|| {
                dissect::clipboard::routes::print_routes(function(summary, Function::Clipboard));
            }),
        ),
    ]
}

/// The commands that print a lens's reading of the records.
fn of_a_lens(records: &[Record], summary: &HealthSummary) -> Said {
    vec![
        (
            "dsisee clipboard observe",
            clipboard::watched_text(&clipboard::watched(records)),
        ),
        (
            "dsido clipboard set",
            clipboard::set_text(&clipboard::set_summary(records)),
        ),
        (
            "dsido output set",
            format!(
                "{}{}",
                outputs::set_text(&outputs::set_summary(records)),
                outputs::change_text(records)
            ),
        ),
        (
            "dsido inject",
            format!(
                "{}{}",
                injection::to_text(&injection::summarize(records)),
                crate::lens::restore_token::sessions_text(records)
            ),
        ),
        (
            "dsisee input witness",
            closed_loop::witnessed_text(&closed_loop::witnessed(records)),
        ),
        ("dsido load cpu", crate::drive::load::print_text(records)),
        (
            "dsido session inhibit",
            crate::drive::session_inhibit::print_text(records),
        ),
        (
            "dsido screen animate",
            crate::lens::glass::animated_text(&crate::lens::glass::animated(records)),
        ),
        // The two audio stream commands print their lens's text and then the
        // audio function. The commands themselves are built only with the
        // PipeWire client, so the same two parts are put together here.
        (
            "dsisee audio stream",
            format!(
                "{}\n{}",
                audio_loop::listened_text(&audio_loop::listened(records)),
                health::function_text(function(summary, Function::Audio))
            ),
        ),
        (
            "dsido audio play",
            format!(
                "{}\n{}",
                audio_loop::play_text(&audio_loop::play_run(records)),
                health::function_text(function(summary, Function::Audio))
            ),
        ),
        (
            "dsisee session remote-desktop",
            remote_desktop_interface::to_text(&remote_desktop_interface::summarize(records)),
        ),
    ]
}

/// The commands that run one dissector and print its records.
fn of_one_dissector(capture: &Capture) -> Said {
    let records = &capture.records;
    vec![
        (
            "dsisee session logind",
            captured(|| dissect::session::logind::print_summary(&of(capture, "logind"))),
        ),
        (
            "dsisee eis diagnose",
            captured(|| {
                dissect::input::libei_install::print_records(records);
                println!();
                dissect::session::compositor::print_records(records);
            }),
        ),
        (
            "dsisee portal diagnose",
            captured(|| dissect::protocols::portal::print_diagnosed(&of(capture, "portal"))),
        ),
        (
            "dsisee pipewire diagnose",
            captured(|| {
                dissect::capture::pipewire_graph::print_diagnosed(&of(capture, "pipewire-graph"));
            }),
        ),
        (
            "dsisee pipewire probe",
            captured(|| {
                dissect::capture::pipewire_profiler::print_text(&cycle_timing::summarize(records));
            }),
        ),
        (
            "dsisee wayland protocols",
            captured(|| {
                let globals = of(capture, "wayland-registry");
                dissect::protocols::wayland_registry::print_protocols(
                    Some("wayland-1"),
                    &globals,
                    &protocol_classes::classify(&globals),
                );
            }),
        ),
    ]
}

#[cfg(feature = "capture")]
fn of_screen_capture(records: &[Record]) -> Said {
    vec![
        (
            "dsisee capture observe",
            captured(|| dissect::capture::route::print_summary(records)),
        ),
        (
            "dsisee capture probe --read-markers",
            captured(|| {
                // The command reads through one route. A capture that read
                // no pixel is rendered as the command says it of no buffer.
                let routes = crate::lens::glass::routes_read(records);
                let route = routes.first().map_or("wlr-screencopy", String::as_str);
                let read = crate::lens::glass::read_account(records, route);
                dissect::capture::route::print_markers(Some(&read));
            }),
        ),
        (
            "dsisee capture observe --route portal",
            captured(|| {
                print!(
                    "{}",
                    dissect::capture::portal_screencast::session_text(records)
                );
                println!();
                crate::lens::cast_timing::print(&crate::lens::cast_timing::summarize(records));
            }),
        ),
    ]
}

#[cfg(feature = "eis")]
fn of_libei(capture: &Capture) -> Said {
    let records = &capture.records;
    vec![
        (
            "dsisee eis observe",
            captured(|| dissect::input::eis::print_summary(&of(capture, "eis"))),
        ),
        (
            "dsisee eis probe",
            captured(|| {
                crate::lens::eis_lifecycle::print(
                    &crate::lens::eis_lifecycle::summarize(records),
                    records,
                    5,
                );
                // What the session did with a restore token, when it was
                // given or asked for one.
                print!("{}", crate::lens::restore_token::sessions_text(records));
            }),
        ),
        (
            "dsisee input capture",
            dissect::input::input_capture::session_text(records),
        ),
    ]
}

#[test]
fn the_rule_finds_a_header_or_a_route_printed_twice_and_nothing_else() {
    let once = "=== Outputs ===\nSinks:\n  one: 2 modes\n  two: 2 modes\n\
                Outputs   working\n  route: wl_output   working\n      advertised: wl_output\n\
                \x20 route: kscreen   absent\n      advertised: wl_output\n";
    assert!(repeated_headers(once).is_empty(), "{once}");
    let twice = format!("{once}  route: wl_output   working\nSinks:\n=== Outputs ===\n");
    assert_eq!(
        repeated_headers(&twice),
        ["route: wl_output   working", "Sinks:", "=== Outputs ==="]
    );
    // A route listed under two states is two lines, and is found by the
    // check on the summary's identifiers, which every rendering starts from.
    assert_eq!(
        repeated_headers("  route: a   absent\n  route: a   present\n"),
        Vec::<&str>::new()
    );
}

#[test]
fn what_is_captured_is_what_was_printed_and_nothing_after() {
    let said = captured(|| {
        println!("=== One ===");
        print!("two");
        println!();
    });
    assert_eq!(said, "=== One ===\ntwo\n");
    assert_eq!(captured(|| ()), "");
}

#[test]
fn no_command_prints_a_section_header_or_a_route_twice() {
    for (name, capture) in fixtures() {
        for (command, said) in renderings(&capture) {
            assert!(!said.is_empty(), "{command} on {name} printed nothing");
            let repeated = repeated_headers(&said);
            assert!(
                repeated.is_empty(),
                "{command} on {name} prints these more than once: {repeated:#?}\n{said}"
            );
        }
    }
}

#[test]
fn no_route_is_under_two_names_or_in_two_places_in_any_capture() {
    for (name, capture) in fixtures() {
        let summary = health::interpret(&capture);
        let text = health::to_text(&summary);
        let routes: Vec<_> = summary
            .functions
            .iter()
            .flat_map(|function| &function.routes)
            .collect();
        for (place, route) in routes.iter().enumerate() {
            assert!(
                routes[place + 1..]
                    .iter()
                    .all(|other| other.id != route.id && other.name != route.name),
                "{name}: {}",
                route.id
            );
            assert_eq!(
                text.lines()
                    .filter(|line| line
                        .trim_start()
                        .strip_prefix("route: ")
                        .is_some_and(|rest| rest.starts_with(route.name)
                            && rest[route.name.len()..].starts_with(' ')))
                    .count(),
                1,
                "{name}: {}",
                route.name
            );
        }
    }
}
