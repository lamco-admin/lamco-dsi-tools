//! Running another program and reading what it printed.
//!
//! Three things can go wrong and they mean different things to a reader: the
//! program is not installed, it ran and reported failure, or it ran and printed
//! something that could not be read. Each is its own [`ProgramFault`] variant,
//! so no caller has to tell them apart from a message.

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

use super::Fault;

/// A program that answers a query should do so at once. One that is still
/// running after this long is waiting on something that is not there, for
/// example a control program whose compositor socket never answers.
const ANSWER_LIMIT: Duration = Duration::from_secs(10);

/// What a program wrote before it exited with status zero.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProgramOutput {
    pub stdout: String,
    pub stderr: String,
}

/// Why a program gave no usable answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ProgramFault {
    /// No program of that name is on `PATH`.
    Absent { program: String },
    /// The program exists and could not be started.
    NotStarted { program: String, reason: String },
    /// The program ran and exited with a status other than zero. `code` is
    /// absent when a signal ended it.
    ExitedNonZero {
        program: String,
        code: Option<i32>,
        stderr: String,
    },
    /// The program ran and exited with status zero, and its output could not
    /// be read as what it should have been.
    Unparseable { program: String, detail: String },
    /// The program was still running when the limit ran out.
    TimedOut { program: String, seconds: u64 },
    /// The program is installed, and this version of it does not have the
    /// option the instrument reads it through. `version` is what the program
    /// said its version is, when it said.
    LacksOption {
        program: String,
        option: String,
        version: Option<String>,
    },
}

impl fmt::Display for ProgramFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Absent { program } => {
                write!(f, "the program `{program}` is not installed or not on PATH")
            }
            Self::NotStarted { program, reason } => {
                write!(f, "`{program}` could not be started: {reason}")
            }
            Self::ExitedNonZero {
                program,
                code,
                stderr,
            } => {
                match code {
                    Some(code) => write!(f, "`{program}` exited with status {code}")?,
                    None => write!(f, "`{program}` was ended by a signal")?,
                }
                let stderr = stderr.trim();
                if stderr.is_empty() {
                    Ok(())
                } else {
                    write!(f, ": {stderr}")
                }
            }
            Self::Unparseable { program, detail } => {
                write!(f, "the output of `{program}` could not be read: {detail}")
            }
            Self::TimedOut { program, seconds } => {
                write!(f, "`{program}` gave no answer within {seconds} seconds")
            }
            Self::LacksOption {
                program,
                option,
                version,
            } => {
                write!(
                    f,
                    "this `{program}` has no `{option}` option, and its output is not read any \
                     other way; "
                )?;
                match version {
                    Some(version) => write!(f, "it reports version {version}"),
                    None => write!(f, "it did not report a version"),
                }
            }
        }
    }
}

impl std::error::Error for ProgramFault {}

impl From<ProgramFault> for Fault {
    fn from(fault: ProgramFault) -> Self {
        let message = fault.to_string();
        match fault {
            ProgramFault::Absent { .. } | ProgramFault::LacksOption { .. } => {
                Self::not_available(message)
            }
            ProgramFault::TimedOut { .. } => Self::timed_out(message),
            ProgramFault::NotStarted { .. }
            | ProgramFault::ExitedNonZero { .. }
            | ProgramFault::Unparseable { .. } => Self::failed(message),
        }
    }
}

/// The fault for a program that could not be spawned.
pub(crate) fn spawn_fault(program: &str, error: &std::io::Error) -> ProgramFault {
    if error.kind() == std::io::ErrorKind::NotFound {
        ProgramFault::Absent {
            program: program.to_owned(),
        }
    } else {
        ProgramFault::NotStarted {
            program: program.to_owned(),
            reason: error.to_string(),
        }
    }
}

/// Run a program to completion and return what it printed.
pub(crate) async fn run(program: &str, args: &[&str]) -> Result<ProgramOutput, ProgramFault> {
    let child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| spawn_fault(program, &e))?;

    let Ok(finished) = tokio::time::timeout(ANSWER_LIMIT, child.wait_with_output()).await else {
        return Err(ProgramFault::TimedOut {
            program: program.to_owned(),
            seconds: ANSWER_LIMIT.as_secs(),
        });
    };
    let output = finished.map_err(|e| ProgramFault::NotStarted {
        program: program.to_owned(),
        reason: e.to_string(),
    })?;

    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    if !output.status.success() {
        return Err(ProgramFault::ExitedNonZero {
            program: program.to_owned(),
            code: output.status.code(),
            stderr,
        });
    }
    Ok(ProgramOutput {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr,
    })
}

/// Where a program of this name sits on `PATH`, if anywhere.
pub(crate) fn find_on_path(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(program))
        .find(|candidate| is_executable_file(candidate))
}

fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
mod tests {
    use super::super::FaultKind;
    use super::*;

    #[tokio::test]
    async fn a_missing_program_is_absent() {
        let fault = run("dsi-tools-no-such-program", &[]).await.unwrap_err();
        assert_eq!(
            fault,
            ProgramFault::Absent {
                program: "dsi-tools-no-such-program".to_owned()
            }
        );
        assert_eq!(Fault::from(fault).kind, FaultKind::NotAvailable);
    }

    #[tokio::test]
    async fn a_failing_program_reports_its_status_and_what_it_wrote() {
        let fault = run("sh", &["-c", "echo no daemon >&2; exit 3"])
            .await
            .unwrap_err();
        let ProgramFault::ExitedNonZero { code, stderr, .. } = &fault else {
            panic!("expected a non-zero exit, got {fault:?}");
        };
        assert_eq!(*code, Some(3));
        assert_eq!(stderr.trim(), "no daemon");
        assert_eq!(fault.to_string(), "`sh` exited with status 3: no daemon");
        assert_eq!(Fault::from(fault).kind, FaultKind::Failed);
    }

    #[tokio::test]
    async fn a_program_that_succeeds_returns_both_streams() {
        let output = run("sh", &["-c", "echo out; echo err >&2"]).await.unwrap();
        assert_eq!(output.stdout, "out\n");
        assert_eq!(output.stderr, "err\n");
    }

    #[test]
    fn the_three_outcomes_are_distinct_and_map_to_two_kinds() {
        let absent = ProgramFault::Absent {
            program: "pw-dump".to_owned(),
        };
        let exited = ProgramFault::ExitedNonZero {
            program: "pw-dump".to_owned(),
            code: Some(1),
            stderr: String::new(),
        };
        let unparseable = ProgramFault::Unparseable {
            program: "pw-dump".to_owned(),
            detail: "expected value at line 1".to_owned(),
        };
        assert_ne!(absent, exited);
        assert_ne!(exited, unparseable);
        assert_eq!(Fault::from(absent).kind, FaultKind::NotAvailable);
        assert_eq!(Fault::from(exited.clone()).kind, FaultKind::Failed);
        assert_eq!(Fault::from(unparseable).kind, FaultKind::Failed);
        assert_eq!(exited.to_string(), "`pw-dump` exited with status 1");
    }

    #[test]
    fn path_lookup_finds_a_shell_and_not_a_made_up_name() {
        assert!(find_on_path("sh").is_some());
        assert!(find_on_path("dsi-tools-no-such-program").is_none());
    }
}
