//! The client types of `KWin`'s output device protocol, generated from the
//! protocol's definition.
//!
//! The definition is `protocols/kde-output-device-v2.xml`, a copy of
//! `src/protocols/kde-output-device-v2.xml` of KDE's plasma-wayland-protocols
//! at its tag v1.23.0, which describes version 26 of three interfaces:
//! `kde_output_device_registry_v2`, `kde_output_device_v2` and
//! `kde_output_device_mode_v2`. `protocols/README.md` gives the address it
//! was fetched from, the commit, the date and the license.
//!
//! The types are made by `wayland-scanner`, the generator the wayland-rs
//! protocol crates use, in the arrangement those crates use. The generated
//! code names `wayland_backend` by path, which this crate reaches through
//! `wayland_client::backend`.

pub(crate) mod client {
    // The generated code reaches the client library as `super::wayland_client`,
    // so the name has to exist in this module.
    extern crate wayland_client;

    pub(crate) mod __interfaces {
        use wayland_client::backend as wayland_backend;
        wayland_scanner::generate_interfaces!("./protocols/kde-output-device-v2.xml");
    }
    use self::__interfaces::{
        KDE_OUTPUT_DEVICE_MODE_V2_INTERFACE, KDE_OUTPUT_DEVICE_REGISTRY_V2_INTERFACE,
        KDE_OUTPUT_DEVICE_V2_INTERFACE,
    };

    wayland_scanner::generate_client_code!("./protocols/kde-output-device-v2.xml");
}
