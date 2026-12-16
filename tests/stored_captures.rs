//! `dsitell` on stored captures, run as a program: The exit codes of a
//! comparison, the files a publishable set is made of, and the refusal of a
//! capture in a format this build does not read.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/captures")
        .join(name)
}

/// A directory of this test's own, empty.
fn scratch(name: &str) -> PathBuf {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    directory
}

fn dsitell(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_dsitell"))
        .args(args)
        .output()
        .unwrap()
}

fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn a_comparison_exits_by_what_it_was_told_to_fail_on() {
    let (before, after) = (
        fixture("pair-sway-before.json"),
        fixture("pair-sway-after.json"),
    );
    let plain = dsitell(&["compare", text(&before), text(&after)]);
    assert_eq!(plain.status.code(), Some(0));
    let said = stdout(&plain);
    assert!(said.contains("one machine and two boots"), "{said}");
    assert!(said.contains("zwlr_virtual_pointer_manager_v1"));
    assert!(said.contains("No class was named with --fail-on"));

    let directory = scratch("compare");
    let junit = directory.join("compare.xml");
    let failing = dsitell(&[
        "compare",
        text(&before),
        text(&after),
        "--fail-on",
        "timing,interfaces",
        "--junit",
        text(&junit),
    ]);
    assert_eq!(failing.status.code(), Some(1));
    let xml = std::fs::read_to_string(&junit).unwrap();
    assert!(xml.contains("failures=\"2\""), "{xml}");
    assert!(xml.contains("skipped=\"3\""), "{xml}");

    // The improvements of the other direction are no regression in timing.
    let reversed = dsitell(&[
        "compare",
        text(&after),
        text(&before),
        "--fail-on",
        "timing",
    ]);
    assert_eq!(reversed.status.code(), Some(0));

    let json = dsitell(&["--json", "compare", text(&before), text(&after)]);
    let document: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(document["schema_version"], "v1");
    assert_eq!(document["clocks"], "one_machine_two_boots");
    assert_eq!(document["failing"], false);
    assert!(document["regressions"].as_array().unwrap().len() >= 5);
}

#[test]
fn a_file_that_is_not_a_capture_ends_a_comparison_with_two() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let output = dsitell(&[
        "--json",
        "compare",
        text(&fixture("gnome.json")),
        text(&manifest),
    ]);
    assert_eq!(output.status.code(), Some(2));
    let document: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(document["error"]["kind"], "not_a_capture");
}

#[test]
fn a_capture_in_a_later_format_is_refused_whole_by_every_reader() {
    let directory = scratch("later-format");
    let mut later: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(fixture("gnome.json")).unwrap()).unwrap();
    later["schema_version"] = "v2".into();
    later["tool_version"] = "9.0.0".into();
    let path = directory.join("later.json");
    std::fs::write(&path, later.to_string()).unwrap();

    for command in ["replay", "health", "matrix"] {
        let output = dsitell(&[command, text(&path)]);
        assert_eq!(output.status.code(), Some(2), "{command}");
        let said = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(said.contains("schema version \"v2\""), "{command}: {said}");
        assert!(
            said.contains("written by dsisee 9.0.0"),
            "{command}: {said}"
        );
        assert!(said.contains("reads \"v1\""), "{command}: {said}");
        assert!(output.stdout.is_empty(), "{command}");
    }
}

#[test]
fn a_replay_writes_the_capture_with_this_builds_reading_beside_the_records() {
    let directory = scratch("replay");
    let out = directory.join("reread.json");
    let output = dsitell(&[
        "replay",
        text(&fixture("wlroots-sway.json")),
        "--out",
        text(&out),
    ]);
    assert_eq!(output.status.code(), Some(0));
    assert!(stdout(&output).contains("Read again by dsitell"));

    let written: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    let original: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(fixture("wlroots-sway.json")).unwrap())
            .unwrap();
    // The records are the capture's own, in their order.
    assert_eq!(written["records"], original["records"]);
    assert_eq!(
        written["replay"]["read_by_version"],
        env!("CARGO_PKG_VERSION")
    );
    assert!(written["replay"]["health"]["functions"].is_array());
    assert!(written["replay"]["timing"]["durations"].is_array());
    // What was written is a capture, and reads again.
    assert_eq!(dsitell(&["health", text(&out)]).status.code(), Some(0));
}

/// `dsitell`, run by a shell whose umask is 022, which is what most accounts
/// have. The umask belongs to the process, so it is set in the child and no
/// test changes its own.
fn dsitell_under_umask_022(args: &[&str]) -> Output {
    Command::new("sh")
        .args(["-c", "umask 022; exec \"$0\" \"$@\""])
        .arg(env!("CARGO_BIN_EXE_dsitell"))
        .args(args)
        .output()
        .unwrap()
}

