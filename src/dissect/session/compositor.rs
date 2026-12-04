//! The compositor's identity: what can be observed, and where each fact came
//! from.
//!
//! Three kinds of fact are recorded, each with its source:
//!
//! - What the session was told about itself: `XDG_CURRENT_DESKTOP`,
//!   `XDG_SESSION_TYPE` and `WAYLAND_DISPLAY`. These are labels the session
//!   was started with, not observations of the compositor.
//! - The compositor's process, which the kernel names: the process that owns
//!   the listening end of the Wayland socket, read with `SO_PEERCRED`.
//! - The compositor's version, from what that compositor provides: its control
//!   program where it has one, which asks the running compositor, and its own
//!   `--version` flag, which answers for the installed program. The command
//!   used and its raw output are both recorded. An answer that is a JSON
//!   document (`swaymsg -t get_version`, `hyprctl version -j`) is also
//!   recorded by the members that state the version, in the answer's own
//!   names, beside the raw output and never in its place.
//!
//! A fact that could not be read is recorded as not read, with the reason. No
//! fact is ever filled in from another: a desktop name is not turned into a
//! compositor name, and no version is assumed.

use anyhow::Result;
use serde::Serialize;

use crate::capture::{CaptureSink, Gates};
use crate::dissector::{self, Descriptor, Dissector, FellShort};
use crate::lens::desktop;
use crate::record::{Kind, Native, Record};
use crate::transport::program::{self, ProgramFault, ProgramOutput};
use crate::transport::wayland::{self, SocketPeer};
use crate::transport::{Fault, host};

const MECHANISM: (&str, &str) = ("compositor-identity", "session.compositor");

pub(crate) const PROCESS_MEMBER: &str = "compositor_process";
pub(crate) const VERSION_MEMBER: &str = "compositor_version";
const VARIABLE_MEMBER: &str = "environment_variable";

/// The session variables that say what the desktop was started as.
const SESSION_VARIABLES: [&str; 3] = ["XDG_CURRENT_DESKTOP", "XDG_SESSION_TYPE", "WAYLAND_DISPLAY"];

/// Whose version a command reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AnswersFor {
    /// The command asks the compositor that is running.
    RunningCompositor,
    /// The command is the compositor's own program printing its version. It
    /// answers for what is installed, which is the running compositor's
    /// version only if the program was not replaced since the session began.
    InstalledProgram,
}

impl AnswersFor {
    fn label(self) -> &'static str {
        match self {
            Self::RunningCompositor => "running compositor",
            Self::InstalledProgram => "installed program",
        }
    }
}

/// One command that reports a compositor's version.
#[derive(Debug, Clone, Copy)]
struct Attempt {
    program: &'static str,
    args: &'static [&'static str],
    answers_for: AnswersFor,
}

impl Attempt {
    fn command_line(&self) -> String {
        std::iter::once(self.program)
            .chain(self.args.iter().copied())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// How one compositor's version is obtained.
#[derive(Debug)]
struct VersionMethod {
    /// The compositor, by the name it is known under.
    compositor: &'static str,
    /// The names its program goes by, in full. A process is matched to one
    /// through [`program_name`], which undoes wrapping and truncation.
    process_names: &'static [&'static str],
    /// What it puts in `XDG_CURRENT_DESKTOP`, compared without regard to case.
    /// Used only when the process could not be identified.
    desktop_names: &'static [&'static str],
    attempts: &'static [Attempt],
}

