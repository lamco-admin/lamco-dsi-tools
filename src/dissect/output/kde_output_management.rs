//! `kde_output_management_v2`: Changing an output on `KWin`, and putting it
//! back.
//!
//! `KWin` describes each output through a `kde_output_device_v2` object and
//! changes one through a second global, `kde_output_management_v2`. A client
//! asks that global for a `kde_output_configuration_v2`, names on it the
//! device and what to set (a mode, by one of the device's own mode objects,
//! a scale, a transform, a position), and asks for it to be applied. The
//! compositor answers `applied` or `failed`, and from version 12 of the
//! protocol sends a `failure_reason` before a `failed`. A device's new state
//! arrives as device events "after the changes have been applied to the
//! hardware and before the server side sends the applied event", in the
//! definition's own words.
//!
//! This is the driver of `dsido output set` on `KWin`, with the contract the
//! wlroots route has: The state is read and kept, the change is applied and
//! held with every device event it causes recorded, and then the state that
//! was read first is applied again, whatever happened in between. One thing
//! the wlroots route does cannot be done here. The protocol has no request
//! that tests a configuration, so a change `KWin` will not take is found out
//! by applying it, and the `action` record says that no test was made.
//!
//! The definition is `protocols/kde-output-management-v2.xml`, fetched on
//! 2026-11-28 from
//! <https://invent.kde.org/libraries/plasma-wayland-protocols/-/raw/c5ac4db818f4a575a6ccfe0065b73ecfaba6e93e/src/protocols/kde-output-management-v2.xml>,
//! which is commit `c5ac4db818f4a575a6ccfe0065b73ecfaba6e93e`, the tag
//! v1.23.0 of plasma-wayland-protocols (2026-09-24), the same commit the
//! device definition beside it is from. It describes version 22 of the three
//! interfaces. Its license is MIT-CMU, kept with it under `protocols/`. The
//! global is bound at the version the compositor advertises and never above
//! 22: `KWin` 6.5.6 advertises 16, and 6.8.2 advertises 22. Every request
//! used here is in version 1.
//!
//! The devices are read by this client itself, since a configuration names
//! them by object. Their events are written as the watcher writes them
//! (`kde_output_device`), under this driver's mechanism.

use std::sync::Arc;
use std::time::{Duration, Instant};

use wayland_client::globals::GlobalListContents;
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, delegate_noop};

use super::kde_output_device::{
    self as devices, Announced, DESCRIBED_VERSION, DEVICE, REGISTRY, REGISTRY_SINCE,
};
use super::kde_output_device_protocol::client::kde_output_device_mode_v2::{
    self, KdeOutputDeviceModeV2,
};
use super::kde_output_device_protocol::client::kde_output_device_registry_v2::{
    self, KdeOutputDeviceRegistryV2,
};
use super::kde_output_device_protocol::client::kde_output_device_v2::{self, KdeOutputDeviceV2};
use super::kde_output_management_protocol::client::kde_output_configuration_v2::{
    self, KdeOutputConfigurationV2,
};
use super::kde_output_management_protocol::client::kde_output_management_v2::KdeOutputManagementV2;
use super::wlr_output_management::{
    ANSWER_WAIT, AnswerWait, Head, Heads, Mode, Purpose, SetPlan, Settings, Unanswered, settings_of,
};
use crate::capture::Gates;
use crate::cli::RequestedWindow;
use crate::dissector::{Descriptor, Dissector, FellShort};
use crate::record::{Correlation, Initiative, Kind, Native, Record};
use crate::timing::{self, ClockSource, Stamp};
use crate::transport::{Fault, wayland};

/// The driver's mechanism.
pub(crate) const SET: (&str, &str) = ("set-kde-output", "output.set_kde_output");

/// The global that changes outputs.
pub(crate) const MANAGEMENT: &str = "kde_output_management_v2";

/// The newest version of the management protocol this build has a
/// description of, which is the highest it binds the global at.
const MANAGEMENT_VERSION: u32 = 22;

/// Why the action was not tested first.
const NO_TEST: &str = "kde_output_configuration_v2 has no request that tests a configuration, so \
                       the change is applied without one";

/// How far apart two scales may be and still be the same scale: The protocol
/// sends a scale as a fixed-point number with eight fractional bits.
const SCALE_STEP: f64 = 1.0 / 256.0;

/// What the compositor answered a configuration with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    Applied,
    Failed,
}

impl Answer {
    fn label(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::Failed => "failed",
        }
    }
}