fn mode_of(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn a_capture_is_written_for_its_owner_alone_and_a_redacted_copy_is_not() {
    let directory = scratch("file-modes");
    let capture = fixture("wlroots-sway.json");

    let replayed = directory.join("reread.json");
    let output = dsitell_under_umask_022(&["replay", text(&capture), "--out", text(&replayed)]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(mode_of(&replayed), 0o600);

    // A copy made to be attached to a report keeps the ordinary mode.
    let bundle = directory.join("bundle.json");
    let output = dsitell_under_umask_022(&["bundle", text(&capture), "--out", text(&bundle)]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(mode_of(&bundle), 0o644);

    let source = scratch("file-modes-in");
    std::fs::copy(&capture, source.join("wlroots-sway.json")).unwrap();
    let set = directory.join("set");
    let output = dsitell_under_umask_022(&["scrub", text(&source), "--out", text(&set)]);
    assert_eq!(output.status.code(), Some(0));
    let mut files = 0;
    for entry in std::fs::read_dir(&set).unwrap() {
        assert_eq!(mode_of(&entry.unwrap().path()), 0o644);
        files += 1;
    }
    assert!(files >= 2, "a capture and the manifest, not {files}");
}

#[test]
fn a_directory_of_captures_becomes_a_redacted_set_with_a_manifest() {
    let source = scratch("scrub-in");
    let out = scratch("scrub-out").join("set");
    for (fixture_name, name) in [
        ("wlroots-sway.json", "sway.json"),
        ("pair-sway-before.json", "sway-before.json"),
        ("redaction.json", "saturn-desk.json"),
    ] {
        std::fs::copy(fixture(fixture_name), source.join(name)).unwrap();
    }
    std::fs::write(source.join("notes.txt"), "not a capture").unwrap();
    std::fs::write(source.join("other.json"), "{}").unwrap();
    std::fs::create_dir(source.join("older")).unwrap();

    let output = dsitell(&["scrub", text(&source), "--out", text(&out)]);
    assert_eq!(output.status.code(), Some(0), "{}", stdout(&output));
    let said = stdout(&output);
    assert!(said.contains("3 capture(s)"), "{said}");
    assert!(said.contains("notes.txt: not a .json or .jsonl file"));
    assert!(said.contains("other.json: not a capture"));
    assert!(said.contains("older: a directory"));

    let mut written: Vec<String> = std::fs::read_dir(&out)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    written.sort();
    // The host name in a file name became its placeholder, without the
    // angle brackets: The stem, and a tag that belongs to the name replaced.
    assert_eq!(written.len(), 4, "{written:?}");
    assert_eq!(written[0], "MANIFEST.json");
    assert_eq!(written[2..], ["sway-before.json", "sway.json"]);
    let host_file = written[1].clone();
    let tag = host_file
        .strip_prefix("host-")
        .and_then(|rest| rest.strip_suffix(".json"))
        .unwrap_or_else(|| panic!("{host_file}"));
    assert!(
        tag.len() >= 8 && tag.bytes().all(|b| b.is_ascii_hexdigit()),
        "{host_file}"
    );

    let manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(out.join("MANIFEST.json")).unwrap()).unwrap();
    let files = manifest["files"].as_array().unwrap();
    assert_eq!(files.len(), 3);
    assert_eq!(manifest["files_not_taken"], 3);
    for file in files {
        let bytes = std::fs::read(out.join(file["file"].as_str().unwrap())).unwrap();
        assert_eq!(file["bytes"], bytes.len());
        assert_eq!(file["sha256"].as_str().unwrap().len(), 64);
        // Nothing private is left in a copy, as a whole word.
        let copy = String::from_utf8(bytes).unwrap();
        assert!(!copy.contains("mlindqvist"));
        assert!(!copy.contains("\"saturn-desk\""));
    }
    assert!(
        !std::fs::read_to_string(out.join("MANIFEST.json"))
            .unwrap()
            .contains("notes.txt")
    );

    // The copies still say which of them share a clock.
    let pooled = dsitell(&[
        "timing",
        text(&out.join("sway.json")),
        text(&out.join("sway-before.json")),
    ]);
    assert_eq!(pooled.status.code(), Some(0));
    assert!(stdout(&pooled).contains("machine=<machine-id-"));
    let apart = dsitell(&[
        "timing",
        text(&out.join("sway.json")),
        text(&out.join(&host_file)),
    ]);
    assert_eq!(apart.status.code(), Some(2));

    // Nothing is overwritten, and a set is never written over its source.
    let again = dsitell(&["scrub", text(&source), "--out", text(&out)]);
    assert_eq!(again.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&again.stderr).contains("already there"));
    let onto_itself = dsitell(&["scrub", text(&source), "--out", text(&source)]);
    assert_eq!(onto_itself.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&onto_itself.stderr).contains("another directory"));

    let empty = scratch("scrub-empty");
    let none = dsitell(&["scrub", text(&empty), "--out", text(&out.join("x"))]);
    assert_eq!(none.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&none.stderr).contains("holds no capture"));
}

#[test]
fn a_long_runs_stream_is_taken_into_a_set_by_its_content_whatever_its_name() {
    let source = scratch("scrub-streams-in");
    let out = scratch("scrub-streams-out").join("set");
    // A closed stream under the name a long run gives it, one a killed run
    // left without its closing line, and one a person renamed.
    for (fixture_name, name) in [
        ("soak-sway-idle.jsonl", "idle.jsonl"),
        ("soak-sway-killed.jsonl", "killed.jsonl"),
        ("soak-sway-loaded.jsonl", "loaded.json"),
        ("wlroots-sway.json", "sway.json"),
    ] {
        std::fs::copy(fixture(fixture_name), source.join(name)).unwrap();
    }
    std::fs::write(source.join("torn.jsonl"), "{\"not\": \"a capture\"}\n").unwrap();

    let output = dsitell(&["scrub", text(&source), "--out", text(&out)]);
    assert_eq!(output.status.code(), Some(0), "{}", stdout(&output));
    let said = stdout(&output);
    assert!(said.contains("4 capture(s)"), "{said}");
    // A file with the name of a stream that is none is said, not passed by.
    assert!(said.contains("torn.jsonl: not a capture"), "{said}");

    let mut written: Vec<String> = std::fs::read_dir(&out)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    written.sort();
    // Each copy is one document, and is named as one.
    assert_eq!(
        written,
        [
            "MANIFEST.json",
            "idle.json",
            "killed.json",
            "loaded.json",
            "sway.json"
        ]
    );
    for (name, closed) in [("idle.json", true), ("killed.json", false)] {
        let copy: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(out.join(name)).unwrap()).unwrap();
        assert_eq!(copy["stream"]["closed"], closed, "{name}");
        assert!(copy["redaction"]["replaced"].is_array());
        assert!(
            copy["clock"]["machine_id"]
                .as_str()
                .unwrap()
                .starts_with("<machine-id-")
        );
        assert_eq!(dsitell(&["health", text(&out.join(name))]).status.code(), {
            dsitell(&["health", text(&source.join(name).with_extension("jsonl"))])
                .status
                .code()
        });
    }

    // Two files that would be written under one name stop the command.
    std::fs::copy(fixture("soak-sway-idle.jsonl"), source.join("sway.jsonl")).unwrap();
    let clash = dsitell(&["scrub", text(&source), "--out", text(&out.join("again"))]);
    assert_eq!(clash.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&clash.stderr).contains("would be written as 'sway.json'"));
}

