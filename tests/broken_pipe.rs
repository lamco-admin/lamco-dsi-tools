//! Each program stops quietly when the reader of its standard output has
//! gone, as it has in `dsitell findings | head`.

use std::process::{Command, Stdio};

/// Run a program with its standard output connected to a pipe nobody reads,
/// and return its exit status and what it wrote to standard error.
fn run_into_a_closed_pipe(program: &str, args: &[&str]) -> (Option<i32>, String) {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let output = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(writer)
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn assert_quiet_exit(program: &str, args: &[&str]) {
    let (status, stderr) = run_into_a_closed_pipe(program, args);
    assert_eq!(status, Some(141), "{program} {args:?}: {stderr}");
    assert!(!stderr.contains("panicked"), "{program} {args:?}: {stderr}");
    assert!(stderr.is_empty(), "{program} {args:?}: {stderr}");
}

#[test]
fn dsitell_stops_quietly_when_its_reader_is_gone() {
    assert_quiet_exit(env!("CARGO_BIN_EXE_dsitell"), &["findings"]);
    assert_quiet_exit(env!("CARGO_BIN_EXE_dsitell"), &["--json", "findings"]);
    assert_quiet_exit(env!("CARGO_BIN_EXE_dsitell"), &["help"]);
}

#[test]
fn dsisee_stops_quietly_when_its_reader_is_gone() {
    assert_quiet_exit(env!("CARGO_BIN_EXE_dsisee"), &["help"]);
    assert_quiet_exit(env!("CARGO_BIN_EXE_dsisee"), &["help", "observe"]);
}

#[test]
fn dsido_stops_quietly_when_its_reader_is_gone() {
    assert_quiet_exit(env!("CARGO_BIN_EXE_dsido"), &["help"]);
}
