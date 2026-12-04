//! Input, in both directions: The libei connection and what of libei is
//! installed, the kernel's uinput node and device list, the `InputCapture`
//! portal session, the witness window that records what a client receives,
//! and the command that says which routes a desktop advertises.

#[cfg(feature = "eis")]
pub(crate) mod eis;
#[cfg(feature = "eis")]
pub(crate) mod input_capture;
pub(crate) mod kernel_input;
pub(crate) mod libei_install;
pub(crate) mod routes;
#[cfg(feature = "input")]
pub(crate) mod witness;
