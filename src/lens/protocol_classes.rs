//! Which Wayland globals serve which part of seeing and controlling a desktop.
//!
//! This reads the registry records and sorts the globals by a built-in table.
//! The table says what each interface is for and which protocol family it
//! belongs to. It does not rank them, and it does not call an absent one a
//! fault: a desktop that captures through the portal and `PipeWire` has no
//! reason to advertise a wlroots capture protocol.

use serde::Serialize;

use crate::record::{Native, Record};

/// The member of a registry record, as the capture format names it.
pub(crate) const GLOBAL_MEMBER: &str = "wl_registry.global";

/// What a protocol is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Function {
    Capture,
    Input,
    Clipboard,
    Output,
    Windows,
    Session,
    Timing,
}

impl Function {
    const ALL: [Self; 7] = [
        Self::Capture,
        Self::Input,
        Self::Clipboard,
        Self::Output,
        Self::Windows,
        Self::Session,
        Self::Timing,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Capture => "Screen capture",
            Self::Input => "Input",
            Self::Clipboard => "Clipboard",
            Self::Output => "Outputs and scaling",
            Self::Windows => "Window list",
            Self::Session => "Session, idle and lock",
            Self::Timing => "Buffers and timing",
        }
    }
}

/// Where a protocol comes from, which says who can be expected to offer it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Family {
    /// Wayland itself, or a protocol in the stable set of wayland-protocols.
    CoreOrStable,
    /// The staging set of wayland-protocols (`ext_` and `wp_` names): meant
    /// for every desktop, adopted by each when it chooses.
    Staging,
    /// The unstable set of wayland-protocols (`zwp_` and `zxdg_` names).
    Unstable,
    /// The wlr-protocols set (`zwlr_` names), written for wlroots compositors.
    Wlroots,
    /// A protocol of KDE Plasma.
    Kde,
    /// Published on its own, outside wayland-protocols and wlr-protocols.
    Independent,
}

impl Family {
    fn label(self) -> &'static str {
        match self {
            Self::CoreOrStable => "core or stable",
            Self::Staging => "wayland-protocols staging",
            Self::Unstable => "wayland-protocols unstable",
            Self::Wlroots => "wlr-protocols",
            Self::Kde => "KDE Plasma",
            Self::Independent => "published on its own",
        }
    }
}

/// One entry of the table.
#[derive(Debug, Clone, Copy, Serialize)]
pub(crate) struct Known {
    pub interface: &'static str,
    pub function: Function,
    pub family: Family,
    pub about: &'static str,
}

const fn known(
    interface: &'static str,
    function: Function,
    family: Family,
    about: &'static str,
) -> Known {
    Known {
        interface,
        function,
        family,
        about,
    }
}