#[test]
fn an_audio_loop_is_paired_from_two_captures_and_refused_across_two_boots() {
    let (play, stream) = (
        fixture("sway-audio-play.json"),
        fixture("sway-audio-stream.json"),
    );
    let paired = dsitell(&["audio", text(&play), text(&stream)]);
    assert_eq!(paired.status.code(), Some(0));
    let said = stdout(&paired);
    assert!(said.contains("3 of 3 markers played were heard"), "{said}");
    assert!(
        said.contains("Both streams were linked to one node"),
        "{said}"
    );
    assert!(said.contains("audio.played_to_heard"), "{said}");
    assert!(said.contains("median 20.810"), "{said}");
    assert!(said.contains("give or take 21.333 ms"), "{said}");
    assert!(said.contains("Reported by PipeWire"), "{said}");

    let json = dsitell(&["--json", "audio", text(&play), text(&stream)]);
    let document: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(document["schema_version"], "v1");
    assert_eq!(document["closed"], true);
    assert_eq!(document["same_node"], true);
    assert_eq!(document["pairs"].as_array().unwrap().len(), 3);
    assert_eq!(document["played_to_heard"]["count"], 3);
    assert_eq!(document["played_to_heard_uncertainty_ns"], 21_333_333);
    let first = &document["pairs"][0]["played_to_heard"];
    assert_eq!(first["start"]["clock"], "instrument_arrival");
    assert_eq!(first["end"]["clock"], "instrument_arrival");
    assert_eq!(first["spans_two_clocks"], false);
    assert_eq!(first["uncertainty_ns"], 21_333_333);
    assert_eq!(document["play_reported_delay"]["median_ns"], 53_333_333);
    // Neither capture holds a sample, so nothing printed from them does.
    assert!(!String::from_utf8_lossy(&json.stdout).contains("\"bytes\""));

    // The same watcher capture under another boot names another clock.
    let directory = scratch("audio");
    let mut other: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&stream).unwrap()).unwrap();
    other["clock"]["boot_id"] = "5f0e2a71-6c3b-4d18-9a47-2be1c8d7f390".into();
    let other_boot = directory.join("stream-other-boot.json");
    std::fs::write(&other_boot, other.to_string()).unwrap();
    let refused = dsitell(&["audio", text(&play), text(&other_boot)]);
    assert_eq!(refused.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&refused.stderr).contains("different boot identifiers"));

    // A watcher that heard two of the three: The loop is not closed.
    let mut short: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&stream).unwrap()).unwrap();
    let records = short["records"].as_array_mut().unwrap();
    let last_heard = records
        .iter()
        .rposition(|record| record["member"] == "marker_detected")
        .unwrap();
    records.remove(last_heard);
    let heard_two = directory.join("stream-heard-two.json");
    std::fs::write(&heard_two, short.to_string()).unwrap();
    let open = dsitell(&["audio", text(&play), text(&heard_two)]);
    assert_eq!(open.status.code(), Some(1));
    assert!(stdout(&open).contains("marker 2: not heard"));

    // The wrong way round is a usage error, and so is a capture of neither.
    let swapped = dsitell(&["audio", text(&stream), text(&play)]);
    assert_eq!(swapped.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&swapped.stderr).contains("holds no audio play"));
}

#[test]
fn a_matrix_prints_text_markdown_and_json() {
    let captures = [
        fixture("wlroots-sway.json"),
        fixture("gnome.json"),
        fixture("kde.json"),
    ];
    let paths: Vec<&str> = captures.iter().map(|path| text(path)).collect();

    let plain = dsitell(&[&["matrix"], &paths[..]].concat());
    assert_eq!(plain.status.code(), Some(0));
    let said = stdout(&plain);
    assert!(said.contains("Sway (sway version 1.11)"), "{said}");
    assert!(said.contains("route: ext-image-copy-capture-v1"));
    // No line ends in the padding of its last cell.
    assert!(said.lines().all(|line| !line.ends_with(' ')), "{said}");

    let markdown = dsitell(&[&["matrix", "--markdown"], &paths[..]].concat());
    assert!(stdout(&markdown).starts_with("# Capture matrix"));

    let json = dsitell(&[&["--json", "matrix"], &paths[..]].concat());
    let document: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(document["columns"].as_array().unwrap().len(), 3);
    assert_eq!(document["columns"][2]["clock_group"], 3);
}

/// The lines of a text that head a block: A section header, a route of the
/// health summary, and a line at the margin that ends with a colon. The same
/// rule the library's own sweep of what `dsisee` and `dsido` print holds to.
fn repeated_headers(text: &str) -> Vec<&str> {
    let headers: Vec<&str> = text
        .lines()
        .filter(|line| {
            line.starts_with("=== ")
                || line.trim_start().starts_with("route: ")
                || (line.ends_with(':') && !line.starts_with(' '))
        })
        .map(str::trim)
        .collect();
    headers
        .iter()
        .enumerate()
        .filter(|(place, header)| headers[..*place].contains(header))
        .map(|(_, header)| *header)
        .collect()
}

fn assert_no_header_twice(args: &[&str]) {
    let output = dsitell(args);
    let said = stdout(&output);
    assert!(
        !said.trim().is_empty(),
        "dsitell {args:?} printed no report: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let repeated = repeated_headers(&said);
    assert!(
        repeated.is_empty(),
        "dsitell {args:?} prints these more than once: {repeated:#?}\n{said}"
    );
}

/// The capture format's code is mirrored into another toolkit and changed
/// with that in mind, so every stored capture is read here after any change
/// to it: Whole captures and streams, each through `dsitell health`, which
/// exits with 2 for a file it cannot read as a capture.
#[test]
fn every_stored_capture_and_stream_is_still_read() {
    let mut stored: Vec<PathBuf> = std::fs::read_dir(fixture(""))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    stored.sort();
    let of_kind = |kind: &str| {
        stored
            .iter()
            .filter(|path| path.extension().is_some_and(|extension| extension == kind))
            .count()
    };
    assert!(of_kind("json") >= 43, "{}", of_kind("json"));
    assert!(of_kind("jsonl") >= 8, "{}", of_kind("jsonl"));
    assert_eq!(
        of_kind("json") + of_kind("jsonl"),
        stored.len(),
        "{stored:?}"
    );
    for path in &stored {
        let output = dsitell(&["--json", "health", text(path)]);
        assert!(
            matches!(output.status.code(), Some(0 | 1)),
            "{}: {}",
            path.display(),
            String::from_utf8_lossy(&output.stderr)
        );
        let report: serde_json::Value = serde_json::from_str(&stdout(&output))
            .unwrap_or_else(|fault| panic!("{}: {fault}", path.display()));
        assert_eq!(report["schema_version"], "v1", "{}", path.display());
    }
}

#[test]
fn no_dsitell_command_prints_a_section_header_or_a_route_twice() {
    let mut captures: Vec<PathBuf> = std::fs::read_dir(fixture(""))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .collect();
    captures.sort();
    assert!(captures.len() >= 20);
    for capture in &captures {
        for command in ["health", "timing", "replay"] {
            assert_no_header_twice(&[command, text(capture)]);
        }
    }

    let pair = |command: &'static str, one: &str, other: &str| {
        assert_no_header_twice(&[command, text(&fixture(one)), text(&fixture(other))]);
    };
    pair("compare", "pair-sway-before.json", "pair-sway-after.json");
    pair("compare", "gnome.json", "kde-device-registry.json");
    pair(
        "compare",
        "kde-device-globals.json",
        "kde-device-registry.json",
    );
    pair(
        "clipboard",
        "sway-clipboard-set.json",
        "sway-clipboard-outputs.json",
    );
    pair("audio", "sway-audio-play.json", "sway-audio-stream.json");

    // The matrix of every capture at once, where a route under two names
    // would be two rows.
    let all: Vec<&str> = captures.iter().map(|capture| text(capture)).collect();
    assert_no_header_twice(&[&["matrix"], all.as_slice()].concat());
    assert_no_header_twice(&[&["matrix", "--all-timings"], all.as_slice()].concat());
    let markdown = stdout(&dsitell(
        &[&["matrix", "--markdown"], all.as_slice()].concat(),
    ));
    let rows: Vec<&str> = markdown
        .lines()
        .filter(|line| line.starts_with("| ↳ ") || line.starts_with("## "))
        .map(|line| line.split(" | ").next().unwrap())
        .collect();
    for (place, row) in rows.iter().enumerate() {
        assert!(!rows[..place].contains(row), "{row}");
    }
    assert_no_header_twice(&["findings"]);
}

