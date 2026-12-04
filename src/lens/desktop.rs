//! Which desktop a capture was taken on, as its records name it.
//!
//! A comparison of two captures, and a matrix of several, needs a name for
//! each: The compositor and what its version command stated. Both come from
//! the records of `compositor-identity`.
//!
//! A version command answers in one of two forms, and each is read in its
//! own terms ([`stated_version`]). A control program that answers with a JSON
//! document (`swaymsg -t get_version`, `hyprctl version -j`) is read by the
//! members that state the version, never by its first line, which is a
//! brace. A program that prints text is quoted by the line that states the
//! version, whole: No number is cut out of a line of text. Nothing guesses a
//! desktop from a variable: What was not recorded is absent, and a caller
//! that has to print something prints that it was not recorded.

use serde::Serialize;

use crate::capture::Capture;
use crate::record::{Native, Record};

const IDENTITY: &str = "compositor-identity";

/// What a capture's records say the desktop is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Desktop {
    /// The name the version method was selected under ("Sway", "`KWin`").
    pub compositor: Option<String>,
    /// What a version command stated ([`stated_version`]): The version member
    /// of a JSON answer, or the line of a text answer that states the
    /// version, verbatim. The running compositor's answer when there is one
    /// that states a version, the installed program's otherwise.
    pub version_output: Option<String>,
    /// The name of the process on the Wayland socket.
    pub process: Option<String>,
    /// `XDG_CURRENT_DESKTOP`, which is what the session was told about
    /// itself and no observation of the compositor.
    pub xdg_current: Option<String>,
    /// `XDG_SESSION_TYPE`, the same way.
    pub session_type: Option<String>,
}

fn text(record: &Record, key: &str) -> Option<String> {
    record
        .field(key)
        .and_then(Native::as_str)
        .map(str::to_owned)
}

/// The members of a JSON version answer that say which version it is, in
/// the answer's own names: `human_readable`, `variant`, `major`, `minor` and
/// `patch` are sway's, `version`, `tag`, `commit` and `branch` Hyprland's.
/// Everything else in such an answer (a configuration file's path, build
/// flags) is left in the raw output.
pub(crate) const VERSION_MEMBERS: [&str; 9] = [
    "human_readable",
    "variant",
    "major",
    "minor",
    "patch",
    "version",
    "tag",
    "commit",
    "branch",
];

/// The version members of an answer that is a JSON document.
///
/// Nothing when the output is not JSON at all, which is a text answer. An
/// error with the reason when it starts as a JSON document and cannot be
/// read as one, or holds none of [`VERSION_MEMBERS`]: Such an answer states
/// no version this build can read, and its first line never stands in.
pub(crate) fn version_members(raw_output: &str) -> Option<Result<Vec<(String, Native)>, String>> {
    let document = raw_output.trim();
    if !document.starts_with(['{', '[']) {
        return None;
    }
    let value: serde_json::Value = match serde_json::from_str(document) {
        Ok(value) => value,
        Err(error) => {
            return Some(Err(format!(
                "the output starts as a JSON document and does not parse as one: {error}"
            )));
        }
    };
    let Some(object) = value.as_object() else {
        return Some(Err(
            "the output is a JSON document that is not an object".to_owned()
        ));
    };
    let members: Vec<(String, Native)> = VERSION_MEMBERS
        .iter()
        .filter_map(|name| Some(((*name).to_owned(), Native::from_json(object.get(*name)?))))
        .collect();
    if members.is_empty() {
        return Some(Err(format!(
            "the output is a JSON object with none of the members {}",
            VERSION_MEMBERS.join(", ")
        )));
    }
    Some(Ok(members))
}

fn member_text(members: &[(String, Native)], name: &str) -> Option<String> {
    let (_, value) = members.iter().find(|(key, _)| key == name)?;
    match value {
        Native::Str(text) if text.trim().is_empty() => None,
        Native::Str(text) => Some(text.trim().to_owned()),
        number @ (Native::U32(_) | Native::U64(_) | Native::I32(_) | Native::I64(_)) => {
            Some(number.to_text())
        }
        _ => None,
    }
}