const fn asks_running(program: &'static str, args: &'static [&'static str]) -> Attempt {
    Attempt {
        program,
        args,
        answers_for: AnswersFor::RunningCompositor,
    }
}

const fn own_version(program: &'static str) -> Attempt {
    Attempt {
        program,
        args: &["--version"],
        answers_for: AnswersFor::InstalledProgram,
    }
}

/// The eight compositors the instrument knows how to ask. `KWin`'s socket is
/// opened by its wrapper program, so both names are listed for it.
const VERSION_METHODS: &[VersionMethod] = &[
    VersionMethod {
        compositor: "Mutter",
        process_names: &["gnome-shell"],
        desktop_names: &["GNOME"],
        attempts: &[own_version("gnome-shell")],
    },
    VersionMethod {
        compositor: "KWin",
        process_names: &["kwin_wayland", "kwin_wayland_wrapper"],
        desktop_names: &["KDE"],
        attempts: &[own_version("kwin_wayland")],
    },
    VersionMethod {
        compositor: "Sway",
        process_names: &["sway"],
        desktop_names: &["sway"],
        attempts: &[
            asks_running("swaymsg", &["-t", "get_version"]),
            own_version("sway"),
        ],
    },
    VersionMethod {
        compositor: "Hyprland",
        process_names: &["Hyprland", "hyprland"],
        desktop_names: &["Hyprland"],
        attempts: &[
            asks_running("hyprctl", &["version", "-j"]),
            own_version("Hyprland"),
        ],
    },
    VersionMethod {
        compositor: "niri",
        process_names: &["niri"],
        desktop_names: &["niri"],
        attempts: &[
            asks_running("niri", &["msg", "version"]),
            own_version("niri"),
        ],
    },
    VersionMethod {
        compositor: "Wayfire",
        process_names: &["wayfire"],
        desktop_names: &["Wayfire"],
        attempts: &[own_version("wayfire")],
    },
    VersionMethod {
        compositor: "COSMIC",
        process_names: &["cosmic-comp"],
        desktop_names: &["COSMIC"],
        attempts: &[own_version("cosmic-comp")],
    },
    VersionMethod {
        compositor: "labwc",
        process_names: &["labwc"],
        desktop_names: &["labwc"],
        attempts: &[own_version("labwc")],
    },
];

/// What picked the version method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SelectedBy {
    ProcessName,
    /// The kernel's name for the process was cut short, so the file name of
    /// its executable was used.
    ExecutableName,
    /// The kernel's name was cut short and the executable could not be read,
    /// so the method is the one whose program name begins with what is left.
    TruncatedProcessName,
    DesktopVariable,
}

impl SelectedBy {
    fn label(self) -> &'static str {
        match self {
            Self::ProcessName => "the name of the process on the Wayland socket",
            Self::ExecutableName => {
                "the file name of the executable of the process on the Wayland socket, because \
                 the kernel cut the process name short at 15 characters"
            }
            Self::TruncatedProcessName => {
                "the name of the process on the Wayland socket as far as the kernel kept it (15 \
                 characters); its executable was not read"
            }
            Self::DesktopVariable => "XDG_CURRENT_DESKTOP, because the process was not identified",
        }
    }
}

/// The kernel keeps this many bytes of a process name (`TASK_COMM_LEN` less
/// its terminator). A name of this length may have lost its end.
const COMM_LIMIT: usize = 15;

/// A wrapper script's naming of the program it wraps: Nix installs the real
/// program as `.<name>-wrapped` beside a script called `<name>`.
const WRAPPED_SUFFIX: &str = "-wrapped";

/// The name a program goes by, with a wrapper's decoration taken off: one
/// leading dot, and the `-wrapped` suffix.
fn unwrapped(name: &str) -> &str {
    let name = name.strip_prefix('.').unwrap_or(name);
    name.strip_suffix(WRAPPED_SUFFIX).unwrap_or(name)
}

/// The program a process runs, by name, and how the name was arrived at.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ProgramName {
    name: String,
    source: SelectedBy,
}

/// Work out a process's program name from what `/proc` gave.
///
/// The kernel's name is used when it is whole. When it fills all 15 bytes it
/// may be cut short, and the file name of the executable is used in its place:
/// `.kwin_wayland_w` is all the kernel keeps of
/// `.kwin_wayland_wrapper-wrapped`. With no executable to read, the cut name
/// is kept and marked, and is matched by how a known name begins.
fn program_name(process_name: Option<&str>, executable: Option<&str>) -> Option<ProgramName> {
    let from_executable = || {
        let path = executable?;
        // The kernel appends this once the file has been replaced on disk.
        let path = path.strip_suffix(" (deleted)").unwrap_or(path);
        let file = path.rsplit('/').next().filter(|file| !file.is_empty())?;
        Some(ProgramName {
            name: unwrapped(file).to_owned(),
            source: SelectedBy::ExecutableName,
        })
    };
    match process_name {
        Some(name) if name.len() < COMM_LIMIT => Some(ProgramName {
            name: unwrapped(name).to_owned(),
            source: SelectedBy::ProcessName,
        }),
        Some(name) => from_executable().or_else(|| {
            Some(ProgramName {
                name: name.to_owned(),
                source: SelectedBy::TruncatedProcessName,
            })
        }),
        None => from_executable(),
    }
}

/// Whether a name the kernel cut short can be the start of `known`, plain or
/// as a wrapper names it.
fn begins_as(known: &str, cut: &str) -> bool {
    match cut.strip_prefix('.') {
        Some(rest) => format!("{known}{WRAPPED_SUFFIX}").starts_with(rest),
        None => known.starts_with(cut),
    }
}