/// An output's state by what it shows and not by the numbers of the objects
/// that describe it: `KWin` may announce a device's modes anew when a mode
/// is set, and a mode's number is then another.
#[derive(Debug, Clone, PartialEq)]
struct Shown {
    /// Width, height, and the refresh rate in millihertz.
    mode: Option<(i32, i32, i32)>,
    scale: Option<f64>,
    transform: Option<u32>,
    position: Option<(i32, i32)>,
}

impl Shown {
    fn of(head: &Head) -> Self {
        Self {
            mode: head
                .current_mode
                .and_then(|id| head.mode(id))
                .map(|mode| (mode.width, mode.height, mode.refresh)),
            scale: head.scale,
            transform: head.transform,
            position: head.position,
        }
    }

    /// Whether `head` shows what this holds, a scale within one step of the
    /// protocol's precision.
    fn is_shown_by(&self, head: &Head) -> bool {
        let now = Self::of(head);
        let same_scale = match (self.scale, now.scale) {
            (Some(wanted), Some(shown)) => (wanted - shown).abs() <= SCALE_STEP,
            (None, None) => true,
            _ => false,
        };
        self.mode == now.mode
            && same_scale
            && self.transform == now.transform
            && self.position == now.position
    }

    /// The settings that put a head back to this: The mode among the head's
    /// modes as they are now that has the size and the rate.
    fn settings_on(&self, head: &Head) -> Settings {
        Settings {
            mode: self.mode.and_then(|(width, height, refresh)| {
                head.modes
                    .iter()
                    .find(|mode| {
                        (mode.width, mode.height, mode.refresh) == (width, height, refresh)
                    })
                    .map(|mode| mode.id)
            }),
            scale: self.scale,
            transform: self.transform,
            position: self.position,
        }
    }
}

struct Changer {
    records: Vec<Record>,
    model: Heads,
    /// Each device object, with the number its records carry.
    devices: Vec<(u32, KdeOutputDeviceV2)>,
    /// Each live mode object, with the number of the device that announced
    /// it.
    modes: Vec<(u32, KdeOutputDeviceModeV2)>,
    answers: Vec<(u64, Answer)>,
    /// The reason sent before a `failed`, by configuration.
    reasons: Vec<(u64, String)>,
    configurations: u64,
}

/// A record the watcher's code made, under this driver's mechanism.
fn as_driver(mut record: Record) -> Record {
    record.mechanism_id = SET.0.into();
    record.finding_prefix = SET.1.into();
    record
}

impl Changer {
    fn op(
        &mut self,
        member: &str,
        fields: Vec<(String, Native)>,
        requested_ns: u64,
    ) -> &mut Record {
        let mut record = Record::observed_at(
            SET,
            member,
            Kind::Op {
                initiative: Initiative::ProtocolPush,
            },
            Native::Map(fields),
            requested_ns,
        );
        "requested".clone_into(&mut record.stamps[0].role);
        self.records.push(record);
        let last = self.records.len() - 1;
        &mut self.records[last]
    }

    fn device_proxy(&self, number: u64) -> Option<&KdeOutputDeviceV2> {
        self.devices
            .iter()
            .find(|(known, _)| u64::from(*known) == number)
            .map(|(_, proxy)| proxy)
    }

    fn mode_proxy(&self, mode: u64) -> Option<&KdeOutputDeviceModeV2> {
        self.modes
            .iter()
            .map(|(_, proxy)| proxy)
            .find(|proxy| devices::id_of(*proxy) == mode)
    }

    fn head_mut(&mut self, device: u32) -> &mut Head {
        let id = u64::from(device);
        let known = self.model.known.iter().position(|head| head.id == id);
        let at = known.unwrap_or_else(|| {
            self.model.known.push(Head {
                id,
                ..Head::default()
            });
            self.model.known.len() - 1
        });
        &mut self.model.known[at]
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Changer {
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

impl Dispatch<KdeOutputDeviceRegistryV2, ()> for Changer {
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
                let number = output.id().protocol_id();
                state
                    .records
                    .push(as_driver(devices::announced_record(number, arrival_ns)));
                state.head_mut(number);
                state.devices.push((number, output));
            }
            Event::Finished => state.records.push(as_driver(devices::plain_record(
                "registry.finished",
                Vec::new(),
                arrival_ns,
            ))),
        }
    }

    wayland_client::event_created_child!(Changer, KdeOutputDeviceRegistryV2, [
        kde_output_device_registry_v2::EVT_OUTPUT_OPCODE => (KdeOutputDeviceV2, Announced::ByRegistry),
    ]);
}