/// The version a JSON answer states: The member that is the version as text,
/// or the numbered parts joined, as far as the answer gives them in order.
fn version_from_members(members: &[(String, Native)]) -> Option<String> {
    ["human_readable", "version", "tag"]
        .iter()
        .find_map(|name| member_text(members, name))
        .or_else(|| {
            let parts: Vec<String> = ["major", "minor", "patch"]
                .iter()
                .map_while(|name| member_text(members, name))
                .collect();
            (!parts.is_empty()).then(|| parts.join("."))
        })
}

/// The label `niri msg version` puts before the running compositor's
/// version. Its other line is the version of the program that asked.
const NIRI_COMPOSITOR_LINE: &str = "Compositor version:";

/// What a version command's output states the version to be.
///
/// A JSON answer is read by its members. A text answer is quoted by its
/// first line that is not empty, whole, except that the answer of `niri msg
/// version` is quoted by its compositor line without the label. Nothing when
/// the output states no version in a form this build reads: A caller says
/// so, and never prints a fragment in a version's place.
pub(crate) fn stated_version(raw_output: &str) -> Option<String> {
    if let Some(members) = version_members(raw_output) {
        return version_from_members(&members.ok()?);
    }
    let mut lines = raw_output.lines().map(str::trim).filter(|l| !l.is_empty());
    if let Some(compositor) = lines
        .clone()
        .find_map(|line| line.strip_prefix(NIRI_COMPOSITOR_LINE))
        .map(str::trim)
        .filter(|rest| !rest.is_empty())
    {
        return Some(compositor.to_owned());
    }
    lines.next().map(str::to_owned)
}

impl Desktop {
    pub(crate) fn read(capture: &Capture) -> Self {
        let of = |member: &'static str| {
            capture
                .records
                .iter()
                .filter(move |r| r.mechanism_id == IDENTITY && r.member == member)
        };
        let variable = |name: &str| {
            of("environment_variable")
                .find(|r| text(r, "name").as_deref() == Some(name))
                .and_then(|r| text(r, "value"))
        };
        let printed = |answers_for: &str| {
            of("compositor_version")
                .filter(|r| text(r, "answers_for").as_deref() == Some(answers_for))
                .find_map(|r| stated_version(&text(r, "raw_output")?))
        };
        Self {
            compositor: of("compositor_version").find_map(|r| text(r, "compositor")),
            version_output: printed("running compositor")
                .or_else(|| printed("installed program"))
                .or_else(|| {
                    of("compositor_version").find_map(|r| stated_version(&text(r, "raw_output")?))
                }),
            process: of("compositor_process").find_map(|r| text(r, "name")),
            xdg_current: variable("XDG_CURRENT_DESKTOP"),
            session_type: variable("XDG_SESSION_TYPE"),
        }
    }

    /// One line that names the desktop, from the most direct observation the
    /// capture holds, or nothing when it holds none.
    pub(crate) fn label(&self) -> Option<String> {
        match (&self.compositor, &self.version_output) {
            (Some(compositor), Some(printed)) => Some(format!("{compositor} ({printed})")),
            (Some(compositor), None) => Some(compositor.clone()),
            (None, Some(printed)) => Some(printed.clone()),
            (None, None) => self
                .process
                .as_ref()
                .map(|process| format!("process {process}"))
                .or_else(|| {
                    self.xdg_current
                        .as_ref()
                        .map(|desktop| format!("XDG_CURRENT_DESKTOP={desktop}"))
                }),
        }
    }
}

