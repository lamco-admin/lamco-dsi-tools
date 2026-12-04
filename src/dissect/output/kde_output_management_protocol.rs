//! The client types of `KWin`'s output management protocol, generated from
//! the protocol's definition.
//!
//! The definition is `protocols/kde-output-management-v2.xml`, a copy of
//! `src/protocols/kde-output-management-v2.xml` of KDE's
//! plasma-wayland-protocols at its tag v1.23.0, which describes version 22 of
//! three interfaces: `kde_output_management_v2`, `kde_output_configuration_v2`
//! and `kde_mode_list_v2`. `protocols/README.md` gives the address it was
//! fetched from, the commit, the date and the license.
//!
//! A configuration names the outputs and modes it changes by their
//! `kde_output_device_v2` and `kde_output_device_mode_v2` objects, which are
//! another definition's. Their types are brought in from
//! `kde_output_device_protocol`, as the wayland-rs protocol crates bring in
//! the types of a protocol another one refers to.
//!
//! Only `dsido output set` reaches this module. The dissector that reads the
//! devices names nothing of it, and a test there holds that.

pub(crate) mod client {
    // The generated code reaches the client library as `super::wayland_client`,
    // so the name has to exist in this module.
    extern crate wayland_client;

    use super::super::kde_output_device_protocol::client::{
        kde_output_device_mode_v2, kde_output_device_v2,
    };

    pub(crate) mod __interfaces {
        // The generated code names each device interface in both of its
        // forms.
        use super::super::super::kde_output_device_protocol::client::__interfaces::{
            KDE_OUTPUT_DEVICE_MODE_V2_INTERFACE, KDE_OUTPUT_DEVICE_V2_INTERFACE,
            kde_output_device_mode_v2_interface, kde_output_device_v2_interface,
        };
        use wayland_client::backend as wayland_backend;
        wayland_scanner::generate_interfaces!("./protocols/kde-output-management-v2.xml");
    }
    use self::__interfaces::{
        KDE_MODE_LIST_V2_INTERFACE, KDE_OUTPUT_CONFIGURATION_V2_INTERFACE,
        KDE_OUTPUT_MANAGEMENT_V2_INTERFACE,
    };

    wayland_scanner::generate_client_code!("./protocols/kde-output-management-v2.xml");
}