/// The table. Interface names are the global names as compositors advertise
/// them.
const KNOWN: &[Known] = &[
    known(
        "ext_image_copy_capture_manager_v1",
        Function::Capture,
        Family::Staging,
        "ext-image-copy-capture-v1: frames copied into the client's buffers",
    ),
    known(
        "ext_output_image_capture_source_manager_v1",
        Function::Capture,
        Family::Staging,
        "ext-image-capture-source-v1: an output as a capture source",
    ),
    known(
        "ext_foreign_toplevel_image_capture_source_manager_v1",
        Function::Capture,
        Family::Staging,
        "ext-image-capture-source-v1: a window as a capture source",
    ),
    known(
        "zwlr_screencopy_manager_v1",
        Function::Capture,
        Family::Wlroots,
        "wlr-screencopy: frame capture, the predecessor of ext-image-copy-capture",
    ),
    known(
        "zwlr_export_dmabuf_manager_v1",
        Function::Capture,
        Family::Wlroots,
        "wlr-export-dmabuf: output frames exported as DMA-BUFs",
    ),
    known(
        "zwp_virtual_keyboard_manager_v1",
        Function::Input,
        Family::Independent,
        "virtual-keyboard: key events from a client",
    ),
    known(
        "zwlr_virtual_pointer_manager_v1",
        Function::Input,
        Family::Wlroots,
        "wlr-virtual-pointer: pointer events from a client",
    ),
    known(
        "ext_transient_seat_manager_v1",
        Function::Input,
        Family::Staging,
        "ext-transient-seat: a seat created for one remote session",
    ),
    known(
        "zwp_pointer_constraints_v1",
        Function::Input,
        Family::Unstable,
        "pointer-constraints: a confined or locked pointer",
    ),
    known(
        "zwp_relative_pointer_manager_v1",
        Function::Input,
        Family::Unstable,
        "relative-pointer: relative pointer motion",
    ),
    known(
        "wp_pointer_warp_v1",
        Function::Input,
        Family::Staging,
        "pointer-warp: a client moving the pointer",
    ),
    known(
        "zwp_keyboard_shortcuts_inhibit_manager_v1",
        Function::Input,
        Family::Unstable,
        "keyboard-shortcuts-inhibit: compositor shortcuts passed to a client",
    ),
    known(
        "wl_data_device_manager",
        Function::Clipboard,
        Family::CoreOrStable,
        "wl_data_device: the clipboard of the focused client",
    ),
    known(
        "ext_data_control_manager_v1",
        Function::Clipboard,
        Family::Staging,
        "ext-data-control: the clipboard read and set without focus",
    ),
    known(
        "zwlr_data_control_manager_v1",
        Function::Clipboard,
        Family::Wlroots,
        "wlr-data-control: the predecessor of ext-data-control",
    ),
    known(
        "zwp_primary_selection_device_manager_v1",
        Function::Clipboard,
        Family::Unstable,
        "primary-selection: the selection pasted with the middle button",
    ),
    known(
        "wl_output",
        Function::Output,
        Family::CoreOrStable,
        "wl_output: one output, its modes and its scale",
    ),
    known(
        "zxdg_output_manager_v1",
        Function::Output,
        Family::Unstable,
        "xdg-output: an output's logical position and size",
    ),
    known(
        "wp_fractional_scale_manager_v1",
        Function::Output,
        Family::Staging,
        "fractional-scale: a surface's preferred fractional scale",
    ),
    known(
        "zwlr_output_manager_v1",
        Function::Output,
        Family::Wlroots,
        "wlr-output-management: outputs configured by a client, which is how a resize is done",
    ),
    known(
        "kde_output_management_v2",
        Function::Output,
        Family::Kde,
        "kde-output-management: outputs configured by a client",
    ),
    known(
        "ext_foreign_toplevel_list_v1",
        Function::Windows,
        Family::Staging,
        "ext-foreign-toplevel-list: the list of windows",
    ),
    known(
        "zwlr_foreign_toplevel_manager_v1",
        Function::Windows,
        Family::Wlroots,
        "wlr-foreign-toplevel-management: windows listed and controlled",
    ),
    known(
        "org_kde_plasma_window_management",
        Function::Windows,
        Family::Kde,
        "plasma-window-management: windows listed and controlled",
    ),
    known(
        "ext_idle_notifier_v1",
        Function::Session,
        Family::Staging,
        "ext-idle-notify: told when the user goes idle",
    ),
    known(
        "zwp_idle_inhibit_manager_v1",
        Function::Session,
        Family::Unstable,
        "idle-inhibit: the screen kept from blanking",
    ),
    known(
        "ext_session_lock_manager_v1",
        Function::Session,
        Family::Staging,
        "ext-session-lock: a client that locks the session",
    ),
    known(
        "wp_security_context_manager_v1",
        Function::Session,
        Family::Staging,
        "security-context: connections marked as coming from a sandbox",
    ),
    known(
        "zwp_linux_dmabuf_v1",
        Function::Timing,
        Family::CoreOrStable,
        "linux-dmabuf: buffers shared as DMA-BUFs",
    ),
    known(
        "wp_presentation",
        Function::Timing,
        Family::CoreOrStable,
        "presentation-time: when a frame reached the screen",
    ),
    known(
        "wp_commit_timing_manager_v1",
        Function::Timing,
        Family::Staging,
        "commit-timing: a target time for a commit",
    ),
    known(
        "wp_fifo_manager_v1",
        Function::Timing,
        Family::Staging,
        "fifo: commits held to one per refresh",
    ),
];