/// What stands in the place of a desktop's name when a capture holds none.
///
/// A capture taken where `WAYLAND_DISPLAY` was not set could not ask a
/// compositor who it is, and says so: The name is missing because of where
/// the instrument ran, which a reader of several columns should not take for
/// a desktop that would not name itself.
pub(crate) fn unnamed(capture: &Capture) -> String {
    let display_not_set = capture.records.iter().any(|r| {
        r.mechanism_id == IDENTITY
            && r.member == "environment_variable"
            && text(r, "name").as_deref() == Some("WAYLAND_DISPLAY")
            && r.field("value")
                .is_some_and(|value| value.why_not_read().is_some())
    });
    if display_not_set {
        "desktop not recorded (WAYLAND_DISPLAY was not set where the capture was taken)".to_owned()
    } else {
        "desktop not recorded".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture;

    #[test]
    fn a_capture_with_no_display_named_says_why_it_names_no_desktop() {
        let mut capture = capture::parse(NO_WAYLAND, "fixture").unwrap();
        assert_eq!(
            unnamed(&capture),
            "desktop not recorded (WAYLAND_DISPLAY was not set where the capture was taken)"
        );
        capture.records.retain(|r| r.mechanism_id != IDENTITY);
        assert_eq!(unnamed(&capture), "desktop not recorded");
        // Where the variable was set, its being set is not the reason.
        assert_eq!(
            unnamed(&capture::parse(SWAY, "fixture").unwrap()),
            "desktop not recorded"
        );
    }

    const SWAY: &str = include_str!("../../tests/fixtures/captures/wlroots-sway.json");
    const NO_WAYLAND: &str = include_str!("../../tests/fixtures/captures/no-wayland.json");

    #[test]
    fn the_desktop_is_named_from_the_identity_records() {
        let desktop = Desktop::read(&capture::parse(SWAY, "sway").unwrap());
        assert_eq!(desktop.compositor.as_deref(), Some("Sway"));
        assert_eq!(desktop.version_output.as_deref(), Some("sway version 1.11"));
        assert_eq!(desktop.process.as_deref(), Some("sway"));
        assert_eq!(desktop.xdg_current.as_deref(), Some("sway:wlroots"));
        assert_eq!(desktop.label().as_deref(), Some("Sway (sway version 1.11)"));
    }

    /// As `swaymsg -t get_version` printed on sway 1.9, but for the path.
    const SWAYMSG_JSON: &str =
        include_str!("../../tests/fixtures/compositor-versions/swaymsg.json");
    const HYPRCTL_JSON: &str =
        include_str!("../../tests/fixtures/compositor-versions/hyprctl.json");

    #[test]
    fn a_json_answer_is_read_by_its_members_and_never_by_its_first_line() {
        assert_eq!(stated_version(SWAYMSG_JSON).as_deref(), Some("1.9"));
        assert_eq!(stated_version(HYPRCTL_JSON).as_deref(), Some("0.52.1"));

        let members = version_members(SWAYMSG_JSON).unwrap().unwrap();
        let names: Vec<&str> = members.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            names,
            ["human_readable", "variant", "major", "minor", "patch"]
        );
        // The path of the configuration file stays in the raw output.
        assert!(!names.contains(&"loaded_config_file_name"));

        // With no readable member that is the version as text, the numbered
        // parts are joined as far as they go.
        assert_eq!(
            stated_version(r#"{"major": 1, "minor": 10, "patch": 1}"#).as_deref(),
            Some("1.10.1")
        );
        assert_eq!(
            stated_version(r#"{"major": 1, "patch": 4}"#).as_deref(),
            Some("1")
        );
        assert_eq!(
            stated_version(r#"{"version": "", "tag": "v0.52.1"}"#).as_deref(),
            Some("v0.52.1")
        );
    }

    #[test]
    fn a_json_answer_that_states_no_version_gives_none_and_says_why() {
        for (output, said) in [
            ("{\n  \"human_readable\": \"1.9\",\n", "does not parse"),
            (
                "{\"success\": false, \"error\": \"x\"}",
                "none of the members",
            ),
            ("[1, 9]", "not an object"),
        ] {
            assert_eq!(stated_version(output), None, "{output}");
            let reason = version_members(output).unwrap().unwrap_err();
            assert!(reason.contains(said), "{reason}");
        }
        // A member of the wrong kind is no version.
        assert_eq!(stated_version(r#"{"version": {"a": 1}}"#), None);
    }

    #[test]
    fn a_text_answer_is_quoted_by_the_line_that_states_the_version() {
        let fixture = |name: &str| {
            std::fs::read_to_string(format!(
                "{}/tests/fixtures/compositor-versions/{name}",
                env!("CARGO_MANIFEST_DIR")
            ))
            .unwrap()
        };
        for (file, stated) in [
            ("gnome-shell.txt", "GNOME Shell 48.4"),
            ("kwin_wayland.txt", "kwin 6.3.6"),
            // What swaymsg prints to a terminal, or with --pretty.
            ("swaymsg.txt", "sway version 1.11"),
            ("sway.txt", "sway version 1.11"),
            (
                "sway-dev.txt",
                "sway version 1.11-dev-4e38ec9 (Mar  3 2025, branch 'master')",
            ),
            // The running compositor's line, and never the asking program's.
            ("niri-msg.txt", "25.08 (unknown commit)"),
            ("niri.txt", "niri 25.08 (unknown commit)"),
            (
                "wayfire.txt",
                "0.9.0-unknown (Apr  1 2025, branch 'unknown')",
            ),
            ("cosmic-comp.txt", "cosmic-comp 1.0.0"),
            ("labwc.txt", "labwc 0.8.4 (+xwayland +nls +rsvg +libsfdo)"),
            // Several lines: The first states the version.
            (
                "hyprland.txt",
                "Hyprland 0.52.1 built from branch  at commit 0000000000000000000000000000000000000000  (version: bump to 0.52.1).",
            ),
        ] {
            assert_eq!(
                stated_version(&fixture(file)).as_deref(),
                Some(stated),
                "{file}"
            );
            assert!(version_members(&fixture(file)).is_none(), "{file}");
        }
        // Blank lines before the answer are passed over, and an answer of
        // nothing states nothing.
        assert_eq!(
            stated_version("\n\n  kwin 6.5.6\n").as_deref(),
            Some("kwin 6.5.6")
        );
        assert_eq!(stated_version(" \n"), None);
        // A compositor line with nothing after its label is not a version.
        assert_eq!(
            stated_version("Compositor version:\nCLI version: 25.08\n").as_deref(),
            Some("Compositor version:")
        );
    }

    fn with_versions(answers: &[(&str, &str, &str)]) -> Capture {
        let mut capture = capture::parse(SWAY, "sway").unwrap();
        capture.records.retain(|r| r.member != "compositor_version");
        for (command, answers_for, output) in answers {
            capture.records.push(Record::observed_now(
                (IDENTITY, "session.compositor"),
                "compositor_version",
                crate::record::Kind::Snapshot,
                Native::Map(vec![
                    ("compositor".to_owned(), Native::Str("Sway".to_owned())),
                    ("command".to_owned(), Native::Str((*command).to_owned())),
                    (
                        "answers_for".to_owned(),
                        Native::Str((*answers_for).to_owned()),
                    ),
                    ("raw_output".to_owned(), Native::Str((*output).to_owned())),
                ]),
            ));
        }
        capture
    }

    #[test]
    fn the_running_compositors_json_answer_names_the_version() {
        // The two records a live sway 1.9 session gave.
        let live = with_versions(&[
            ("swaymsg -t get_version", "running compositor", SWAYMSG_JSON),
            ("sway --version", "installed program", "sway version 1.9\n"),
        ]);
        let desktop = Desktop::read(&live);
        assert_eq!(desktop.version_output.as_deref(), Some("1.9"));
        assert_eq!(desktop.label().as_deref(), Some("Sway (1.9)"));

        // A running answer that states no version gives way to the installed
        // program's, and never to a brace.
        let unreadable = with_versions(&[
            (
                "swaymsg -t get_version",
                "running compositor",
                "{\n  \"success\": false\n}\n",
            ),
            ("sway --version", "installed program", "sway version 1.9\n"),
        ]);
        assert_eq!(
            Desktop::read(&unreadable).version_output.as_deref(),
            Some("sway version 1.9")
        );
        let nothing = with_versions(&[("swaymsg -t get_version", "running compositor", "{\n")]);
        let desktop = Desktop::read(&nothing);
        assert_eq!(desktop.version_output, None);
        assert_eq!(desktop.label().as_deref(), Some("Sway"));
    }

    #[test]
    fn a_capture_with_no_compositor_names_none() {
        let desktop = Desktop::read(&capture::parse(NO_WAYLAND, "none").unwrap());
        assert_eq!(desktop.compositor, None);
        assert_eq!(desktop.version_output, None);
        assert_eq!(desktop.process, None);
        // What the session was told about itself is said as that, or not at
        // all, and never as the compositor.
        if let Some(label) = desktop.label() {
            assert!(label.starts_with("XDG_CURRENT_DESKTOP="), "{label}");
        }
    }
}