/// What a device event changes in the model of its head. The events that
/// only describe the output change nothing here.
fn apply_to_head(head: &mut Head, event: &kde_output_device_v2::Event) {
    use kde_output_device_v2::Event;
    match event {
        Event::Geometry {
            x, y, transform, ..
        } => {
            head.position = Some((*x, *y));
            head.transform = u32::try_from(*transform).ok();
        }
        Event::CurrentMode { mode } => head.current_mode = Some(devices::id_of(mode)),
        Event::Mode { mode } => head.modes.push(Mode {
            id: devices::id_of(mode),
            ..Mode::default()
        }),
        Event::Enabled { enabled } => head.enabled = Some(*enabled != 0),
        Event::Scale { factor } => head.scale = Some(*factor),
        Event::Name { name } => head.name = Some(name.clone()),
        Event::Removed => head.finished = true,
        _ => {}
    }
}

impl Dispatch<KdeOutputDeviceV2, Announced> for Changer {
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
        let device = devices::device_number(*announced, proxy);
        apply_to_head(state.head_mut(device), &event);
        let (member, fields) = match event {
            Event::Mode { mode } => {
                let id = devices::id_of(&mode);
                state.modes.push((device, mode));
                ("device.mode", vec![("mode".to_owned(), Native::U64(id))])
            }
            Event::CurrentMode { mode } => (
                "device.current_mode",
                vec![("mode".to_owned(), Native::U64(devices::id_of(&mode)))],
            ),
            Event::Done => {
                state.model.dones += 1;
                ("device.done", Vec::new())
            }
            other => match devices::device_fields(other) {
                Some(described) => described,
                None => return,
            },
        };
        state.records.push(as_driver(devices::device_record(
            member, device, fields, arrival_ns,
        )));
    }

    wayland_client::event_created_child!(Changer, KdeOutputDeviceV2, [
        kde_output_device_v2::EVT_MODE_OPCODE => (KdeOutputDeviceModeV2, ()),
    ]);
}

/// What a mode event says of the mode it belongs to.
fn describe_mode(mode: &mut Mode, event: &kde_output_device_mode_v2::Event) {
    use kde_output_device_mode_v2::Event;
    match event {
        Event::Size { width, height } => (mode.width, mode.height) = (*width, *height),
        Event::Refresh { refresh } => mode.refresh = *refresh,
        Event::Preferred => mode.preferred = true,
        _ => {}
    }
}

impl Dispatch<KdeOutputDeviceModeV2, ()> for Changer {
    fn event(
        state: &mut Self,
        proxy: &KdeOutputDeviceModeV2,
        event: kde_output_device_mode_v2::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        use kde_output_device_mode_v2::Event;
        let arrival_ns = timing::monotonic_now_ns();
        let id = devices::id_of(proxy);
        let device = state
            .modes
            .iter()
            .find(|(_, known)| devices::id_of(known) == id)
            .map(|(device, _)| *device);
        let head = device.and_then(|device| state.model.head_mut(u64::from(device)));
        if let Some(head) = head {
            // The object is gone once the compositor says so, and its number
            // may stand for another mode from here on.
            if matches!(event, Event::Removed) {
                head.modes.retain(|mode| mode.id != id);
            } else if let Some(mode) = head.modes.iter_mut().find(|mode| mode.id == id) {
                describe_mode(mode, &event);
            }
        }
        let (member, fields) = devices::mode_fields(&event);
        state.records.push(as_driver(devices::mode_record(
            member, id, device, fields, arrival_ns,
        )));
        if matches!(event, Event::Removed) {
            state.modes.retain(|(_, known)| devices::id_of(known) != id);
        }
    }
}

impl Dispatch<KdeOutputConfigurationV2, u64> for Changer {
    fn event(
        state: &mut Self,
        _proxy: &KdeOutputConfigurationV2,
        event: kde_output_configuration_v2::Event,
        number: &u64,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        use kde_output_configuration_v2::Event;
        let arrival_ns = timing::monotonic_now_ns();
        let (member, mut fields) = match event {
            Event::Applied => {
                state.answers.push((*number, Answer::Applied));
                ("configuration.applied", Vec::new())
            }
            Event::Failed => {
                state.answers.push((*number, Answer::Failed));
                ("configuration.failed", Vec::new())
            }
            // Sent before `failed`, from version 12 of the protocol.
            Event::FailureReason { reason } => {
                state.reasons.push((*number, reason.clone()));
                (
                    "configuration.failure_reason",
                    vec![("reason".to_owned(), Native::Str(reason))],
                )
            }
        };
        fields.insert(0, ("configuration".to_owned(), Native::U64(*number)));
        let mut record =
            Record::observed_at(SET, member, Kind::Event, Native::Map(fields), arrival_ns);
        record.correlation = Some(Correlation::Positional(*number));
        state.records.push(record);
    }
}

