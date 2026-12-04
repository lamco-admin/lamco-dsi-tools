//! The session: who is logged in, which compositor is running it, whether it
//! exports the draft interface for remote desktop servers, and what the
//! instrument's own session did while a command recorded.

pub(crate) mod compositor;
pub(crate) mod logind;
// The power of the outputs, watched beside the session's state. It needs the
// wlr protocol definitions, which every feature with a Wayland client brings.
#[cfg(any(
    feature = "capture",
    feature = "input",
    feature = "clipboard",
    feature = "outputs"
))]
pub(crate) mod output_power;
pub(crate) mod remote_desktop_interface;
pub(crate) mod session_watch;
