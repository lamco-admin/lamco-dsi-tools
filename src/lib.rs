//! lamco-dsi-tools: the shared in-process library behind `dsisee`, `dsido` and
//! `dsitell`.
//!
//! The toolkit measures and diagnoses how programs see and control a Linux
//! desktop. `dsisee` watches and never changes anything, `dsido` drives, and
//! `dsitell` reads what `dsisee` recorded. Each is a thin binary that calls its application
//! module's `run_cli()`. Those three functions are the public items, with `uinput_helper::run`,
//! the whole of the `dsido-uinput` helper, in a build with the `kernel` feature.

// The crate's own `println!` and `print!`. They are declared before the
// modules so that every one of them gets these and not the standard pair,
// which panics when the reader of standard output has closed the pipe.
macro_rules! println {
    () => {
        $crate::stdout::write(format_args!(""), true)
    };
    ($($arg:tt)*) => {
        $crate::stdout::write(format_args!($($arg)*), true)
    };
}
macro_rules! print {
    ($($arg:tt)*) => {
        $crate::stdout::write(format_args!($($arg)*), false)
    };
}

// The shapes an address is told by in a text, which the redaction replaces.
mod address_shape;
mod bundle;
mod capture;
// A capture written line by line while a long run is taken, and read back.
mod capture_stream;
mod cli;
mod dissect;
mod dissector;
mod drive;
mod environment;
mod fault;
// The digest of content a capture does not keep, and of each file a
// publishable set is made of.
mod fingerprint;
mod help;
// The part of the help a second toolkit mirrors. It grades a command's
// maturity, which no command here is given, so the grades are made only in
// that file's own tests.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "mirrored whole by another toolkit, whose commands state a maturity"
    )
)]
mod help_core;
mod lens;
// The man pages and shell completions, held to the command definitions. The
// stored copies are of a build with every feature of `portable`.
#[cfg(all(
    test,
    feature = "eis",
    feature = "capture",
    feature = "input",
    feature = "kernel",
    feature = "clipboard",
    feature = "outputs"
))]
mod manual;
mod observe;
// `record` and `timing` are mirrored whole by another toolkit, so no item in
// them is behind a build feature. What only a portal session uses (a number
// named from a protocol's table, the wait for a person) is unused in a build
// with neither feature that opens one, and that is said here, outside the
// mirrored files.
#[cfg_attr(
    not(any(test, feature = "eis", feature = "capture")),
    expect(
        dead_code,
        reason = "Native::enumerated is called by the dissectors of the eis and capture features only"
    )
)]
mod record;
mod report;
// A long run: Its flags, its stream and what it says of the machine.
mod soak;
// Where a long run's records go while it is still running.
mod spill;
// The frame counter a window of the toolkit draws and a capture reads back.
#[cfg(any(test, feature = "input", feature = "capture"))]
mod screen_marker;
mod stdout;
// What every command prints, held to printing no header and no route twice.
#[cfg(test)]
mod text_sweep;
#[cfg_attr(
    not(any(test, feature = "eis", feature = "capture")),
    expect(
        dead_code,
        reason = "HumanWait::begin is called by the portal sessions of the eis and capture features only"
    )
)]
mod timing;
mod transport;

pub mod dsido;
pub mod dsisee;
pub mod dsitell;
/// The uinput helper `dsido kernel inject` starts. It is a program of its own
/// because it is the one piece that may run with more rights than the user.
#[cfg(feature = "kernel")]
pub mod uinput_helper;
