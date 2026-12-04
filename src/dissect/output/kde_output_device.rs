//! The outputs as `KWin` describes them: `kde_output_device_v2`, handed out
//! one global for each output or through `kde_output_device_registry_v2`.
//!
//! A `KWin` session has no display configuration service on the session bus
//! (Plasma 6.5.6 and 6.8.2 were looked at, and `org.kde.KScreen` was neither
//! owned nor activatable on either). `KWin` describes each output through a
//! `kde_output_device_v2` object instead, which sends a client everything the
//! compositor knows about that output: Its position, its modes and which is
//! current, its scale and transform, its name and serial number, its
//! capabilities, and the settings that go with them. How a client comes by
//! those objects differs by release:
//!
//! - `KWin` 6.5.6 advertises one `kde_output_device_v2` global for each
//!   output (version 16 there). Binding the global is the device.
//! - `KWin` 6.8.2 advertises no such global. It advertises one
//!   `kde_output_device_registry_v2` (version 26 there), and a client that
//!   binds it is sent an `output` event with a new device object for each
//!   output.
//!
//! This dissector does whichever the compositor offers, and both where both
//! are offered, and listens. Each `global_bound` record names the interface
//! that was bound, so a capture says which way its devices came. It also
//! binds `kde_output_order_v1` where that is advertised, which sends the
//! names of the outputs in the order the desktop places its parts on them.
//!
//! Nothing here changes anything. Binding is the only thing sent: The
//! registry's `stop` and the `release` of a device or a mode, which end a
//! client's own objects, are not sent either, and the objects go when the
//! connection closes. The interface that changes outputs is a separate
//! global with its own protocol file. That file is kept beside this one's,
//! for `dsido output set`, and is another file on purpose: This dissector's
//! types are generated from the device definition alone, and nothing in
//! this file names the other. A test below holds both.
//!
//! The device protocol is read from `protocols/kde-output-device-v2.xml`,
//! fetched on 2026-11-27 from
//! <https://invent.kde.org/libraries/plasma-wayland-protocols/-/raw/c5ac4db818f4a575a6ccfe0065b73ecfaba6e93e/src/protocols/kde-output-device-v2.xml>,
//! which is commit `c5ac4db818f4a575a6ccfe0065b73ecfaba6e93e`, the tag
//! v1.23.0 of plasma-wayland-protocols (2026-09-24). It describes version 26
//! of the three interfaces. Its license is MIT-CMU, kept with it under
//! `protocols/`. The `wayland-protocols-plasma` crate holds version 11 of the
//! file, which has no registry, so the types come from the definition here
//! through `wayland-scanner` (`kde_output_device_protocol`). A compositor
//! that advertises a later version than 26 is bound at 26 and sent no event
//! added after it, and the `global_bound` record says so with both versions.
//! `kde_output_order_v1` is version 1 in that crate and upstream alike, and
//! is taken from the crate.

use std::sync::Arc;
use std::time::{Duration, Instant};

use wayland_client::globals::GlobalListContents;
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum};
use wayland_protocols_plasma::output_order::v1::client::kde_output_order_v1::{
    self, KdeOutputOrderV1,
};

use super::kde_output_device_protocol::client::kde_output_device_mode_v2::{
    self, KdeOutputDeviceModeV2,
};
use super::kde_output_device_protocol::client::kde_output_device_registry_v2::{
    self, KdeOutputDeviceRegistryV2,
};
use super::kde_output_device_protocol::client::kde_output_device_v2::{self, KdeOutputDeviceV2};
use super::wayland_outputs::TRANSFORM;
use crate::capture::Gates;
use crate::cli::RequestedWindow;
use crate::dissector::{Descriptor, Dissector, FellShort};
use crate::record::{Kind, Native, Phase, Record, Resource};
use crate::timing;
use crate::transport::{Fault, wayland};

pub(crate) const MECHANISM: (&str, &str) = ("kde-output-device", "output.kde_output_device");

/// The device interface, which `KWin` up to 6.5 advertises once for each
/// output.
pub(super) const DEVICE: &str = "kde_output_device_v2";
/// The interface that hands the devices out, which `KWin` 6.8 advertises in
/// the place of them.
pub(super) const REGISTRY: &str = "kde_output_device_registry_v2";
/// The order of the outputs.
const ORDER: &str = "kde_output_order_v1";

/// The newest version of the device protocol this build has a description
/// of, which is the highest it binds a device or the registry at.
pub(super) const DESCRIBED_VERSION: u32 = 26;

/// The lowest version the registry may be bound at: The protocol makes a
/// lower one the error `unsupported_version`.
pub(super) const REGISTRY_SINCE: u32 = 21;

/// The version of `kde_output_order_v1` this build has a description of.
const ORDER_VERSION: u32 = 1;

/// `kde_output_device_v2.subpixel`, by the protocol's names.
const SUBPIXEL: [(u32, &str); 6] = [
    (0, "unknown"),
    (1, "none"),
    (2, "horizontal_rgb"),
    (3, "horizontal_bgr"),
    (4, "vertical_rgb"),
    (5, "vertical_bgr"),
];

/// `kde_output_device_v2.capability`, a bit field, by the protocol's names.
const CAPABILITIES: [(u32, &str); 18] = [
    (0x1, "overscan"),
    (0x2, "vrr"),
    (0x4, "rgb_range"),
    (0x8, "high_dynamic_range"),
    (0x10, "wide_color_gamut"),
    (0x20, "auto_rotate"),
    (0x40, "icc_profile"),
    (0x80, "brightness"),
    (0x100, "built_in_color"),
    (0x200, "ddc_ci"),
    (0x400, "max_bits_per_color"),
    (0x800, "edr"),
    (0x1000, "sharpness"),
    (0x2000, "custom_modes"),
    (0x4000, "auto_brightness"),
    (0x8000, "hdr_icc_profile"),
    (0x1_0000, "abm_level"),
    (0x2_0000, "disable"),
];

const VRR_POLICY: [(u32, &str); 3] = [(0, "never"), (1, "always"), (2, "automatic")];
const RGB_RANGE: [(u32, &str); 3] = [(0, "automatic"), (1, "full"), (2, "limited")];
const AUTO_ROTATE_POLICY: [(u32, &str); 3] = [(0, "never"), (1, "in_tablet_mode"), (2, "always")];
const COLOR_PROFILE_SOURCE: [(u32, &str); 3] = [(0, "sRGB"), (1, "ICC"), (2, "EDID")];
const COLOR_POWER_TRADEOFF: [(u32, &str); 2] = [(0, "efficiency"), (1, "accuracy")];
const EDR_POLICY: [(u32, &str); 2] = [(0, "never"), (1, "always")];
/// `kde_output_device_mode_v2.flags`. The protocol declares it an
/// enumeration and not a bit field, so a value is named only when it is one
/// of the entries.
const MODE_FLAGS: [(u32, &str); 2] = [(1, "custom"), (2, "reduced_blanking")];

