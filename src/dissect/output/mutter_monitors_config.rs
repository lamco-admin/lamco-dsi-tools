//! `org.gnome.Mutter.DisplayConfig`: Changing a monitor on GNOME, and putting
//! it back.
//!
//! Mutter keeps the display configuration on the session bus. A client reads
//! it with `GetCurrentState`, which answers with a serial, the monitors with
//! their modes, and the logical monitors they are arranged as. It changes it
//! with `ApplyMonitorsConfig`, which takes that serial, a method and the
//! whole arrangement of logical monitors, each naming its monitors by
//! connector and their modes by Mutter's mode identifier. The method says
//! what is to be done with the arrangement: 0 verifies it and changes
//! nothing, 1 applies it for now, and 2 applies it and writes it to the
//! user's monitor configuration. Mutter announces every change of the
//! configuration with the signal `MonitorsChanged`, which carries nothing.
//!
//! This is the driver of `dsido output set` on GNOME, with the contract the
//! wlroots route has. The state is read and kept. The change is first sent
//! with the method `verify`, and nothing is applied that Mutter has not
//! answered that with a plain return. It is then applied with the method
//! `temporary`, held with every `MonitorsChanged` recorded, and the
//! arrangement that was read first is applied again, whatever happened in
//! between. The method `persistent` is used only when the command line asks
//! for it, and then for the apply and the restore both, so that what is
//! written to disk in the end is what was there.
//!
//! Nothing about the interface is taken from memory. The two method
//! signatures are those of Mutter's own interface file,
//! `data/dbus-interfaces/org.gnome.Mutter.DisplayConfig.xml`, fetched on
//! 2026-11-28 from
//! <https://gitlab.gnome.org/GNOME/mutter/-/raw/55982815dc228fe3a885b5cecc8b3a27bea82b79/data/dbus-interfaces/org.gnome.Mutter.DisplayConfig.xml>,
//! which is commit `55982815dc228fe3a885b5cecc8b3a27bea82b79` of Mutter's
//! `main` (2026-11-12), the last to change the file. The same two signatures
//! are in the file at the tags `48.7` and `51.0`. Before anything is sent,
//! the driver reads the description the running service gives of itself and
//! holds the two signatures in it against these; where they differ nothing
//! is applied (`docs/reference/display-configuration.md` has the detail).
//!
//! A bus name with no owner is not called and nothing is started: A session
//! that Mutter does not serve has no such name, and the answer is that the
//! route is not there.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt;
use zbus::Variant;

use super::display_config::{self, StateCall};
use super::wlr_output_management::{
    AnswerWait, Head, Mode, Purpose, SetPlan, Settings, Unanswered, settings_of,
};
use crate::capture::Gates;
use crate::cli::RequestedWindow;
use crate::dissect::session::remote_desktop_interface::parse_introspection;
use crate::dissector::{Descriptor, Dissector, FellShort};
use crate::fault::BusError;
use crate::record::{Correlation, Initiative, Kind, Native, Record};
use crate::timing::{self, ClockSource, Stamp};
use crate::transport::Fault;
use crate::transport::dbus::{self, Bus, Interface};

/// The driver's mechanism.
pub(crate) const SET: (&str, &str) = (
    "set-mutter-display-config",
    "output.set_mutter_display_config",
);

const AT: Interface<'static> = display_config::MUTTER.at;

/// Where the signatures below were read, for the records that hold them.
pub(crate) const INTERFACE_SOURCE: &str = "data/dbus-interfaces/org.gnome.Mutter.DisplayConfig.xml \
                                           of GNOME's mutter, commit \
                                           55982815dc228fe3a885b5cecc8b3a27bea82b79 (2026-11-12), \
                                           fetched 2026-11-28";

/// The values `GetCurrentState` answers with, as that file declares them.
pub(crate) const GET_CURRENT_STATE_OUT: &str =
    "ua((ssss)a(siiddada{sv})a{sv})a(iiduba(ssss)a{sv})a{sv}";

/// The arguments `ApplyMonitorsConfig` takes, as that file declares them.
pub(crate) const APPLY_MONITORS_CONFIG_IN: &str = "uua(iiduba(ssa{sv}))a{sv}";

const GET_CURRENT_STATE: &str = "GetCurrentState";
const APPLY_MONITORS_CONFIG: &str = "ApplyMonitorsConfig";
const MONITORS_CHANGED: &str = "MonitorsChanged";

/// The methods of `ApplyMonitorsConfig`, by the interface file's names.
const METHODS: [(u32, &str); 3] = [(0, "verify"), (1, "temporary"), (2, "persistent")];
const VERIFY: u32 = 0;
const TEMPORARY: u32 = 1;
const PERSISTENT: u32 = 2;

/// How long a `MonitorsChanged` is waited for after a configuration was
/// answered, before the state is read again. The signal can follow the
/// method's return, and the state is read whether or not it came.
const CHANGE_WAIT: Duration = Duration::from_secs(2);

/// How far apart two scales may be and still be the same scale. Mutter's
/// scales are single-precision numbers sent as doubles.
const SCALE_TOLERANCE: f64 = 1e-4;

/// How near a scale that was asked for has to be to one the mode supports to
/// be taken for it: A person writes 1.5 for 1.5094339847564697.
const SCALE_NEAR: f64 = 0.02;

// ── The state, as `GetCurrentState` answers it ──────────────────────────────

/// One mode of a monitor.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MonitorMode {
    /// Mutter's identifier for the mode, which a configuration names it by.
    pub id: String,
    pub width: i32,
    pub height: i32,
    /// In hertz, as Mutter sends it.
    pub refresh: f64,
    pub supported_scales: Vec<f64>,
    pub is_current: bool,
    pub is_preferred: bool,
}

/// One monitor.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Monitor {
    pub connector: String,
    pub modes: Vec<MonitorMode>,
    /// The monitor's `is-underscanning` property. Absent when the monitor
    /// does not support underscanning.
    pub underscanning: Option<bool>,
    /// The monitor's `color-mode` property, when it has one.
    pub color_mode: Option<u32>,
    pub for_lease: bool,
}

/// One logical monitor: A place in the layout that one or more monitors
/// show.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LogicalMonitor {
    pub x: i32,
    pub y: i32,
    pub scale: f64,
    pub transform: u32,
    pub primary: bool,
    /// The connectors of the monitors that show it.
    pub connectors: Vec<String>,
}

/// The whole answer of `GetCurrentState`, as far as a configuration needs
/// it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MonitorsState {
    pub serial: u32,
    pub monitors: Vec<Monitor>,
    pub logical: Vec<LogicalMonitor>,
    /// The `layout-mode` property. Absent when Mutter sent none.
    pub layout_mode: Option<u32>,
    pub supports_changing_layout_mode: bool,
}

fn list<'a>(value: Option<&'a Native>, what: &str) -> Result<&'a [Native], String> {
    value
        .and_then(Native::as_list)
        .ok_or_else(|| format!("{what} is not a list"))
}

fn string(value: Option<&Native>, what: &str) -> Result<String, String> {
    value
        .and_then(Native::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("{what} is not a string"))
}

fn int(value: Option<&Native>, what: &str) -> Result<i32, String> {
    match value {
        Some(Native::I32(v)) => Ok(*v),
        _ => Err(format!("{what} is not a 32-bit integer")),
    }
}

fn unsigned(value: Option<&Native>, what: &str) -> Result<u32, String> {
    match value {
        Some(Native::U32(v)) => Ok(*v),
        _ => Err(format!("{what} is not an unsigned 32-bit integer")),
    }
}