delegate_noop!(Changer: ignore KdeOutputManagementV2);

struct Bound {
    display: wayland::Session<Changer>,
    management: KdeOutputManagementV2,
    /// Held so that the registry lives as long as the connection does.
    _registries: Vec<KdeOutputDeviceRegistryV2>,
}

/// What each round trip that reads the first state is for, as in the
/// watcher: A device the registry hands out arrives one round trip later
/// than one that was bound.
const FIRST_ROUND_TRIPS: [&str; 3] = [
    "the devices the output device registry announces",
    "the state of each output device",
    "the events of the modes each device announced",
];

/// The version a global advertised at `advertised` is bound at: Never above
/// what the compositor offers, and never above what this build describes.
fn bound_version(advertised: u32, described: u32) -> u32 {
    advertised.min(described)
}

/// Connect, bind the management global and the devices, and read the state
/// of every output.
fn bind(state: &mut Changer, window: &RequestedWindow) -> Result<Bound, Fault> {
    let mut display = wayland::connect::<Changer>()?;
    let qh = display.handle();
    let registry = display.globals.registry();
    let mut management = None;
    let mut registries = Vec::new();
    for global in display.advertised() {
        let (name, version) = (global.name, global.version);
        let described = match global.interface.as_str() {
            MANAGEMENT => {
                let bound: KdeOutputManagementV2 =
                    registry.bind(name, bound_version(version, MANAGEMENT_VERSION), &qh, ());
                management = Some(bound);
                MANAGEMENT_VERSION
            }
            DEVICE => {
                let device: KdeOutputDeviceV2 = registry.bind(
                    name,
                    bound_version(version, DESCRIBED_VERSION),
                    &qh,
                    Announced::AsGlobal(name),
                );
                state.head_mut(name);
                state.devices.push((name, device));
                DESCRIBED_VERSION
            }
            REGISTRY if version >= REGISTRY_SINCE => {
                registries.push(registry.bind(
                    name,
                    bound_version(version, DESCRIBED_VERSION),
                    &qh,
                    (),
                ));
                DESCRIBED_VERSION
            }
            _ => continue,
        };
        state.records.push(as_driver(devices::bound_record(
            &global.interface,
            name,
            version,
            described,
            timing::monotonic_now_ns(),
        )));
    }
    let Some(management) = management else {
        return Err(Fault::not_available(format!(
            "the compositor does not advertise {MANAGEMENT}, the interface KWin changes outputs \
             through"
        )));
    };
    if state.devices.is_empty() && registries.is_empty() {
        return Err(Fault::not_available(format!(
            "the compositor advertises neither {DEVICE} nor {REGISTRY}, and a configuration \
             names an output by its device"
        )));
    }
    let skip = usize::from(registries.is_empty());
    for purpose in &FIRST_ROUND_TRIPS[skip..] {
        if let Some(unanswered) = display.roundtrip_within(state, purpose, || window.is_cut())? {
            state
                .records
                .push(unanswered.record(SET, timing::monotonic_now_ns()));
            return Err(unanswered.fault());
        }
    }
    Ok(Bound {
        display,
        management,
        _registries: registries,
    })
}

/// What a submitted configuration came to: The compositor's answer, the
/// reason it gave for a failure, and whether the round trip after the answer
/// was itself answered.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Submitted {
    answer: Answer,
    reason: Option<String>,
    /// Why the round trip after the answer ended without one, when it did.
    unsettled: Option<Unanswered>,
}

/// A configuration that sets `settings` on one device, not yet applied, and
/// what it sets as the request's record holds it.
fn configuration_for(
    bound: &Bound,
    state: &Changer,
    number: u64,
    target: u64,
    settings: &Settings,
) -> Result<(KdeOutputConfigurationV2, Native), Fault> {
    let qh = bound.display.handle();
    let Some(device) = state.device_proxy(target) else {
        return Err(Fault::failed(
            "the output's device object is gone, so no configuration can name it",
        ));
    };
    let configuration = bound.management.create_configuration(&qh, number);
    if let Some(mode) = settings.mode.and_then(|id| state.mode_proxy(id)) {
        configuration.mode(device, mode);
    }
    if let Some(scale) = settings.scale {
        configuration.scale(device, scale);
    }
    if let Some(transform) = settings.transform.and_then(|raw| i32::try_from(raw).ok()) {
        configuration.transform(device, transform);
    }
    if let Some((x, y)) = settings.position {
        configuration.position(device, x, y);
    }
    let set = state
        .model
        .head(target)
        .map_or(Native::Null, |head| settings.fields(head));
    Ok((configuration, set))
}