/// A number the protocol defines as one of an enumeration: As sent, and the
/// protocol's name for it when it has one.
fn enumerated(raw: u32, table: &[(u32, &str)]) -> Native {
    let mut fields = vec![("raw".to_owned(), Native::U32(raw))];
    if let Some((_, name)) = table.iter().find(|(value, _)| *value == raw) {
        fields.push(("name".to_owned(), Native::Str((*name).to_owned())));
    }
    Native::Map(fields)
}

/// The same for a value the protocol sends as a signed integer, which
/// `geometry` does for the subpixel order and the transform. A negative one
/// is kept as sent and has no name.
fn enumerated_int(raw: i32, table: &[(u32, &str)]) -> Native {
    match u32::try_from(raw) {
        Ok(value) => enumerated(value, table),
        Err(_) => Native::Map(vec![("raw".to_owned(), Native::I32(raw))]),
    }
}

fn raw_of<T: Into<u32>>(value: WEnum<T>) -> u32 {
    match value {
        WEnum::Value(known) => known.into(),
        WEnum::Unknown(raw) => raw,
    }
}

/// One event of one output, as a record against the output. `device` is the
/// registry's name of the output's global where each output is a global,
/// and the number of the device object where the output device registry
/// handed it out.
pub(super) fn device_record(
    member: &str,
    device: u32,
    mut fields: Vec<(String, Native)>,
    arrival_ns: u64,
) -> Record {
    fields.insert(0, ("device".to_owned(), Native::U32(device)));
    let mut record = Record::observed_at(
        MECHANISM,
        member,
        Kind::Event,
        Native::Map(fields),
        arrival_ns,
    );
    record.resource = Some(Resource {
        kind: "output".to_owned(),
        id: u64::from(device),
        phase: Phase::Updated,
    });
    record
}

/// One event of one mode. `device` is the output the mode was announced for,
/// and is null for a mode no `mode` event of a device introduced.
pub(super) fn mode_record(
    member: &str,
    mode: u64,
    device: Option<u32>,
    mut fields: Vec<(String, Native)>,
    arrival_ns: u64,
) -> Record {
    fields.insert(0, ("mode".to_owned(), Native::U64(mode)));
    fields.insert(
        1,
        (
            "device".to_owned(),
            device.map_or(Native::Null, Native::U32),
        ),
    );
    let mut record = Record::observed_at(
        MECHANISM,
        member,
        Kind::Event,
        Native::Map(fields),
        arrival_ns,
    );
    record.resource = device.map(|device| Resource {
        kind: "output".to_owned(),
        id: u64::from(device),
        phase: Phase::Updated,
    });
    record
}

fn text(name: &str, value: String) -> (String, Native) {
    (name.to_owned(), Native::Str(value))
}

fn unsigned(name: &str, value: u32) -> (String, Native) {
    (name.to_owned(), Native::U32(value))
}

fn signed(name: &str, value: i32) -> (String, Native) {
    (name.to_owned(), Native::I32(value))
}

