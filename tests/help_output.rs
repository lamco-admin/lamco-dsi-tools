//! What the three programs print as help, held to a stored copy.
//!
//! `tests/fixtures/help/<program>.txt` is every help surface of one program,
//! each under the command line that printed it: `--help`, `help`, `help
//! <group>` for each first word that is a group, and `help <command>` for
//! each command. The copies were first written from the code as it was before
//! the help formatters moved into `src/help_core.rs`, so the move is held to
//! having changed no byte of what a person reads.
//!
//! When a command's help changes on purpose, write the copies again and read
//! the difference before committing it:
//!
//! ```text
//! DSI_WRITE_HELP=1 cargo test --locked --features portable --test help_output
//! ```
//!
//! The stored copies are of a build with every feature of `portable`, since a
//! command whose feature is off is absent from the help. The test is compiled
//! for such a build only.
#![cfg(all(
    feature = "eis",
    feature = "capture",
    feature = "input",
    feature = "kernel",
    feature = "clipboard",
    feature = "outputs"
))]

use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::Command;

fn stored(program: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/help")
        .join(format!("{program}.txt"))
}

fn printed(binary: &str, args: &[&str]) -> String {
    let output = Command::new(binary).args(args).output().unwrap();
    assert!(
        output.status.success(),
        "{binary} {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// The commands a program's `help` lists: A name stands two spaces in, ahead
/// of its aliases and its gate tags, and everything under it stands four in.
fn listed_commands(listing: &str) -> Vec<String> {
    listing
        .lines()
        .filter(|line| line.starts_with("  ") && !line.starts_with("   "))
        .map(|line| {
            let name = line.trim_start();
            let end = [" (aliases: ", " ["]
                .iter()
                .filter_map(|mark| name.find(mark))
                .min()
                .unwrap_or(name.len());
            name[..end].to_owned()
        })
        .collect()
}

/// Every help surface of one program, in a fixed order.
fn every_surface(program: &str, binary: &str) -> String {
    let listing = printed(binary, &["help"]);
    let commands = listed_commands(&listing);
    assert!(commands.len() >= 5, "{program}: {commands:?}");

    let mut groups: Vec<&str> = commands
        .iter()
        .filter(|name| name.contains(' '))
        .map(|name| name.split(' ').next().unwrap())
        .collect();
    groups.dedup();

    let mut invocations: Vec<Vec<&str>> = vec![vec!["--help"], vec!["help"]];
    for group in groups {
        invocations.push(vec!["help", group]);
    }
    for command in &commands {
        let mut args = vec!["help"];
        args.extend(command.split(' '));
        invocations.push(args);
    }

    let mut out = String::new();
    for args in invocations {
        let _ = writeln!(out, "$ {program} {}", args.join(" "));
        out.push_str(&printed(binary, &args));
        out.push('\n');
    }
    out
}

fn assert_help_is_as_stored(program: &str, binary: &str) {
    let now = every_surface(program, binary);
    let path = stored(program);
    if std::env::var_os("DSI_WRITE_HELP").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &now).unwrap();
        return;
    }
    let before = std::fs::read_to_string(&path).unwrap();
    if before == now {
        return;
    }
    let differs = before
        .lines()
        .zip(now.lines())
        .position(|(stored, printed)| stored != printed)
        .unwrap_or_else(|| before.lines().count().min(now.lines().count()));
    panic!(
        "{program}: the help differs from {} at line {}:\n  stored:  {}\n  printed: {}\n\
         If the change is meant, write the copies again with DSI_WRITE_HELP=1.",
        path.display(),
        differs + 1,
        before.lines().nth(differs).unwrap_or("(nothing)"),
        now.lines().nth(differs).unwrap_or("(nothing)"),
    );
}

#[test]
fn dsisee_prints_the_help_it_printed() {
    assert_help_is_as_stored("dsisee", env!("CARGO_BIN_EXE_dsisee"));
}

#[test]
fn dsido_prints_the_help_it_printed() {
    assert_help_is_as_stored("dsido", env!("CARGO_BIN_EXE_dsido"));
}

#[test]
fn dsitell_prints_the_help_it_printed() {
    assert_help_is_as_stored("dsitell", env!("CARGO_BIN_EXE_dsitell"));
}

#[test]
fn a_listing_gives_up_each_command_name_without_its_aliases_and_tags() {
    let listing = "Group:\n  one two (aliases: ot) [dialog]\n    Summary\n    Syntax: x\n\n  \
                   three [side effects]\n    Summary\n";
    assert_eq!(listed_commands(listing), vec!["one two", "three"]);
}