/// The round trip behind a configuration's answer, inside what is left of
/// its wait. The definition has the device events before the answer; this
/// reads whatever was still on its way. One the compositor did not answer is
/// a record, and the answer stands.
fn settle(
    bound: &mut Bound,
    state: &mut Changer,
    wait: &mut AnswerWait<'_>,
    (number, purpose): (u64, Purpose),
) -> Result<Option<Unanswered>, Fault> {
    let mut ended = None;
    let trip = bound.display.roundtrip_until(state, |now| {
        ended = wait.over(now);
        ended.is_some()
    })?;
    let (wayland::RoundTrip::Unanswered, Some(why)) = (trip, ended) else {
        return Ok(None);
    };
    state.records.push(Record::observed_at(
        SET,
        wayland::round_trip::ROUND_TRIP_UNANSWERED,
        Kind::Event,
        Native::Map(vec![
            ("configuration".to_owned(), Native::U64(number)),
            (
                "purpose".to_owned(),
                Native::Str(purpose.label().to_owned()),
            ),
            ("ended_by".to_owned(), Native::Str(why.label().to_owned())),
            (
                "wait_ms".to_owned(),
                Native::U64(ANSWER_WAIT.as_millis() as u64),
            ),
        ]),
        timing::monotonic_now_ns(),
    ));
    Ok(Some(why))
}

/// Build a configuration that sets `settings` on one device, ask for it to
/// be applied, and wait for the compositor's answer and for the round trip
/// behind it, all inside one [`AnswerWait`].
fn submit(
    bound: &mut Bound,
    state: &mut Changer,
    purpose: Purpose,
    target: u64,
    settings: &Settings,
    window: &RequestedWindow,
) -> Result<Submitted, Fault> {
    let mut wait = AnswerWait::begin(window, purpose);
    let number = state.configurations;
    state.configurations += 1;
    let (configuration, set) = configuration_for(bound, state, number, target, settings)?;
    let requested_ns = timing::monotonic_now_ns();
    configuration.apply();
    bound
        .display
        .conn
        .flush()
        .map_err(|e| Fault::failed(format!("writing to the Wayland display: {e}")))?;
    let sent_ns = timing::monotonic_now_ns();
    let record = state.op(
        "apply",
        vec![
            ("configuration".to_owned(), Native::U64(number)),
            (
                "purpose".to_owned(),
                Native::Str(purpose.label().to_owned()),
            ),
            ("device".to_owned(), Native::U64(target)),
            ("set".to_owned(), set),
        ],
        requested_ns,
    );
    record.stamps.push(Stamp {
        clock: ClockSource::InstrumentArrival,
        value_ns: sent_ns,
        role: "sent".to_owned(),
    });
    record.instrument_arrival_ns = sent_ns;
    record.correlation = Some(Correlation::Positional(number));

    let answer = loop {
        if let Some((_, answer)) = state.answers.iter().find(|(of, _)| *of == number) {
            break Ok(*answer);
        }
        if let Some(why) = wait.over(Instant::now()) {
            break Err(why.fault(&format!("the {} of the configuration", purpose.label())));
        }
        if let Err(fault) = bound
            .display
            .dispatch_once(state, Duration::from_millis(100), &[])
        {
            break Err(fault);
        }
    };
    configuration.destroy();
    let answer = answer?;
    let unsettled = settle(bound, state, &mut wait, (number, purpose))?;
    Ok(Submitted {
        answer,
        reason: state
            .reasons
            .iter()
            .find(|(of, _)| *of == number)
            .map(|(_, reason)| reason.clone()),
        unsettled,
    })
}

/// The state of a head, as a record: `state_before`, and `state_after` with
/// whether it is the state that was there first.
fn state_record(state: &mut Changer, member: &str, head: u64, restored: Option<bool>) {
    let mut fields = state
        .model
        .head(head)
        .map(Head::state_fields)
        .unwrap_or_default();
    // The protocol's word for what a configuration names is a device.
    if let Some(first) = fields.first_mut().filter(|(key, _)| key == "head") {
        "device".clone_into(&mut first.0);
    }
    if let Some(restored) = restored {
        fields.push(("restored".to_owned(), Native::Bool(restored)));
    }
    state.records.push(Record::observed_at(
        SET,
        member,
        Kind::Snapshot,
        Native::Map(fields),
        timing::monotonic_now_ns(),
    ));
}

