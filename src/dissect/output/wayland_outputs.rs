//! The outputs as every Wayland client is told of them: `wl_output`, and
//! `xdg-output` where the compositor offers it.
//!
//! This is the read layer every desktop has. `wl_output` gives each output's
//! geometry, its modes, its integer scale and, from version 4, its name;
//! `zxdg_output_v1` adds the position and size in the compositor's logical
//! coordinates, which is what a program needs once the scale is not a whole
//! number. The dissector binds every output, asks for the `xdg_output` of
//! each, and records each event as sent, against the registry's name for the
//! output's global.
//!
//! With a duration it goes on recording, so that a change made meanwhile (a
//! mode set by `dsido output set`, a monitor plugged in) is in the capture
//! with the time each event arrived.

use std::sync::Arc;
use std::time::{Duration, Instant};

use wayland_client::globals::GlobalListContents;
use wayland_client::protocol::wl_output::{self, WlOutput};
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::xdg::xdg_output::zv1::client::zxdg_output_manager_v1::ZxdgOutputManagerV1;
use wayland_protocols::xdg::xdg_output::zv1::client::zxdg_output_v1::{self, ZxdgOutputV1};

use crate::capture::Gates;
use crate::cli::RequestedWindow;
use crate::dissector::{Descriptor, Dissector, FellShort};
use crate::record::{Kind, Native, Phase, Record, Resource};
use crate::timing;
use crate::transport::{Fault, wayland};

pub(crate) const MECHANISM: (&str, &str) = ("wayland-outputs", "output.wayland");

/// `wl_output.subpixel`, by the protocol's names.
const SUBPIXEL: [(u32, &str); 6] = [
    (0, "unknown"),
    (1, "none"),
    (2, "horizontal_rgb"),
    (3, "horizontal_bgr"),
    (4, "vertical_rgb"),
    (5, "vertical_bgr"),
];

/// `wl_output.transform`, by the protocol's names.
pub(crate) const TRANSFORM: [(u32, &str); 8] = [
    (0, "normal"),
    (1, "90"),
    (2, "180"),
    (3, "270"),
    (4, "flipped"),
    (5, "flipped_90"),
    (6, "flipped_180"),
    (7, "flipped_270"),
];

/// `wl_output.mode` flags.
const MODE_FLAGS: [(u32, &str); 2] = [(1, "current"), (2, "preferred")];

/// A number the protocol defines as one of an enumeration: As sent, and the
/// protocol's name for it when it has one.
fn enumerated(raw: u32, table: &[(u32, &str)]) -> Native {
    let mut fields = vec![("raw".to_owned(), Native::U32(raw))];
    if let Some((_, name)) = table.iter().find(|(value, _)| *value == raw) {
        fields.push(("name".to_owned(), Native::Str((*name).to_owned())));
    }
    Native::Map(fields)
}

fn raw_of<T: Into<u32>>(value: WEnum<T>) -> u32 {
    match value {
        WEnum::Value(known) => known.into(),
        WEnum::Unknown(raw) => raw,
    }
}

/// One event of one output, as a record against the output's global.
fn output_record(
    member: &str,
    global: u32,
    fields: Vec<(String, Native)>,
    arrival_ns: u64,
) -> Record {
    let mut record = Record::observed_at(
        MECHANISM,
        member,
        Kind::Event,
        Native::Map(fields),
        arrival_ns,
    );
    record.resource = Some(Resource {
        kind: "output".to_owned(),
        id: u64::from(global),
        phase: Phase::Updated,
    });
    record
}

/// A `wl_output` event as its member name and fields. Nothing for an event
/// this version of the instrument does not know.
fn wl_output_fields(event: wl_output::Event) -> Option<(&'static str, Vec<(String, Native)>)> {
    let int = |value: i32| Native::I32(value);
    Some(match event {
        wl_output::Event::Geometry {
            x,
            y,
            physical_width,
            physical_height,
            subpixel,
            make,
            model,
            transform,
        } => (
            "wl_output.geometry",
            vec![
                ("x".to_owned(), int(x)),
                ("y".to_owned(), int(y)),
                ("physical_width".to_owned(), int(physical_width)),
                ("physical_height".to_owned(), int(physical_height)),
                (
                    "subpixel".to_owned(),
                    enumerated(raw_of(subpixel), &SUBPIXEL),
                ),
                ("make".to_owned(), Native::Str(make)),
                ("model".to_owned(), Native::Str(model)),
                (
                    "transform".to_owned(),
                    enumerated(raw_of(transform), &TRANSFORM),
                ),
            ],
        ),
        wl_output::Event::Mode {
            flags,
            width,
            height,
            refresh,
        } => (
            "wl_output.mode",
            vec![
                (
                    "flags".to_owned(),
                    Native::bitmask(
                        match flags {
                            WEnum::Value(known) => known.bits(),
                            WEnum::Unknown(raw) => raw,
                        },
                        &MODE_FLAGS,
                    ),
                ),
                ("width".to_owned(), int(width)),
                ("height".to_owned(), int(height)),
                // In millihertz, as the protocol sends it.
                ("refresh".to_owned(), int(refresh)),
            ],
        ),
        wl_output::Event::Scale { factor } => {
            ("wl_output.scale", vec![("factor".to_owned(), int(factor))])
        }
        wl_output::Event::Name { name } => (
            "wl_output.name",
            vec![("name".to_owned(), Native::Str(name))],
        ),
        wl_output::Event::Description { description } => (
            "wl_output.description",
            vec![("description".to_owned(), Native::Str(description))],
        ),
        wl_output::Event::Done => ("wl_output.done", Vec::new()),
        _ => return None,
    })
}