const BASIS: &str = "A built-in table of interface names. The function and family of each entry \
                     follow the protocol's own specification and the repository it is published \
                     in. The table does not rank protocols and is not a list of requirements.";

/// The build plan, section 7, records that neither desktop offers the capture
/// protocol. Said beside every classification, so that an empty capture group
/// on those desktops is read as their design and not as a fault.
const CAPTURE_NOTE: &str = "GNOME and KDE do not offer ext-image-copy-capture or the wlr capture \
                            protocols: on both, screen capture goes through the portal and \
                            PipeWire. A capture protocol that is not advertised there is how the \
                            desktop works, not something it lacks.";

/// A global the table knows, as advertised.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct ClassifiedGlobal {
    pub interface: String,
    pub version: Option<u64>,
    pub function: Function,
    pub family: Family,
    pub about: &'static str,
}

/// The registry records read through the table.
#[derive(Debug, Serialize)]
pub(crate) struct Classification {
    pub basis: &'static str,
    pub note: &'static str,
    /// Advertised globals the table has an entry for.
    pub advertised: Vec<ClassifiedGlobal>,
    /// Table entries no advertised global matched.
    pub not_advertised: Vec<Known>,
    /// How many advertised globals the table says nothing about.
    pub not_in_table: usize,
}

/// Sort the registry records by the table. Records of any other member are
/// ignored, so the whole of a capture can be passed in.
pub(crate) fn classify(records: &[Record]) -> Classification {
    let globals: Vec<(&str, Option<u64>)> = records
        .iter()
        .filter(|r| r.member == GLOBAL_MEMBER)
        .filter_map(|r| {
            let interface = r.field("interface")?.as_str()?;
            Some((interface, r.field("version").and_then(Native::as_u64)))
        })
        .collect();

    let advertised: Vec<ClassifiedGlobal> = globals
        .iter()
        .filter_map(|(interface, version)| {
            let entry = KNOWN.iter().find(|k| k.interface == *interface)?;
            Some(ClassifiedGlobal {
                interface: (*interface).to_owned(),
                version: *version,
                function: entry.function,
                family: entry.family,
                about: entry.about,
            })
        })
        .collect();
    let not_advertised: Vec<Known> = KNOWN
        .iter()
        .filter(|k| {
            !globals
                .iter()
                .any(|(interface, _)| *interface == k.interface)
        })
        .copied()
        .collect();
    let in_table = globals
        .iter()
        .filter(|(interface, _)| KNOWN.iter().any(|k| k.interface == *interface))
        .count();

    Classification {
        basis: BASIS,
        note: CAPTURE_NOTE,
        advertised,
        not_advertised,
        not_in_table: globals.len() - in_table,
    }
}