/// What the restoring configuration came to, given whether the output now
/// shows what it showed before the change.
fn restore_outcome(restored: Result<Submitted, Fault>, is_back: bool) -> Result<(), Fault> {
    let not_restored = |why: String| {
        Fault::failed(format!(
            "the output's prior state could not be put back ({why}). It may still be in the \
             state this command set; `state_before` in the capture holds what it was"
        ))
    };
    match restored {
        Err(fault) if is_back => Err(Fault {
            message: format!(
                "the output reads as it was before, and the restoring configuration ended \
                 without the compositor's answer ({fault})"
            ),
            ..fault
        }),
        Err(fault) => Err(not_restored(fault.to_string())),
        Ok(Submitted {
            answer: Answer::Failed,
            reason,
            ..
        }) => Err(not_restored(format!(
            "KWin answered the restoring configuration with `failed`{}",
            reason.map_or_else(String::new, |why| format!(": {why}"))
        ))),
        Ok(_) if is_back => Ok(()),
        Ok(Submitted {
            unsettled: Some(why),
            ..
        }) => Err(why.fault(
            "the round trip after it answered the restoring configuration with `applied`, so \
             the output's state was not read again and is not shown to be what it was",
        )),
        Ok(_) => Err(not_restored(
            "KWin took the restoring configuration and the output's state is not what it was"
                .to_owned(),
        )),
    }
}

fn change_and_restore(
    plan: &SetPlan,
    window: &RequestedWindow,
    bound: &mut Bound,
    state: &mut Changer,
) -> Result<(), Fault> {
    let head = match &plan.output {
        Some(name) => state.model.by_name(name)?,
        None => state.model.first_enabled()?,
    }
    .clone();
    let wanted = settings_of(plan, &head)?;
    let before = Shown::of(&head);
    state.op(
        "action",
        vec![
            ("action".to_owned(), Native::Str("set_output".to_owned())),
            (
                "output".to_owned(),
                head.name.clone().map_or(Native::Null, Native::Str),
            ),
            ("device".to_owned(), Native::U64(head.id)),
            ("set".to_owned(), wanted.fields(&head)),
            ("test_only".to_owned(), Native::Bool(plan.test_only)),
            ("tested".to_owned(), Native::not_read(NO_TEST)),
            (
                "hold_ms".to_owned(),
                Native::U64(plan.hold.as_millis() as u64),
            ),
        ],
        timing::monotonic_now_ns(),
    );
    state_record(state, "state_before", head.id, None);
    if plan.test_only {
        state_record(state, "state_after", head.id, Some(true));
        return Err(Fault::not_available(format!(
            "--test-only cannot be done on KWin: {NO_TEST}. Nothing was applied"
        )));
    }

    // From here on the output may be in another state, and whatever happens
    // the state that was read first is applied again.
    let applied = submit(bound, state, Purpose::Apply, head.id, &wanted, window);
    let mut hold = Ok(());
    if matches!(
        applied,
        Ok(Submitted {
            answer: Answer::Applied,
            ..
        })
    ) {
        let _open = window.open(plan.hold);
        let deadline = Instant::now() + plan.hold;
        while Instant::now() < deadline && !window.is_cut() && hold.is_ok() {
            hold = bound
                .display
                .dispatch_once(state, Duration::from_millis(100), &[])
                .map(|_| ());
        }
    }
    // The modes are looked up as they are now: The object that was current
    // before may have been replaced by another of the same size and rate.
    let back = state
        .model
        .head(head.id)
        .map_or_else(Settings::default, |now| before.settings_on(now));
    let restored = submit(bound, state, Purpose::Restore, head.id, &back, window);
    let is_back = state
        .model
        .head(head.id)
        .is_some_and(|now| before.is_shown_by(now));
    state_record(state, "state_after", head.id, Some(is_back));

    restore_outcome(restored, is_back)?;
    hold?;
    match applied? {
        Submitted {
            answer: Answer::Applied,
            ..
        } => Ok(()),
        Submitted { reason, .. } => Err(Fault::refused(format!(
            "KWin answered the applied configuration with `{}`{}: It did not take this change",
            Answer::Failed.label(),
            reason.map_or_else(String::new, |why| format!(" ({why})"))
        ))),
    }
}