/// Pick the version method. The process decides when it was identified: That
/// is an observation. The desktop variable is the fallback and is recorded as
/// such, since a session can be told any name.
fn select_method(
    program: Option<&ProgramName>,
    current_desktop: Option<&str>,
) -> Option<(&'static VersionMethod, SelectedBy)> {
    if let Some(program) = program {
        let is_this = |known: &&str| match program.source {
            SelectedBy::TruncatedProcessName => begins_as(known, &program.name),
            _ => **known == program.name,
        };
        return VERSION_METHODS
            .iter()
            .find(|m| m.process_names.iter().any(is_this))
            .map(|m| (m, program.source));
    }
    let desktop = current_desktop?;
    VERSION_METHODS
        .iter()
        .find(|m| {
            desktop
                .split(':')
                .any(|part| m.desktop_names.iter().any(|d| d.eq_ignore_ascii_case(part)))
        })
        .map(|m| (m, SelectedBy::DesktopVariable))
}

// ── Pure: what was read, as records ─────────────────────────────────────────

fn variable_record(name: &str, value: Option<&str>) -> Record {
    Record::observed_now(
        MECHANISM,
        VARIABLE_MEMBER,
        Kind::Snapshot,
        Native::Map(vec![
            ("name".to_owned(), Native::Str(name.to_owned())),
            (
                "value".to_owned(),
                value.map_or_else(
                    || Native::not_read("the variable is not set"),
                    |v| Native::Str(v.to_owned()),
                ),
            ),
            (
                "source".to_owned(),
                Native::Str("environment variable of this process".to_owned()),
            ),
        ]),
    )
}

/// What `/proc` said about the process the kernel named.
struct ProcessFacts {
    peer: SocketPeer,
    name: Result<String, Fault>,
    executable: Result<String, Fault>,
}

fn process_record(socket: Option<&str>, facts: Result<&ProcessFacts, &Fault>) -> Record {
    let source = "SO_PEERCRED of the Wayland socket, then /proc/<pid>/comm and /proc/<pid>/exe";
    let mut fields = vec![("source".to_owned(), Native::Str(source.to_owned()))];
    if let Some(socket) = socket {
        fields.push(("socket".to_owned(), Native::Str(socket.to_owned())));
    }
    match facts {
        Err(fault) => fields.push(("process".to_owned(), Native::not_read(fault.to_string()))),
        Ok(facts) => {
            let or_reason = |read: &Result<String, Fault>| match read {
                Ok(text) => Native::Str(text.clone()),
                Err(fault) => Native::not_read(fault.to_string()),
            };
            fields.push(("pid".to_owned(), Native::I32(facts.peer.pid)));
            fields.push(("uid".to_owned(), Native::U32(facts.peer.uid)));
            fields.push(("name".to_owned(), or_reason(&facts.name)));
            fields.push(("executable".to_owned(), or_reason(&facts.executable)));
        }
    }
    Record::observed_now(
        MECHANISM,
        PROCESS_MEMBER,
        Kind::Snapshot,
        Native::Map(fields),
    )
}

/// One attempt to read the version: the command, whose version it reports, and
/// what it printed or why nothing was read.
fn version_record(
    method: &VersionMethod,
    selection: &Selection<'_>,
    attempt: &Attempt,
    answer: Result<&ProgramOutput, &ProgramFault>,
) -> Record {
    let raw_output = match answer {
        Ok(output) => Native::Str(output.stdout.clone()),
        Err(fault) => Native::not_read(fault.to_string()),
    };
    let mut fields = vec![
        (
            "compositor".to_owned(),
            Native::Str(method.compositor.to_owned()),
        ),
        (
            "selected_by".to_owned(),
            Native::Str(selection.by.label().to_owned()),
        ),
    ];
    if let Some(matched) = selection.matched_name {
        fields.push(("matched_name".to_owned(), Native::Str(matched.to_owned())));
    }
    fields.extend([
        ("command".to_owned(), Native::Str(attempt.command_line())),
        (
            "answers_for".to_owned(),
            Native::Str(attempt.answers_for.label().to_owned()),
        ),
        ("raw_output".to_owned(), raw_output),
    ]);
    // Only a JSON answer has members to record. A text answer is its own
    // statement, and no number is cut out of it.
    if let Some(members) = answer
        .ok()
        .and_then(|output| desktop::version_members(&output.stdout))
    {
        fields.push((
            "version".to_owned(),
            members.map_or_else(Native::not_read, Native::Map),
        ));
    }
    Record::observed_now(
        MECHANISM,
        VERSION_MEMBER,
        Kind::Snapshot,
        Native::Map(fields),
    )
}

/// What picked a version method, and the program name it was matched on when
/// that is not the kernel's process name as recorded: a wrapper's decoration
/// was taken off, or the executable's file name was used.
struct Selection<'a> {
    by: SelectedBy,
    matched_name: Option<&'a str>,
}