#[test]
fn input_to_pixels_exits_by_whether_every_frame_was_captured_and_names_each_clock() {
    let animation = dsitell(&[
        "--json",
        "glass",
        text(&fixture("sway-screen-animate.json")),
        text(&fixture("sway-capture-markers.json")),
    ]);
    // The route dropped a frame the compositor presented.
    assert_eq!(animation.status.code(), Some(1));
    let document: serde_json::Value = serde_json::from_slice(&animation.stdout).unwrap();
    assert_eq!(document["schema_version"], "v1");
    assert_eq!(document["form"], "animation");
    assert_eq!(document["capture_route"], "wlr-screencopy");
    assert_eq!(document["closed"], false);
    assert_eq!(document["frames"]["committed"], 15);
    assert_eq!(document["frames"]["captured"], 12);
    assert_eq!(document["frames"]["dropped_by_the_route"][0], 7);
    assert_eq!(document["frames"]["presented_and_in_doubt"], 1);
    assert_eq!(document["frames"]["skipped_not_presented"], 1);
    assert_eq!(document["reads"]["not_decodable"], 1);
    // Both headers record that the instrument stamps with clock id 1, the
    // id the compositor named for its presentation times, so the two legs
    // through that time are computed, and each says what it rests on.
    assert_eq!(document["clock"]["instrument_clock_id"], 1);
    for figure in document["figures"].as_array().unwrap() {
        let through_the_compositors_time = [
            "glass.committed_to_presented",
            "glass.presented_to_captured",
        ]
        .contains(&figure["name"].as_str().unwrap());
        if through_the_compositors_time {
            assert_eq!(figure["one_clock"]["clock_id"], 1, "{figure}");
            assert!(
                figure["rests_on"].as_str().unwrap().contains("clock id 1"),
                "{figure}"
            );
        } else {
            assert_eq!(figure["clock"], "instrument_arrival", "{figure}");
            assert!(figure["one_clock"].is_null(), "{figure}");
        }
    }
    assert_eq!(document["figures"].as_array().unwrap().len(), 4);
    assert_eq!(document["not_computed"].as_array().unwrap().len(), 0);

    let input = dsitell(&[
        "glass",
        text(&fixture("sway-inject-keys.json")),
        text(&fixture("sway-witness-markers.json")),
        text(&fixture("sway-capture-witness-markers.json")),
    ]);
    assert_eq!(input.status.code(), Some(0));
    let said = stdout(&input);
    assert!(said.contains("Shown by a captured buffer: 4"), "{said}");
    assert!(
        said.contains("glass.requested_to_captured (instrument_arrival)"),
        "{said}"
    );
    assert!(said.contains("Capture route: wlr-screencopy"), "{said}");
    // These three captures are of a build that did not record the clock id
    // the instrument stamps with, so the refusal stands.
    assert!(said.contains("Not computed:"), "{said}");
    assert!(
        said.contains("glass.presented_to_captured: its start (`presented`)"),
        "{said}"
    );
    assert!(
        said.contains("The two are not taken for one clock"),
        "{said}"
    );

    // The wrong way round is a usage error, and so is a capture that read
    // no pixel.
    let swapped = dsitell(&[
        "--json",
        "glass",
        text(&fixture("sway-capture-markers.json")),
        text(&fixture("sway-screen-animate.json")),
    ]);
    assert_eq!(swapped.status.code(), Some(2));
    let document: serde_json::Value = serde_json::from_slice(&swapped.stdout).unwrap();
    assert_eq!(document["error"]["kind"], "usage");
    let unread = dsitell(&[
        "glass",
        text(&fixture("sway-screen-animate.json")),
        text(&fixture("wlroots-sway.json")),
    ]);
    assert_eq!(unread.status.code(), Some(2));
}

