//! The man pages and the shell completions of the three programs, held to
//! the stored copies a package ships.
//!
//! `doc/man/` holds one page for each program and one for each of its
//! commands, at every depth (`dsisee.1`, `dsisee-capture.1`,
//! `dsisee-capture-probe.1`), and `completions/` holds each program's
//! completions for bash, zsh and fish under the file names those shells look
//! for (`dsisee.bash`, `_dsisee`, `dsisee.fish`). All of it is generated from
//! the clap command definitions, by `clap_mangen` and `clap_complete`, so that
//! a page can say nothing the command line does not. The files are stored and
//! not made at build time so that a package and a release tarball have them
//! with no build step, and so that a change to them is read in a diff.
//!
//! When a command or its flags change on purpose, or the version does (a page
//! names it), write the files again and read the difference before committing
//! it:
//!
//! ```text
//! DSI_WRITE_MANUAL=1 cargo test --locked --features portable manual
//! ```
//!
//! That also removes the page of a command that is gone. The stored copies are
//! of a build with every feature of `portable`, since a command whose feature
//! is off is absent from the command line, and this module is compiled for
//! such a build only. Each program's own tests call [`assert_as_stored`] with
//! its command tree, which no other module can name.
//!
//! What the generators write depends on their release and on clap's. The lock
//! file holds the releases the stored copies were written with.
//!
//! `doc/man/dsido-uinput.1` is written by hand: The helper takes no arguments
//! and has no command definition. A test here holds it to the protocol name,
//! the bounds and the exit codes the code has.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use clap_complete::Generator as _;

/// Set to anything, the stored files are written and nothing is compared.
const WRITE: &str = "DSI_WRITE_MANUAL";

const PROGRAMS: [&str; 3] = ["dsisee", "dsido", "dsitell"];

/// The one page nothing generates.
const HAND_WRITTEN_PAGE: &str = "dsido-uinput.1";

fn man_directory() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("doc/man")
}

fn completions_directory() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("completions")
}

fn writing() -> bool {
    std::env::var_os(WRITE).is_some()
}

/// A command's page and the pages of the commands under it, by file name.
fn pages_from(command: clap::Command, pages: &mut BTreeMap<String, Vec<u8>>) {
    for below in command.get_subcommands().filter(|c| !c.is_hide_set()) {
        pages_from(below.clone(), pages);
    }
    // Left to itself the generator names a page's source by the command's
    // last word and gives the version on a program's own page only.
    let man = clap_mangen::Man::new(command)
        .source(concat!("lamco-dsi-tools ", env!("CARGO_PKG_VERSION")))
        .manual("User Commands");
    let mut text = Vec::new();
    man.render(&mut text).unwrap();
    pages.insert(man.get_filename(), text);
}

/// Every man page of a program, by file name.
fn man_pages(command: &clap::Command) -> BTreeMap<String, Vec<u8>> {
    // Building the tree is what gives each command under the program its
    // whole name, which its page's title and file name are made from.
    let mut command = command.clone();
    command.build();
    let mut pages = BTreeMap::new();
    pages_from(command, &mut pages);
    pages
}

/// A program's completions for the three shells, by file name.
fn completions(program: &str, command: &clap::Command) -> BTreeMap<String, Vec<u8>> {
    use clap_complete::Shell;
    [Shell::Bash, Shell::Zsh, Shell::Fish]
        .into_iter()
        .map(|shell| {
            let mut text = Vec::new();
            clap_complete::generate(shell, &mut command.clone(), program, &mut text);
            (shell.file_name(program), text)
        })
        .collect()
}

/// Whether a stored page is one of this program's generated ones, by its name.
fn page_of(program: &str, file: &str) -> bool {
    file != HAND_WRITTEN_PAGE
        && (file == format!("{program}.1")
            || (file.starts_with(&format!("{program}-")) && file.ends_with(".1")))
}

fn names_in(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("{}: {error}", directory.display()))
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// One generated file against its stored copy, or written in its place.
fn hold(directory: &Path, name: &str, generated: &[u8]) {
    let path = directory.join(name);
    if writing() {
        std::fs::create_dir_all(directory).unwrap();
        std::fs::write(&path, generated).unwrap();
        return;
    }
    let stored = std::fs::read(&path).unwrap_or_else(|error| {
        panic!(
            "{}: {error}. If the file is new, write the copies with {WRITE}=1.",
            path.display()
        )
    });
    if stored == generated {
        return;
    }
    let (stored, generated) = (
        String::from_utf8_lossy(&stored),
        String::from_utf8_lossy(generated),
    );
    let differs = stored
        .lines()
        .zip(generated.lines())
        .position(|(stored, generated)| stored != generated)
        .unwrap_or_else(|| stored.lines().count().min(generated.lines().count()));
    panic!(
        "{} differs from what the code generates at line {}:\n  stored:    {}\n  generated: {}\n\
         If the change is meant, write the copies again with {WRITE}=1.",
        path.display(),
        differs + 1,
        stored.lines().nth(differs).unwrap_or("<the file ends>"),
        generated.lines().nth(differs).unwrap_or("<the text ends>"),
    );
}