fn double(value: Option<&Native>, what: &str) -> Result<f64, String> {
    match value {
        Some(Native::F64(v)) => Ok(*v),
        _ => Err(format!("{what} is not a double")),
    }
}

fn boolean(value: Option<&Native>, what: &str) -> Result<bool, String> {
    match value {
        Some(Native::Bool(v)) => Ok(*v),
        _ => Err(format!("{what} is not a boolean")),
    }
}

/// A property of a dictionary that is a boolean when it is there.
fn flag(properties: Option<&Native>, key: &str) -> Option<bool> {
    match properties?.get(key)? {
        Native::Bool(v) => Some(*v),
        _ => None,
    }
}

fn read_mode(value: &Native) -> Result<MonitorMode, String> {
    let fields = list(Some(value), "a mode")?;
    let scales = list(fields.get(5), "a mode's supported scales")?
        .iter()
        .map(|scale| double(Some(scale), "a supported scale"))
        .collect::<Result<Vec<f64>, String>>()?;
    Ok(MonitorMode {
        id: string(fields.first(), "a mode's id")?,
        width: int(fields.get(1), "a mode's width")?,
        height: int(fields.get(2), "a mode's height")?,
        refresh: double(fields.get(3), "a mode's refresh rate")?,
        supported_scales: scales,
        is_current: flag(fields.get(6), "is-current").unwrap_or(false),
        is_preferred: flag(fields.get(6), "is-preferred").unwrap_or(false),
    })
}

fn read_monitor(value: &Native) -> Result<Monitor, String> {
    let fields = list(Some(value), "a monitor")?;
    let named = list(fields.first(), "a monitor's names")?;
    let properties = fields.get(2);
    Ok(Monitor {
        connector: string(named.first(), "a monitor's connector")?,
        modes: list(fields.get(1), "a monitor's modes")?
            .iter()
            .map(read_mode)
            .collect::<Result<Vec<MonitorMode>, String>>()?,
        underscanning: flag(properties, "is-underscanning"),
        color_mode: match properties.and_then(|p| p.get("color-mode")) {
            Some(Native::U32(mode)) => Some(*mode),
            _ => None,
        },
        for_lease: flag(properties, "is-for-lease").unwrap_or(false),
    })
}

fn read_logical(value: &Native) -> Result<LogicalMonitor, String> {
    let fields = list(Some(value), "a logical monitor")?;
    let connectors = list(fields.get(5), "a logical monitor's monitors")?
        .iter()
        .map(|monitor| {
            string(
                list(Some(monitor), "a logical monitor's monitor")?.first(),
                "a logical monitor's connector",
            )
        })
        .collect::<Result<Vec<String>, String>>()?;
    Ok(LogicalMonitor {
        x: int(fields.first(), "a logical monitor's x")?,
        y: int(fields.get(1), "a logical monitor's y")?,
        scale: double(fields.get(2), "a logical monitor's scale")?,
        transform: unsigned(fields.get(3), "a logical monitor's transform")?,
        primary: boolean(fields.get(4), "a logical monitor's primary flag")?,
        connectors,
    })
}

/// Read the answer of `GetCurrentState` from its record's payload, value by
/// value at the place the interface file gives each. A value that is not of
/// the type the file declares ends the reading with what was wrong: An
/// answer of another shape is not guessed at, and nothing is built on one.
pub(crate) fn read_state(payload: &Native) -> Result<MonitorsState, String> {
    let properties = payload.get("properties");
    Ok(MonitorsState {
        serial: unsigned(payload.get("serial"), "the serial")?,
        monitors: list(payload.get("monitors"), "the monitors")?
            .iter()
            .map(read_monitor)
            .collect::<Result<Vec<Monitor>, String>>()?,
        logical: list(payload.get("logical_monitors"), "the logical monitors")?
            .iter()
            .map(read_logical)
            .collect::<Result<Vec<LogicalMonitor>, String>>()?,
        layout_mode: match properties.and_then(|p| p.get("layout-mode")) {
            Some(Native::U32(mode)) => Some(*mode),
            _ => None,
        },
        supports_changing_layout_mode: flag(properties, "supports-changing-layout-mode")
            .unwrap_or(false),
    })
}

impl MonitorsState {
    fn logical_of(&self, connector: &str) -> Option<&LogicalMonitor> {
        self.logical
            .iter()
            .find(|logical| logical.connectors.iter().any(|known| known == connector))
    }

    /// A monitor as the head the plan is read against: Its place in the
    /// list as its number, its connector as its name, and each mode by its
    /// place among the monitor's modes, with the rate in millihertz. A
    /// monitor no logical monitor shows is not enabled.
    pub(crate) fn head_of(&self, place: usize) -> Option<Head> {
        let monitor = self.monitors.get(place)?;
        let logical = self.logical_of(&monitor.connector);
        Some(Head {
            id: place as u64,
            name: Some(monitor.connector.clone()),
            enabled: Some(logical.is_some()),
            modes: monitor
                .modes
                .iter()
                .enumerate()
                .map(|(index, mode)| Mode {
                    id: index as u64,
                    width: mode.width,
                    height: mode.height,
                    refresh: (mode.refresh * 1000.0).round() as i32,
                    preferred: mode.is_preferred,
                })
                .collect(),
            current_mode: monitor
                .modes
                .iter()
                .position(|mode| mode.is_current)
                .map(|index| index as u64),
            position: logical.map(|logical| (logical.x, logical.y)),
            transform: logical.map(|logical| logical.transform),
            scale: logical.map(|logical| logical.scale),
            finished: false,
        })
    }

    /// The place of the monitor a plan names, or of the first that a logical
    /// monitor shows.
    fn place_of(&self, output: Option<&str>) -> Result<usize, Fault> {
        let shown = |monitor: &Monitor| self.logical_of(&monitor.connector).is_some();
        let found = match output {
            Some(name) => self
                .monitors
                .iter()
                .position(|monitor| monitor.connector == name),
            None => self.monitors.iter().position(shown),
        };
        found.ok_or_else(|| {
            let connectors: Vec<&str> = self
                .monitors
                .iter()
                .map(|monitor| monitor.connector.as_str())
                .collect();
            Fault::not_available(match output {
                Some(name) => format!(
                    "no monitor is on the connector `{name}`. Mutter's monitors: {}",
                    if connectors.is_empty() {
                        "none".to_owned()
                    } else {
                        connectors.join(", ")
                    }
                ),
                None => "Mutter shows no monitor in a logical monitor".to_owned(),
            })
        })
    }
}

// ── A configuration, as `ApplyMonitorsConfig` takes it ──────────────────────

/// One monitor of a logical monitor, with the mode it is to show.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MonitorAssigned {
    pub connector: String,
    pub mode_id: String,
    /// Sent as the property `underscanning`, only for a monitor that says it
    /// supports it.
    pub underscanning: Option<bool>,
    /// Sent as the property `color-mode`, only for a monitor that has one.
    pub color_mode: Option<u32>,
}

/// One logical monitor of a configuration.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LogicalAssigned {
    pub x: i32,
    pub y: i32,
    pub scale: f64,
    pub transform: u32,
    pub primary: bool,
    pub monitors: Vec<MonitorAssigned>,
}

/// The whole arrangement `ApplyMonitorsConfig` takes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Arrangement {
    pub logical: Vec<LogicalAssigned>,
    /// Sent as the property `layout-mode`, which the interface file allows
    /// only where the state says the layout mode can be changed.
    pub layout_mode: Option<u32>,
}