#[test]
fn a_capture_of_a_window_alone_is_paired_and_one_that_pairs_nothing_says_why() {
    let (animation, window) = (
        fixture("cosmic-screen-animate.json"),
        fixture("cosmic-window-capture.json"),
    );
    let paired = dsitell(&["glass", text(&animation), text(&window)]);
    assert_eq!(paired.status.code(), Some(0));
    let said = stdout(&paired);
    assert!(said.contains("Capture route: ext-image-copy"), "{said}");
    assert!(
        said.contains("Frames a captured buffer showed: 12."),
        "{said}"
    );
    // Five frames from before the capture began and three after it ended.
    assert!(said.contains("outside what the capture saw: 8"), "{said}");
    assert!(said.contains("glass.committed_to_captured"), "{said}");
    assert!(!said.contains("No frame was paired"), "{said}");

    // The same capture with the markers of the other window of the toolkit
    // in its buffers pairs nothing, and the report says that and what the
    // capture's source was.
    let other = scratch("window-other-emitter").join("window.json");
    let capture = std::fs::read_to_string(&window).unwrap();
    std::fs::write(&other, capture.replace("\"animation\"", "\"witness\"")).unwrap();
    let unpaired = dsitell(&["glass", text(&animation), text(&other)]);
    assert_eq!(unpaired.status.code(), Some(1));
    let said = stdout(&unpaired);
    assert!(
        said.contains("No frame was paired with a buffer:"),
        "{said}"
    );
    assert!(
        said.contains("carry markers of the emitter `witness`, and the frames are the animation's"),
        "{said}"
    );
    assert!(
        said.contains(
            "The capture's source was the window with the app id `dsido-screen-animate` and the \
             title `dsido screen animate`"
        ),
        "{said}"
    );
    let document: serde_json::Value = serde_json::from_str(&stdout(&dsitell(&[
        "--json",
        "glass",
        text(&animation),
        text(&other),
    ])))
    .unwrap();
    assert_eq!(document["closed"], false);
    assert_eq!(
        document["frames"]["nothing_paired_because"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn a_bundle_of_a_window_capture_replaces_the_titles_and_says_what_it_did_with_app_ids() {
    let window = fixture("cosmic-window-capture.json");
    let directory = scratch("window-bundle");
    let bundle = directory.join("bundle.json");
    let made = dsitell(&["bundle", text(&window), "--out", text(&bundle)]);
    assert_eq!(made.status.code(), Some(0));
    let said = stdout(&made);
    assert!(said.contains("window titles"), "{said}");
    assert!(said.contains("(<title-ID>)"), "{said}");
    assert!(said.contains("--redact-app-ids replaces them"), "{said}");
    let held = std::fs::read_to_string(&bundle).unwrap();
    assert!(!held.contains("notes.txt"));
    assert!(!held.contains("tester@"));
    assert!(held.contains("org.example.Editor"));
    assert!(held.contains("dsido screen animate"));
    // The bundle is still a capture, and still pairs with its animation.
    let paired = dsitell(&[
        "glass",
        text(&fixture("cosmic-screen-animate.json")),
        text(&bundle),
    ]);
    // The machine's identifier is a placeholder in the bundle and not in
    // the animation's capture, so the two no longer name one clock.
    assert_eq!(paired.status.code(), Some(2));

    let with_ids = directory.join("bundle-ids.json");
    let made = dsitell(&[
        "--json",
        "bundle",
        text(&window),
        "--out",
        text(&with_ids),
        "--redact-app-ids",
    ]);
    let document: serde_json::Value = serde_json::from_str(&stdout(&made)).unwrap();
    let replaced = document["redaction"]["replaced"].as_array().unwrap();
    assert_eq!(replaced.len(), 16);
    assert_eq!(replaced[15]["kind"], "app_id");
    assert_eq!(replaced[15]["distinct"], 2);
    let held = std::fs::read_to_string(&with_ids).unwrap();
    assert!(!held.contains("org.example.Editor"));
    assert!(held.contains("dsido-screen-animate"));

    // A set is redacted the same way, and its manifest says so.
    let (set, out) = (scratch("window-set"), scratch("window-set-out"));
    std::fs::remove_dir_all(&out).unwrap();
    std::fs::copy(&window, set.join("window.json")).unwrap();
    let scrubbed = dsitell(&["scrub", text(&set), "--out", text(&out), "--redact-app-ids"]);
    assert_eq!(scrubbed.status.code(), Some(0));
    let manifest = std::fs::read_to_string(out.join("MANIFEST.json")).unwrap();
    assert!(manifest.contains("\"window_title\""), "{manifest}");
    assert!(manifest.contains("\"app_id\""), "{manifest}");
    let held = std::fs::read_to_string(out.join("window.json")).unwrap();
    assert!(!held.contains("notes.txt") && !held.contains("org.example.Terminal"));
}

#[test]
fn a_text_typed_on_a_named_layout_says_which_characters_the_layout_refused_and_why() {
    let typed = fixture("sway-inject-layout-de.json");
    let health = stdout(&dsitell(&["health", text(&typed)]));
    assert!(health.contains("INPUT-007"), "{health}");
    assert!(
        health.contains("had no key on the de layout and were not sent: \"^\""),
        "{health}"
    );
    assert!(
        health.contains("it is a dead key (dead_circumflex)"),
        "{health}"
    );
    // The keys of the German layout: Z on the key a US keyboard has Y on,
    // and the at sign with the right Alt key.
    let held = std::fs::read_to_string(&typed).unwrap();
    assert!(held.contains("pc+de+inet(evdev)"));
    assert!(held.contains("\"rightalt\""));
}

#[test]
fn a_capture_that_read_markers_says_so_in_its_header_and_holds_no_pixel() {
    let capture: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(fixture("sway-capture-markers.json")).unwrap(),
    )
    .unwrap();
    let cost = &capture["instrument"]["pixel_reading"];
    assert_eq!(cost["on"], true);
    assert_eq!(cost["buffers_searched"], 14);
    assert_eq!(cost["buffers_not_read"], 0);
    // What a marker_read record holds is a counter, a place and a
    // confidence, and no member of it is bytes.
    for record in capture["records"].as_array().unwrap() {
        if record["member"] != "marker_read" {
            continue;
        }
        let said = record["payload"].to_string();
        assert!(!said.contains("\"bytes\":"), "{said}");
        assert!(said.len() < 800, "{said}");
    }
    // The capture of a window says that no pixel was read for it.
    let animation: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(fixture("sway-screen-animate.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(animation["instrument"]["pixel_reading"]["on"], false);
    // A health summary of the capture names the findings of what was read.
    let health = dsitell(&["health", text(&fixture("sway-capture-markers.json"))]);
    assert_eq!(health.status.code(), Some(0));
    let said = stdout(&health);
    assert!(said.contains("CAP-007"), "{said}");
    assert!(said.contains("CAP-008"), "{said}");
    assert!(said.contains("were searched for a screen marker"), "{said}");
}

#[test]
fn buffers_with_no_marker_say_what_their_rows_held_as_figures_and_no_pixel() {
    let capture: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(fixture("cosmic-capture-dmabuf.json")).unwrap(),
    )
    .unwrap();
    for record in capture["records"].as_array().unwrap() {
        if record["member"] != "marker_read" {
            continue;
        }
        let held = &record["payload"]["map"]
            .as_array()
            .unwrap()
            .iter()
            .find(|pair| pair[0] == "rows_held")
            .expect("each buffer with no marker says what its rows held")[1];
        // Counts, and lists of no more than four numbers.
        let said = held.to_string();
        assert!(!said.contains("\"bytes\":"), "{said}");
        assert!(said.len() < 600, "{said}");
    }
    let glass = dsitell(&[
        "glass",
        text(&fixture("cosmic-screen-animate.json")),
        text(&fixture("cosmic-capture-dmabuf.json")),
    ]);
    let said = stdout(&glass);
    assert!(
        said.contains(
            "  What the rows held, as read, of 8 of 8 buffer(s) with no marker decoded: 8 held \
             only zero bytes; 8 had every row byte for byte the same as the first.\n"
        ),
        "{said}"
    );
    // The same in the JSON report, under the reads.
    let json = dsitell(&[
        "glass",
        "--json",
        text(&fixture("cosmic-screen-animate.json")),
        text(&fixture("cosmic-capture-dmabuf.json")),
    ]);
    let report: serde_json::Value = serde_json::from_str(&stdout(&json)).unwrap();
    let rows = &report["reads"]["rows_held"];
    assert_eq!(rows["unmarked"], 8);
    assert_eq!(rows["only_zero"], 8);
    // And in the health summary, as a statement on those buffers' records.
    let health = dsitell(&["health", text(&fixture("cosmic-capture-dmabuf.json"))]);
    let said = stdout(&health);
    assert!(
        said.contains(
            "What the rows held of `ext-image-copy`, as read, of 8 of 8 buffer(s) with no marker \
             decoded: 8 held only zero bytes"
        ),
        "{said}"
    );
}

#[test]
fn a_leg_through_the_compositors_time_is_refused_for_a_header_with_no_clock_id() {
    // The same pair when the capture's header does not say which clock its
    // instrument stamped with, as a build before that was recorded wrote
    // it: The leg across the two captures is refused, with the reason.
    let directory = scratch("glass-older-header");
    let mut older: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(fixture("sway-capture-markers.json")).unwrap(),
    )
    .unwrap();
    older["clock"]
        .as_object_mut()
        .unwrap()
        .remove("instrument_clock_id");
    let older_path = directory.join("older.json");
    std::fs::write(&older_path, older.to_string()).unwrap();
    let with_older = dsitell(&[
        "--json",
        "glass",
        text(&fixture("sway-screen-animate.json")),
        text(&older_path),
    ]);
    let document: serde_json::Value = serde_json::from_slice(&with_older.stdout).unwrap();
    let refused = document["not_computed"].as_array().unwrap();
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert_eq!(refused[0]["name"], "glass.presented_to_captured");
    assert!(
        refused[0]["reason"]
            .as_str()
            .unwrap()
            .contains("does not record the id of the clock the instrument stamps with")
    );
}

#[test]
fn input_to_pixels_pairs_nothing_across_two_clocks_or_two_routes() {
    let directory = scratch("glass-refusals");
    let read = |name: &str| -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(fixture(name)).unwrap()).unwrap()
    };
    let write = |name: &str, document: &serde_json::Value| {
        let path = directory.join(name);
        std::fs::write(&path, document.to_string()).unwrap();
        path
    };
    let animation = fixture("sway-screen-animate.json");
    let refused = |capture: &Path| {
        let output = dsitell(&["--json", "glass", text(&animation), text(capture)]);
        assert_eq!(output.status.code(), Some(2));
        let document: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        (
            document["error"]["kind"].as_str().unwrap().to_owned(),
            document["error"]["message"].as_str().unwrap().to_owned(),
        )
    };

    // The capture of another boot.
    let mut rebooted = read("sway-capture-markers.json");
    rebooted["clock"]["boot_id"] = "another-boot".into();
    let (kind, message) = refused(&write("rebooted.json", &rebooted));
    assert_eq!(kind, "clock_mismatch");
    assert!(message.contains("different boot identifiers"), "{message}");

    // A capture that does not say which machine it was taken on.
    let mut unnamed = read("sway-capture-markers.json");
    unnamed["clock"]["machine_id"] = serde_json::Value::Null;
    assert_eq!(
        refused(&write("unnamed.json", &unnamed)).0,
        "clock_mismatch"
    );

    // Marker reads of two routes in one capture are not one measurement.
    let mut two_routes = read("sway-capture-markers.json");
    let records = two_routes["records"].as_array_mut().unwrap();
    let last_read = records
        .iter()
        .rposition(|record| record["member"] == "marker_read")
        .unwrap();
    records[last_read]["mechanism_id"] = "ext-image-copy".into();
    let (kind, message) = refused(&write("two-routes.json", &two_routes));
    assert_eq!(kind, "usage");
    assert!(message.contains("2 capture routes"), "{message}");

    // The same three captures on two clocks, in the input form.
    let mut other_machine = read("sway-witness-markers.json");
    other_machine["clock"]["machine_id"] = "0123456789abcdef0123456789abcdef".into();
    let output = dsitell(&[
        "glass",
        text(&fixture("sway-inject-keys.json")),
        text(&write("other-machine.json", &other_machine)),
        text(&fixture("sway-capture-witness-markers.json")),
    ]);
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("different machine identifiers"));
}

