//! The clipboard: The two data-control protocols, the portal's Clipboard
//! interface, and the command that says which of them a desktop offers.
//!
//! A selection can be reached three ways by a program that has no window in
//! focus. `data_control` is the client of `ext-data-control-v1` and of
//! `wlr-data-control`, the wlroots protocol it was made from; a compositor
//! offers one, both or neither. `portal_clipboard` is the portal's Clipboard
//! interface, which belongs to a `RemoteDesktop` session and is the one route
//! on a desktop that offers neither protocol. `route` picks among the three
//! for the `clipboard` commands, `content` is how a selection's content is
//! taken (its length and its fingerprint, and nothing else unless told to),
//! and `routes` is the command that reads what a desktop advertises and runs
//! nothing a person has to answer.

#[cfg(feature = "clipboard")]
pub(crate) mod content;
#[cfg(feature = "clipboard")]
pub(crate) mod data_control;
#[cfg(all(feature = "clipboard", feature = "eis"))]
pub(crate) mod portal_clipboard;
#[cfg(feature = "clipboard")]
pub(crate) mod route;
pub(crate) mod routes;