/// The arrangement a state is in: What applying it again would set. Every
/// monitor a logical monitor shows needs a current mode, since a
/// configuration names one for each.
pub(crate) fn arrangement_of(state: &MonitorsState) -> Result<Arrangement, Fault> {
    if let Some(leased) = state.monitors.iter().find(|monitor| monitor.for_lease) {
        // A monitor offered for lease is named in a property of its own,
        // `monitors-for-lease`, and one a configuration leaves out is no
        // longer offered. This build does not write that list.
        return Err(Fault::not_available(format!(
            "the monitor on {} is offered for lease, and a configuration that does not name it \
             as that would withdraw it. This command does not change outputs on a session that \
             leases one",
            leased.connector
        )));
    }
    let mut logical = Vec::with_capacity(state.logical.len());
    for shown in &state.logical {
        let mut monitors = Vec::with_capacity(shown.connectors.len());
        for connector in &shown.connectors {
            let monitor = state
                .monitors
                .iter()
                .find(|monitor| &monitor.connector == connector)
                .ok_or_else(|| {
                    Fault::failed(format!(
                        "a logical monitor names the connector {connector}, and the monitors \
                         hold none of that name"
                    ))
                })?;
            let current = monitor
                .modes
                .iter()
                .find(|mode| mode.is_current)
                .ok_or_else(|| {
                    Fault::failed(format!(
                        "the monitor on {connector} is shown and has no mode marked current, so \
                         its state cannot be written as a configuration"
                    ))
                })?;
            monitors.push(MonitorAssigned {
                connector: connector.clone(),
                mode_id: current.id.clone(),
                underscanning: monitor.underscanning,
                color_mode: monitor.color_mode,
            });
        }
        logical.push(LogicalAssigned {
            x: shown.x,
            y: shown.y,
            scale: shown.scale,
            transform: shown.transform,
            primary: shown.primary,
            monitors,
        });
    }
    Ok(Arrangement {
        logical,
        layout_mode: state
            .layout_mode
            .filter(|_| state.supports_changing_layout_mode),
    })
}

/// The scale a mode supports that is the one asked for: The nearest of its
/// supported scales, when one is near enough.
fn supported_scale(mode: &MonitorMode, asked: f64) -> Result<f64, Fault> {
    mode.supported_scales
        .iter()
        .copied()
        .filter(|scale| (scale - asked).abs() <= SCALE_NEAR)
        .min_by(|a, b| (a - asked).abs().total_cmp(&(b - asked).abs()))
        .ok_or_else(|| {
            let scales: Vec<String> = mode
                .supported_scales
                .iter()
                .map(|scale| format!("{scale:.4}"))
                .collect();
            Fault::not_available(format!(
                "the mode {} supports no scale of {asked}. Its scales: {}",
                mode.id,
                scales.join(", ")
            ))
        })
}

/// An arrangement with one monitor changed: Its mode, by the place among
/// the monitor's modes that `settings` names, and the scale and transform of
/// the logical monitor that shows it. Every other value is as it was. A
/// scale is replaced by the one the mode supports that it stands for.
pub(crate) fn changed(
    now: &Arrangement,
    monitor: &Monitor,
    settings: &Settings,
) -> Result<Arrangement, Fault> {
    let mut wanted = now.clone();
    let Some(logical) = wanted.logical.iter_mut().find(|logical| {
        logical
            .monitors
            .iter()
            .any(|assigned| assigned.connector == monitor.connector)
    }) else {
        return Err(Fault::not_available(format!(
            "the monitor on {} is in no logical monitor, so it shows nothing to change",
            monitor.connector
        )));
    };
    let assigned = logical
        .monitors
        .iter_mut()
        .find(|assigned| assigned.connector == monitor.connector);
    let mut mode = monitor.modes.iter().find(|mode| mode.is_current);
    if let (Some(index), Some(assigned)) = (settings.mode, assigned) {
        let chosen = usize::try_from(index)
            .ok()
            .and_then(|index| monitor.modes.get(index))
            .ok_or_else(|| Fault::failed("the mode that was chosen is not among the monitor's"))?;
        assigned.mode_id.clone_from(&chosen.id);
        mode = Some(chosen);
    }
    if let Some(asked) = settings.scale {
        let mode = mode.ok_or_else(|| {
            Fault::failed("the monitor has no current mode to read the supported scales of")
        })?;
        logical.scale = supported_scale(mode, asked)?;
    }
    if let Some(transform) = settings.transform {
        logical.transform = transform;
    }
    Ok(wanted)
}

impl Arrangement {
    /// Whether another arrangement is this one, a scale within the
    /// tolerance of a number that was a single-precision one.
    pub(crate) fn is(&self, other: &Self) -> bool {
        self.layout_mode == other.layout_mode
            && self.logical.len() == other.logical.len()
            && self.logical.iter().zip(&other.logical).all(|(a, b)| {
                (a.x, a.y, a.transform, a.primary) == (b.x, b.y, b.transform, b.primary)
                    && (a.scale - b.scale).abs() <= SCALE_TOLERANCE
                    && a.monitors == b.monitors
            })
    }

    /// The arrangement as the record of a request holds it: Each logical
    /// monitor with its place, scale, transform and the mode of each
    /// monitor.
    fn fields(&self) -> Native {
        Native::List(
            self.logical
                .iter()
                .map(|logical| {
                    Native::Map(vec![
                        ("x".to_owned(), Native::I32(logical.x)),
                        ("y".to_owned(), Native::I32(logical.y)),
                        ("scale".to_owned(), Native::F64(logical.scale)),
                        ("transform".to_owned(), Native::U32(logical.transform)),
                        ("primary".to_owned(), Native::Bool(logical.primary)),
                        (
                            "monitors".to_owned(),
                            Native::List(
                                logical
                                    .monitors
                                    .iter()
                                    .map(|monitor| {
                                        Native::Map(vec![
                                            (
                                                "connector".to_owned(),
                                                Native::Str(monitor.connector.clone()),
                                            ),
                                            (
                                                "mode".to_owned(),
                                                Native::Str(monitor.mode_id.clone()),
                                            ),
                                        ])
                                    })
                                    .collect(),
                            ),
                        ),
                    ])
                })
                .collect(),
        )
    }
}

/// One monitor of a logical monitor, as the bus carries it: `(ssa{sv})`.
type MonitorBody = (String, String, HashMap<String, Variant<'static>>);
/// One logical monitor: `(iiduba(ssa{sv}))`.
type LogicalBody = (i32, i32, f64, u32, bool, Vec<MonitorBody>);
/// The arguments of `ApplyMonitorsConfig`: `uua(iiduba(ssa{sv}))a{sv}`.
type ApplyBody = (
    u32,
    u32,
    Vec<LogicalBody>,
    HashMap<String, Variant<'static>>,
);

/// The arguments of one `ApplyMonitorsConfig` call.
fn body_of(serial: u32, method: u32, arrangement: &Arrangement) -> ApplyBody {
    let logical = arrangement
        .logical
        .iter()
        .map(|logical| {
            let monitors = logical
                .monitors
                .iter()
                .map(|monitor| {
                    let mut properties = HashMap::new();
                    if let Some(underscanning) = monitor.underscanning {
                        properties.insert("underscanning".to_owned(), Variant::Bool(underscanning));
                    }
                    if let Some(color_mode) = monitor.color_mode {
                        properties.insert("color-mode".to_owned(), Variant::U32(color_mode));
                    }
                    (
                        monitor.connector.clone(),
                        monitor.mode_id.clone(),
                        properties,
                    )
                })
                .collect();
            (
                logical.x,
                logical.y,
                logical.scale,
                logical.transform,
                logical.primary,
                monitors,
            )
        })
        .collect();
    let mut properties = HashMap::new();
    if let Some(layout_mode) = arrangement.layout_mode {
        properties.insert("layout-mode".to_owned(), Variant::U32(layout_mode));
    }
    (serial, method, logical, properties)
}

// ── What the service says of itself ─────────────────────────────────────────

/// The two methods and the signal, as the running service's own description
/// declares them. What the description does not hold is absent.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Described {
    /// The types of the values `GetCurrentState` answers with, one after
    /// another.
    pub get_current_state_out: Option<String>,
    /// The types of the arguments `ApplyMonitorsConfig` takes.
    pub apply_monitors_config_in: Option<String>,
    pub monitors_changed: bool,
}