/// A device event that names no other object, as its member name and fields,
/// in the protocol's own names for both. Nothing for `mode` and
/// `current_mode`, which name a mode object and are read where the objects
/// are known. Every other event of the definition has an arm, so one that a
/// later definition adds does not build until it is described here.
#[expect(
    clippy::too_many_lines,
    reason = "one arm for each event of the interface, and the interface has forty"
)]
pub(super) fn device_fields(
    event: kde_output_device_v2::Event,
) -> Option<(&'static str, Vec<(String, Native)>)> {
    use kde_output_device_v2::Event;
    Some(match event {
        Event::Geometry {
            x,
            y,
            physical_width,
            physical_height,
            subpixel,
            make,
            model,
            transform,
        } => (
            "device.geometry",
            vec![
                signed("x", x),
                signed("y", y),
                // In millimeters, as the protocol sends them.
                signed("physical_width", physical_width),
                signed("physical_height", physical_height),
                ("subpixel".to_owned(), enumerated_int(subpixel, &SUBPIXEL)),
                text("make", make),
                text("model", model),
                (
                    "transform".to_owned(),
                    enumerated_int(transform, &TRANSFORM),
                ),
            ],
        ),
        Event::Done => ("device.done", Vec::new()),
        Event::Scale { factor } => (
            "device.scale",
            vec![("factor".to_owned(), Native::F64(factor))],
        ),
        // Base64 of the monitor's EDID block, as sent.
        Event::Edid { raw } => ("device.edid", vec![text("raw", raw)]),
        // An integer in the protocol: Zero is disabled.
        Event::Enabled { enabled } => ("device.enabled", vec![signed("enabled", enabled)]),
        Event::Uuid { uuid } => ("device.uuid", vec![text("uuid", uuid)]),
        Event::SerialNumber {
            serialNumber: serial_number,
        } => (
            "device.serial_number",
            vec![text("serial_number", serial_number)],
        ),
        Event::EisaId { eisaId: eisa_id } => ("device.eisa_id", vec![text("eisa_id", eisa_id)]),
        Event::Capabilities { flags } => (
            "device.capabilities",
            vec![(
                "flags".to_owned(),
                Native::bitmask(
                    match flags {
                        WEnum::Value(known) => known.bits(),
                        WEnum::Unknown(raw) => raw,
                    },
                    &CAPABILITIES,
                ),
            )],
        ),
        Event::Overscan { overscan } => ("device.overscan", vec![unsigned("overscan", overscan)]),
        Event::VrrPolicy { vrr_policy } => (
            "device.vrr_policy",
            vec![(
                "vrr_policy".to_owned(),
                enumerated(raw_of(vrr_policy), &VRR_POLICY),
            )],
        ),
        Event::RgbRange { rgb_range } => (
            "device.rgb_range",
            vec![(
                "rgb_range".to_owned(),
                enumerated(raw_of(rgb_range), &RGB_RANGE),
            )],
        ),
        Event::Name { name } => ("device.name", vec![text("name", name)]),
        // One when it is on and zero when it is off, as the protocol sends it.
        Event::HighDynamicRange { hdr_enabled } => (
            "device.high_dynamic_range",
            vec![unsigned("hdr_enabled", hdr_enabled)],
        ),
        Event::SdrBrightness { sdr_brightness } => (
            "device.sdr_brightness",
            vec![unsigned("sdr_brightness", sdr_brightness)],
        ),
        Event::WideColorGamut { wcg_enabled } => (
            "device.wide_color_gamut",
            vec![unsigned("wcg_enabled", wcg_enabled)],
        ),
        Event::AutoRotatePolicy { policy } => (
            "device.auto_rotate_policy",
            vec![(
                "policy".to_owned(),
                enumerated(raw_of(policy), &AUTO_ROTATE_POLICY),
            )],
        ),
        Event::IccProfilePath { profile_path } => (
            "device.icc_profile_path",
            vec![text("profile_path", profile_path)],
        ),
        // The first two in nits and the third in 0.0001 nits, as sent.
        Event::BrightnessMetadata {
            max_peak_brightness,
            max_frame_average_brightness,
            min_brightness,
        } => (
            "device.brightness_metadata",
            vec![
                unsigned("max_peak_brightness", max_peak_brightness),
                unsigned("max_frame_average_brightness", max_frame_average_brightness),
                unsigned("min_brightness", min_brightness),
            ],
        ),
        // Minus one where there is no override.
        Event::BrightnessOverrides {
            max_peak_brightness,
            max_average_brightness,
            min_brightness,
        } => (
            "device.brightness_overrides",
            vec![
                signed("max_peak_brightness", max_peak_brightness),
                signed("max_average_brightness", max_average_brightness),
                signed("min_brightness", min_brightness),
            ],
        ),
        Event::SdrGamutWideness { gamut_wideness } => (
            "device.sdr_gamut_wideness",
            vec![unsigned("gamut_wideness", gamut_wideness)],
        ),
        Event::ColorProfileSource { source } => (
            "device.color_profile_source",
            vec![(
                "source".to_owned(),
                enumerated(raw_of(source), &COLOR_PROFILE_SOURCE),
            )],
        ),
        // From 0 to 10000, as the protocol sends it.
        Event::Brightness { brightness } => (
            "device.brightness",
            vec![unsigned("brightness", brightness)],
        ),
        Event::ColorPowerTradeoff { preference } => (
            "device.color_power_tradeoff",
            vec![(
                "preference".to_owned(),
                enumerated(raw_of(preference), &COLOR_POWER_TRADEOFF),
            )],
        ),
        Event::Dimming { multiplier } => {
            ("device.dimming", vec![unsigned("multiplier", multiplier)])
        }
        // The identifier of the output this one mirrors, as sent.
        Event::ReplicationSource { source } => {
            ("device.replication_source", vec![text("source", source)])
        }
        Event::DdcCiAllowed { allowed } => {
            ("device.ddc_ci_allowed", vec![unsigned("allowed", allowed)])
        }
        // Zero is the default.
        Event::MaxBitsPerColor { max_bpc } => (
            "device.max_bits_per_color",
            vec![unsigned("max_bpc", max_bpc)],
        ),
        Event::MaxBitsPerColorRange {
            min_value,
            max_value,
        } => (
            "device.max_bits_per_color_range",
            vec![
                unsigned("min_value", min_value),
                unsigned("max_value", max_value),
            ],
        ),
        Event::AutomaticMaxBitsPerColorLimit { max_bpc_limit } => (
            "device.automatic_max_bits_per_color_limit",
            vec![unsigned("max_bpc_limit", max_bpc_limit)],
        ),
        Event::EdrPolicy { policy } => (
            "device.edr_policy",
            vec![("policy".to_owned(), enumerated(raw_of(policy), &EDR_POLICY))],
        ),
        // From 0 to 10000, as the protocol sends it.
        Event::Sharpness { sharpness } => {
            ("device.sharpness", vec![unsigned("sharpness", sharpness)])
        }
        Event::Priority { priority } => ("device.priority", vec![unsigned("priority", priority)]),
        Event::AutoBrightness { enabled } => {
            ("device.auto_brightness", vec![unsigned("enabled", enabled)])
        }
        // The output is gone and the object sends nothing more.
        Event::Removed => ("device.removed", Vec::new()),
        Event::HdrIccProfilePath { profile_path } => (
            "device.hdr_icc_profile_path",
            vec![text("profile_path", profile_path)],
        ),
        Event::HdrColorProfileSource { source } => (
            "device.hdr_color_profile_source",
            vec![(
                "source".to_owned(),
                enumerated(raw_of(source), &COLOR_PROFILE_SOURCE),
            )],
        ),
        // Zero is off and four the strongest, as the protocol sends it.
        Event::AbmLevel { level } => ("device.abm_level", vec![unsigned("level", level)]),
        Event::Mode { .. } | Event::CurrentMode { .. } => return None,
    })
}

/// A mode event as its member name and fields. Every event of the
/// definition has an arm, so one that a later definition adds does not build
/// until it is described here.
pub(super) fn mode_fields(
    event: &kde_output_device_mode_v2::Event,
) -> (&'static str, Vec<(String, Native)>) {
    use kde_output_device_mode_v2::Event;
    match event {
        Event::Size { width, height } => (
            "mode.size",
            vec![signed("width", *width), signed("height", *height)],
        ),
        // In millihertz, as the protocol sends it.
        Event::Refresh { refresh } => ("mode.refresh", vec![signed("refresh", *refresh)]),
        Event::Preferred => ("mode.preferred", Vec::new()),
        Event::Removed => ("mode.removed", Vec::new()),
        Event::Flags { flags } => (
            "mode.flags",
            vec![("flags".to_owned(), enumerated(raw_of(*flags), &MODE_FLAGS))],
        ),
        // The mode's timings, each as sent: The pixel clock in kilohertz,
        // and the flags as the kernel's mode flags.
        Event::Cvt {
            dot_clock,
            hdisplay,
            hsync_start,
            hsync_end,
            htotal,
            hskew,
            vdisplay,
            vsync_start,
            vsync_end,
            vtotal,
            vscan,
            flags,
        } => (
            "mode.cvt",
            vec![
                unsigned("dot_clock", *dot_clock),
                unsigned("hdisplay", *hdisplay),
                unsigned("hsync_start", *hsync_start),
                unsigned("hsync_end", *hsync_end),
                unsigned("htotal", *htotal),
                unsigned("hskew", *hskew),
                unsigned("vdisplay", *vdisplay),
                unsigned("vsync_start", *vsync_start),
                unsigned("vsync_end", *vsync_end),
                unsigned("vtotal", *vtotal),
                unsigned("vscan", *vscan),
                unsigned("flags", *flags),
            ],
        ),
    }
}