#[test]
fn a_figure_is_followed_through_a_stream_as_text_markdown_and_json() {
    let loaded = fixture("soak-sway-loaded.jsonl");
    let series = [
        "timing",
        text(&loaded),
        "--series",
        "wlr_screencopy.ready_interval",
        "--bucket",
        "10s",
    ];
    let said = dsitell(&series);
    assert_eq!(said.status.code(), Some(0));
    let said = stdout(&said);
    assert!(said.contains("632 records read"), "{said}");
    assert!(
        said.contains("Longer than 2.500 s (10 times the median): 1"),
        "{said}"
    );
    assert!(said.contains("3.000 s at +1:13.000"), "{said}");
    assert!(said.contains("It fell"), "{said}");
    assert!(said.contains("+1:10.000      15"), "{said}");

    let mut with_thresholds = series.to_vec();
    with_thresholds.extend(["--over", "300ms", "--over", "1s", "--markdown"]);
    let markdown = stdout(&dsitell(&with_thresholds));
    assert!(
        markdown.contains("# wlr_screencopy.ready_interval over time"),
        "{markdown}"
    );
    assert!(
        markdown.contains("- Longer than 300.00 ms (given with --over): 115"),
        "{markdown}"
    );
    assert!(
        markdown.contains("- Longer than 1.000 s (given with --over): 1"),
        "{markdown}"
    );
    assert!(markdown.contains("| +0:50.000 | 20 |"), "{markdown}");

    let mut as_json = vec!["--json"];
    as_json.extend(series);
    let document: serde_json::Value = serde_json::from_str(&stdout(&dsitell(&as_json))).unwrap();
    assert_eq!(document["schema_version"], "v1");
    assert_eq!(document["figure"], "wlr_screencopy.ready_interval");
    assert_eq!(document["whole"]["count"], 314);
    assert_eq!(document["whole"]["p99_9_ns"], serde_json::Value::Null);
    assert_eq!(document["buckets"].as_array().unwrap().len(), 12);
    assert_eq!(document["rate"]["fell"], true);
    assert_eq!(document["stream"]["closed"], true);
    assert_eq!(document["stream"]["ended"], "ran_its_length");
}

