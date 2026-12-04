//! One module per protocol, grouped by what the protocol is for. Each records
//! its protocol in that protocol's own terms and interprets nothing.

pub(crate) mod audio;
pub(crate) mod capture;
pub(crate) mod clipboard;
pub(crate) mod input;
pub(crate) mod output;
pub(crate) mod protocols;
pub(crate) mod session;