pub(super) fn id_of(proxy: &impl Proxy) -> u64 {
    u64::from(proxy.id().protocol_id())
}

/// How a device object came to this client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Announced {
    /// The instrument bound the output's own global, of this name.
    AsGlobal(u32),
    /// The output device registry sent it in an `output` event.
    ByRegistry,
}

/// The number a device's records carry: The global's name, or the object's
/// number for a device the registry handed out.
pub(super) fn device_number(announced: Announced, proxy: &KdeOutputDeviceV2) -> u32 {
    match announced {
        Announced::AsGlobal(name) => name,
        Announced::ByRegistry => proxy.id().protocol_id(),
    }
}

struct Devices {
    records: Vec<Record>,
    /// Each live mode object, with the number of the output it was
    /// announced for. A mode's number is the object's, and is used again
    /// once the mode is gone.
    modes: Vec<(u32, KdeOutputDeviceModeV2)>,
    /// The devices the registry handed out. They are kept so that the
    /// objects live as long as the connection does: Nothing is sent to end
    /// one.
    announced: Vec<KdeOutputDeviceV2>,
}

/// The registry's `output` event as a record: The device object it made.
pub(super) fn announced_record(device: u32, arrival_ns: u64) -> Record {
    let mut record = Record::observed_at(
        MECHANISM,
        "registry.output",
        Kind::Event,
        Native::Map(vec![("device".to_owned(), Native::U32(device))]),
        arrival_ns,
    );
    record.resource = Some(Resource {
        kind: "output".to_owned(),
        id: u64::from(device),
        phase: Phase::Created,
    });
    record
}

/// An event that carries nothing, of an object that is no device.
pub(super) fn plain_record(member: &str, fields: Vec<(String, Native)>, arrival_ns: u64) -> Record {
    Record::observed_at(
        MECHANISM,
        member,
        Kind::Event,
        Native::Map(fields),
        arrival_ns,
    )
}

impl Dispatch<KdeOutputDeviceRegistryV2, ()> for Devices {
    fn event(
        state: &mut Self,
        _proxy: &KdeOutputDeviceRegistryV2,
        event: kde_output_device_registry_v2::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        use kde_output_device_registry_v2::Event;
        let arrival_ns = timing::monotonic_now_ns();
        match event {
            Event::Output { output } => {
                state
                    .records
                    .push(announced_record(output.id().protocol_id(), arrival_ns));
                state.announced.push(output);
            }
            // Sent only in answer to a request this client never makes. One
            // that arrives all the same is recorded as it came.
            Event::Finished => {
                state
                    .records
                    .push(plain_record("registry.finished", Vec::new(), arrival_ns));
            }
        }
    }

    wayland_client::event_created_child!(Devices, KdeOutputDeviceRegistryV2, [
        kde_output_device_registry_v2::EVT_OUTPUT_OPCODE => (KdeOutputDeviceV2, Announced::ByRegistry),
    ]);
}

impl Dispatch<KdeOutputDeviceV2, Announced> for Devices {
    fn event(
        state: &mut Self,
        proxy: &KdeOutputDeviceV2,
        event: kde_output_device_v2::Event,
        announced: &Announced,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        use kde_output_device_v2::Event;
        let arrival_ns = timing::monotonic_now_ns();
        let device = device_number(*announced, proxy);
        let (member, fields) = match event {
            Event::Mode { mode } => {
                let id = id_of(&mode);
                state.modes.push((device, mode));
                ("device.mode", vec![("mode".to_owned(), Native::U64(id))])
            }
            Event::CurrentMode { mode } => (
                "device.current_mode",
                vec![("mode".to_owned(), Native::U64(id_of(&mode)))],
            ),
            other => match device_fields(other) {
                Some(described) => described,
                None => return,
            },
        };
        state
            .records
            .push(device_record(member, device, fields, arrival_ns));
    }

    wayland_client::event_created_child!(Devices, KdeOutputDeviceV2, [
        kde_output_device_v2::EVT_MODE_OPCODE => (KdeOutputDeviceModeV2, ()),
    ]);
}

impl Dispatch<KdeOutputDeviceModeV2, ()> for Devices {
    fn event(
        state: &mut Self,
        proxy: &KdeOutputDeviceModeV2,
        event: kde_output_device_mode_v2::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let arrival_ns = timing::monotonic_now_ns();
        let id = id_of(proxy);
        let device = state
            .modes
            .iter()
            .find(|(_, known)| id_of(known) == id)
            .map(|(device, _)| *device);
        let (member, fields) = mode_fields(&event);
        state
            .records
            .push(mode_record(member, id, device, fields, arrival_ns));
        // The object is gone once the compositor says so, and its number
        // may then stand for another mode.
        if matches!(event, kde_output_device_mode_v2::Event::Removed) {
            state.modes.retain(|(_, known)| id_of(known) != id);
        }
    }
}

/// An event of `kde_output_order_v1` as its member name and fields. The
/// names are those of `wl_output.name`, in the order they are sent, and
/// `done` ends one list.
fn order_fields(
    event: kde_output_order_v1::Event,
) -> Option<(&'static str, Vec<(String, Native)>)> {
    use kde_output_order_v1::Event;
    Some(match event {
        Event::Output { output_name } => ("order.output", vec![text("output_name", output_name)]),
        Event::Done => ("order.done", Vec::new()),
        _ => return None,
    })
}

