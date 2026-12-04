//! Standard output whose reader may have gone away.
//!
//! `dsisee observe | head` closes the pipe while the tool is still printing.
//! The standard `println!` panics on the write that fails then. The crate's
//! own `println!` and `print!`, defined in `lib.rs`, come here instead, and a
//! closed pipe ends the process quietly with the status a shell reports for a
//! program that `SIGPIPE` ended.

use std::fmt;
use std::io::{self, Write};

/// 128 plus `SIGPIPE` (13): What a shell reports for a program the signal
/// ended, and so what scripts already expect from the left side of `| head`.
pub(crate) const BROKEN_PIPE_STATUS: i32 = 141;

/// The exit status for a failed write to standard output, when the failure is
/// the reader having closed the pipe. Any other failure has none.
fn status_for(error: &io::Error) -> Option<i32> {
    (error.kind() == io::ErrorKind::BrokenPipe).then_some(BROKEN_PIPE_STATUS)
}

/// Write to standard output. A closed pipe ends the process; any other
/// failure is a panic, as it is with the standard macros.
pub(crate) fn write(text: fmt::Arguments<'_>, end_line: bool) {
    #[cfg(test)]
    if capture::take(text, end_line) {
        return;
    }
    let mut out = io::stdout().lock();
    let written = if end_line {
        writeln!(out, "{text}")
    } else {
        write!(out, "{text}")
    };
    let Err(error) = written else {
        return;
    };
    match status_for(&error) {
        Some(status) => std::process::exit(status),
        None => panic!("failed printing to stdout: {error}"),
    }
}

/// What a test reads of a command's printing: While [`capture::captured`]
/// runs on a thread, what that thread prints is kept and not written.
#[cfg(test)]
pub(crate) mod capture {
    use std::cell::RefCell;
    use std::fmt::{self, Write};

    thread_local! {
        static KEPT: RefCell<Option<String>> = const { RefCell::new(None) };
    }

    pub(super) fn take(text: fmt::Arguments<'_>, end_line: bool) -> bool {
        KEPT.with_borrow_mut(|kept| {
            let Some(kept) = kept else {
                return false;
            };
            let _ = kept.write_fmt(text);
            if end_line {
                kept.push('\n');
            }
            true
        })
    }

    /// Everything `print` printed through the crate's `println!` and
    /// `print!`.
    pub(crate) fn captured(print: impl FnOnce()) -> String {
        KEPT.set(Some(String::new()));
        print();
        KEPT.take().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_pipe_has_the_status_of_sigpipe_and_other_failures_have_none() {
        let closed = io::Error::from(io::ErrorKind::BrokenPipe);
        assert_eq!(status_for(&closed), Some(141));
        let epipe = io::Error::from_raw_os_error(32);
        assert_eq!(status_for(&epipe), Some(141));
        let full = io::Error::from(io::ErrorKind::StorageFull);
        assert_eq!(status_for(&full), None);
    }
}