/// The record for a session whose compositor the instrument has no way to ask.
fn no_method_record(process_name: Option<&str>, current_desktop: Option<&str>) -> Record {
    let reason = match (process_name, current_desktop) {
        (Some(name), _) => format!("no version method is known for the process `{name}`"),
        (None, Some(desktop)) => format!(
            "the compositor's process was not identified, and no version method is known for \
             the desktop name `{desktop}`"
        ),
        (None, None) => "the compositor's process was not identified and XDG_CURRENT_DESKTOP is \
                         not set"
            .to_owned(),
    };
    Record::observed_now(
        MECHANISM,
        VERSION_MEMBER,
        Kind::Snapshot,
        Native::Map(vec![("raw_output".to_owned(), Native::not_read(reason))]),
    )
}

// ── Reading the system ──────────────────────────────────────────────────────

fn read_process() -> Result<ProcessFacts, Fault> {
    let peer = wayland::socket_peer()?;
    Ok(ProcessFacts {
        peer,
        name: host::process_name(peer.pid),
        executable: host::process_executable(peer.pid)
            .map(|path| path.to_string_lossy().into_owned()),
    })
}

async fn observe_identity() -> Vec<Record> {
    let mut records: Vec<Record> = SESSION_VARIABLES
        .iter()
        .map(|name| variable_record(name, host::env_var(name).as_deref()))
        .collect();

    let socket = wayland::socket_path().map(|p| p.to_string_lossy().into_owned());
    let process = read_process();
    records.push(process_record(socket.as_deref(), process.as_ref()));

    let facts = process.as_ref().ok();
    let process_name = facts.and_then(|p| p.name.as_deref().ok());
    let program = program_name(
        process_name,
        facts.and_then(|p| p.executable.as_deref().ok()),
    );
    let current_desktop = host::env_var("XDG_CURRENT_DESKTOP");
    let Some((method, by)) = select_method(program.as_ref(), current_desktop.as_deref()) else {
        records.push(no_method_record(
            program.as_ref().map(|p| p.name.as_str()),
            current_desktop.as_deref(),
        ));
        return records;
    };
    let selection = Selection {
        by,
        matched_name: program
            .as_ref()
            .map(|p| p.name.as_str())
            .filter(|matched| Some(*matched) != process_name),
    };
    for attempt in method.attempts {
        let answer = program::run(attempt.program, attempt.args).await;
        records.push(version_record(method, &selection, attempt, answer.as_ref()));
    }
    records
}

struct CompositorDissector {
    descriptor: Descriptor,
}

#[async_trait::async_trait(?Send)]
impl Dissector for CompositorDissector {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    /// Every fact that cannot be read is a record saying so, so this dissector
    /// has no way to fail as a whole.
    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        Ok(observe_identity().await)
    }
}

pub(crate) fn dissector() -> Box<dyn Dissector> {
    Box::new(CompositorDissector {
        descriptor: Descriptor {
            mechanism_id: MECHANISM.0,
            function: "session",
            transport: "host",
            observability: "polled",
            finding_prefix: MECHANISM.1,
            gates: Gates::NONE,
        },
    })
}

/// The compositor the version records name, if any did. This is the name the
/// version method was selected under, not something read from the compositor.
pub(crate) fn compositor_named(records: &[Record]) -> Option<&str> {
    records
        .iter()
        .filter(|r| r.member == VERSION_MEMBER)
        .find_map(|r| r.field("compositor"))
        .and_then(Native::as_str)
}

/// The identity records as text.
pub(crate) fn print_records(records: &[Record]) {
    let text =
        |record: &Record, key: &str| record.field(key).map_or_else(String::new, Native::to_text);

    for record in records.iter().filter(|r| r.member == VARIABLE_MEMBER) {
        println!("{:<20} {}", text(record, "name"), text(record, "value"));
    }

    for record in records.iter().filter(|r| r.member == PROCESS_MEMBER) {
        println!("\nCompositor process (from {}):", text(record, "source"));
        if let Some(socket) = record.field("socket") {
            println!("  socket      {}", socket.to_text());
        }
        if let Some(unread) = record.field("process") {
            println!("  {}", unread.to_text());
            continue;
        }
        println!("  pid         {}", text(record, "pid"));
        println!("  name        {}", text(record, "name"));
        println!("  executable  {}", text(record, "executable"));
    }

    println!("\nCompositor version:");
    for record in records.iter().filter(|r| r.member == VERSION_MEMBER) {
        let Some(command) = record.field("command") else {
            println!("  {}", text(record, "raw_output"));
            continue;
        };
        println!(
            "  `{}` (answers for the {}; method for {}, selected by {}{}):",
            command.to_text(),
            text(record, "answers_for"),
            text(record, "compositor"),
            text(record, "selected_by"),
            record
                .field("matched_name")
                .map_or_else(String::new, |name| format!(
                    ", matched as `{}`",
                    name.to_text()
                ))
        );
        for line in text(record, "raw_output").lines() {
            println!("      {line}");
        }
    }
}