impl Dispatch<KdeOutputOrderV1, ()> for Devices {
    fn event(
        state: &mut Self,
        _proxy: &KdeOutputOrderV1,
        event: kde_output_order_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let arrival_ns = timing::monotonic_now_ns();
        if let Some((member, fields)) = order_fields(event) {
            state.records.push(plain_record(member, fields, arrival_ns));
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Devices {
    fn event(
        _state: &mut Self,
        _proxy: &WlRegistry,
        _event: wayland_client::protocol::wl_registry::Event,
        _data: &GlobalListContents,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

/// Why the events of later versions are not in the capture, in the place of
/// them.
fn later_versions_unread(interface: &str, advertised: u32, described: u32) -> String {
    format!(
        "the compositor advertises version {advertised} of {interface}, and this build's \
         description of the protocol is version {described}: A client bound at {described} is \
         sent no event added after it, so what later versions carry was not read"
    )
}

/// What the instrument bound, as a record: The interface, its global, the
/// version the compositor advertises and the one it was bound at. When the
/// compositor's is later than this build describes, the record says that the
/// events of the versions in between were not read.
pub(super) fn bound_record(
    interface: &str,
    global: u32,
    advertised: u32,
    described: u32,
    arrival_ns: u64,
) -> Record {
    let bound = advertised.min(described);
    let mut fields = vec![
        ("interface".to_owned(), Native::Str(interface.to_owned())),
        ("version".to_owned(), Native::U32(bound)),
        ("advertised_version".to_owned(), Native::U32(advertised)),
        ("global".to_owned(), Native::U32(global)),
    ];
    if advertised > described {
        fields.push((
            "later_events".to_owned(),
            Native::not_read(later_versions_unread(interface, advertised, described)),
        ));
    }
    Record::observed_at(
        MECHANISM,
        "global_bound",
        Kind::Snapshot,
        Native::Map(fields),
        arrival_ns,
    )
}

/// A registry that is advertised at a version it may not be bound at: What
/// was seen, and why nothing was bound.
fn registry_not_bound_record(global: u32, advertised: u32, arrival_ns: u64) -> Record {
    Record::observed_at(
        MECHANISM,
        "global_not_bound",
        Kind::Snapshot,
        Native::Map(vec![
            ("interface".to_owned(), Native::Str(REGISTRY.to_owned())),
            ("advertised_version".to_owned(), Native::U32(advertised)),
            ("global".to_owned(), Native::U32(global)),
            (
                "bound".to_owned(),
                Native::not_read(format!(
                    "the compositor advertises version {advertised} of {REGISTRY}, and the \
                     protocol makes binding it below version {REGISTRY_SINCE} an error, so it \
                     was not bound"
                )),
            ),
        ]),
        arrival_ns,
    )
}

/// What each round trip that reads the first state is for. A device the
/// registry hands out arrives one round trip later than one that was bound.
const FIRST_ROUND_TRIPS: [&str; 3] = [
    "the devices the output device registry announces",
    "the state of each output device",
    "the events of the modes each device announced",
];

/// What was bound. The objects are held until the connection closes, and
/// nothing is sent to end one.
#[derive(Default)]
struct Bound {
    devices: Vec<KdeOutputDeviceV2>,
    registries: Vec<KdeOutputDeviceRegistryV2>,
    orders: Vec<KdeOutputOrderV1>,
}

impl Bound {
    /// Whether anything that describes an output was bound. The order names
    /// outputs and describes none.
    fn describes_outputs(&self) -> bool {
        !self.devices.is_empty() || !self.registries.is_empty()
    }
}

/// Bind what the compositor advertises of the three interfaces, and write a
/// record for each bind.
fn bind_advertised(
    display: &wayland::Session<Devices>,
    qh: &QueueHandle<Devices>,
    state: &mut Devices,
) -> Bound {
    let mut bound = Bound::default();
    let registry = display.globals.registry();
    for global in display.advertised() {
        let (name, version) = (global.name, global.version);
        let described = match global.interface.as_str() {
            DEVICE => {
                bound.devices.push(registry.bind(
                    name,
                    version.min(DESCRIBED_VERSION),
                    qh,
                    Announced::AsGlobal(name),
                ));
                DESCRIBED_VERSION
            }
            REGISTRY if version < REGISTRY_SINCE => {
                state.records.push(registry_not_bound_record(
                    name,
                    version,
                    timing::monotonic_now_ns(),
                ));
                continue;
            }
            REGISTRY => {
                bound
                    .registries
                    .push(registry.bind(name, version.min(DESCRIBED_VERSION), qh, ()));
                DESCRIBED_VERSION
            }
            ORDER => {
                bound
                    .orders
                    .push(registry.bind(name, version.min(ORDER_VERSION), qh, ()));
                ORDER_VERSION
            }
            _ => continue,
        };
        state.records.push(bound_record(
            &global.interface,
            name,
            version,
            described,
            timing::monotonic_now_ns(),
        ));
    }
    bound
}

/// Bind every output device, or the registry that hands them out, and record
/// the events that follow, for as long as `duration` says after the first
/// state is in. Nothing but the binds is sent.
///
/// This blocks on the display socket. Call it from a blocking task.
fn read_devices(duration: Duration, window: &RequestedWindow) -> Result<Vec<Record>, FellShort> {
    let mut display = wayland::connect::<Devices>()?;
    let qh = display.handle();
    let mut state = Devices {
        records: Vec::new(),
        modes: Vec::new(),
        announced: Vec::new(),
    };
    let bound = bind_advertised(&display, &qh, &mut state);
    if !bound.describes_outputs() {
        // The order alone describes no output, so it is not waited for.
        return Err(FellShort::after(
            state.records,
            Fault::not_available(format!(
                "the compositor advertises neither {DEVICE} nor {REGISTRY}, the interfaces KWin \
                 describes each output through"
            )),
        ));
    }
    // With a registry, the first round trip brings the devices. The next
    // brings each device's state and its mode objects, and the last the
    // events of the modes that were made in the one before.
    let skip = usize::from(bound.registries.is_empty());
    for purpose in &FIRST_ROUND_TRIPS[skip..] {
        match display.roundtrip_within(&mut state, purpose, || window.is_cut()) {
            Ok(None) => {}
            Ok(Some(unanswered)) => {
                state
                    .records
                    .push(unanswered.record(MECHANISM, timing::monotonic_now_ns()));
                return Err(FellShort::after(state.records, unanswered.fault()));
            }
            Err(fault) => return Err(FellShort::after(state.records, fault)),
        }
    }
    if !duration.is_zero() {
        let _open = window.open(duration);
        let deadline = Instant::now() + duration;
        while Instant::now() < deadline && !window.is_cut() {
            if let Err(fault) = display.dispatch_once(&mut state, Duration::from_millis(100), &[]) {
                return Err(FellShort::after(state.records, fault));
            }
        }
    }
    drop(bound);
    Ok(state.records)
}

struct KdeOutputDeviceDissector {
    descriptor: Descriptor,
    duration: Duration,
    window: Arc<RequestedWindow>,
}

#[async_trait::async_trait(?Send)]
impl Dissector for KdeOutputDeviceDissector {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        let (duration, window) = (self.duration, Arc::clone(&self.window));
        tokio::task::spawn_blocking(move || read_devices(duration, &window))
            .await
            .map_err(|e| Fault::failed(format!("the output task did not finish: {e}")))?
    }
}

/// The dissector of `KWin`'s output devices. With a zero duration it reads
/// the present state and returns. It declares no gate: It binds, listens,
/// and sends nothing else.
pub(crate) fn dissector(duration: Duration, window: Arc<RequestedWindow>) -> Box<dyn Dissector> {
    Box::new(KdeOutputDeviceDissector {
        descriptor: Descriptor {
            mechanism_id: MECHANISM.0,
            function: "outputs",
            transport: "wayland",
            observability: if duration.is_zero() {
                "polled"
            } else {
                "passive-evented"
            },
            finding_prefix: MECHANISM.1,
            gates: Gates::NONE,
        },
        duration,
        window,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields_of(event: kde_output_device_v2::Event) -> (&'static str, Native) {
        let (member, fields) = device_fields(event).expect("an event this build describes");
        (member, Native::Map(fields))
    }

    #[test]
    fn geometry_is_recorded_as_sent_with_its_two_enumerations_named() {
        let (member, sent) = fields_of(kde_output_device_v2::Event::Geometry {
            x: 1920,
            y: 0,
            physical_width: 597,
            physical_height: 336,
            subpixel: 2,
            make: "Example Displays".to_owned(),
            model: "ED-27".to_owned(),
            transform: 5,
        });
        assert_eq!(member, "device.geometry");
        assert!(matches!(sent.get("x"), Some(Native::I32(1920))));
        assert!(matches!(sent.get("physical_width"), Some(Native::I32(597))));
        assert_eq!(
            sent.at(&["subpixel", "name"]).and_then(Native::as_str),
            Some("horizontal_rgb")
        );
        assert!(matches!(
            sent.at(&["transform", "raw"]),
            Some(Native::U32(5))
        ));
        assert_eq!(
            sent.at(&["transform", "name"]).and_then(Native::as_str),
            Some("flipped_90")
        );
        assert_eq!(
            sent.get("make").and_then(Native::as_str),
            Some("Example Displays")
        );
    }

    #[test]
    fn a_value_outside_an_enumeration_is_kept_raw_and_given_no_name() {
        let (_, sent) = fields_of(kde_output_device_v2::Event::Geometry {
            x: 0,
            y: 0,
            physical_width: 0,
            physical_height: 0,
            subpixel: 9,
            make: String::new(),
            model: String::new(),
            transform: -1,
        });
        assert!(matches!(
            sent.at(&["subpixel", "raw"]),
            Some(Native::U32(9))
        ));
        assert!(sent.at(&["subpixel", "name"]).is_none());
        // A negative value is no member of the enumeration and stays signed.
        assert!(matches!(
            sent.at(&["transform", "raw"]),
            Some(Native::I32(-1))
        ));
        assert!(sent.at(&["transform", "name"]).is_none());

        let (_, policy) = fields_of(kde_output_device_v2::Event::VrrPolicy {
            vrr_policy: WEnum::Unknown(7),
        });
        assert!(matches!(
            policy.at(&["vrr_policy", "raw"]),
            Some(Native::U32(7))
        ));
        assert!(policy.at(&["vrr_policy", "name"]).is_none());
    }

    #[test]
    fn capabilities_are_a_bit_field_with_each_bit_named() {
        // overscan, vrr and high_dynamic_range, and one bit this build has
        // no name for.
        let (member, sent) = fields_of(kde_output_device_v2::Event::Capabilities {
            flags: WEnum::Unknown(0x1 | 0x2 | 0x8 | 0x8_0000),
        });
        assert_eq!(member, "device.capabilities");
        assert!(matches!(
            sent.at(&["flags", "raw"]),
            Some(Native::U32(0x8_000b))
        ));
        let names: Vec<&str> = sent
            .at(&["flags", "names"])
            .and_then(Native::as_list)
            .unwrap()
            .iter()
            .filter_map(Native::as_str)
            .collect();
        assert_eq!(names, ["overscan", "vrr", "high_dynamic_range"]);
    }

    #[test]
    fn each_plain_event_keeps_the_protocols_name_and_its_value() {
        let cases: Vec<(kde_output_device_v2::Event, &str, &str)> = vec![
            (
                kde_output_device_v2::Event::Name {
                    name: "DP-1".to_owned(),
                },
                "device.name",
                "name",
            ),
            (
                kde_output_device_v2::Event::SerialNumber {
                    serialNumber: "SN0001".to_owned(),
                },
                "device.serial_number",
                "serial_number",
            ),
            (
                kde_output_device_v2::Event::EisaId {
                    eisaId: "EXD".to_owned(),
                },
                "device.eisa_id",
                "eisa_id",
            ),
            (
                kde_output_device_v2::Event::Uuid {
                    uuid: "5a0f".to_owned(),
                },
                "device.uuid",
                "uuid",
            ),
            (
                kde_output_device_v2::Event::Edid {
                    raw: "AP///w==".to_owned(),
                },
                "device.edid",
                "raw",
            ),
            (
                kde_output_device_v2::Event::IccProfilePath {
                    profile_path: String::new(),
                },
                "device.icc_profile_path",
                "profile_path",
            ),
        ];
        for (event, member, field) in cases {
            let (named, sent) = fields_of(event);
            assert_eq!(named, member);
            assert!(
                sent.get(field).and_then(Native::as_str).is_some(),
                "{member}"
            );
        }

        let (member, scale) = fields_of(kde_output_device_v2::Event::Scale { factor: 1.25 });
        assert_eq!(member, "device.scale");
        assert!(matches!(scale.get("factor"), Some(Native::F64(f)) if (*f - 1.25).abs() < 1e-9));
        let (member, enabled) = fields_of(kde_output_device_v2::Event::Enabled { enabled: 1 });
        assert_eq!(member, "device.enabled");
        assert!(matches!(enabled.get("enabled"), Some(Native::I32(1))));
        let (member, limits) = fields_of(kde_output_device_v2::Event::BrightnessOverrides {
            max_peak_brightness: -1,
            max_average_brightness: 400,
            min_brightness: -1,
        });
        assert_eq!(member, "device.brightness_overrides");
        assert!(matches!(
            limits.get("max_peak_brightness"),
            Some(Native::I32(-1))
        ));
        let (member, _) = fields_of(kde_output_device_v2::Event::Done);
        assert_eq!(member, "device.done");
    }

    #[test]
    fn a_device_event_is_a_record_against_the_outputs_global() {
        let (member, fields) = device_fields(kde_output_device_v2::Event::Name {
            name: "DP-1".to_owned(),
        })
        .unwrap();
        let record = device_record(member, 64, fields, 500);
        assert_eq!(record.mechanism_id, "kde-output-device");
        assert_eq!(record.finding_prefix, "output.kde_output_device");
        assert!(matches!(record.kind, Kind::Event));
        assert!(matches!(record.field("device"), Some(Native::U32(64))));
        let resource = record.resource.as_ref().unwrap();
        assert_eq!((resource.kind.as_str(), resource.id), ("output", 64));
        assert_eq!(record.instrument_arrival_ns, 500);
    }

    #[test]
    fn a_mode_event_names_its_mode_and_the_device_that_announced_it() {
        let (member, fields) = mode_fields(&kde_output_device_mode_v2::Event::Size {
            width: 2560,
            height: 1440,
        });
        let record = mode_record(member, 4_278_190_081, Some(64), fields, 600);
        assert_eq!(record.member, "mode.size");
        assert_eq!(
            record.field("mode").and_then(Native::as_u64),
            Some(4_278_190_081)
        );
        assert!(matches!(record.field("device"), Some(Native::U32(64))));
        assert!(matches!(record.field("width"), Some(Native::I32(2560))));
        assert_eq!(record.resource.as_ref().unwrap().id, 64);

        let (member, fields) =
            mode_fields(&kde_output_device_mode_v2::Event::Refresh { refresh: 59_951 });
        let orphan = mode_record(member, 7, None, fields, 700);
        assert_eq!(orphan.member, "mode.refresh");
        assert!(matches!(orphan.field("device"), Some(Native::Null)));
        assert!(orphan.resource.is_none());
        for (event, member) in [
            (
                kde_output_device_mode_v2::Event::Preferred,
                "mode.preferred",
            ),
            (kde_output_device_mode_v2::Event::Removed, "mode.removed"),
        ] {
            assert_eq!(mode_fields(&event).0, member);
        }
    }

    #[test]
    fn the_events_of_versions_12_to_26_keep_the_protocols_names() {
        use kde_output_device_v2::Event;
        let cases: Vec<(Event, &str, &str)> = vec![
            (
                Event::ReplicationSource {
                    source: "5a0f".to_owned(),
                },
                "device.replication_source",
                "source",
            ),
            (
                Event::DdcCiAllowed { allowed: 1 },
                "device.ddc_ci_allowed",
                "allowed",
            ),
            (
                Event::MaxBitsPerColor { max_bpc: 10 },
                "device.max_bits_per_color",
                "max_bpc",
            ),
            (
                Event::MaxBitsPerColorRange {
                    min_value: 6,
                    max_value: 12,
                },
                "device.max_bits_per_color_range",
                "max_value",
            ),
            (
                Event::AutomaticMaxBitsPerColorLimit { max_bpc_limit: 8 },
                "device.automatic_max_bits_per_color_limit",
                "max_bpc_limit",
            ),
            (
                Event::Sharpness { sharpness: 2500 },
                "device.sharpness",
                "sharpness",
            ),
            (
                Event::Priority { priority: 1 },
                "device.priority",
                "priority",
            ),
            (
                Event::AutoBrightness { enabled: 0 },
                "device.auto_brightness",
                "enabled",
            ),
            (
                Event::HdrIccProfilePath {
                    profile_path: String::new(),
                },
                "device.hdr_icc_profile_path",
                "profile_path",
            ),
            (Event::AbmLevel { level: 4 }, "device.abm_level", "level"),
        ];
        for (event, member, field) in cases {
            let (named, sent) = fields_of(event);
            assert_eq!(named, member);
            assert!(sent.get(field).is_some(), "{member}");
        }

        let (member, policy) = fields_of(Event::EdrPolicy {
            policy: WEnum::Unknown(1),
        });
        assert_eq!(member, "device.edr_policy");
        assert_eq!(
            policy.at(&["policy", "name"]).and_then(Native::as_str),
            Some("always")
        );
        let (member, source) = fields_of(Event::HdrColorProfileSource {
            source: WEnum::Unknown(2),
        });
        assert_eq!(member, "device.hdr_color_profile_source");
        assert_eq!(
            source.at(&["source", "name"]).and_then(Native::as_str),
            Some("EDID")
        );
        let (member, gone) = fields_of(Event::Removed);
        assert_eq!(member, "device.removed");
        assert!(matches!(gone, Native::Map(fields) if fields.is_empty()));

        // The capabilities of the later versions are named too.
        let (_, sent) = fields_of(Event::Capabilities {
            flags: WEnum::Unknown(0x100 | 0x2000 | 0x2_0000),
        });
        let names: Vec<&str> = sent
            .at(&["flags", "names"])
            .and_then(Native::as_list)
            .unwrap()
            .iter()
            .filter_map(Native::as_str)
            .collect();
        assert_eq!(names, ["built_in_color", "custom_modes", "disable"]);
    }

    #[test]
    fn a_modes_flags_and_timings_are_recorded_as_sent() {
        use kde_output_device_mode_v2::Event;
        let (member, fields) = mode_fields(&Event::Flags {
            flags: WEnum::Unknown(1),
        });
        let sent = Native::Map(fields);
        assert_eq!(member, "mode.flags");
        assert_eq!(
            sent.at(&["flags", "name"]).and_then(Native::as_str),
            Some("custom")
        );
        // Two flags at once is no entry of the enumeration, and has no name.
        let (_, fields) = mode_fields(&Event::Flags {
            flags: WEnum::Unknown(3),
        });
        let both = Native::Map(fields);
        assert!(matches!(both.at(&["flags", "raw"]), Some(Native::U32(3))));
        assert!(both.at(&["flags", "name"]).is_none());

        let (member, fields) = mode_fields(&Event::Cvt {
            dot_clock: 241_500,
            hdisplay: 2560,
            hsync_start: 2608,
            hsync_end: 2640,
            htotal: 2720,
            hskew: 0,
            vdisplay: 1440,
            vsync_start: 1443,
            vsync_end: 1448,
            vtotal: 1481,
            vscan: 0,
            flags: 9,
        });
        let timings = Native::Map(fields);
        assert_eq!(member, "mode.cvt");
        assert!(matches!(
            timings.get("dot_clock"),
            Some(Native::U32(241_500))
        ));
        assert!(matches!(timings.get("vtotal"), Some(Native::U32(1481))));
        assert!(matches!(timings.get("flags"), Some(Native::U32(9))));
    }

    #[test]
    fn a_device_the_registry_hands_out_is_a_record_of_its_own() {
        let record = announced_record(4_278_190_080, 900);
        assert_eq!(record.member, "registry.output");
        assert!(matches!(record.kind, Kind::Event));
        assert!(matches!(
            record.field("device"),
            Some(Native::U32(4_278_190_080))
        ));
        let resource = record.resource.as_ref().unwrap();
        assert_eq!(resource.kind, "output");
        assert_eq!(resource.id, 4_278_190_080);
        assert!(matches!(resource.phase, Phase::Created));
        // Its events then carry the same number.
        let (member, fields) = device_fields(kde_output_device_v2::Event::Name {
            name: "Virtual-1".to_owned(),
        })
        .unwrap();
        let named = device_record(member, 4_278_190_080, fields, 950);
        assert_eq!(
            named.field("device").and_then(Native::as_u64),
            record.field("device").and_then(Native::as_u64)
        );
    }

    #[test]
    fn the_output_order_is_recorded_name_by_name() {
        let (member, fields) = order_fields(kde_output_order_v1::Event::Output {
            output_name: "DP-1".to_owned(),
        })
        .unwrap();
        let record = plain_record(member, fields, 300);
        assert_eq!(record.member, "order.output");
        assert_eq!(
            record.field("output_name").and_then(Native::as_str),
            Some("DP-1")
        );
        assert!(record.resource.is_none());
        assert_eq!(
            order_fields(kde_output_order_v1::Event::Done).unwrap().0,
            "order.done"
        );
    }

    #[test]
    fn each_bind_names_its_interface_and_both_versions() {
        // What KWin advertised on Plasma 6.8.2: The registry, at the version
        // this build describes.
        let registry = bound_record(REGISTRY, 32, 26, DESCRIBED_VERSION, 100);
        assert_eq!(registry.member, "global_bound");
        assert_eq!(
            registry.field("interface").and_then(Native::as_str),
            Some("kde_output_device_registry_v2")
        );
        assert!(matches!(registry.field("version"), Some(Native::U32(26))));
        assert!(matches!(registry.field("global"), Some(Native::U32(32))));
        assert!(registry.field("later_events").is_none());

        // What it advertised on Plasma 6.5.6: One device global at 16.
        let device = bound_record(DEVICE, 64, 16, DESCRIBED_VERSION, 100);
        assert_eq!(
            device.field("interface").and_then(Native::as_str),
            Some("kde_output_device_v2")
        );
        assert!(matches!(device.field("version"), Some(Native::U32(16))));
        assert!(device.field("later_events").is_none());

        let order = bound_record(ORDER, 66, 1, ORDER_VERSION, 100);
        assert!(matches!(order.field("version"), Some(Native::U32(1))));
    }

    #[test]
    fn a_later_version_than_this_build_describes_is_bound_lower_and_said() {
        let record = bound_record(REGISTRY, 32, 31, DESCRIBED_VERSION, 100);
        assert!(matches!(record.field("version"), Some(Native::U32(26))));
        assert!(matches!(
            record.field("advertised_version"),
            Some(Native::U32(31))
        ));
        let why = record
            .field("later_events")
            .and_then(Native::why_not_read)
            .expect("the events of later versions are not read, with why");
        assert!(
            why.contains("advertises version 31 of kde_output_device_registry_v2"),
            "{why}"
        );
        assert!(
            why.contains("description of the protocol is version 26"),
            "{why}"
        );
    }

    #[test]
    fn a_registry_older_than_it_may_be_bound_at_is_recorded_and_not_bound() {
        let record = registry_not_bound_record(32, 20, 100);
        assert_eq!(record.member, "global_not_bound");
        assert!(matches!(
            record.field("advertised_version"),
            Some(Native::U32(20))
        ));
        let why = record
            .field("bound")
            .and_then(Native::why_not_read)
            .unwrap();
        assert!(why.contains("below version 21"), "{why}");
    }

    /// The names of the requests a protocol definition holds.
    fn requests_of(definition: &str) -> Vec<&str> {
        definition
            .split("<request name=\"")
            .skip(1)
            .filter_map(|rest| rest.split('"').next())
            .collect()
    }

    fn interfaces_of(definition: &str) -> Vec<&str> {
        definition
            .split("<interface name=\"")
            .skip(1)
            .filter_map(|rest| rest.split('"').next())
            .collect()
    }

    #[test]
    fn the_dissector_declares_no_gate_and_sends_no_request() {
        let descriptor = dissector(Duration::ZERO, Arc::default())
            .descriptor()
            .clone();
        assert_eq!(descriptor.mechanism_id, "kde-output-device");
        assert_eq!(descriptor.function, "outputs");
        assert_eq!(descriptor.observability, "polled");
        let gates = descriptor.gates;
        assert!(!gates.side_effects && !gates.needs_privilege && !gates.permission_dialog);

        // The definition this build generates its types from holds the three
        // interfaces that describe outputs and none that changes one.
        let definition = include_str!("../../../protocols/kde-output-device-v2.xml");
        assert_eq!(
            interfaces_of(definition),
            [
                "kde_output_device_registry_v2",
                "kde_output_device_v2",
                "kde_output_device_mode_v2"
            ]
        );
        // Its requests only end a client's own objects. None is sent here,
        // and neither is the one request of the output order.
        let mut requests = requests_of(definition);
        assert_eq!(requests, ["stop", "release", "release"]);
        requests.push("destroy");

        for (file, source) in [
            ("kde_output_device.rs", include_str!("kde_output_device.rs")),
            (
                "kde_output_device_protocol.rs",
                include_str!("kde_output_device_protocol.rs"),
            ),
        ] {
            let code = source
                .lines()
                .filter(|line| !line.trim_start().starts_with("//"))
                .collect::<Vec<_>>()
                .join("\n")
                .to_ascii_lowercase();
            for request in &requests {
                let call = [".", request, "("].concat();
                assert!(!code.contains(&call), "{file} sends `{request}`");
            }
            // The interfaces that change outputs are another protocol: The
            // global, the object a change is built in, and its requests.
            // Nothing of them is named, by interface or by word.
            for word in [
                ["manage", "ment"].concat(),
                ["configur", "ation"].concat(),
                ["mode", "_list"].concat(),
                ["create", "_configur"].concat(),
                [".app", "ly("].concat(),
            ] {
                assert!(!code.contains(&word), "{file} names `{word}`");
            }
        }
    }
}
