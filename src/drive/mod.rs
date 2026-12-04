//! Actions that change the machine. Only `dsido` reaches this module, which is
//! what lets `dsisee` promise that it never injects or alters anything.
//!
//! Input goes in over three routes, and all of them speak the one vocabulary
//! of `vocabulary`: `eis_inject` through libei and the `RemoteDesktop` portal,
//! `wlr_inject` through the virtual keyboard and pointer of wlroots
//! compositors, and `kernel_inject` through a uinput device that the
//! `dsido-uinput` helper creates (`kernel_protocol` is what the two say to
//! each other). `injection` is what the routes share: The record of an action
//! and of each step, and the command around a route. `replay` reads the
//! action back out of a capture, for each route's `replay` command.
//!
//! `screen_animate` is the command around the window that changes the screen
//! at a requested rate, a marker in each frame. The window itself is the
//! witness's, in `dissect/input/witness`, since the two are one client.
//!
//! `session_inhibit` takes and holds the idle inhibitors of logind and of the
//! session's screen saver service, for `dsido session inhibit` and for an
//! animation run with `--inhibit-idle`.
//!
//! `audio_play` plays a marked sound into a sink. It is in every build: In
//! one without the `pipewire` feature the command is there and ends as not
//! available.

pub(crate) mod audio_play;
#[cfg(feature = "clipboard")]
pub(crate) mod clipboard_set;
#[cfg(feature = "eis")]
pub(crate) mod eis_inject;
#[cfg(any(feature = "eis", feature = "input", feature = "kernel"))]
pub(crate) mod injection;
#[cfg(feature = "kernel")]
pub(crate) mod kernel_inject;
#[cfg(feature = "kernel")]
pub(crate) mod kernel_protocol;
#[cfg(any(feature = "eis", feature = "input", feature = "kernel"))]
pub(crate) mod layout_tables;
pub(crate) mod load;
#[cfg(feature = "outputs")]
pub(crate) mod output_set;
#[cfg(any(feature = "eis", feature = "input", feature = "kernel"))]
pub(crate) mod replay;
#[cfg(feature = "input")]
pub(crate) mod screen_animate;
pub(crate) mod session_inhibit;
#[cfg(any(feature = "eis", feature = "input", feature = "kernel"))]
pub(crate) mod vocabulary;
#[cfg(feature = "input")]
pub(crate) mod wlr_inject;