/// Read the interface out of an introspection document.
pub(crate) fn described(xml: &str) -> Described {
    let document = parse_introspection(xml);
    let Some(interface) = document
        .interfaces
        .iter()
        .find(|interface| interface.name == AT.name)
    else {
        return Described::default();
    };
    // An argument with no direction is an argument in, by the D-Bus
    // specification's rule for a method.
    let signature_of = |method: &str, direction: &str| {
        interface
            .methods
            .iter()
            .find(|member| member.name == method)
            .map(|member| {
                member
                    .arguments
                    .iter()
                    .filter(|argument| argument.direction.as_deref().unwrap_or("in") == direction)
                    .map(|argument| argument.signature.as_str())
                    .collect::<String>()
            })
    };
    Described {
        get_current_state_out: signature_of(GET_CURRENT_STATE, "out"),
        apply_monitors_config_in: signature_of(APPLY_MONITORS_CONFIG, "in"),
        monitors_changed: interface
            .signals
            .iter()
            .any(|signal| signal.name == MONITORS_CHANGED),
    }
}

impl Described {
    /// Whether the service declares the two methods with the signatures of
    /// the interface file. The signal is not required: A service that does
    /// not announce its changes can still be changed and read again.
    pub(crate) fn as_expected(&self) -> bool {
        self.get_current_state_out.as_deref() == Some(GET_CURRENT_STATE_OUT)
            && self.apply_monitors_config_in.as_deref() == Some(APPLY_MONITORS_CONFIG_IN)
    }
}

fn described_record(seen: &Described, arrival_ns: u64) -> Record {
    let declared = |signature: &Option<String>, expected: &str| {
        Native::Map(vec![
            (
                "declared".to_owned(),
                signature.clone().map_or_else(
                    || Native::not_read("the service's description holds no such method"),
                    Native::Str,
                ),
            ),
            ("expected".to_owned(), Native::Str(expected.to_owned())),
        ])
    };
    Record::observed_at(
        SET,
        "interface_described",
        Kind::Snapshot,
        Native::Map(vec![
            ("interface".to_owned(), Native::Str(AT.name.to_owned())),
            (
                "get_current_state_out".to_owned(),
                declared(&seen.get_current_state_out, GET_CURRENT_STATE_OUT),
            ),
            (
                "apply_monitors_config_in".to_owned(),
                declared(&seen.apply_monitors_config_in, APPLY_MONITORS_CONFIG_IN),
            ),
            (
                "monitors_changed_signal".to_owned(),
                Native::Bool(seen.monitors_changed),
            ),
            ("as_expected".to_owned(), Native::Bool(seen.as_expected())),
            (
                "expected_from".to_owned(),
                Native::Str(INTERFACE_SOURCE.to_owned()),
            ),
        ]),
        arrival_ns,
    )
}

// ── The driver ──────────────────────────────────────────────────────────────

/// The call that reads the state, recorded under the driver's mechanism.
const STATE_CALL: StateCall = StateCall {
    mechanism: SET,
    ..display_config::MUTTER
};

/// What Mutter answered a configuration with.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Answer {
    /// The method returned, which is how it says yes.
    Returned,
    /// The method answered with an error, which is how it says no.
    Error(BusError),
}

impl Answer {
    fn label(&self) -> &'static str {
        match self {
            Self::Returned => "returned",
            Self::Error(_) => "error",
        }
    }

    /// What an answer that is an error said.
    fn said(&self) -> String {
        match self {
            Self::Returned => "a return".to_owned(),
            Self::Error(error) => format!(
                "the error {}{}",
                error.name,
                error
                    .message
                    .as_ref()
                    .map_or_else(String::new, |message| format!(": {message}"))
            ),
        }
    }
}

/// What the driver has seen so far: Its records, and the subscription its
/// `MonitorsChanged` signals arrive on.
struct Seen {
    records: Vec<Record>,
    changes: Option<zbus::MessageStream>,
    configurations: u64,
}

impl Seen {
    fn changed_record(&mut self, body_signature: String, arrival_ns: u64) {
        self.records.push(Record::observed_at(
            SET,
            "monitors_changed",
            Kind::Event,
            Native::Map(vec![
                (
                    "signal".to_owned(),
                    Native::Str(MONITORS_CHANGED.to_owned()),
                ),
                ("body_signature".to_owned(), Native::Str(body_signature)),
            ]),
            arrival_ns,
        ));
    }

    /// The next `MonitorsChanged`, recorded as it arrives. With no
    /// subscription nothing can arrive, and this never completes.
    async fn next_change(&mut self) {
        let Some(changes) = &mut self.changes else {
            return std::future::pending().await;
        };
        match changes.next().await {
            Some(Ok(message)) => {
                let arrival_ns = timing::monotonic_now_ns();
                let signature = message.body().signature().to_string_no_parens();
                self.changed_record(signature, arrival_ns);
            }
            // A message that could not be read is no signal, and a stream
            // that ended delivers nothing more.
            Some(Err(_)) => {}
            None => {
                self.changes = None;
                std::future::pending::<()>().await;
            }
        }
    }
}

/// How often a wait looks whether it is over.
const LOOK: Duration = Duration::from_millis(100);

/// Await a call inside what is left of a wait, recording every
/// `MonitorsChanged` that arrives meanwhile. A call that was not answered
/// when the wait ended is given up, and the fault says for what.
async fn answered<T>(
    seen: &mut Seen,
    wait: &mut AnswerWait<'_>,
    what: &str,
    call: impl Future<Output = T>,
) -> Result<T, Fault> {
    tokio::pin!(call);
    loop {
        tokio::select! {
            biased;
            answer = &mut call => return Ok(answer),
            () = seen.next_change() => {}
            () = tokio::time::sleep(LOOK) => {
                if let Some(why) = wait.over(Instant::now()) {
                    return Err(mutter_fault(why, what));
                }
            }
        }
    }
}

/// The fault of a wait that ended without Mutter's answer.
fn mutter_fault(why: Unanswered, what: &str) -> Fault {
    Fault::timed_out(match why {
        Unanswered::OutOfTime => format!("Mutter did not answer {what} in time"),
        Unanswered::CommandEnded => {
            format!("Mutter had not answered {what} when the command was ended")
        }
    })
}

/// Read the state: The reply and the answer as records, as the dissector
/// that only reads writes them, and the answer as a state.
async fn read_current(
    conn: &zbus::Connection,
    seen: &mut Seen,
    wait: &mut AnswerWait<'_>,
) -> Result<MonitorsState, Fault> {
    let requested_ns = timing::monotonic_now_ns();
    let reply = answered(
        seen,
        wait,
        "GetCurrentState",
        dbus::call_for_reply(conn, AT, GET_CURRENT_STATE),
    )
    .await?;
    let answered_ns = timing::monotonic_now_ns();
    let reply = match reply {
        Ok(reply) => reply,
        Err(unread) => {
            if let Some((signature, bytes)) = &unread.body {
                seen.records.push(display_config::reply_record(
                    &STATE_CALL,
                    signature,
                    Some((*bytes, &unread.fault)),
                    answered_ns,
                ));
            }
            return Err(unread.fault);
        }
    };
    seen.records.push(display_config::reply_record(
        &STATE_CALL,
        &reply.signature,
        None,
        answered_ns,
    ));
    let signature = reply.signature.clone();
    let record = display_config::state_record(&STATE_CALL, reply, (requested_ns, answered_ns));
    let read = read_state(&record.payload);
    seen.records.push(record);
    read.map_err(|why| {
        Fault::failed(format!(
            "GetCurrentState answered with values of the signature `{signature}`, which this \
             build does not read as a display configuration ({why}). Nothing is built on an \
             answer of another shape"
        ))
    })
}