/// A program's man pages and completions, held to the stored copies, or
/// written in their place when [`WRITE`] is set.
pub(crate) fn assert_as_stored(program: &str, command: &clap::Command) {
    assert!(PROGRAMS.contains(&program), "{program}");

    let pages = man_pages(command);
    assert!(pages.contains_key(&format!("{program}.1")), "{program}");
    assert!(
        !pages.contains_key(HAND_WRITTEN_PAGE),
        "a command's page would take the place of the page written by hand"
    );
    let directory = man_directory();
    for (name, text) in &pages {
        hold(&directory, name, text);
    }
    // A page with no command behind it is one a reader would follow nowhere.
    let left_over: Vec<String> = names_in(&directory)
        .into_iter()
        .filter(|name| page_of(program, name) && !pages.contains_key(name))
        .collect();
    if writing() {
        for name in &left_over {
            std::fs::remove_file(directory.join(name)).unwrap();
        }
    } else {
        assert_eq!(
            left_over,
            Vec::<String>::new(),
            "{} holds pages of commands {program} no longer has. Write the copies again with \
             {WRITE}=1.",
            directory.display()
        );
    }

    let directory = completions_directory();
    for (name, text) in &completions(program, command) {
        hold(&directory, name, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drive::kernel_protocol as protocol;

    #[test]
    fn a_page_is_a_programs_by_its_name_and_the_hand_written_one_is_nobodys() {
        assert!(page_of("dsido", "dsido.1"));
        assert!(page_of("dsido", "dsido-eis-inject.1"));
        assert!(!page_of("dsido", "dsido-uinput.1"));
        assert!(!page_of("dsido", "dsisee.1"));
        assert!(!page_of("dsisee", "dsisee-capture.7"));
        // No program's name begins another's, so no page is claimed twice.
        for one in PROGRAMS {
            for other in PROGRAMS {
                assert!(one == other || !page_of(one, &format!("{other}-observe.1")));
            }
        }
    }

    #[test]
    fn the_two_directories_hold_nothing_but_the_three_programs_files_and_the_helpers_page() {
        // While the copies are being written the directories change under a
        // reader, and what is in them is then held by the next run.
        if writing() {
            return;
        }
        let pages = names_in(&man_directory());
        assert!(pages.len() > PROGRAMS.len(), "{pages:?}");
        for name in &pages {
            assert!(
                name == HAND_WRITTEN_PAGE || PROGRAMS.iter().any(|program| page_of(program, name)),
                "doc/man/{name} is no program's page"
            );
        }
        let mut expected: Vec<String> = PROGRAMS
            .iter()
            .flat_map(|program| {
                [
                    format!("{program}.bash"),
                    format!("_{program}"),
                    format!("{program}.fish"),
                ]
            })
            .collect();
        expected.sort();
        assert_eq!(names_in(&completions_directory()), expected);
    }

    #[test]
    fn the_helpers_page_names_the_protocol_the_bounds_and_the_exit_codes_the_code_has() {
        let page = std::fs::read_to_string(man_directory().join(HAND_WRITTEN_PAGE)).unwrap();
        // The page is roff, in which a hyphen that is meant as one is escaped.
        let said = page.replace("\\-", "-");
        for stated in [
            protocol::PROTOCOL.to_owned(),
            protocol::UINPUT_NODE.to_owned(),
            format!(
                "At most {} bytes, read as one line.",
                protocol::MAX_REQUEST_BYTES
            ),
            format!("At most {}.", protocol::MAX_STEPS),
            format!("At most {} ms for each pause.", protocol::MAX_PAUSE_MS),
            format!(
                "At most {} ms before the first step, and at most {} ms after the last.",
                protocol::MAX_SETTLE_MS,
                protocol::MAX_SETTLE_AFTER_MS
            ),
            format!("At most {:#x}.", protocol::MAX_KEY_CODE),
            format!("At most {} for each step.", protocol::MAX_RELATIVE),
            format!("At most {} in each direction.", protocol::MAX_EXTENT),
            format!("Numbered 0 to {}.", protocol::MAX_TOUCH_ID),
            format!("line \\fB{}\\fR arrives", protocol::GO_AHEAD),
        ] {
            assert!(said.contains(&stated), "the page does not say `{stated}`");
        }
        for (code, meaning) in [
            (0, "Done."),
            (protocol::EXIT_FAILED, "Failed."),
            (protocol::EXIT_USAGE, "Not a request the helper takes"),
            (protocol::EXIT_REFUSED, "Refused:"),
            (protocol::EXIT_NOT_AVAILABLE, "No uinput here:"),
        ] {
            assert!(
                said.contains(&format!(".TP\n.B {code}\n{meaning}")),
                "the page does not give exit code {code} as `{meaning}`"
            );
        }
    }
}