/// Apply a change of one output, hold it, and put the prior state back.
///
/// This blocks on the display socket. Call it from a blocking task.
fn set(plan: &SetPlan, window: &RequestedWindow) -> Result<Vec<Record>, FellShort> {
    let mut state = Changer {
        records: Vec::new(),
        model: Heads::default(),
        devices: Vec::new(),
        modes: Vec::new(),
        answers: Vec::new(),
        reasons: Vec::new(),
        configurations: 0,
    };
    let mut bound = match bind(&mut state, window) {
        Ok(bound) => bound,
        Err(fault) => return Err(FellShort::after(state.records, fault)),
    };
    match change_and_restore(plan, window, &mut bound, &mut state) {
        Ok(()) => Ok(state.records),
        Err(fault) => Err(FellShort::after(state.records, fault)),
    }
}

struct SetDriver {
    descriptor: Descriptor,
    plan: SetPlan,
    window: Arc<RequestedWindow>,
}

#[async_trait::async_trait(?Send)]
impl Dissector for SetDriver {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        let (plan, window) = (self.plan.clone(), Arc::clone(&self.window));
        tokio::task::spawn_blocking(move || set(&plan, &window))
            .await
            .map_err(|e| Fault::failed(format!("the output task did not finish: {e}")))?
    }
}