/// Send one configuration and wait for Mutter's answer to it.
async fn submit(
    conn: &zbus::Connection,
    seen: &mut Seen,
    wait: &mut AnswerWait<'_>,
    (purpose, method): (Purpose, u32),
    serial: u32,
    arrangement: &Arrangement,
) -> Result<Answer, Fault> {
    let number = seen.configurations;
    seen.configurations += 1;
    let body = body_of(serial, method, arrangement);
    let requested_ns = timing::monotonic_now_ns();
    let mut record = Record::observed_at(
        SET,
        if purpose == Purpose::Test {
            "test"
        } else {
            "apply"
        },
        Kind::Op {
            initiative: Initiative::ProtocolPush,
        },
        Native::Map(vec![
            ("configuration".to_owned(), Native::U64(number)),
            (
                "purpose".to_owned(),
                Native::Str(purpose.label().to_owned()),
            ),
            ("serial".to_owned(), Native::U32(serial)),
            ("method".to_owned(), method_named(method)),
            ("logical_monitors".to_owned(), arrangement.fields()),
        ]),
        requested_ns,
    );
    "requested".clone_into(&mut record.stamps[0].role);
    record.correlation = Some(Correlation::Positional(number));
    seen.records.push(record);

    let what = format!("the {} of the configuration", purpose.label());
    let called = answered(
        seen,
        wait,
        &what,
        dbus::call_with(conn, AT, APPLY_MONITORS_CONFIG, &body),
    )
    .await??;
    let arrival_ns = timing::monotonic_now_ns();
    let answer = match called {
        Ok(()) => Answer::Returned,
        Err(error) => Answer::Error(error),
    };
    let mut fields = vec![("configuration".to_owned(), Native::U64(number))];
    if let Answer::Error(error) = &answer {
        let mut named = vec![("name".to_owned(), Native::Str(error.name.clone()))];
        if let Some(message) = &error.message {
            named.push(("message".to_owned(), Native::Str(message.clone())));
        }
        fields.push(("error".to_owned(), Native::Map(named)));
    }
    let mut answered = Record::observed_at(
        SET,
        &format!("configuration.{}", answer.label()),
        Kind::Event,
        Native::Map(fields),
        arrival_ns,
    );
    answered.stamps.push(Stamp {
        clock: ClockSource::InstrumentArrival,
        value_ns: requested_ns,
        role: "requested".to_owned(),
    });
    answered.correlation = Some(Correlation::Positional(number));
    seen.records.push(answered);
    Ok(answer)
}

fn method_named(method: u32) -> Native {
    let mut fields = vec![("raw".to_owned(), Native::U32(method))];
    if let Some((_, name)) = METHODS.iter().find(|(raw, _)| *raw == method) {
        fields.push(("name".to_owned(), Native::Str((*name).to_owned())));
    }
    Native::Map(fields)
}

/// Wait for a `MonitorsChanged` that follows a configuration's answer, for
/// [`CHANGE_WAIT`] at most and inside what is left of the wait. Whether one
/// came is in the records; the state is read again either way.
async fn await_change(seen: &mut Seen, wait: &mut AnswerWait<'_>, since: usize) {
    let until = Instant::now() + CHANGE_WAIT;
    let came = |seen: &Seen| {
        seen.records[since..]
            .iter()
            .any(|record| record.member == "monitors_changed")
    };
    while !came(seen) && Instant::now() < until && wait.over(Instant::now()).is_none() {
        tokio::select! {
            () = seen.next_change() => {}
            () = tokio::time::sleep(LOOK) => {}
        }
    }
}

/// A monitor's state, as a record: `state_before`, and `state_after` with
/// whether the arrangement is the one that was there first.
fn state_record(seen: &mut Seen, member: &str, head: Option<&Head>, restored: Option<bool>) {
    let mut fields = head.map(Head::state_fields).unwrap_or_default();
    // The interface's word for what a configuration names is a monitor.
    if let Some(first) = fields.first_mut().filter(|(key, _)| key == "head") {
        "monitor".clone_into(&mut first.0);
    }
    if let Some(restored) = restored {
        fields.push(("restored".to_owned(), Native::Bool(restored)));
    }
    seen.records.push(Record::observed_at(
        SET,
        member,
        Kind::Snapshot,
        Native::Map(fields),
        timing::monotonic_now_ns(),
    ));
}

/// What a set is asked to do on this route.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MutterPlan {
    pub set: SetPlan,
    /// Apply and restore with the method `persistent`, which writes the
    /// user's monitor configuration.
    pub persistent: bool,
}

/// What the service is before anything is asked of it: Who owns the name,
/// what it declares, and whether it allows a configuration to be applied.
async fn examine(conn: &zbus::Connection, seen: &mut Seen) -> Result<(), Fault> {
    let owner = dbus::name_owner(conn, AT.destination).await?;
    seen.records.push(display_config::service_record(
        &STATE_CALL,
        owner.as_deref(),
        None,
        timing::monotonic_now_ns(),
    ));
    if owner.is_none() {
        return Err(Fault::not_available(format!(
            "the bus name {} has no owner: Mutter's display configuration is not on this \
             session's bus. Nothing was started and nothing was applied",
            AT.destination
        )));
    }
    let xml = dbus::introspection_xml(conn, AT.destination, AT.path).await?;
    let declared = described(&xml);
    seen.records
        .push(described_record(&declared, timing::monotonic_now_ns()));
    if !declared.as_expected() {
        return Err(Fault::refused(format!(
            "{} does not declare GetCurrentState and ApplyMonitorsConfig with the signatures \
             this build was written to (GetCurrentState out `{}`, ApplyMonitorsConfig in `{}`; \
             expected `{GET_CURRENT_STATE_OUT}` and `{APPLY_MONITORS_CONFIG_IN}`). Nothing was \
             applied",
            AT.name,
            declared
                .get_current_state_out
                .as_deref()
                .unwrap_or("not declared"),
            declared
                .apply_monitors_config_in
                .as_deref()
                .unwrap_or("not declared")
        )));
    }
    let allowed = dbus::property(conn, AT, "ApplyMonitorsConfigAllowed").await;
    seen.records.push(Record::observed_at(
        SET,
        "apply_allowed",
        Kind::Snapshot,
        Native::Map(vec![
            (
                "property".to_owned(),
                Native::Str("ApplyMonitorsConfigAllowed".to_owned()),
            ),
            (
                "value".to_owned(),
                match &allowed {
                    Ok(value) => value.clone(),
                    Err(fault) => Native::not_read(fault.to_string()),
                },
            ),
        ]),
        timing::monotonic_now_ns(),
    ));
    if matches!(allowed, Ok(Native::Bool(false))) {
        return Err(Fault::refused(
            "Mutter's ApplyMonitorsConfigAllowed is false: This session does not let a client \
             change the display configuration. Nothing was applied",
        ));
    }
    match dbus::signals(conn, AT, MONITORS_CHANGED).await {
        Ok(changes) => seen.changes = Some(changes),
        Err(fault) => seen.records.push(Record::observed_at(
            SET,
            "monitors_changed_watch",
            Kind::Snapshot,
            Native::Map(vec![(
                "watching".to_owned(),
                Native::not_read(fault.to_string()),
            )]),
            timing::monotonic_now_ns(),
        )),
    }
    Ok(())
}