#[test]
fn a_stream_that_was_killed_or_capped_is_read_and_says_so() {
    let killed = dsitell(&[
        "timing",
        text(&fixture("soak-sway-killed.jsonl")),
        "--series",
        "wlr_screencopy.ready_interval",
        "--bucket",
        "1s",
    ]);
    assert_eq!(killed.status.code(), Some(0));
    let said = stdout(&killed);
    assert!(said.contains("has no closing line"), "{said}");
    assert!(
        said.contains("last line of the stream was not whole"),
        "{said}"
    );
    assert!(said.contains("Whole run: 11 lengths"), "{said}");

    let capped = stdout(&dsitell(&[
        "timing",
        text(&fixture("soak-sway-capped.jsonl")),
        "--series",
        "wlr_screencopy.request_to_ready",
    ]));
    assert!(
        capped.contains("ended early: Its file reached the size cap"),
        "{capped}"
    );

    // Every command that reads a capture reads a stream, whole.
    let health = stdout(&dsitell(&[
        "health",
        text(&fixture("soak-sway-capped.jsonl")),
    ]));
    assert!(health.contains("SOAK-003"), "{health}");
    let timing = stdout(&dsitell(&[
        "timing",
        text(&fixture("soak-sway-idle.jsonl")),
    ]));
    assert!(timing.contains("wlr_screencopy.ready_interval"), "{timing}");
    assert!(timing.contains("882 records"), "{timing}");
}

