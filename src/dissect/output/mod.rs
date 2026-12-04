//! Outputs: What a desktop's screens are, and the interfaces that change
//! them.
//!
//! `wayland_outputs` is the read layer every Wayland desktop has, `wl_output`
//! with `xdg-output`. `wlr_output_management` is the wlroots protocol that
//! lists the heads and their modes and changes them, watched here and driven
//! only from `dsido`. `kde_output_device` is how `KWin` describes each output
//! to a client, `kde_output_device_v2`, which it hands out as one global for
//! each output or through `kde_output_device_registry_v2`, and which is only
//! listened to; `kde_output_device_protocol` holds its generated types. `display_config` reads the two D-Bus interfaces of GNOME and
//! KDE, Mutter's `DisplayConfig` and `KScreen`'s backend, and writes to
//! neither; the second is not there on a `KWin` session, where the protocol
//! is what describes the outputs. `observe` is the command that runs them
//! all.
//!
//! Two more modules change an output, and only `dsido output set` reaches
//! them: `mutter_monitors_config`, which reads Mutter's state as a model and
//! sends it back changed through `ApplyMonitorsConfig`, and
//! `kde_output_management`, the client of `KWin`'s output management
//! protocol, whose generated types are in `kde_output_management_protocol`.

pub(crate) mod display_config;
#[cfg(feature = "outputs")]
pub(crate) mod kde_output_device;
#[cfg(feature = "outputs")]
mod kde_output_device_protocol;
#[cfg(feature = "outputs")]
pub(crate) mod kde_output_management;
#[cfg(feature = "outputs")]
mod kde_output_management_protocol;
#[cfg(feature = "outputs")]
pub(crate) mod mutter_monitors_config;
pub(crate) mod observe;
#[cfg(feature = "outputs")]
pub(crate) mod wayland_outputs;
#[cfg(feature = "outputs")]
pub(crate) mod wlr_output_management;