/// What the restoring configuration came to, given whether the arrangement
/// that was read afterward is the one that was there first.
fn restore_outcome(restored: Result<Answer, Fault>, is_back: Option<bool>) -> Result<(), Fault> {
    let not_restored = |why: String| {
        Fault::failed(format!(
            "the display configuration could not be put back ({why}). It may still be in the \
             state this command set; `state_before` in the capture holds what it was"
        ))
    };
    match (restored, is_back) {
        (Ok(Answer::Returned), Some(true)) => Ok(()),
        (Ok(Answer::Returned), Some(false)) => Err(not_restored(
            "Mutter took the restoring configuration and its state is not what it was".to_owned(),
        )),
        (Ok(Answer::Returned), None) => Err(Fault::timed_out(
            "Mutter took the restoring configuration, and its state could not be read again, so \
             it is not shown to be what it was",
        )),
        (Ok(refused @ Answer::Error(_)), _) => Err(not_restored(format!(
            "Mutter answered the restoring configuration with {}",
            refused.said()
        ))),
        (Err(fault), Some(true)) => Err(Fault {
            message: format!(
                "the display configuration reads as it was before, and the restoring \
                 configuration ended without Mutter's answer ({fault})"
            ),
            ..fault
        }),
        (Err(fault), _) => Err(not_restored(fault.to_string())),
    }
}

async fn change_and_restore(
    plan: &MutterPlan,
    window: &RequestedWindow,
    conn: &zbus::Connection,
    seen: &mut Seen,
) -> Result<(), Fault> {
    examine(conn, seen).await?;
    let mut reading = AnswerWait::begin(window, Purpose::Test);
    let state = read_current(conn, seen, &mut reading).await?;
    let place = state.place_of(plan.set.output.as_deref())?;
    let (Some(head), Some(monitor)) = (state.head_of(place), state.monitors.get(place)) else {
        return Err(Fault::failed(
            "the monitor that was chosen is not in the state",
        ));
    };
    let wanted = settings_of(&plan.set, &head)?;
    let before = arrangement_of(&state)?;
    let change = changed(&before, monitor, &wanted)?;
    let method = if plan.persistent {
        PERSISTENT
    } else {
        TEMPORARY
    };

    let mut action = Record::observed_at(
        SET,
        "action",
        Kind::Op {
            initiative: Initiative::ProtocolPush,
        },
        Native::Map(vec![
            ("action".to_owned(), Native::Str("set_output".to_owned())),
            ("output".to_owned(), Native::Str(monitor.connector.clone())),
            ("monitor".to_owned(), Native::U64(head.id)),
            ("set".to_owned(), wanted.fields(&head)),
            ("test_only".to_owned(), Native::Bool(plan.set.test_only)),
            ("apply_method".to_owned(), method_named(method)),
            (
                "hold_ms".to_owned(),
                Native::U64(plan.set.hold.as_millis() as u64),
            ),
        ]),
        timing::monotonic_now_ns(),
    );
    "requested".clone_into(&mut action.stamps[0].role);
    seen.records.push(action);
    state_record(seen, "state_before", Some(&head), None);

    // Nothing is applied that Mutter has not first verified.
    let mut testing = AnswerWait::begin(window, Purpose::Test);
    let verify = (Purpose::Test, VERIFY);
    let tested = submit(conn, seen, &mut testing, verify, state.serial, &change).await?;
    if tested != Answer::Returned {
        state_record(seen, "state_after", Some(&head), Some(true));
        return Err(Fault::refused(format!(
            "Mutter answered the verify of the configuration with {}: It will not take this \
             change, and nothing was applied",
            tested.said()
        )));
    }
    if plan.set.test_only {
        state_record(seen, "state_after", Some(&head), Some(true));
        return Ok(());
    }

    // From here on the display may be in another state, and whatever
    // happens the arrangement that was read first is applied again.
    let mut applying = AnswerWait::begin(window, Purpose::Apply);
    let since = seen.records.len();
    let apply = (Purpose::Apply, method);
    let applied = submit(conn, seen, &mut applying, apply, state.serial, &change).await;
    if applied == Ok(Answer::Returned) {
        await_change(seen, &mut applying, since).await;
        let _open = window.open(plan.set.hold);
        let deadline = Instant::now() + plan.set.hold;
        while Instant::now() < deadline && !window.is_cut() {
            tokio::select! {
                () = seen.next_change() => {}
                () = tokio::time::sleep(LOOK) => {}
            }
        }
    }

    let first = Restoring {
        serial: state.serial,
        arrangement: &before,
        method,
        connector: &monitor.connector,
    };
    let (restored, is_back) = restore(conn, seen, window, &first).await;
    restore_outcome(restored, is_back)?;
    match applied? {
        Answer::Returned => Ok(()),
        refused @ Answer::Error(_) => Err(Fault::failed(format!(
            "Mutter answered the applied configuration with {} after it had verified it",
            refused.said()
        ))),
    }
}

/// What a restore puts back: The arrangement that was read first, the serial
/// it was read with, the method the change was applied with, and the
/// connector of the monitor that was changed.
struct Restoring<'a> {
    serial: u32,
    arrangement: &'a Arrangement,
    method: u32,
    connector: &'a str,
}

/// Apply the arrangement that was read first again, read the state after
/// it, and record that state with whether it is the one that was there.
/// The answer is Mutter's to the restoring configuration, and whether the
/// arrangement read afterward is the first one, when it could be read.
///
/// One wait bounds the whole of it: The read for the serial, the
/// configuration, the signal after it and the read that shows the state. A
/// command that was ended leaves it the shorter time a restore has, so the
/// records come back.
async fn restore(
    conn: &zbus::Connection,
    seen: &mut Seen,
    window: &RequestedWindow,
    first: &Restoring<'_>,
) -> (Result<Answer, Fault>, Option<bool>) {
    let mut restoring = AnswerWait::begin(window, Purpose::Restore);
    // The serial a configuration is built on changes with every change, so
    // it is read again. Where it cannot be, the first is tried: It still
    // holds when the apply changed nothing.
    let serial = read_current(conn, seen, &mut restoring)
        .await
        .map_or(first.serial, |now| now.serial);
    let since = seen.records.len();
    let restore = (Purpose::Restore, first.method);
    let restored = submit(
        conn,
        seen,
        &mut restoring,
        restore,
        serial,
        first.arrangement,
    )
    .await;
    if restored == Ok(Answer::Returned) {
        await_change(seen, &mut restoring, since).await;
    }
    let after = read_current(conn, seen, &mut restoring).await.ok();
    let is_back = after
        .as_ref()
        .and_then(|now| arrangement_of(now).ok())
        .map(|now| now.is(first.arrangement));
    let head_after = after.as_ref().and_then(|now| {
        now.monitors
            .iter()
            .position(|known| known.connector == first.connector)
            .and_then(|place| now.head_of(place))
    });
    state_record(
        seen,
        "state_after",
        head_after.as_ref(),
        Some(is_back == Some(true)),
    );
    (restored, is_back)
}

/// Verify a change of one monitor, apply it, hold it, and put the prior
/// arrangement back.
async fn set(plan: &MutterPlan, window: &RequestedWindow) -> Result<Vec<Record>, FellShort> {
    let conn = dbus::connect(Bus::Session).await?;
    let mut seen = Seen {
        records: Vec::new(),
        changes: None,
        configurations: 0,
    };
    match change_and_restore(plan, window, &conn, &mut seen).await {
        Ok(()) => Ok(seen.records),
        Err(fault) => Err(FellShort::after(seen.records, fault)),
    }
}