/// A `zxdg_output_v1` event as its member name and fields.
fn xdg_output_fields(
    event: zxdg_output_v1::Event,
) -> Option<(&'static str, Vec<(String, Native)>)> {
    Some(match event {
        zxdg_output_v1::Event::LogicalPosition { x, y } => (
            "xdg_output.logical_position",
            vec![
                ("x".to_owned(), Native::I32(x)),
                ("y".to_owned(), Native::I32(y)),
            ],
        ),
        zxdg_output_v1::Event::LogicalSize { width, height } => (
            "xdg_output.logical_size",
            vec![
                ("width".to_owned(), Native::I32(width)),
                ("height".to_owned(), Native::I32(height)),
            ],
        ),
        zxdg_output_v1::Event::Name { name } => (
            "xdg_output.name",
            vec![("name".to_owned(), Native::Str(name))],
        ),
        zxdg_output_v1::Event::Description { description } => (
            "xdg_output.description",
            vec![("description".to_owned(), Native::Str(description))],
        ),
        zxdg_output_v1::Event::Done => ("xdg_output.done", Vec::new()),
        _ => return None,
    })
}

struct Outputs {
    records: Vec<Record>,
}

impl Dispatch<WlOutput, u32> for Outputs {
    fn event(
        state: &mut Self,
        _proxy: &WlOutput,
        event: wl_output::Event,
        global: &u32,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let arrival_ns = timing::monotonic_now_ns();
        if let Some((member, fields)) = wl_output_fields(event) {
            state
                .records
                .push(output_record(member, *global, fields, arrival_ns));
        }
    }
}

impl Dispatch<ZxdgOutputV1, u32> for Outputs {
    fn event(
        state: &mut Self,
        _proxy: &ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        global: &u32,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let arrival_ns = timing::monotonic_now_ns();
        if let Some((member, fields)) = xdg_output_fields(event) {
            state
                .records
                .push(output_record(member, *global, fields, arrival_ns));
        }
    }
}

delegate_noop!(Outputs: ignore ZxdgOutputManagerV1);

