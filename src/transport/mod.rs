//! The only code that touches the system.
//!
//! Each module here is one way of reaching the machine: the Wayland display,
//! the session and system buses, the `PipeWire` programs, any other program,
//! the host's files and environment, the portal sessions (the one that hands
//! out a libei socket, the one that hands out a screen cast's `PipeWire`
//! remote, and the one that captures input), the `PipeWire` client that
//! reads the streams on that remote, and the one that makes an audio stream
//! on the session's own `PipeWire` daemon.
//! A dissector is built
//! on one of them and holds no connection code of its own, so each sequence is
//! written once.
//!
//! Every transport reports what went wrong as a [`Fault`], whose kind says
//! which of four things happened. Callers decide on the kind and never on the
//! wording of a message. The type lives in `crate::fault`, because the code
//! that only reads captures names faults too and reaches no transport.

#[cfg(feature = "pipewire")]
pub(crate) mod audio_stream;
pub(crate) mod dbus;
pub(crate) mod host;
#[cfg(feature = "eis")]
pub(crate) mod input_capture;
pub(crate) mod logind;
pub(crate) mod machine;
pub(crate) mod pipewire;
#[cfg(all(feature = "clipboard", feature = "eis"))]
pub(crate) mod portal_clipboard;
#[cfg(any(feature = "eis", feature = "capture"))]
pub(crate) mod portal_session;
pub(crate) mod program;
#[cfg(feature = "eis")]
pub(crate) mod remote_desktop;
#[cfg(any(feature = "eis", feature = "capture"))]
pub(crate) mod restore_token;
#[cfg(feature = "capture")]
pub(crate) mod screen_cast;
#[cfg(feature = "pipewire")]
pub(crate) mod screen_cast_stream;
pub(crate) mod screen_saver;
pub(crate) mod wayland;

pub(crate) use crate::fault::{Fault, FaultKind};