struct SetDriver {
    descriptor: Descriptor,
    plan: MutterPlan,
    window: Arc<RequestedWindow>,
}

#[async_trait::async_trait(?Send)]
impl Dissector for SetDriver {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        set(&self.plan, &self.window).await
    }
}

/// The driver that changes a monitor on GNOME. A verification alone changes
/// nothing; anything else changes the display until it is put back.
pub(crate) fn driver(plan: MutterPlan, window: Arc<RequestedWindow>) -> Box<dyn Dissector> {
    Box::new(SetDriver {
        descriptor: Descriptor {
            mechanism_id: SET.0,
            function: "outputs",
            transport: "dbus",
            observability: "first-party",
            finding_prefix: SET.1,
            gates: Gates {
                permission_dialog: false,
                needs_privilege: false,
                side_effects: !plan.set.test_only,
            },
        },
        plan,
        window,
    })
}

#[cfg(test)]
mod tests {
    use zbus::zvariant::Type;

    use super::*;
    use crate::fault::FaultKind;

    fn s(text: &str) -> Native {
        Native::Str(text.to_owned())
    }

    fn map(pairs: Vec<(&str, Native)>) -> Native {
        Native::Map(
            pairs
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value))
                .collect(),
        )
    }

    fn mode(
        id: &str,
        width: i32,
        height: i32,
        refresh: f64,
        scales: &[f64],
        marks: &[&str],
    ) -> Native {
        Native::List(vec![
            s(id),
            Native::I32(width),
            Native::I32(height),
            Native::F64(refresh),
            Native::F64(1.0),
            Native::List(scales.iter().map(|scale| Native::F64(*scale)).collect()),
            map(marks
                .iter()
                .map(|mark| (*mark, Native::Bool(true)))
                .collect()),
        ])
    }

    /// The answer of `GetCurrentState` in the shape GNOME 48.7 and GNOME 51
    /// gave it on a virtual machine (2026-11-27): One monitor on
    /// `Virtual-1`, its modes with their supported scales, one logical
    /// monitor at the origin, and a layout mode that can be changed.
    fn answer() -> Native {
        let monitor = Native::List(vec![
            Native::List(vec![
                s("Virtual-1"),
                s("RHT"),
                s("QEMU Monitor"),
                s("0x00000000"),
            ]),
            Native::List(vec![
                mode(
                    "1920x1080@60.000",
                    1920,
                    1080,
                    60.0,
                    &[1.0, 1.25, 1.509_433_984_756_469_7, 2.0],
                    &[],
                ),
                mode(
                    "1280x800@74.994",
                    1280,
                    800,
                    74.993_850_708_007_81,
                    &[1.0, 1.25, 1.495_327_115_058_899],
                    &["is-current", "is-preferred"],
                ),
            ]),
            map(vec![
                ("color-mode", Native::U32(0)),
                ("display-name", s("Red Hat, Inc. 15\"")),
                ("is-builtin", Native::Bool(false)),
                ("is-for-lease", Native::Bool(false)),
                ("min-refresh-rate", Native::I32(50)),
                ("supported-color-modes", Native::List(vec![Native::U32(0)])),
            ]),
        ]);
        let logical = Native::List(vec![
            Native::I32(0),
            Native::I32(0),
            Native::F64(1.0),
            Native::U32(0),
            Native::Bool(true),
            Native::List(vec![Native::List(vec![
                s("Virtual-1"),
                s("RHT"),
                s("QEMU Monitor"),
                s("0x00000000"),
            ])]),
            map(Vec::new()),
        ]);
        map(vec![
            ("serial", Native::U32(1)),
            ("monitors", Native::List(vec![monitor])),
            ("logical_monitors", Native::List(vec![logical])),
            (
                "properties",
                map(vec![
                    ("layout-mode", Native::U32(1)),
                    ("supports-changing-layout-mode", Native::Bool(true)),
                ]),
            ),
        ])
    }

    fn plan(mode: Option<&str>, scale: Option<f64>) -> SetPlan {
        SetPlan {
            output: None,
            mode: mode.map(|text| super::super::wlr_output_management::parse_mode(text).unwrap()),
            scale,
            transform: None,
            test_only: false,
            hold: Duration::ZERO,
        }
    }

    #[test]
    fn the_arguments_sent_are_of_the_signature_the_interface_file_declares() {
        // The Rust type of the body, held to the signature that was read
        // from Mutter's own file and never written from memory.
        assert_eq!(
            <ApplyBody as Type>::SIGNATURE.to_string_no_parens(),
            APPLY_MONITORS_CONFIG_IN
        );
        assert_eq!(
            METHODS,
            [(0, "verify"), (1, "temporary"), (2, "persistent")]
        );
        assert_eq!((VERIFY, TEMPORARY, PERSISTENT), (0, 1, 2));
        assert!(INTERFACE_SOURCE.contains("55982815dc228fe3a885b5cecc8b3a27bea82b79"));
    }

    #[test]
    fn the_state_is_read_value_by_value_and_another_shape_is_refused() {
        let state = read_state(&answer()).unwrap();
        assert_eq!(state.serial, 1);
        assert_eq!(state.monitors.len(), 1);
        let monitor = &state.monitors[0];
        assert_eq!(monitor.connector, "Virtual-1");
        assert_eq!(monitor.modes.len(), 2);
        assert!(monitor.modes[1].is_current && monitor.modes[1].is_preferred);
        assert_eq!(monitor.modes[1].supported_scales.len(), 3);
        assert_eq!(monitor.color_mode, Some(0));
        assert_eq!(monitor.underscanning, None);
        assert!(!monitor.for_lease);
        assert_eq!(state.logical[0].connectors, ["Virtual-1"]);
        assert!(state.logical[0].primary);
        assert_eq!(state.layout_mode, Some(1));
        assert!(state.supports_changing_layout_mode);

        // A serial of another type, a mode that is a string, an answer with
        // no monitors: Each ends the reading, and nothing is made up.
        let wrong_serial = map(vec![("serial", Native::I32(1))]);
        assert!(read_state(&wrong_serial).unwrap_err().contains("serial"));
        let mut odd = answer();
        if let Native::Map(fields) = &mut odd {
            fields[1].1 = Native::List(vec![Native::List(vec![
                Native::List(vec![s("DP-1")]),
                Native::List(vec![s("not a mode")]),
                map(Vec::new()),
            ])]);
        }
        assert!(read_state(&odd).unwrap_err().contains("a mode"));
        assert!(read_state(&map(vec![("serial", Native::U32(1))])).is_err());
    }

    #[test]
    fn a_monitor_reads_as_the_head_a_plan_is_held_against() {
        let state = read_state(&answer()).unwrap();
        let head = state.head_of(0).unwrap();
        assert_eq!(head.name.as_deref(), Some("Virtual-1"));
        assert_eq!(head.enabled, Some(true));
        assert_eq!(head.current_mode, Some(1));
        // Mutter's rate is in hertz, and a head's in millihertz.
        assert_eq!(head.modes[1].refresh, 74_994);
        assert_eq!((head.scale, head.transform), (Some(1.0), Some(0)));
        assert_eq!(head.position, Some((0, 0)));
        assert!(state.head_of(1).is_none());

        assert_eq!(state.place_of(None).unwrap(), 0);
        assert_eq!(state.place_of(Some("Virtual-1")).unwrap(), 0);
        let fault = state.place_of(Some("DP-9")).unwrap_err();
        assert_eq!(fault.kind, FaultKind::NotAvailable);
        assert!(fault.message.contains("Virtual-1"), "{}", fault.message);
    }

    #[test]
    fn a_change_touches_one_monitor_and_leaves_every_other_value_as_it_was() {
        let state = read_state(&answer()).unwrap();
        let head = state.head_of(0).unwrap();
        let before = arrangement_of(&state).unwrap();
        assert_eq!(before.logical[0].monitors[0].mode_id, "1280x800@74.994");
        assert_eq!(before.logical[0].monitors[0].color_mode, Some(0));
        assert_eq!(before.layout_mode, Some(1));

        let wanted = settings_of(&plan(Some("1920x1080@60"), Some(1.5)), &head).unwrap();
        let change = changed(&before, &state.monitors[0], &wanted).unwrap();
        assert_eq!(change.logical[0].monitors[0].mode_id, "1920x1080@60.000");
        // 1.5 stands for the scale the new mode supports that is nearest it.
        assert!((change.logical[0].scale - 1.509_433_984_756_469_7).abs() < 1e-12);
        assert_eq!(change.logical[0].transform, 0);
        assert!(change.logical[0].primary);
        assert!(!change.is(&before));
        assert!(before.is(&before.clone()));

        // A scale the mode does not support is said, with the ones it does.
        let wanted = settings_of(&plan(None, Some(3.0)), &head).unwrap();
        let fault = changed(&before, &state.monitors[0], &wanted).unwrap_err();
        assert_eq!(fault.kind, FaultKind::NotAvailable);
        assert!(fault.message.contains("1.4953"), "{}", fault.message);
    }

    #[test]
    fn the_layout_mode_is_sent_only_where_the_state_says_it_can_be_changed() {
        let mut state = read_state(&answer()).unwrap();
        state.supports_changing_layout_mode = false;
        assert_eq!(arrangement_of(&state).unwrap().layout_mode, None);

        // A monitor offered for lease is not written around.
        state.monitors[0].for_lease = true;
        let fault = arrangement_of(&state).unwrap_err();
        assert_eq!(fault.kind, FaultKind::NotAvailable);
        assert!(fault.message.contains("lease"));
    }

    #[test]
    fn the_body_holds_the_serial_the_method_and_each_monitors_mode() {
        let state = read_state(&answer()).unwrap();
        let before = arrangement_of(&state).unwrap();
        let (serial, method, logical, properties) = body_of(7, VERIFY, &before);
        assert_eq!((serial, method), (7, 0));
        assert_eq!(logical.len(), 1);
        let (x, y, scale, transform, primary, monitors) = &logical[0];
        assert_eq!((*x, *y, *transform, *primary), (0, 0, 0, true));
        assert!((scale - 1.0).abs() < f64::EPSILON);
        assert_eq!(monitors[0].0, "Virtual-1");
        assert_eq!(monitors[0].1, "1280x800@74.994");
        assert!(matches!(
            monitors[0].2.get("color-mode"),
            Some(Variant::U32(0))
        ));
        assert!(!monitors[0].2.contains_key("underscanning"));
        assert!(matches!(
            properties.get("layout-mode"),
            Some(Variant::U32(1))
        ));
    }

    const DECLARED: &str = r#"<node>
      <interface name="org.gnome.Mutter.DisplayConfig">
        <signal name="MonitorsChanged" />
        <method name="GetCurrentState">
          <arg name="serial" direction="out" type="u" />
          <arg name="monitors" direction="out" type="a((ssss)a(siiddada{sv})a{sv})" />
          <arg name="logical_monitors" direction="out" type="a(iiduba(ssss)a{sv})" />
          <arg name="properties" direction="out" type="a{sv}" />
        </method>
        <method name="ApplyMonitorsConfig">
          <arg name="serial" direction="in" type="u" />
          <arg name="method" direction="in" type="u" />
          <arg name="logical_monitors" direction="in" type="a(iiduba(ssa{sv}))" />
          <arg name="properties" direction="in" type="a{sv}" />
        </method>
      </interface>
    </node>"#;

    #[test]
    fn the_services_own_description_is_held_against_the_interface_file() {
        let seen = described(DECLARED);
        assert_eq!(
            seen.get_current_state_out.as_deref(),
            Some(GET_CURRENT_STATE_OUT)
        );
        assert_eq!(
            seen.apply_monitors_config_in.as_deref(),
            Some(APPLY_MONITORS_CONFIG_IN)
        );
        assert!(seen.monitors_changed && seen.as_expected());
        let record = described_record(&seen, 5);
        assert_eq!(record.member, "interface_described");
        assert!(matches!(
            record.field("as_expected"),
            Some(Native::Bool(true))
        ));

        // A service that takes other arguments is not sent these.
        let other = DECLARED.replace("a(iiduba(ssa{sv}))", "a(iidba(ssa{sv}))");
        let seen = described(&other);
        assert!(!seen.as_expected());
        let record = described_record(&seen, 5);
        assert!(matches!(
            record.field("as_expected"),
            Some(Native::Bool(false))
        ));
        assert_eq!(
            record
                .payload
                .at(&["apply_monitors_config_in", "declared"])
                .and_then(Native::as_str),
            Some("uua(iidba(ssa{sv}))a{sv}")
        );
        // An object without the interface declares nothing.
        let none = described("<node><interface name=\"org.example.Other\"/></node>");
        assert_eq!(none, Described::default());
        assert!(!none.as_expected());
        assert!(
            described_record(&none, 5)
                .payload
                .at(&["get_current_state_out", "declared"])
                .and_then(Native::why_not_read)
                .is_some()
        );
    }

    #[test]
    fn a_restore_is_judged_by_its_answer_and_by_the_state_read_after_it() {
        assert!(restore_outcome(Ok(Answer::Returned), Some(true)).is_ok());
        let changed = restore_outcome(Ok(Answer::Returned), Some(false)).unwrap_err();
        assert_eq!(changed.kind, FaultKind::Failed);
        assert!(changed.to_string().contains("could not be put back"));
        let unread = restore_outcome(Ok(Answer::Returned), None).unwrap_err();
        assert_eq!(unread.kind, FaultKind::TimedOut);
        assert!(unread.to_string().contains("could not be read again"));

        let stale = Answer::Error(BusError {
            name: "org.freedesktop.DBus.Error.AccessDenied".to_owned(),
            message: Some("The requested configuration is based on stale information".to_owned()),
        });
        let refused = restore_outcome(Ok(stale), Some(false)).unwrap_err();
        assert!(refused.to_string().contains("stale information"));

        let unanswered = || Err(mutter_fault(Unanswered::OutOfTime, "the restore"));
        let back = restore_outcome(unanswered(), Some(true)).unwrap_err();
        assert_eq!(back.kind, FaultKind::TimedOut);
        assert!(back.to_string().contains("reads as it was before"));
        assert_eq!(
            restore_outcome(unanswered(), None).unwrap_err().kind,
            FaultKind::Failed
        );
    }

    #[test]
    fn only_a_change_that_is_applied_is_a_side_effect() {
        let of = |test_only| MutterPlan {
            set: SetPlan {
                test_only,
                ..plan(None, Some(1.25))
            },
            persistent: false,
        };
        let applying = driver(of(false), Arc::default());
        assert!(applying.descriptor().gates.side_effects);
        assert_eq!(
            applying.descriptor().mechanism_id,
            "set-mutter-display-config"
        );
        assert_eq!(applying.descriptor().transport, "dbus");
        assert!(
            !driver(of(true), Arc::default())
                .descriptor()
                .gates
                .side_effects
        );
        assert_eq!(Answer::Returned.label(), "returned");
        assert_eq!(
            method_named(2).get("name").and_then(Native::as_str),
            Some("persistent")
        );
        assert!(method_named(9).get("name").is_none());
    }
}