#[derive(Debug, Serialize)]
struct IdentitySummary {
    /// The compositor whose version method was used, or nothing when none
    /// applied.
    method_for: Option<String>,
    commands_answered: usize,
    commands_tried: usize,
}

fn summarize(records: &[Record]) -> IdentitySummary {
    let attempts: Vec<&Record> = records
        .iter()
        .filter(|r| r.member == VERSION_MEMBER && r.field("command").is_some())
        .collect();
    IdentitySummary {
        method_for: compositor_named(records).map(str::to_owned),
        commands_answered: attempts
            .iter()
            .filter(|r| {
                r.field("raw_output")
                    .is_some_and(|out| out.why_not_read().is_none())
            })
            .count(),
        commands_tried: attempts.len(),
    }
}

/// `wayland diagnose`: the compositor's identity, from records.
pub(crate) async fn run(tool: &'static str, sink: &CaptureSink) -> Result<()> {
    let capture = dissector::capture_from(tool, dissector().as_mut()).await?;
    if sink.emit(&capture.with_summary(&summarize(&capture.records)))? {
        return Ok(());
    }
    println!("=== Compositor identity ===");
    print_records(&capture.records);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(text: &str) -> ProgramOutput {
        ProgramOutput {
            stdout: text.to_owned(),
            stderr: String::new(),
        }
    }

    fn method(compositor: &str) -> &'static VersionMethod {
        VERSION_METHODS
            .iter()
            .find(|m| m.compositor == compositor)
            .unwrap()
    }

    #[test]
    fn all_eight_compositors_have_a_version_method() {
        let names: Vec<&str> = VERSION_METHODS.iter().map(|m| m.compositor).collect();
        assert_eq!(
            names,
            [
                "Mutter", "KWin", "Sway", "Hyprland", "niri", "Wayfire", "COSMIC", "labwc"
            ]
        );
        for m in VERSION_METHODS {
            assert!(!m.attempts.is_empty(), "{}", m.compositor);
            assert!(!m.process_names.is_empty(), "{}", m.compositor);
        }
    }

    #[test]
    fn the_command_for_each_compositor_is_the_one_it_provides() {
        let commands = |compositor: &str| -> Vec<String> {
            method(compositor)
                .attempts
                .iter()
                .map(Attempt::command_line)
                .collect()
        };
        assert_eq!(commands("Mutter"), ["gnome-shell --version"]);
        assert_eq!(commands("KWin"), ["kwin_wayland --version"]);
        assert_eq!(
            commands("Sway"),
            ["swaymsg -t get_version", "sway --version"]
        );
        assert_eq!(
            commands("Hyprland"),
            ["hyprctl version -j", "Hyprland --version"]
        );
        assert_eq!(commands("niri"), ["niri msg version", "niri --version"]);
        assert_eq!(commands("Wayfire"), ["wayfire --version"]);
        assert_eq!(commands("COSMIC"), ["cosmic-comp --version"]);
        assert_eq!(commands("labwc"), ["labwc --version"]);

        // A control program asks the running compositor; a --version flag does not.
        assert_eq!(
            method("Sway").attempts[0].answers_for,
            AnswersFor::RunningCompositor
        );
        assert_eq!(
            method("Sway").attempts[1].answers_for,
            AnswersFor::InstalledProgram
        );
    }

    fn by(by: SelectedBy) -> Selection<'static> {
        Selection {
            by,
            matched_name: None,
        }
    }

    /// The method a process selects, and by what.
    fn selected(
        process_name: Option<&str>,
        executable: Option<&str>,
        desktop: Option<&str>,
    ) -> Option<(&'static str, SelectedBy)> {
        let program = program_name(process_name, executable);
        select_method(program.as_ref(), desktop).map(|(m, by)| (m.compositor, by))
    }

    #[test]
    fn the_process_name_selects_the_method_before_the_desktop_variable() {
        assert_eq!(
            selected(Some("Hyprland"), None, Some("GNOME")),
            Some(("Hyprland", SelectedBy::ProcessName))
        );

        // A process that is known and not in the table selects nothing. The
        // desktop variable is not consulted to paper over it.
        assert_eq!(selected(Some("weston"), None, Some("GNOME")), None);
    }

    #[test]
    fn a_name_the_kernel_cut_short_is_read_from_the_executable() {
        // As on NixOS with Plasma 6: the wrapped wrapper, 29 characters long.
        let nix = "/nix/store/0123456789abcdfghijklmnpqrsvwxyz-kwin-6.5.6/bin/.kwin_wayland_wrapper-wrapped";
        assert_eq!(
            program_name(Some(".kwin_wayland_w"), Some(nix)),
            Some(ProgramName {
                name: "kwin_wayland_wrapper".to_owned(),
                source: SelectedBy::ExecutableName,
            })
        );
        assert_eq!(
            selected(Some(".kwin_wayland_w"), Some(nix), None),
            Some(("KWin", SelectedBy::ExecutableName))
        );

        // KWin's wrapper where nothing is wrapped: 20 characters, cut to 15.
        assert_eq!(
            selected(
                Some("kwin_wayland_wr"),
                Some("/usr/bin/kwin_wayland_wrapper"),
                None
            ),
            Some(("KWin", SelectedBy::ExecutableName))
        );
        // A program replaced on disk since it started.
        assert_eq!(
            selected(
                Some("kwin_wayland_wr"),
                Some("/usr/bin/kwin_wayland_wrapper (deleted)"),
                None
            ),
            Some(("KWin", SelectedBy::ExecutableName))
        );
    }

    #[test]
    fn a_cut_name_with_no_executable_is_matched_by_how_a_known_name_begins() {
        for (cut, compositor) in [
            ("kwin_wayland_wr", "KWin"),
            (".kwin_wayland_w", "KWin"),
            (".gnome-shell-wr", "Mutter"),
            (".Hyprland-wrapp", "Hyprland"),
            (".wayfire-wrappe", "Wayfire"),
            (".cosmic-comp-wr", "COSMIC"),
        ] {
            assert_eq!(cut.len(), COMM_LIMIT, "{cut}");
            assert_eq!(
                selected(Some(cut), None, Some("XFCE")),
                Some((compositor, SelectedBy::TruncatedProcessName)),
                "{cut}"
            );
        }
        // A cut name that begins no known program selects nothing.
        assert_eq!(selected(Some("weston-desktop-"), None, None), None);
        assert_eq!(selected(Some(".weston-wrapped-"), None, None), None);
    }

    #[test]
    fn a_wrapped_name_is_recognized_for_every_compositor() {
        for method in VERSION_METHODS {
            for known in method.process_names {
                let wrapped = format!(".{known}{WRAPPED_SUFFIX}");
                let executable = format!("/nix/store/example-1.0/bin/{wrapped}");
                // What the kernel keeps of it.
                let comm: String = wrapped.chars().take(COMM_LIMIT).collect();

                let (found, _) = selected(Some(&comm), Some(&executable), None).unwrap();
                assert_eq!(found, method.compositor, "{wrapped} with its executable");
                let (found, _) = selected(Some(&comm), None, None).unwrap();
                assert_eq!(found, method.compositor, "{comm} alone");
                // The process name could not be read at all.
                let (found, by) = selected(None, Some(&executable), Some("XFCE")).unwrap();
                assert_eq!(found, method.compositor);
                assert_eq!(by, SelectedBy::ExecutableName);
            }
        }
        // Short enough to arrive whole: the kernel's name is the source.
        assert_eq!(
            selected(Some(".sway-wrapped"), None, None),
            Some(("Sway", SelectedBy::ProcessName))
        );
        assert_eq!(unwrapped(".labwc-wrapped"), "labwc");
        assert_eq!(unwrapped("sway"), "sway");
        // Only the wrapper's decoration is taken off.
        assert_eq!(unwrapped("..sway"), ".sway");
    }

    #[test]
    fn the_record_names_what_was_matched_when_it_is_not_the_process_name() {
        let attempt = &method("KWin").attempts[0];
        let answer = output("kwin 6.5.6\n");
        let unwrapped_match = version_record(
            method("KWin"),
            &Selection {
                by: SelectedBy::ExecutableName,
                matched_name: Some("kwin_wayland_wrapper"),
            },
            attempt,
            Ok(&answer),
        );
        assert_eq!(
            unwrapped_match
                .field("matched_name")
                .and_then(Native::as_str),
            Some("kwin_wayland_wrapper")
        );
        assert!(
            unwrapped_match
                .field("selected_by")
                .and_then(Native::as_str)
                .is_some_and(|by| by.contains("cut the process name short"))
        );
        assert_eq!(
            unwrapped_match.field("raw_output").and_then(Native::as_str),
            Some("kwin 6.5.6\n")
        );

        let plain = version_record(
            method("KWin"),
            &Selection {
                by: SelectedBy::ProcessName,
                matched_name: None,
            },
            attempt,
            Ok(&answer),
        );
        assert!(plain.field("matched_name").is_none());
    }

    #[test]
    fn the_desktop_variable_is_a_labeled_fallback() {
        let (found, by) = select_method(None, Some("ubuntu:GNOME")).unwrap();
        assert_eq!(found.compositor, "Mutter");
        assert_eq!(by, SelectedBy::DesktopVariable);

        assert_eq!(
            select_method(None, Some("sway:wlroots"))
                .unwrap()
                .0
                .compositor,
            "Sway"
        );
        assert_eq!(
            select_method(None, Some("KDE")).unwrap().0.compositor,
            "KWin"
        );
        assert!(select_method(None, Some("XFCE")).is_none());
        assert!(select_method(None, None).is_none());
    }

    #[test]
    fn each_compositors_output_is_recorded_raw_with_its_command() {
        let cases: [(&str, usize, &str); 13] = [
            (
                "Sway",
                0,
                include_str!("../../../tests/fixtures/compositor-versions/swaymsg.json"),
            ),
            (
                "Sway",
                1,
                include_str!("../../../tests/fixtures/compositor-versions/sway-dev.txt"),
            ),
            (
                "Hyprland",
                1,
                include_str!("../../../tests/fixtures/compositor-versions/hyprland.txt"),
            ),
            (
                "Mutter",
                0,
                include_str!("../../../tests/fixtures/compositor-versions/gnome-shell.txt"),
            ),
            (
                "KWin",
                0,
                include_str!("../../../tests/fixtures/compositor-versions/kwin_wayland.txt"),
            ),
            (
                "Sway",
                0,
                include_str!("../../../tests/fixtures/compositor-versions/swaymsg.txt"),
            ),
            (
                "Sway",
                1,
                include_str!("../../../tests/fixtures/compositor-versions/sway.txt"),
            ),
            (
                "Hyprland",
                0,
                include_str!("../../../tests/fixtures/compositor-versions/hyprctl.json"),
            ),
            (
                "niri",
                0,
                include_str!("../../../tests/fixtures/compositor-versions/niri-msg.txt"),
            ),
            (
                "niri",
                1,
                include_str!("../../../tests/fixtures/compositor-versions/niri.txt"),
            ),
            (
                "Wayfire",
                0,
                include_str!("../../../tests/fixtures/compositor-versions/wayfire.txt"),
            ),
            (
                "COSMIC",
                0,
                include_str!("../../../tests/fixtures/compositor-versions/cosmic-comp.txt"),
            ),
            (
                "labwc",
                0,
                include_str!("../../../tests/fixtures/compositor-versions/labwc.txt"),
            ),
        ];
        for (compositor, attempt_index, printed) in cases {
            let m = method(compositor);
            let attempt = &m.attempts[attempt_index];
            let record = version_record(
                m,
                &by(SelectedBy::ProcessName),
                attempt,
                Ok(&output(printed)),
            );

            assert_eq!(record.member, "compositor_version");
            assert_eq!(
                record.field("raw_output").and_then(Native::as_str),
                Some(printed),
                "{compositor}"
            );
            assert_eq!(
                record.field("command").and_then(Native::as_str),
                Some(attempt.command_line().as_str())
            );
            assert_eq!(
                record.field("compositor").and_then(Native::as_str),
                Some(compositor)
            );
        }
    }

    #[test]
    fn a_json_answer_is_recorded_by_its_version_members_beside_the_raw_output() {
        let printed = include_str!("../../../tests/fixtures/compositor-versions/swaymsg.json");
        let m = method("Sway");
        let record = version_record(
            m,
            &by(SelectedBy::ProcessName),
            &m.attempts[0],
            Ok(&output(printed)),
        );
        assert_eq!(
            record.field("raw_output").and_then(Native::as_str),
            Some(printed)
        );
        let Some(Native::Map(version)) = record.field("version") else {
            panic!("no version members: {record:?}");
        };
        let member = |name: &str| version.iter().find(|(key, _)| key == name).map(|(_, v)| v);
        assert_eq!(
            member("human_readable").and_then(Native::as_str),
            Some("1.9")
        );
        assert_eq!(member("major").map(Native::to_text).as_deref(), Some("1"));
        assert_eq!(member("minor").map(Native::to_text).as_deref(), Some("9"));
        assert_eq!(member("patch").map(Native::to_text).as_deref(), Some("0"));
        assert!(member("loaded_config_file_name").is_none());

        let hyprland = method("Hyprland");
        let record = version_record(
            hyprland,
            &by(SelectedBy::ProcessName),
            &hyprland.attempts[0],
            Ok(&output(include_str!(
                "../../../tests/fixtures/compositor-versions/hyprctl.json"
            ))),
        );
        let Some(Native::Map(version)) = record.field("version") else {
            panic!("no version members: {record:?}");
        };
        assert!(
            version
                .iter()
                .any(|(key, value)| key == "version" && value.as_str() == Some("0.52.1"))
        );

        // A JSON answer that cannot be read says so, and the output stays.
        let cut = version_record(
            m,
            &by(SelectedBy::ProcessName),
            &m.attempts[0],
            Ok(&output("{\n  \"human_readable\": ")),
        );
        assert!(
            cut.field("version")
                .and_then(Native::why_not_read)
                .is_some_and(|reason| reason.contains("does not parse"))
        );
        assert!(cut.field("raw_output").and_then(Native::as_str).is_some());

        // A text answer has no members: Nothing is parsed out of it.
        for (compositor, attempt, printed) in [
            ("Sway", 0, "sway version 1.11\n"),
            ("Sway", 1, "sway version 1.9\n"),
            ("KWin", 0, "kwin 6.5.6\n"),
            ("Mutter", 0, "GNOME Shell 48.7\n"),
            (
                "niri",
                0,
                "Compositor version: 25.08 (unknown commit)\nCLI version:        25.08\n",
            ),
        ] {
            let m = method(compositor);
            let record = version_record(
                m,
                &by(SelectedBy::ProcessName),
                &m.attempts[attempt],
                Ok(&output(printed)),
            );
            assert!(record.field("version").is_none(), "{compositor}");
        }
    }

    #[test]
    fn a_command_that_gave_no_answer_is_recorded_as_not_read_with_the_reason() {
        let m = method("Hyprland");
        let absent = ProgramFault::Absent {
            program: "hyprctl".to_owned(),
        };
        let record = version_record(
            m,
            &by(SelectedBy::DesktopVariable),
            &m.attempts[0],
            Err(&absent),
        );
        let reason = record
            .field("raw_output")
            .and_then(Native::why_not_read)
            .unwrap();
        assert!(reason.contains("hyprctl"));
        assert!(reason.contains("not installed"));
        assert!(
            record
                .field("selected_by")
                .and_then(Native::as_str)
                .is_some_and(|by| by.contains("XDG_CURRENT_DESKTOP"))
        );

        let summary = summarize(&[record]);
        assert_eq!(summary.commands_tried, 1);
        assert_eq!(summary.commands_answered, 0);
    }

    #[test]
    fn an_unknown_compositor_gets_no_version_and_no_guess() {
        let record = no_method_record(None, Some("XFCE"));
        assert!(record.field("command").is_none());
        assert!(record.field("compositor").is_none());
        assert!(
            record
                .field("raw_output")
                .and_then(Native::why_not_read)
                .is_some_and(|reason| reason.contains("XFCE"))
        );
        assert_eq!(compositor_named(&[record]), None);

        let known_process = no_method_record(Some("weston"), Some("GNOME"));
        assert!(
            known_process
                .field("raw_output")
                .and_then(Native::why_not_read)
                .is_some_and(|reason| reason.contains("weston") && !reason.contains("GNOME"))
        );
    }

    #[test]
    fn an_unset_variable_is_not_read_and_a_set_one_is_kept_as_it_is() {
        let unset = variable_record("WAYLAND_DISPLAY", None);
        assert!(
            unset
                .field("value")
                .and_then(Native::why_not_read)
                .is_some()
        );

        let set = variable_record("XDG_CURRENT_DESKTOP", Some("ubuntu:GNOME"));
        assert_eq!(
            set.field("value").and_then(Native::as_str),
            Some("ubuntu:GNOME")
        );
        assert!(set.field("source").is_some());
    }

    #[test]
    fn the_process_record_names_its_source_and_keeps_partial_reads() {
        let unreachable = Fault::not_available("no Wayland display: WAYLAND_DISPLAY is not set");
        let none = process_record(None, Err(&unreachable));
        assert!(
            none.field("process")
                .and_then(Native::why_not_read)
                .is_some()
        );
        assert!(none.field("pid").is_none());
        assert!(
            none.field("source")
                .and_then(Native::as_str)
                .is_some_and(|s| s.contains("SO_PEERCRED"))
        );

        let facts = ProcessFacts {
            peer: SocketPeer {
                pid: 4242,
                uid: 1000,
            },
            name: Ok("sway".to_owned()),
            executable: Err(Fault::refused("/proc/4242/exe may not be read")),
        };
        let some = process_record(Some("/run/user/1000/wayland-1"), Ok(&facts));
        assert!(matches!(some.field("pid"), Some(Native::I32(4242))));
        assert_eq!(some.field("name").and_then(Native::as_str), Some("sway"));
        assert!(
            some.field("executable")
                .and_then(Native::why_not_read)
                .is_some()
        );
    }
}