#[test]
fn a_cursor_sent_as_metadata_has_its_lines_and_a_requested_motion_is_set_against_it() {
    let cast = fixture("sway-screencast-cursor.json");
    let alone = stdout(&dsitell(&["timing", text(&cast)]));
    assert!(
        alone.contains("portal_screencast.cursor.position_interval       3    8.00 ms"),
        "{alone}"
    );
    assert!(
        alone.contains("portal_screencast.cursor.position_to_frame       3    8.00 ms"),
        "{alone}"
    );
    assert!(
        alone.contains("portal_screencast.cursor.estimated_position_rate     125.00 per second"),
        "{alone}"
    );
    // One image change, so no interval between two, and no motion to set
    // anything against.
    assert!(!alone.contains("cursor.image_interval"), "{alone}");
    assert!(!alone.contains("cursor.motion_to_position"), "{alone}");

    // With the capture of the pointer motion that was requested meanwhile.
    let motion = fixture("sway-inject-motion.json");
    let both = dsitell(&["timing", text(&motion), text(&cast)]);
    assert_eq!(both.status.code(), Some(0));
    let both = stdout(&both);
    assert!(
        both.contains("portal_screencast.cursor.motion_to_position      1    7.00 ms"),
        "{both}"
    );

    let document: serde_json::Value = serde_json::from_str(&stdout(&dsitell(&[
        "--json",
        "timing",
        text(&motion),
        text(&cast),
    ])))
    .unwrap();
    let line = document["durations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|line| line["name"] == "portal_screencast.cursor.motion_to_position")
        .unwrap();
    assert_eq!(line["median_ns"], 7_000_000);
    assert_eq!(line["clock"], "instrument_arrival");

    // The health summary counts what the buffers carried, and no capture
    // holds a cursor's image: Its hash stands for it.
    let health = stdout(&dsitell(&["health", text(&cast)]));
    assert!(
        health.contains("7 of 7 buffer(s) carried cursor metadata, 6 of them naming a cursor"),
        "{health}"
    );
    let held = std::fs::read_to_string(&cast).unwrap();
    assert!(held.contains("\"sha256\""));
    assert!(held.contains("image_hashed_in_ns"));
}

#[test]
fn a_long_run_through_the_portal_route_is_followed_by_its_buffers() {
    let portal = fixture("soak-gnome-portal.jsonl");
    let series = dsitell(&[
        "timing",
        text(&portal),
        "--series",
        "portal_screencast.buffer_interval",
        "--bucket",
        "30s",
    ]);
    assert_eq!(series.status.code(), Some(0));
    let said = stdout(&series);
    assert!(said.contains("492 records read"), "{said}");
    assert!(said.contains("Whole run: 235 lengths"), "{said}");
    assert!(said.contains("+1:00.000      60"), "{said}");
    assert!(!said.contains("has no closing line"), "{said}");

    // Its markers are read from the stream like those of any capture.
    let timing = stdout(&dsitell(&["timing", text(&portal)]));
    assert!(
        timing.contains("portal_screencast.marker_read                  236"),
        "{timing}"
    );
    let health = stdout(&dsitell(&["health", text(&portal)]));
    assert!(
        health.contains("went through the read path \"helper mmap, read-only, synced\""),
        "{health}"
    );
    assert!(!health.contains("SOAK-"), "{health}");
}

#[test]
fn a_capture_that_outlasts_its_animation_is_counted_inside_the_time_it_presented() {
    let (capture, animation) = (
        fixture("soak-sway-paired-capture.jsonl"),
        fixture("soak-sway-paired-animate.jsonl"),
    );
    let series = [
        "timing",
        text(&capture),
        "--series",
        "wlr_screencopy.ready_interval",
    ];
    // Alone, the three frames of the still screen are in the figure, and
    // the last bucket is said to be partial.
    let alone = stdout(&dsitell(&series));
    assert!(alone.contains("Whole run: 581 lengths"), "{alone}");
    assert!(
        alone.contains("Longer than 500.00 ms (10 times the median): 3"),
        "{alone}"
    );
    assert!(
        alone.contains("The last bucket is partial: It covers 1.950 s of 10.000 s"),
        "{alone}"
    );
    assert!(!alone.contains("Counted:"), "{alone}");

    let mut paired = series.to_vec();
    paired.extend(["--animation", text(&animation)]);
    let output = dsitell(&paired);
    assert_eq!(output.status.code(), Some(0));
    let said = stdout(&output);
    assert!(
        said.contains("between +0:00.000 and +0:28.950 of the capture"),
        "{said}"
    );
    assert!(
        said.contains("from the first of its 600 commits to the last"),
        "{said}"
    );
    // The three of the still screen, and the one that ended just after the
    // last commit, which reaches across the span's end.
    assert!(
        said.contains("Left out: 0 that began before it and 4 that ended after it"),
        "{said}"
    );
    assert!(said.contains("Inside the span: 577 lengths"), "{said}");
    assert!(
        said.contains("Longer than 500.00 ms (10 times the median): 0"),
        "{said}"
    );
    assert!(!said.contains("+0:30.000"), "{said}");

    let mut as_json = vec!["--json"];
    as_json.extend(&paired);
    let document: serde_json::Value = serde_json::from_str(&stdout(&dsitell(&as_json))).unwrap();
    assert_eq!(document["span"]["left_out_after"], 4);
    assert_eq!(document["span"]["until_offset_ns"], 28_950_060_000u64);
    assert_eq!(document["whole"]["max_ns"], 50_000_000);
    assert_eq!(document["last_bucket_covers_ns"], 8_950_060_000u64);

    // Offsets from the start of the capture do the same without a second
    // capture, and both together are what both allow.
    let mut offsets = series.to_vec();
    offsets.extend(["--from", "10s", "--until", "25s"]);
    let said = stdout(&dsitell(&offsets));
    assert!(said.contains("given with --from and --until"), "{said}");
    assert!(said.contains("Inside the span: 299 lengths"), "{said}");
    let mut both = paired.clone();
    both.extend(["--from", "10s"]);
    let said = stdout(&dsitell(&both));
    assert!(
        said.contains("between +0:10.000 and +0:28.950 of the capture"),
        "{said}"
    );

    // The findings of the run are held to the same span.
    let health = stdout(&dsitell(&["health", text(&capture)]));
    assert!(health.contains("SOAK-001"), "{health}");
    let health = dsitell(&["health", text(&capture), "--animation", text(&animation)]);
    assert_eq!(health.status.code(), Some(0));
    let health = stdout(&health);
    assert!(!health.contains("SOAK-001  "), "{health}");
    assert!(
        health.contains("count only the lengths that began and ended inside the time in which"),
        "{health}"
    );
    let document: serde_json::Value = serde_json::from_str(&stdout(&dsitell(&[
        "--json",
        "health",
        text(&capture),
        "--animation",
        text(&animation),
    ])))
    .unwrap();
    let span = &document["captures"][0]["run_counted_within"];
    assert_eq!(span["until_ns"], 5_630_950_060_000u64);
    assert_eq!(
        document["captures"][0]["findings"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
}

#[test]
fn a_span_is_refused_across_two_boots_without_an_animation_or_without_a_series() {
    let capture = fixture("soak-sway-paired-capture.jsonl");
    let series = |more: &[&str]| {
        let mut line = vec![
            "timing",
            text(&capture),
            "--series",
            "wlr_screencopy.ready_interval",
        ];
        line.extend(more);
        dsitell(&line)
    };
    // The portal run is of another machine: Its times are no bound here.
    let other = fixture("soak-gnome-portal.jsonl");
    let refused = series(&["--animation", text(&other)]);
    assert_eq!(refused.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("holds no commit of an animation"),
        "{}",
        String::from_utf8_lossy(&refused.stderr)
    );
    // An animation of another boot.
    let rebooted = scratch("animate-other-boot").join("animate.jsonl");
    let animation = std::fs::read_to_string(fixture("soak-sway-paired-animate.jsonl")).unwrap();
    std::fs::write(
        &rebooted,
        animation.replace("0c7a1e52-93b4-4d6f-8a21-5e9b7c3d1f04", "another-boot"),
    )
    .unwrap();
    for refused in [
        series(&["--animation", text(&rebooted)]),
        dsitell(&["health", text(&capture), "--animation", text(&rebooted)]),
    ] {
        assert_eq!(refused.status.code(), Some(2));
        assert!(
            String::from_utf8_lossy(&refused.stderr).contains("different boot identifiers"),
            "{}",
            String::from_utf8_lossy(&refused.stderr)
        );
    }
    assert_eq!(
        series(&["--from", "20s", "--until", "10s"]).status.code(),
        Some(2)
    );
    let without = dsitell(&["timing", text(&capture), "--from", "5s"]);
    assert_eq!(without.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&without.stderr).contains("go with --series"));
}

#[test]
fn a_run_ended_by_its_until_file_is_read_as_a_run_that_ended_as_asked() {
    let ended = fixture("soak-sway-until-file.jsonl");
    let series = stdout(&dsitell(&[
        "timing",
        text(&ended),
        "--series",
        "wlr_screencopy.ready_interval",
        "--bucket",
        "1s",
    ]));
    assert!(
        series.contains("ended when the file named with --until-file appeared"),
        "{series}"
    );
    let health = dsitell(&["health", text(&ended)]);
    assert_eq!(health.status.code(), Some(0));
    let health = stdout(&health);
    // Neither a cap, nor an unclosed stream, nor a dissector that did not
    // finish.
    assert!(!health.contains("SOAK-"), "{health}");
    assert!(!health.contains("did not finish"), "{health}");
}

#[test]
fn a_figure_that_is_not_one_or_a_series_of_two_captures_is_a_usage_error() {
    let idle = fixture("soak-sway-idle.jsonl");
    let unknown = dsitell(&["timing", text(&idle), "--series", "capture.window"]);
    assert_eq!(unknown.status.code(), Some(2));
    let said = String::from_utf8_lossy(&unknown.stderr).into_owned();
    assert!(said.contains("not a figure that can be followed"), "{said}");
    assert!(said.contains("animation.commit_interval"), "{said}");

    let two = dsitell(&[
        "timing",
        text(&idle),
        text(&fixture("soak-sway-loaded.jsonl")),
        "--series",
        "wlr_screencopy.ready_interval",
    ]);
    assert_eq!(two.status.code(), Some(2));

    // A capture written as one document is followed the same way.
    let animated = stdout(&dsitell(&[
        "timing",
        text(&fixture("sway-screen-animate.json")),
        "--series",
        "animation.commit_interval",
        "--bucket",
        "100ms",
    ]));
    assert!(
        animated.contains("figure: animation.commit_interval"),
        "{animated}"
    );
    assert!(animated.contains("Whole run:"), "{animated}");
}

#[test]
fn an_idle_run_and_a_loaded_one_are_compared_with_the_load_each_was_taken_under() {
    let (idle, loaded) = (
        fixture("soak-sway-idle.jsonl"),
        fixture("soak-sway-loaded.jsonl"),
    );
    let compared = dsitell(&["compare", text(&idle), text(&loaded)]);
    let said = stdout(&compared);
    assert!(
        said.contains("Taken under: No load of this toolkit was running"),
        "{said}"
    );
    assert!(
        said.contains("Taken under: Running meanwhile was a cpu load of 4 worker(s)"),
        "{said}"
    );
    assert!(said.contains("wlr_screencopy.ready_interval"), "{said}");
    assert!(said.contains("SOAK-001"), "{said}");

    // The findings the load brought are a regression class of their own.
    let failing = dsitell(&[
        "compare",
        text(&idle),
        text(&loaded),
        "--fail-on",
        "findings",
    ]);
    assert_eq!(failing.status.code(), Some(1));
    let same = dsitell(&[
        "compare",
        text(&idle),
        text(&idle),
        "--fail-on",
        "findings,timing",
    ]);
    assert_eq!(same.status.code(), Some(0));

    // A capture that recorded nothing of the machine says so, and is not
    // called idle.
    let plain = stdout(&dsitell(&[
        "compare",
        text(&fixture("pair-sway-before.json")),
        text(&fixture("pair-sway-after.json")),
    ]));
    assert!(
        plain.contains("Taken under: The machine's state was not recorded"),
        "{plain}"
    );
}