/// The classification as text, grouped by what each protocol is for.
pub(crate) fn print(classification: &Classification) {
    println!("Interpretation (not an observation):");
    println!("  {}", classification.basis);
    println!("  {}", classification.note);

    for function in Function::ALL {
        let present: Vec<&ClassifiedGlobal> = classification
            .advertised
            .iter()
            .filter(|g| g.function == function)
            .collect();
        let absent: Vec<&Known> = classification
            .not_advertised
            .iter()
            .filter(|k| k.function == function)
            .collect();

        println!("\n{}:", function.label());
        for global in present {
            let version = global
                .version
                .map_or_else(String::new, |v| format!(" v{v}"));
            println!(
                "  advertised      {}{version}  [{}]  {}",
                global.interface,
                global.family.label(),
                global.about
            );
        }
        for entry in absent {
            println!(
                "  not advertised  {}  [{}]  {}",
                entry.interface,
                entry.family.label(),
                entry.about
            );
        }
    }
    println!(
        "\nGlobals the table says nothing about: {}",
        classification.not_in_table
    );
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;
    use crate::dissect::protocols::wayland_registry::global_record;
    use crate::transport::wayland::Global;

    #[derive(Deserialize)]
    struct FixtureGlobal {
        name: u32,
        interface: String,
        version: u32,
    }

    /// The registry of a Hyprland session, as recorded by an earlier run.
    fn hyprland_records() -> Vec<Record> {
        let globals: Vec<FixtureGlobal> = serde_json::from_str(include_str!(
            "../../tests/fixtures/wayland-globals-hyprland.json"
        ))
        .unwrap();
        globals
            .into_iter()
            .map(|g| {
                global_record(
                    &Global {
                        name: g.name,
                        interface: g.interface,
                        version: g.version,
                    },
                    0,
                )
            })
            .collect()
    }

    fn records_of(interfaces: &[(&str, u32)]) -> Vec<Record> {
        interfaces
            .iter()
            .zip(1u32..)
            .map(|((interface, version), name)| {
                global_record(
                    &Global {
                        name,
                        interface: (*interface).to_owned(),
                        version: *version,
                    },
                    0,
                )
            })
            .collect()
    }

    #[test]
    fn the_capture_protocols_are_in_the_table() {
        let classification = classify(&hyprland_records());
        let capture: Vec<&str> = classification
            .advertised
            .iter()
            .filter(|g| g.function == Function::Capture)
            .map(|g| g.interface.as_str())
            .collect();
        assert!(capture.contains(&"ext_image_copy_capture_manager_v1"));
        assert!(capture.contains(&"ext_output_image_capture_source_manager_v1"));
        assert!(capture.contains(&"ext_foreign_toplevel_image_capture_source_manager_v1"));
        assert!(capture.contains(&"zwlr_screencopy_manager_v1"));
    }

    #[test]
    fn every_advertised_global_is_counted_once() {
        let records = hyprland_records();
        let classification = classify(&records);
        // wl_output is advertised once in the fixture and is in the table.
        assert_eq!(
            classification.advertised.len() + classification.not_in_table,
            records.len()
        );
        assert!(classification.not_in_table > 0);
        // A version is carried through as advertised.
        let dmabuf = classification
            .advertised
            .iter()
            .find(|g| g.interface == "zwp_linux_dmabuf_v1")
            .unwrap();
        assert_eq!(dmabuf.version, Some(5));
    }

    #[test]
    fn a_wlroots_protocol_that_is_absent_is_named_by_family_and_not_ranked() {
        // What a desktop that captures through the portal advertises: no
        // capture protocol and no wlroots protocol at all.
        let classification = classify(&records_of(&[
            ("wl_compositor", 6),
            ("wl_output", 4),
            ("wl_data_device_manager", 3),
            ("wp_presentation", 2),
        ]));

        let screencopy = classification
            .not_advertised
            .iter()
            .find(|k| k.interface == "zwlr_screencopy_manager_v1")
            .unwrap();
        assert_eq!(screencopy.family, Family::Wlroots);
        assert!(classification.note.contains("portal"));

        let json = serde_json::to_string(&classification).unwrap();
        assert!(!json.to_lowercase().contains("critical"));
        assert!(!json.to_lowercase().contains("missing"));
        assert_eq!(classification.not_in_table, 1);
    }

    #[test]
    fn the_table_names_each_interface_once() {
        let mut names: Vec<&str> = KNOWN.iter().map(|k| k.interface).collect();
        names.sort_unstable();
        let before = names.len();
        names.dedup();
        assert_eq!(names.len(), before);
    }

    #[test]
    fn records_of_other_members_are_ignored() {
        let mut records = records_of(&[("wl_output", 4)]);
        records[0].member = "something_else".to_owned();
        let classification = classify(&records);
        assert!(classification.advertised.is_empty());
        assert_eq!(classification.not_in_table, 0);
    }
}