/// The driver that changes an output on `KWin`. The protocol has no test, so
/// a plan that only tests changes nothing and ends as not available.
pub(crate) fn driver(plan: SetPlan, window: Arc<RequestedWindow>) -> Box<dyn Dissector> {
    Box::new(SetDriver {
        descriptor: Descriptor {
            mechanism_id: SET.0,
            function: "outputs",
            transport: "wayland",
            observability: "first-party",
            finding_prefix: SET.1,
            gates: Gates {
                permission_dialog: false,
                needs_privilege: false,
                side_effects: !plan.test_only,
            },
        },
        plan,
        window,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fault::FaultKind;

    fn mode(id: u64, width: i32, height: i32, refresh: i32) -> Mode {
        Mode {
            id,
            width,
            height,
            refresh,
            preferred: false,
        }
    }

    fn head() -> Head {
        Head {
            id: 64,
            name: Some("DP-1".to_owned()),
            enabled: Some(true),
            modes: vec![
                mode(101, 1920, 1080, 60_000),
                mode(102, 3840, 2160, 143_998),
            ],
            current_mode: Some(102),
            position: Some((0, 0)),
            transform: Some(0),
            scale: Some(1.25),
            finished: false,
        }
    }

    #[test]
    fn the_global_is_bound_at_no_more_than_the_compositor_advertises() {
        // KWin 6.5.6 advertises 16 and 6.8.2 advertises 22.
        assert_eq!(bound_version(16, MANAGEMENT_VERSION), 16);
        assert_eq!(bound_version(22, MANAGEMENT_VERSION), 22);
        // A later compositor is bound at what this build describes.
        assert_eq!(bound_version(30, MANAGEMENT_VERSION), 22);
        assert_eq!(bound_version(16, DESCRIBED_VERSION), 16);
    }

    #[test]
    fn the_definition_is_the_one_the_types_were_generated_for() {
        let definition = include_str!("../../../protocols/kde-output-management-v2.xml");
        for interface in [
            "kde_output_management_v2",
            "kde_output_configuration_v2",
            "kde_mode_list_v2",
        ] {
            assert!(
                definition.contains(&format!(
                    "<interface name=\"{interface}\" version=\"{MANAGEMENT_VERSION}\">"
                )),
                "{interface}"
            );
        }
        // The license notice travels with the file.
        assert!(definition.contains("SPDX-License-Identifier: MIT-CMU"));
        // The protocol has no request that tests, which the driver says of
        // every action it records.
        assert!(!definition.contains("<request name=\"test\""));
        assert!(definition.contains("<request name=\"apply\""));
        assert!(definition.contains("<event name=\"failure_reason\" since=\"12\">"));
    }

    #[test]
    fn a_state_is_kept_by_what_the_output_shows_and_found_again_among_new_mode_objects() {
        let before = Shown::of(&head());
        assert_eq!(before.mode, Some((3840, 2160, 143_998)));
        assert!(before.is_shown_by(&head()));

        // KWin announced the modes anew: Other numbers, the same modes.
        let mut renumbered = head();
        renumbered.modes = vec![
            mode(201, 1920, 1080, 60_000),
            mode(202, 3840, 2160, 143_998),
        ];
        renumbered.current_mode = Some(201);
        assert!(!before.is_shown_by(&renumbered));
        let back = before.settings_on(&renumbered);
        assert_eq!(back.mode, Some(202));
        assert_eq!(back.scale, Some(1.25));
        assert_eq!(back.position, Some((0, 0)));
        renumbered.current_mode = Some(202);
        assert!(before.is_shown_by(&renumbered));

        // A scale is the same scale within one step of a fixed-point number.
        renumbered.scale = Some(1.25 + SCALE_STEP / 2.0);
        assert!(before.is_shown_by(&renumbered));
        renumbered.scale = Some(1.5);
        assert!(!before.is_shown_by(&renumbered));

        // A mode that is no longer offered cannot be set, and is not made up.
        let mut gone = head();
        gone.modes.truncate(1);
        assert_eq!(before.settings_on(&gone).mode, None);
    }

    #[test]
    fn a_device_event_updates_the_head_it_belongs_to() {
        use kde_output_device_v2::Event;
        let mut seen = Head::default();
        apply_to_head(
            &mut seen,
            &Event::Geometry {
                x: 1920,
                y: 0,
                physical_width: 600,
                physical_height: 340,
                subpixel: 0,
                make: "Maker".to_owned(),
                model: "Model".to_owned(),
                transform: 1,
            },
        );
        apply_to_head(&mut seen, &Event::Scale { factor: 1.5 });
        apply_to_head(&mut seen, &Event::Enabled { enabled: 1 });
        apply_to_head(
            &mut seen,
            &Event::Name {
                name: "HDMI-A-1".to_owned(),
            },
        );
        assert_eq!(seen.position, Some((1920, 0)));
        assert_eq!(seen.transform, Some(1));
        assert_eq!((seen.scale, seen.enabled), (Some(1.5), Some(true)));
        assert_eq!(seen.name.as_deref(), Some("HDMI-A-1"));
        apply_to_head(&mut seen, &Event::Removed);
        assert!(seen.finished);
    }

    #[test]
    fn a_restore_is_judged_by_its_answer_and_by_what_the_output_then_shows() {
        let took = |unsettled| {
            Ok(Submitted {
                answer: Answer::Applied,
                reason: None,
                unsettled,
            })
        };
        assert!(restore_outcome(took(None), true).is_ok());
        assert!(restore_outcome(took(Some(Unanswered::OutOfTime)), true).is_ok());

        let unread = restore_outcome(took(Some(Unanswered::OutOfTime)), false).unwrap_err();
        assert_eq!(unread.kind, FaultKind::TimedOut);
        assert!(unread.to_string().contains("was not read again"));

        let changed = restore_outcome(took(None), false).unwrap_err();
        assert_eq!(changed.kind, FaultKind::Failed);
        assert!(changed.to_string().contains("could not be put back"));

        let refused = restore_outcome(
            Ok(Submitted {
                answer: Answer::Failed,
                reason: Some("the mode is not supported".to_owned()),
                unsettled: None,
            }),
            true,
        )
        .unwrap_err();
        assert!(
            refused
                .to_string()
                .contains("`failed`: the mode is not supported")
        );

        let fault = || Err(Unanswered::OutOfTime.fault("the restore of the configuration"));
        let back = restore_outcome(fault(), true).unwrap_err();
        assert_eq!(back.kind, FaultKind::TimedOut);
        assert!(back.to_string().contains("reads as it was before"));
        assert_eq!(
            restore_outcome(fault(), false).unwrap_err().kind,
            FaultKind::Failed
        );
    }

    #[test]
    fn only_a_change_that_is_applied_is_a_side_effect_and_the_answers_keep_kwins_words() {
        let plan = |test_only| SetPlan {
            output: None,
            mode: None,
            scale: Some(2.0),
            transform: None,
            test_only,
            hold: Duration::ZERO,
        };
        let applying = driver(plan(false), Arc::default());
        assert!(applying.descriptor().gates.side_effects);
        assert_eq!(applying.descriptor().mechanism_id, "set-kde-output");
        assert!(
            !driver(plan(true), Arc::default())
                .descriptor()
                .gates
                .side_effects
        );
        assert_eq!(Answer::Applied.label(), "applied");
        assert_eq!(Answer::Failed.label(), "failed");
        assert!(NO_TEST.contains("no request that tests"));

        let relabeled = as_driver(devices::announced_record(71, 9));
        assert_eq!(relabeled.mechanism_id, "set-kde-output");
        assert_eq!(relabeled.finding_prefix, "output.set_kde_output");
        assert_eq!(relabeled.member, "registry.output");
    }
}
