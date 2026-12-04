//! Reading what this session offers the instrument: which transports are
//! there. The result is a `crate::capture::Environment`, which every capture
//! carries.
//!
//! The runner reads this once and uses it to decide which dissectors are worth
//! starting. It records presence only. What the compositor is, and every other
//! fact about the desktop, comes from a dissector as records with their
//! provenance, and is not summarized here.

use std::path::Path;

use crate::capture::{Environment, Need};
use crate::transport::pipewire::{DUMP_PROGRAM, PROFILER_PROGRAM};
use crate::transport::{host, program, wayland};

/// Whether this session has what a dissector needs, read from the system now.
fn is_present(need: Need, xdg_runtime_dir: Option<&str>) -> bool {
    match need {
        Need::Nothing => true,
        Need::WaylandSocket => wayland::socket_path().is_some_and(|path| path.exists()),
        Need::SessionBus => {
            host::env_var("DBUS_SESSION_BUS_ADDRESS").is_some()
                || xdg_runtime_dir.is_some_and(|dir| Path::new(dir).join("bus").exists())
        }
        Need::SystemBus => Path::new("/run/dbus/system_bus_socket").exists(),
        Need::PwDump => program::find_on_path(DUMP_PROGRAM).is_some(),
        Need::PwProfiler => program::find_on_path(PROFILER_PROGRAM).is_some(),
    }
}

/// The environment lines of a text report.
pub(crate) fn print_summary(env: &Environment) {
    println!(
        "WAYLAND_DISPLAY: {}",
        env.wayland_display.as_deref().unwrap_or("not set")
    );
    for need in Need::FINDABLE {
        println!(
            "  {:<26} {}",
            need.label(),
            if env.has(need) {
                "present"
            } else {
                "not found"
            }
        );
    }
}

/// Read which transports this session has.
pub(crate) fn fingerprint() -> Environment {
    let xdg_runtime_dir = host::env_var("XDG_RUNTIME_DIR");
    let present = Need::FINDABLE
        .into_iter()
        .filter(|need| is_present(*need, xdg_runtime_dir.as_deref()))
        .collect();
    Environment {
        wayland_display: host::env_var("WAYLAND_DISPLAY"),
        xdg_runtime_dir,
        present,
    }
}

/// The kernel's host name, for the report's `host` field.
pub(crate) fn hostname() -> String {
    host::read_text(Path::new("/proc/sys/kernel/hostname"))
        .map_or_else(|_| "unknown".to_owned(), |s| s.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fingerprint_can_be_taken_anywhere() {
        let env = fingerprint();
        assert!(env.has(Need::Nothing));
        // A socket can only exist where a display is named.
        assert!(!env.has(Need::WaylandSocket) || env.wayland_display.is_some());
        assert_ne!(hostname(), "");
    }
}