impl Dispatch<WlRegistry, GlobalListContents> for Outputs {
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

/// What the instrument bound, as a record: The interface and the version it
/// was bound at.
fn bound_record(interface: &str, version: u32, global: Option<u32>, arrival_ns: u64) -> Record {
    let mut fields = vec![
        ("interface".to_owned(), Native::Str(interface.to_owned())),
        ("version".to_owned(), Native::U32(version)),
    ];
    if let Some(global) = global {
        fields.push(("global".to_owned(), Native::U32(global)));
    }
    Record::observed_at(
        MECHANISM,
        "global_bound",
        Kind::Snapshot,
        Native::Map(fields),
        arrival_ns,
    )
}

/// What each of the two round trips that read the first state is for.
const FIRST_ROUND_TRIPS: [&str; 2] = [
    "the state of each output",
    "the xdg_output events of each output",
];

/// Bind every output, ask for each one's `xdg_output`, and record the events
/// that follow, for as long as `duration` says after the first state is in.
///
/// This blocks on the display socket. Call it from a blocking task.
fn read_outputs(duration: Duration, window: &RequestedWindow) -> Result<Vec<Record>, FellShort> {
    let mut display = wayland::connect::<Outputs>()?;
    let qh = display.handle();
    let mut state = Outputs {
        records: Vec::new(),
    };
    let xdg: Option<ZxdgOutputManagerV1> = display.bind(1..=3, ()).ok();
    if let Some(manager) = &xdg {
        state.records.push(bound_record(
            "zxdg_output_manager_v1",
            wayland_client::Proxy::version(manager),
            None,
            timing::monotonic_now_ns(),
        ));
    }
    let mut bound = Vec::new();
    for global in display.advertised() {
        if global.interface != "wl_output" {
            continue;
        }
        let version = global.version.min(4);
        let output: WlOutput =
            display
                .globals
                .registry()
                .bind(global.name, version, &qh, global.name);
        state.records.push(bound_record(
            "wl_output",
            version,
            Some(global.name),
            timing::monotonic_now_ns(),
        ));
        let logical = xdg
            .as_ref()
            .map(|manager| manager.get_xdg_output(&output, &qh, global.name));
        bound.push((output, logical));
    }
    if bound.is_empty() {
        return Err(Fault::not_available("the compositor advertises no wl_output").into());
    }
    // The first round trip brings each output's state; the second the
    // `xdg_output` events of objects made after the first was sent.
    for purpose in FIRST_ROUND_TRIPS {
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

struct WaylandOutputsDissector {
    descriptor: Descriptor,
    duration: Duration,
    window: Arc<RequestedWindow>,
}

#[async_trait::async_trait(?Send)]
impl Dissector for WaylandOutputsDissector {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        let (duration, window) = (self.duration, Arc::clone(&self.window));
        tokio::task::spawn_blocking(move || read_outputs(duration, &window))
            .await
            .map_err(|e| Fault::failed(format!("the output task did not finish: {e}")))?
    }
}

/// The dissector of `wl_output` and `xdg-output`. With a zero duration it
/// reads the present state and returns.
pub(crate) fn dissector(duration: Duration, window: Arc<RequestedWindow>) -> Box<dyn Dissector> {
    Box::new(WaylandOutputsDissector {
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

    #[test]
    fn a_mode_is_recorded_as_sent_with_its_flags_named() {
        let (member, fields) = wl_output_fields(wl_output::Event::Mode {
            flags: WEnum::Value(wl_output::Mode::Current | wl_output::Mode::Preferred),
            width: 2560,
            height: 1440,
            refresh: 59_951,
        })
        .unwrap();
        assert_eq!(member, "wl_output.mode");
        let record = output_record(member, 42, fields, 900);
        assert_eq!(record.mechanism_id, "wayland-outputs");
        assert_eq!(record.field("width").and_then(Native::as_u64), Some(2560));
        // Millihertz, as the protocol sends it.
        assert_eq!(
            record.field("refresh").and_then(Native::as_u64),
            Some(59_951)
        );
        assert_eq!(
            record.payload.at(&["flags", "names"]).unwrap().to_text(),
            "[current, preferred]"
        );
        let resource = record.resource.as_ref().unwrap();
        assert_eq!((resource.kind.as_str(), resource.id), ("output", 42));
        assert_eq!(record.instrument_arrival_ns, 900);
    }

    #[test]
    fn the_geometry_names_what_the_protocol_names_and_keeps_the_numbers() {
        let (member, fields) = wl_output_fields(wl_output::Event::Geometry {
            x: 1920,
            y: 0,
            physical_width: 600,
            physical_height: 340,
            subpixel: WEnum::Unknown(9),
            make: "Maker".to_owned(),
            model: "Model".to_owned(),
            transform: WEnum::Value(wl_output::Transform::_90),
        })
        .unwrap();
        assert_eq!(member, "wl_output.geometry");
        let payload = Native::Map(fields);
        assert_eq!(
            payload.at(&["transform", "name"]).and_then(Native::as_str),
            Some("90")
        );
        // A subpixel order the protocol does not name is kept as its number.
        assert_eq!(
            payload.at(&["subpixel", "raw"]).and_then(Native::as_u64),
            Some(9)
        );
        assert!(payload.at(&["subpixel", "name"]).is_none());
        assert!(matches!(payload.get("x"), Some(Native::I32(1920))));
    }

    #[test]
    fn the_logical_size_is_its_own_record_beside_the_mode() {
        let (member, fields) = xdg_output_fields(zxdg_output_v1::Event::LogicalSize {
            width: 1707,
            height: 960,
        })
        .unwrap();
        assert_eq!(member, "xdg_output.logical_size");
        assert!(matches!(
            Native::Map(fields).get("width"),
            Some(Native::I32(1707))
        ));
        let (member, _) = xdg_output_fields(zxdg_output_v1::Event::Done).unwrap();
        assert_eq!(member, "xdg_output.done");
        let (member, fields) = wl_output_fields(wl_output::Event::Scale { factor: 2 }).unwrap();
        assert_eq!(member, "wl_output.scale");
        assert!(matches!(
            Native::Map(fields).get("factor"),
            Some(Native::I32(2))
        ));
    }

    #[test]
    fn the_dissector_only_reads_and_says_whether_it_watches() {
        let once = dissector(Duration::ZERO, Arc::default());
        assert_eq!(once.descriptor().gates, Gates::NONE);
        assert_eq!(once.descriptor().observability, "polled");
        assert_eq!(once.descriptor().function, "outputs");
        let watching = dissector(Duration::from_secs(5), Arc::default());
        assert_eq!(watching.descriptor().observability, "passive-evented");
        let bound = bound_record("wl_output", 4, Some(33), 1);
        assert_eq!(bound.field("global").and_then(Native::as_u64), Some(33));
    }
}
