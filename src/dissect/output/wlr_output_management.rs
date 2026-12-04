//! `wlr-output-management-unstable-v1`: The heads a compositor has, their
//! modes, and the protocol that changes them.
//!
//! The manager announces a head for every output, each head its modes and
//! its state (enabled, current mode, position, transform, scale), and then
//! `done` with a serial that stands for the state as a whole. A client
//! changes it by building a configuration against that serial and asking for
//! it to be tested or applied; the compositor answers `succeeded`, `failed`
//! or `cancelled`, and a state that changed arrives as head events followed
//! by a new `done`.
//!
//! Watching records every event as sent. Setting, which only `dsido` does,
//! is one sequence: The state is read and kept, the change is tested, and
//! only a change the compositor says it would take is applied. It is held
//! for a while with every event it causes recorded, and then the state that
//! was read first is applied again, whatever happened in between. The
//! operations carry the time they were asked and written, and the answers
//! and events the time they arrived, so the time from a request to its
//! answer and to the events it causes is in the capture.
//!
//! The model of the heads and the choice of a mode are pure, and are what the
//! tests cover.

use std::sync::Arc;
use std::time::{Duration, Instant};

use wayland_client::globals::GlobalListContents;
use wayland_client::protocol::wl_output;
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols_wlr::output_management::v1::client::zwlr_output_configuration_head_v1::ZwlrOutputConfigurationHeadV1;
use wayland_protocols_wlr::output_management::v1::client::zwlr_output_configuration_v1::{
    self, ZwlrOutputConfigurationV1,
};
use wayland_protocols_wlr::output_management::v1::client::zwlr_output_head_v1::{
    self, ZwlrOutputHeadV1,
};
use wayland_protocols_wlr::output_management::v1::client::zwlr_output_manager_v1::{
    self, ZwlrOutputManagerV1,
};
use wayland_protocols_wlr::output_management::v1::client::zwlr_output_mode_v1::{
    self, ZwlrOutputModeV1,
};

use super::wayland_outputs::TRANSFORM;
use crate::capture::Gates;
use crate::cli::{CUT_GRACE, RequestedWindow};
use crate::dissector::{Descriptor, Dissector, FellShort};
use crate::record::{Correlation, Initiative, Kind, Native, Record};
use crate::timing::{self, ClockSource, Stamp};
use crate::transport::{Fault, wayland};

/// The watching dissector's mechanism.
pub(crate) const WATCH: (&str, &str) = ("wlr-output-management", "output.wlr_output_management");
/// The setting driver's mechanism.
pub(crate) const SET: (&str, &str) = ("set-wlr-output", "output.set_wlr_output");

pub(crate) const MANAGER: &str = "zwlr_output_manager_v1";

/// How long the compositor has to answer a configuration.
pub(super) const ANSWER_WAIT: Duration = Duration::from_secs(10);

/// How long the answer to a restoring configuration is waited for once the
/// command has been ended from outside. The restoring request is written
/// before any waiting, so the restoration itself does not hang on this; what
/// the wait decides is only whether the capture can say the compositor
/// answered. It is shorter than the time a driver that was ended has to hand
/// back its records, so the records always come back, with a `state_after`
/// that says the answer had not come.
pub(super) const RESTORE_WAIT_WHEN_CUT: Duration = CUT_GRACE.saturating_sub(Duration::from_secs(1));

/// How long a configuration's answer is waited for, and what the command
/// being ended from outside does to the wait.
pub(super) struct AnswerWait<'a> {
    until: Instant,
    window: &'a RequestedWindow,
    /// A test or an apply stops waiting when the command is ended, so that
    /// the restoring configuration goes out at once. A restore keeps waiting,
    /// for [`RESTORE_WAIT_WHEN_CUT`] at most from when the end was noticed.
    restoring: bool,
    noticed_cut: bool,
}

/// Why a wait for an answer ended without one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Unanswered {
    /// The time the compositor has for an answer ran out.
    OutOfTime,
    /// The command was ended from outside while the answer was awaited.
    CommandEnded,
}

impl Unanswered {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::OutOfTime => "out_of_time",
            Self::CommandEnded => "command_ended",
        }
    }

    /// The fault of a wait for `what` that ended this way. Either is a time
    /// that ran out, and nothing the compositor said.
    pub(super) fn fault(self, what: &str) -> Fault {
        Fault::timed_out(match self {
            Self::OutOfTime => format!(
                "the compositor did not answer {what} within {} seconds",
                ANSWER_WAIT.as_secs()
            ),
            Self::CommandEnded => {
                format!("the compositor had not answered {what} when the command was ended")
            }
        })
    }
}

impl<'a> AnswerWait<'a> {
    pub(super) fn begin(window: &'a RequestedWindow, purpose: Purpose) -> Self {
        Self {
            until: Instant::now() + ANSWER_WAIT,
            window,
            restoring: purpose == Purpose::Restore,
            noticed_cut: false,
        }
    }

    /// Whether the wait is over, as of `now`, and why.
    pub(super) fn over(&mut self, now: Instant) -> Option<Unanswered> {
        if self.window.is_cut() && !self.noticed_cut {
            self.noticed_cut = true;
            if !self.restoring {
                return Some(Unanswered::CommandEnded);
            }
            self.until = self.until.min(now + RESTORE_WAIT_WHEN_CUT);
        }
        if now < self.until {
            return None;
        }
        Some(if self.noticed_cut {
            Unanswered::CommandEnded
        } else {
            Unanswered::OutOfTime
        })
    }
}

/// One mode of a head.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Mode {
    pub id: u64,
    pub width: i32,
    pub height: i32,
    /// In millihertz, as the protocol sends it. Zero when it was not sent.
    pub refresh: i32,
    pub preferred: bool,
}

/// One head, as the events so far describe it. What was not sent is absent.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Head {
    pub id: u64,
    pub name: Option<String>,
    pub enabled: Option<bool>,
    pub modes: Vec<Mode>,
    pub current_mode: Option<u64>,
    pub position: Option<(i32, i32)>,
    pub transform: Option<u32>,
    pub scale: Option<f64>,
    pub finished: bool,
}

/// A mode a person asked for: A size, and a refresh rate when one was named.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ModeAsked {
    pub width: i32,
    pub height: i32,
    /// In millihertz.
    pub refresh: Option<i32>,
}

/// Read `1920x1080` or `1920x1080@59.94`.
pub(crate) fn parse_mode(text: &str) -> Result<ModeAsked, String> {
    let bad = || format!("`{text}` is not a mode: Write it as WIDTHxHEIGHT or WIDTHxHEIGHT@HZ");
    let (size, refresh) = match text.split_once('@') {
        Some((size, hz)) => (size, Some(hz)),
        None => (text, None),
    };
    let (width, height) = size.split_once(['x', 'X']).ok_or_else(bad)?;
    let width: i32 = width.trim().parse().map_err(|_| bad())?;
    let height: i32 = height.trim().parse().map_err(|_| bad())?;
    let refresh = match refresh {
        Some(hz) => {
            let hz: f64 = hz
                .trim()
                .trim_end_matches("Hz")
                .parse()
                .map_err(|_| bad())?;
            if !(1.0..=1000.0).contains(&hz) {
                return Err(bad());
            }
            Some((hz * 1000.0).round() as i32)
        }
        None => None,
    };
    if width <= 0 || height <= 0 {
        return Err(bad());
    }
    Ok(ModeAsked {
        width,
        height,
        refresh,
    })
}

/// Read a transform by the name `wl_output.transform` gives it.
pub(crate) fn parse_transform(text: &str) -> Result<u32, String> {
    TRANSFORM
        .iter()
        .find(|(_, name)| *name == text)
        .map(|(raw, _)| *raw)
        .ok_or_else(|| {
            let names: Vec<&str> = TRANSFORM.iter().map(|(_, name)| *name).collect();
            format!(
                "`{text}` is not a transform. The transforms are: {}",
                names.join(", ")
            )
        })
}

/// A refresh rate asked for in hertz matches a mode whose rate is this close,
/// in millihertz: A person writes 60 for a mode of 59.951.
const REFRESH_TOLERANCE_MHZ: i32 = 500;

impl Head {
    /// The mode the head offers for what was asked: Of the modes of that
    /// size, the one nearest the refresh rate asked for when one was, and
    /// otherwise the preferred one, or the fastest.
    pub(crate) fn find_mode(&self, asked: ModeAsked) -> Option<&Mode> {
        let of_size = self
            .modes
            .iter()
            .filter(|mode| mode.width == asked.width && mode.height == asked.height);
        if let Some(refresh) = asked.refresh {
            return of_size
                .filter(|mode| (mode.refresh - refresh).abs() <= REFRESH_TOLERANCE_MHZ)
                .min_by_key(|mode| (mode.refresh - refresh).abs());
        }
        let candidates: Vec<&Mode> = of_size.collect();
        candidates
            .iter()
            .find(|mode| mode.preferred)
            .or_else(|| candidates.iter().max_by_key(|mode| mode.refresh))
            .copied()
    }

    pub(super) fn mode(&self, id: u64) -> Option<&Mode> {
        self.modes.iter().find(|mode| mode.id == id)
    }

    /// What a configuration would have to set to put the head back as it is.
    pub(crate) fn settings_now(&self) -> Settings {
        Settings {
            mode: self.current_mode,
            scale: self.scale,
            transform: self.transform,
            position: self.position,
        }
    }

    /// Whether the head is in the state `settings` describes, in everything
    /// the settings name.
    pub(crate) fn is_as(&self, settings: &Settings) -> bool {
        let same_scale = match (settings.scale, self.scale) {
            (Some(wanted), Some(now)) => (wanted - now).abs() < 1e-4,
            (None, _) => true,
            (Some(_), None) => false,
        };
        (settings.mode.is_none() || settings.mode == self.current_mode)
            && same_scale
            && (settings.transform.is_none() || settings.transform == self.transform)
            && (settings.position.is_none() || settings.position == self.position)
    }

    /// The head's state as the fields of a record.
    pub(super) fn state_fields(&self) -> Vec<(String, Native)> {
        let mode = self.current_mode.and_then(|id| self.mode(id));
        vec![
            ("head".to_owned(), Native::U64(self.id)),
            (
                "name".to_owned(),
                self.name
                    .clone()
                    .map_or_else(|| Native::not_read("the head sent no name"), Native::Str),
            ),
            (
                "enabled".to_owned(),
                self.enabled.map_or(Native::Null, Native::Bool),
            ),
            ("mode".to_owned(), mode.map_or(Native::Null, mode_fields)),
            (
                "scale".to_owned(),
                self.scale.map_or(Native::Null, Native::F64),
            ),
            (
                "transform".to_owned(),
                self.transform.map_or(Native::Null, transform_named),
            ),
            (
                "position".to_owned(),
                self.position.map_or(Native::Null, |(x, y)| {
                    Native::Map(vec![
                        ("x".to_owned(), Native::I32(x)),
                        ("y".to_owned(), Native::I32(y)),
                    ])
                }),
            ),
        ]
    }
}

fn mode_fields(mode: &Mode) -> Native {
    Native::Map(vec![
        ("mode".to_owned(), Native::U64(mode.id)),
        ("width".to_owned(), Native::I32(mode.width)),
        ("height".to_owned(), Native::I32(mode.height)),
        ("refresh".to_owned(), Native::I32(mode.refresh)),
    ])
}

fn transform_named(raw: u32) -> Native {
    let mut fields = vec![("raw".to_owned(), Native::U32(raw))];
    if let Some((_, name)) = TRANSFORM.iter().find(|(value, _)| *value == raw) {
        fields.push(("name".to_owned(), Native::Str((*name).to_owned())));
    }
    Native::Map(fields)
}

/// What a configuration sets on one head. What is absent is left as it is.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Settings {
    /// The mode, by the head's own number for it.
    pub mode: Option<u64>,
    pub scale: Option<f64>,
    pub transform: Option<u32>,
    pub position: Option<(i32, i32)>,
}

impl Settings {
    pub(super) fn fields(&self, head: &Head) -> Native {
        let mut fields = Vec::new();
        if let Some(mode) = self.mode.and_then(|id| head.mode(id)) {
            fields.push(("mode".to_owned(), mode_fields(mode)));
        }
        if let Some(scale) = self.scale {
            fields.push(("scale".to_owned(), Native::F64(scale)));
        }
        if let Some(transform) = self.transform {
            fields.push(("transform".to_owned(), transform_named(transform)));
        }
        if let Some((x, y)) = self.position {
            fields.push((
                "position".to_owned(),
                Native::Map(vec![
                    ("x".to_owned(), Native::I32(x)),
                    ("y".to_owned(), Native::I32(y)),
                ]),
            ));
        }
        Native::Map(fields)
    }
}

/// The heads as the events so far describe them, and the serial of the last
/// `done`.
#[derive(Debug, Clone, Default)]
pub(crate) struct Heads {
    pub known: Vec<Head>,
    pub serial: Option<u32>,
    /// How many `done` events have arrived.
    pub dones: u64,
}

impl Heads {
    pub(super) fn head_mut(&mut self, id: u64) -> Option<&mut Head> {
        self.known.iter_mut().find(|head| head.id == id)
    }

    pub(crate) fn head(&self, id: u64) -> Option<&Head> {
        self.known.iter().find(|head| head.id == id)
    }

    /// The head of an output, by the name the head sent.
    pub(crate) fn by_name(&self, name: &str) -> Result<&Head, Fault> {
        self.known
            .iter()
            .find(|head| !head.finished && head.name.as_deref() == Some(name))
            .ok_or_else(|| {
                let names: Vec<&str> = self
                    .known
                    .iter()
                    .filter(|head| !head.finished)
                    .map(|head| head.name.as_deref().unwrap_or("(sent no name)"))
                    .collect();
                Fault::not_available(format!(
                    "no output is named `{name}`. Outputs the compositor manages: {}",
                    if names.is_empty() {
                        "none".to_owned()
                    } else {
                        names.join(", ")
                    }
                ))
            })
    }

    /// The first enabled head, which is what a command takes when no output
    /// was named.
    pub(crate) fn first_enabled(&self) -> Result<&Head, Fault> {
        self.known
            .iter()
            .find(|head| !head.finished && head.enabled == Some(true))
            .ok_or_else(|| Fault::not_available("the compositor manages no enabled output"))
    }
}

/// What the compositor answered a configuration with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    Succeeded,
    Failed,
    /// The state changed since the serial the configuration was built on.
    Cancelled,
}

impl Answer {
    fn label(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

struct Client {
    mechanism: (&'static str, &'static str),
    records: Vec<Record>,
    model: Heads,
    heads: Vec<ZwlrOutputHeadV1>,
    /// Each mode with the head it belongs to.
    modes: Vec<(u64, ZwlrOutputModeV1)>,
    answers: Vec<(u64, Answer)>,
    configurations: u64,
    finished: bool,
}

fn id_of(proxy: &impl Proxy) -> u64 {
    u64::from(proxy.id().protocol_id())
}

impl Client {
    fn event(&mut self, member: &str, fields: Vec<(String, Native)>, arrival_ns: u64) {
        self.records.push(Record::observed_at(
            self.mechanism,
            member,
            Kind::Event,
            Native::Map(fields),
            arrival_ns,
        ));
    }

    /// An operation of the instrument, stamped when it was asked for.
    fn op(
        &mut self,
        member: &str,
        fields: Vec<(String, Native)>,
        requested_ns: u64,
    ) -> &mut Record {
        let mut record = Record::observed_at(
            self.mechanism,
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

    fn head_of_mode(&self, mode: u64) -> Option<u64> {
        self.modes
            .iter()
            .find(|(_, proxy)| id_of(proxy) == mode)
            .map(|(head, _)| *head)
    }

    fn mode_proxy(&self, mode: u64) -> Option<&ZwlrOutputModeV1> {
        self.modes
            .iter()
            .map(|(_, proxy)| proxy)
            .find(|proxy| id_of(*proxy) == mode)
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Client {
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

impl Dispatch<ZwlrOutputManagerV1, ()> for Client {
    fn event(
        state: &mut Self,
        _proxy: &ZwlrOutputManagerV1,
        event: zwlr_output_manager_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let arrival_ns = timing::monotonic_now_ns();
        match event {
            zwlr_output_manager_v1::Event::Head { head } => {
                let id = id_of(&head);
                state.model.known.push(Head {
                    id,
                    ..Head::default()
                });
                state.heads.push(head);
                state.event(
                    "head",
                    vec![("head".to_owned(), Native::U64(id))],
                    arrival_ns,
                );
            }
            zwlr_output_manager_v1::Event::Done { serial } => {
                state.model.serial = Some(serial);
                state.model.dones += 1;
                state.event(
                    "done",
                    vec![("serial".to_owned(), Native::U32(serial))],
                    arrival_ns,
                );
                if let Some(record) = state.records.last_mut() {
                    record.correlation = Some(Correlation::Id(u64::from(serial)));
                }
            }
            zwlr_output_manager_v1::Event::Finished => {
                state.finished = true;
                state.event("finished", Vec::new(), arrival_ns);
            }
            _ => {}
        }
    }

    wayland_client::event_created_child!(Client, ZwlrOutputManagerV1, [
        zwlr_output_manager_v1::EVT_HEAD_OPCODE => (ZwlrOutputHeadV1, ()),
    ]);
}

/// The head events that describe the head and change nothing the model
/// keeps: Its description, its physical size, and what the display says of
/// itself.
fn described_only(
    event: zwlr_output_head_v1::Event,
) -> Option<(&'static str, Vec<(String, Native)>)> {
    use zwlr_output_head_v1::Event;
    let text = |key: &str, value: String| (key.to_owned(), Native::Str(value));
    Some(match event {
        Event::Description { description } => {
            ("head.description", vec![text("description", description)])
        }
        Event::PhysicalSize { width, height } => (
            "head.physical_size",
            vec![
                ("width".to_owned(), Native::I32(width)),
                ("height".to_owned(), Native::I32(height)),
            ],
        ),
        Event::Make { make } => ("head.make", vec![text("make", make)]),
        Event::Model { model } => ("head.model", vec![text("model", model)]),
        Event::SerialNumber { serial_number } => (
            "head.serial_number",
            vec![text("serial_number", serial_number)],
        ),
        Event::AdaptiveSync { state: sync } => {
            let raw: u32 = match sync {
                WEnum::Value(known) => known.into(),
                WEnum::Unknown(raw) => raw,
            };
            (
                "head.adaptive_sync",
                vec![("state".to_owned(), Native::U32(raw))],
            )
        }
        _ => return None,
    })
}

impl Dispatch<ZwlrOutputHeadV1, ()> for Client {
    fn event(
        state: &mut Self,
        proxy: &ZwlrOutputHeadV1,
        event: zwlr_output_head_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        use zwlr_output_head_v1::Event;
        let arrival_ns = timing::monotonic_now_ns();
        let id = id_of(proxy);
        let text = |key: &str, value: String| (key.to_owned(), Native::Str(value));
        let (member, mut fields): (&str, Vec<(String, Native)>) = match event {
            Event::Name { name } => {
                if let Some(head) = state.model.head_mut(id) {
                    head.name = Some(name.clone());
                }
                ("head.name", vec![text("name", name)])
            }
            Event::Mode { mode } => {
                let mode_id = id_of(&mode);
                if let Some(head) = state.model.head_mut(id) {
                    head.modes.push(Mode {
                        id: mode_id,
                        ..Mode::default()
                    });
                }
                state.modes.push((id, mode));
                ("head.mode", vec![("mode".to_owned(), Native::U64(mode_id))])
            }
            Event::Enabled { enabled } => {
                if let Some(head) = state.model.head_mut(id) {
                    head.enabled = Some(enabled != 0);
                }
                // An integer in the protocol: Zero is disabled.
                (
                    "head.enabled",
                    vec![("enabled".to_owned(), Native::I32(enabled))],
                )
            }
            Event::CurrentMode { mode } => {
                let mode_id = id_of(&mode);
                if let Some(head) = state.model.head_mut(id) {
                    head.current_mode = Some(mode_id);
                }
                (
                    "head.current_mode",
                    vec![("mode".to_owned(), Native::U64(mode_id))],
                )
            }
            Event::Position { x, y } => {
                if let Some(head) = state.model.head_mut(id) {
                    head.position = Some((x, y));
                }
                (
                    "head.position",
                    vec![
                        ("x".to_owned(), Native::I32(x)),
                        ("y".to_owned(), Native::I32(y)),
                    ],
                )
            }
            Event::Transform { transform } => {
                let raw: u32 = match transform {
                    WEnum::Value(known) => known.into(),
                    WEnum::Unknown(raw) => raw,
                };
                if let Some(head) = state.model.head_mut(id) {
                    head.transform = Some(raw);
                }
                (
                    "head.transform",
                    vec![("transform".to_owned(), transform_named(raw))],
                )
            }
            Event::Scale { scale } => {
                if let Some(head) = state.model.head_mut(id) {
                    head.scale = Some(scale);
                }
                ("head.scale", vec![("scale".to_owned(), Native::F64(scale))])
            }
            Event::Finished => {
                if let Some(head) = state.model.head_mut(id) {
                    head.finished = true;
                }
                ("head.finished", Vec::new())
            }
            other => match described_only(other) {
                Some(described) => described,
                None => return,
            },
        };
        fields.insert(0, ("head".to_owned(), Native::U64(id)));
        state.event(member, fields, arrival_ns);
    }

    wayland_client::event_created_child!(Client, ZwlrOutputHeadV1, [
        zwlr_output_head_v1::EVT_MODE_OPCODE => (ZwlrOutputModeV1, ()),
    ]);
}

impl Dispatch<ZwlrOutputModeV1, ()> for Client {
    fn event(
        state: &mut Self,
        proxy: &ZwlrOutputModeV1,
        event: zwlr_output_mode_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        use zwlr_output_mode_v1::Event;
        let arrival_ns = timing::monotonic_now_ns();
        let id = id_of(proxy);
        let head = state.head_of_mode(id);
        let mode = head
            .and_then(|head| state.model.head_mut(head))
            .and_then(|head| head.modes.iter_mut().find(|mode| mode.id == id));
        let (member, mut fields): (&str, Vec<(String, Native)>) = match event {
            Event::Size { width, height } => {
                if let Some(mode) = mode {
                    (mode.width, mode.height) = (width, height);
                }
                (
                    "mode.size",
                    vec![
                        ("width".to_owned(), Native::I32(width)),
                        ("height".to_owned(), Native::I32(height)),
                    ],
                )
            }
            Event::Refresh { refresh } => {
                if let Some(mode) = mode {
                    mode.refresh = refresh;
                }
                // In millihertz, as the protocol sends it.
                (
                    "mode.refresh",
                    vec![("refresh".to_owned(), Native::I32(refresh))],
                )
            }
            Event::Preferred => {
                if let Some(mode) = mode {
                    mode.preferred = true;
                }
                ("mode.preferred", Vec::new())
            }
            Event::Finished => ("mode.finished", Vec::new()),
            _ => return,
        };
        fields.insert(0, ("mode".to_owned(), Native::U64(id)));
        fields.insert(
            1,
            ("head".to_owned(), head.map_or(Native::Null, Native::U64)),
        );
        state.event(member, fields, arrival_ns);
    }
}

impl Dispatch<ZwlrOutputConfigurationV1, u64> for Client {
    fn event(
        state: &mut Self,
        _proxy: &ZwlrOutputConfigurationV1,
        event: zwlr_output_configuration_v1::Event,
        number: &u64,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        use zwlr_output_configuration_v1::Event;
        let arrival_ns = timing::monotonic_now_ns();
        let answer = match event {
            Event::Succeeded => Answer::Succeeded,
            Event::Failed => Answer::Failed,
            Event::Cancelled => Answer::Cancelled,
            _ => return,
        };
        state.answers.push((*number, answer));
        state.event(
            &format!("configuration.{}", answer.label()),
            vec![("configuration".to_owned(), Native::U64(*number))],
            arrival_ns,
        );
        if let Some(record) = state.records.last_mut() {
            record.correlation = Some(Correlation::Positional(*number));
        }
    }
}

delegate_noop!(Client: ignore ZwlrOutputConfigurationHeadV1);

struct Bound {
    display: wayland::Session<Client>,
    manager: ZwlrOutputManagerV1,
}

/// Connect, bind the manager, and read the state up to its first `done`.
fn bind(state: &mut Client) -> Result<Bound, Fault> {
    let mut display = wayland::connect::<Client>()?;
    let manager: ZwlrOutputManagerV1 = display.bind(1..=4, ())?;
    state.records.push(Record::observed_at(
        state.mechanism,
        "global_bound",
        Kind::Snapshot,
        Native::Map(vec![
            ("interface".to_owned(), Native::Str(MANAGER.to_owned())),
            ("version".to_owned(), Native::U32(manager.version())),
        ]),
        timing::monotonic_now_ns(),
    ));
    // The heads come with the first round trip, their modes' properties with
    // the next, and `done` closes the state.
    let deadline = Instant::now() + ANSWER_WAIT;
    while state.model.dones == 0 {
        if Instant::now() >= deadline {
            return Err(Fault::timed_out(
                "the compositor sent no `done` for the state of its outputs",
            ));
        }
        // A round trip that is not answered ends at the deadline, where the
        // check above then says what was missing.
        display.roundtrip_until(state, |now| now >= deadline)?;
    }
    Ok(Bound { display, manager })
}

fn new_client(mechanism: (&'static str, &'static str)) -> Client {
    Client {
        mechanism,
        records: Vec::new(),
        model: Heads::default(),
        heads: Vec::new(),
        modes: Vec::new(),
        answers: Vec::new(),
        configurations: 0,
        finished: false,
    }
}

/// Record the heads and their state, and their changes for as long as
/// `duration` says.
///
/// This blocks on the display socket. Call it from a blocking task.
fn watch(duration: Duration, window: &RequestedWindow) -> Result<Vec<Record>, FellShort> {
    let mut state = new_client(WATCH);
    let mut bound = match bind(&mut state) {
        Ok(bound) => bound,
        Err(fault) => return Err(FellShort::after(state.records, fault)),
    };
    if !duration.is_zero() {
        let _open = window.open(duration);
        let deadline = Instant::now() + duration;
        while Instant::now() < deadline && !window.is_cut() && !state.finished {
            if let Err(fault) =
                bound
                    .display
                    .dispatch_once(&mut state, Duration::from_millis(100), &[])
            {
                return Err(FellShort::after(state.records, fault));
            }
        }
    }
    bound.manager.stop();
    let _ = bound.display.conn.flush();
    Ok(state.records)
}

/// What a set is asked to do.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SetPlan {
    /// The output, by the name its head sends. Nothing means the first
    /// enabled one.
    pub output: Option<String>,
    pub mode: Option<ModeAsked>,
    pub scale: Option<f64>,
    pub transform: Option<u32>,
    /// Ask the compositor whether it would take the change, and apply
    /// nothing.
    pub test_only: bool,
    /// How long the change is held before the prior state is applied again.
    pub hold: Duration,
}

/// What a configuration is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Purpose {
    Test,
    Apply,
    Restore,
}

impl Purpose {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Test => "test",
            Self::Apply => "apply",
            Self::Restore => "restore",
        }
    }
}

/// How the round trip that follows a configuration's answer ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Settled {
    /// The compositor answered it, so the events the change caused, and the
    /// `done` that closes them, have been read.
    EventsRead,
    /// The wait ran out, or the command was ended, before the compositor
    /// answered it. The head's state as the client holds it may be the state
    /// before the change.
    Unanswered(Unanswered),
}

/// What a submitted configuration came to: The compositor's answer, and
/// whether the events that follow an answer were read to their end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Submitted {
    answer: Answer,
    settled: Settled,
}

/// One round trip inside what is left of a configuration's wait.
fn settle(
    bound: &mut Bound,
    state: &mut Client,
    wait: &mut AnswerWait<'_>,
) -> Result<Settled, Fault> {
    let mut ended = None;
    let trip = bound.display.roundtrip_until(state, |now| {
        ended = wait.over(now);
        ended.is_some()
    })?;
    Ok(match (trip, ended) {
        (wayland::RoundTrip::Unanswered, Some(why)) => Settled::Unanswered(why),
        _ => Settled::EventsRead,
    })
}

/// The member under which a round trip the compositor did not answer is
/// recorded: The one every Wayland client here records it under.
const UNSETTLED_MEMBER: &str = wayland::round_trip::ROUND_TRIP_UNANSWERED;

/// A round trip after a configuration's answer that the compositor did not
/// answer, as a record: Which configuration, and why the wait ended.
fn unsettled_record(state: &mut Client, number: u64, purpose: Purpose, why: Unanswered) {
    state.event(
        UNSETTLED_MEMBER,
        vec![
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
        ],
        timing::monotonic_now_ns(),
    );
}

/// Build a configuration that sets `settings` on one head and leaves every
/// other head as it is, ask for it to be tested or applied, and wait for the
/// compositor's answer. A configuration the compositor cancelled, because
/// the state changed under it, is built again once on the new serial.
///
/// Everything here waits inside the one [`AnswerWait`]: The answer, the
/// round trip for the new serial after a cancellation, and the round trip
/// for the events that follow an answer. None of them can hold the command
/// past it, and so none can keep the restoring configuration from going out.
fn submit(
    bound: &mut Bound,
    state: &mut Client,
    purpose: Purpose,
    target: u64,
    settings: &Settings,
    window: &RequestedWindow,
) -> Result<Submitted, Fault> {
    let mut wait = AnswerWait::begin(window, purpose);
    let mut answer = submit_once(bound, state, purpose, target, settings, &mut wait)?;
    if answer == Answer::Cancelled {
        // Without the new serial there is nothing to build again on.
        if let Settled::Unanswered(why) = settle(bound, state, &mut wait)? {
            return Err(why.fault(&format!(
                "a round trip for the state the {} of the configuration was cancelled over",
                purpose.label()
            )));
        }
        answer = submit_once(bound, state, purpose, target, settings, &mut wait)?;
    }
    // The events a change causes, and the `done` that closes them, follow
    // the answer. The answer stands whether or not they are read.
    let settled = settle(bound, state, &mut wait)?;
    if let Settled::Unanswered(why) = settled {
        let number = state.configurations.saturating_sub(1);
        unsettled_record(state, number, purpose, why);
    }
    Ok(Submitted { answer, settled })
}

fn submit_once(
    bound: &mut Bound,
    state: &mut Client,
    purpose: Purpose,
    target: u64,
    settings: &Settings,
    wait: &mut AnswerWait<'_>,
) -> Result<Answer, Fault> {
    let qh = bound.display.handle();
    let serial = state
        .model
        .serial
        .ok_or_else(|| Fault::failed("the compositor has sent no serial for its output state"))?;
    let number = state.configurations;
    state.configurations += 1;
    let configuration = bound.manager.create_configuration(serial, &qh, number);
    // Every head has to be named: Enabled as it is, or disabled.
    for proxy in &state.heads {
        let Some(head) = state.model.head(id_of(proxy)).filter(|head| !head.finished) else {
            continue;
        };
        if head.enabled != Some(true) {
            configuration.disable_head(proxy);
            continue;
        }
        let configured = configuration.enable_head(proxy, &qh, ());
        if head.id != target {
            continue;
        }
        if let Some(mode) = settings.mode.and_then(|id| state.mode_proxy(id)) {
            configured.set_mode(mode);
        }
        if let Some(scale) = settings.scale {
            configured.set_scale(scale);
        }
        if let Some(transform) = settings
            .transform
            .and_then(|raw| wl_output::Transform::try_from(raw).ok())
        {
            configured.set_transform(transform);
        }
        if let Some((x, y)) = settings.position {
            configured.set_position(x, y);
        }
    }
    let set = state
        .model
        .head(target)
        .map_or(Native::Null, |head| settings.fields(head));
    let requested_ns = timing::monotonic_now_ns();
    match purpose {
        Purpose::Test => configuration.test(),
        Purpose::Apply | Purpose::Restore => configuration.apply(),
    }
    bound
        .display
        .conn
        .flush()
        .map_err(|e| Fault::failed(format!("writing to the Wayland display: {e}")))?;
    let sent_ns = timing::monotonic_now_ns();
    let record = state.op(
        if purpose == Purpose::Test {
            "test"
        } else {
            "apply"
        },
        vec![
            ("configuration".to_owned(), Native::U64(number)),
            (
                "purpose".to_owned(),
                Native::Str(purpose.label().to_owned()),
            ),
            ("serial".to_owned(), Native::U32(serial)),
            ("head".to_owned(), Native::U64(target)),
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

    let answer = await_answer(bound, state, number, purpose, wait);
    configuration.destroy();
    answer
}

/// Dispatch the display's events until the compositor has answered the
/// configuration of this number, or the wait for it is over.
fn await_answer(
    bound: &mut Bound,
    state: &mut Client,
    number: u64,
    purpose: Purpose,
    wait: &mut AnswerWait<'_>,
) -> Result<Answer, Fault> {
    let answered = |state: &Client| {
        state
            .answers
            .iter()
            .find(|(of, _)| *of == number)
            .map(|(_, answer)| *answer)
    };
    loop {
        if let Some(answer) = answered(state) {
            return Ok(answer);
        }
        if let Some(why) = wait.over(Instant::now()) {
            return Err(why.fault(&format!("the {} of the configuration", purpose.label())));
        }
        bound
            .display
            .dispatch_once(state, Duration::from_millis(100), &[])?;
    }
}

/// The settings a plan asks for on a head, with the mode found among the
/// head's own.
pub(super) fn settings_of(plan: &SetPlan, head: &Head) -> Result<Settings, Fault> {
    let mode = match plan.mode {
        Some(asked) => Some(head.find_mode(asked).map(|mode| mode.id).ok_or_else(|| {
            let offered: Vec<String> = head
                .modes
                .iter()
                .map(|mode| {
                    format!(
                        "{}x{}@{:.3}",
                        mode.width,
                        mode.height,
                        f64::from(mode.refresh) / 1000.0
                    )
                })
                .collect();
            Fault::not_available(format!(
                "the output offers no mode of {}x{}{}. Its modes: {}",
                asked.width,
                asked.height,
                asked.refresh.map_or_else(String::new, |mhz| format!(
                    " at {:.3} Hz",
                    f64::from(mhz) / 1000.0
                )),
                offered.join(", ")
            ))
        })?),
        None => None,
    };
    Ok(Settings {
        mode,
        scale: plan.scale,
        transform: plan.transform,
        position: None,
    })
}

/// The state of a head, as a record: `state_before`, and `state_after` with
/// whether it is the state that was there first.
fn state_record(state: &mut Client, member: &str, head: u64, restored: Option<bool>) {
    let mut fields = state
        .model
        .head(head)
        .map(Head::state_fields)
        .unwrap_or_default();
    if let Some(restored) = restored {
        fields.push(("restored".to_owned(), Native::Bool(restored)));
    }
    state.records.push(Record::observed_at(
        state.mechanism,
        member,
        Kind::Snapshot,
        Native::Map(fields),
        timing::monotonic_now_ns(),
    ));
}

/// Test a change of one output, apply it, hold it, and put the prior state
/// back.
///
/// This blocks on the display socket. Call it from a blocking task.
fn set(plan: &SetPlan, window: &RequestedWindow) -> Result<Vec<Record>, FellShort> {
    let mut state = new_client(SET);
    let mut bound = match bind(&mut state) {
        Ok(bound) => bound,
        Err(fault) => return Err(FellShort::after(state.records, fault)),
    };
    match change_and_restore(plan, window, &mut bound, &mut state) {
        Ok(()) => Ok(state.records),
        Err(fault) => Err(FellShort::after(state.records, fault)),
    }
}

fn change_and_restore(
    plan: &SetPlan,
    window: &RequestedWindow,
    bound: &mut Bound,
    state: &mut Client,
) -> Result<(), Fault> {
    let head = match &plan.output {
        Some(name) => state.model.by_name(name)?,
        None => state.model.first_enabled()?,
    }
    .clone();
    let wanted = settings_of(plan, &head)?;
    let before = head.settings_now();
    state.op(
        "action",
        vec![
            ("action".to_owned(), Native::Str("set_output".to_owned())),
            (
                "output".to_owned(),
                head.name.clone().map_or(Native::Null, Native::Str),
            ),
            ("head".to_owned(), Native::U64(head.id)),
            ("set".to_owned(), wanted.fields(&head)),
            ("test_only".to_owned(), Native::Bool(plan.test_only)),
            (
                "hold_ms".to_owned(),
                Native::U64(plan.hold.as_millis() as u64),
            ),
        ],
        timing::monotonic_now_ns(),
    );
    state_record(state, "state_before", head.id, None);

    // Nothing is applied that the compositor has not first said it would
    // take.
    let tested = submit(bound, state, Purpose::Test, head.id, &wanted, window)?.answer;
    if tested != Answer::Succeeded {
        state_record(state, "state_after", head.id, Some(true));
        return Err(Fault::refused(format!(
            "the compositor answered the test of the configuration with `{}`: It will not take \
             this change, and nothing was applied",
            tested.label()
        )));
    }
    if plan.test_only {
        state_record(state, "state_after", head.id, Some(true));
        return Ok(());
    }

    // From here on the output may be in another state, and whatever happens
    // the state that was read first is applied again. A command that is
    // ended while the apply's answer is awaited stops waiting for it, and the
    // restoring request is written before anything else is waited for.
    let applied = submit(bound, state, Purpose::Apply, head.id, &wanted, window);
    let mut hold = Ok(());
    if matches!(
        applied,
        Ok(Submitted {
            answer: Answer::Succeeded,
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
    let restored = submit(bound, state, Purpose::Restore, head.id, &before, window);
    let is_back = state
        .model
        .head(head.id)
        .is_some_and(|now| now.is_as(&before));
    state_record(state, "state_after", head.id, Some(is_back));

    restore_outcome(restored, is_back)?;
    hold?;
    match applied?.answer {
        Answer::Succeeded => Ok(()),
        other => Err(Fault::failed(format!(
            "the compositor answered the applied configuration with `{}` after its test had \
             succeeded",
            other.label()
        ))),
    }
}

/// What the restoring configuration came to, given whether the head now
/// reads as it did before the change.
fn restore_outcome(restored: Result<Submitted, Fault>, is_back: bool) -> Result<(), Fault> {
    let not_restored = |why: String| {
        Fault::failed(format!(
            "the output's prior state could not be put back ({why}). It may still be in the \
             state this command set; `state_before` in the capture holds what it was"
        ))
    };
    match restored {
        // The events of the restored state can arrive without the answer
        // that should follow them. What the head reads as is said as it is.
        Err(fault) if is_back => Err(Fault {
            message: format!(
                "the output reads as it was before, and the restoring configuration ended \
                 without the compositor's answer ({fault})"
            ),
            ..fault
        }),
        Err(fault) => Err(not_restored(fault.to_string())),
        Ok(Submitted { answer, .. }) if answer != Answer::Succeeded => Err(not_restored(format!(
            "the compositor answered the restoring configuration with `{}`",
            answer.label()
        ))),
        Ok(_) if is_back => Ok(()),
        // The compositor took the restoring configuration, and the events
        // that would show the restored state were not read: The head is not
        // known to be anything but restored, and is not shown to be.
        Ok(Submitted {
            settled: Settled::Unanswered(why),
            ..
        }) => Err(why.fault(
            "the round trip after it answered the restoring configuration with `succeeded`, so \
             the head's state was not read again and is not shown to be what it was",
        )),
        Ok(_) => Err(not_restored(
            "the compositor took the restoring configuration and the head's state is not what \
             it was"
                .to_owned(),
        )),
    }
}

struct WatchDissector {
    descriptor: Descriptor,
    duration: Duration,
    window: Arc<RequestedWindow>,
}

#[async_trait::async_trait(?Send)]
impl Dissector for WatchDissector {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        let (duration, window) = (self.duration, Arc::clone(&self.window));
        tokio::task::spawn_blocking(move || watch(duration, &window))
            .await
            .map_err(|e| Fault::failed(format!("the output task did not finish: {e}")))?
    }
}

/// The watching dissector. It binds the manager and reads, and asks for no
/// configuration, so it has no gate.
pub(crate) fn dissector(duration: Duration, window: Arc<RequestedWindow>) -> Box<dyn Dissector> {
    Box::new(WatchDissector {
        descriptor: Descriptor {
            mechanism_id: WATCH.0,
            function: "outputs",
            transport: "wayland",
            observability: if duration.is_zero() {
                "polled"
            } else {
                "passive-evented"
            },
            finding_prefix: WATCH.1,
            gates: Gates::NONE,
        },
        duration,
        window,
    })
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

/// The driver that changes an output. A test alone changes nothing; anything
/// else changes the output's mode, scale or transform until it is put back.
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
    use crate::capture::CutShortBy;

    #[test]
    fn a_command_that_is_ended_gives_up_a_test_or_an_apply_and_goes_on_waiting_for_a_restore() {
        // The records come back inside the time a driver that was ended has.
        assert!(RESTORE_WAIT_WHEN_CUT < CUT_GRACE);
        assert!(!RESTORE_WAIT_WHEN_CUT.is_zero());

        let window = RequestedWindow::default();
        let now = Instant::now();
        for purpose in [Purpose::Test, Purpose::Apply, Purpose::Restore] {
            let mut wait = AnswerWait::begin(&window, purpose);
            assert_eq!(wait.over(now), None, "{}", purpose.label());
            assert_eq!(
                wait.over(now + ANSWER_WAIT + Duration::from_secs(1)),
                Some(Unanswered::OutOfTime)
            );
        }

        window.cut_short(CutShortBy::Interrupted);
        for purpose in [Purpose::Test, Purpose::Apply] {
            let mut wait = AnswerWait::begin(&window, purpose);
            assert_eq!(wait.over(now), Some(Unanswered::CommandEnded));
        }
        // A restore that is being waited for is not given up at once: It has
        // its shorter wait, counted from when the end was noticed.
        let mut restore = AnswerWait::begin(&window, Purpose::Restore);
        assert_eq!(restore.over(now), None);
        assert_eq!(restore.over(now + RESTORE_WAIT_WHEN_CUT / 2), None);
        assert_eq!(
            restore.over(now + RESTORE_WAIT_WHEN_CUT),
            Some(Unanswered::CommandEnded)
        );
    }

    #[test]
    fn a_wait_that_ended_is_a_timeout_whichever_way_it_ended() {
        use crate::fault::FaultKind;

        let out_of_time = Unanswered::OutOfTime.fault("the apply of the configuration");
        assert_eq!(out_of_time.kind, FaultKind::TimedOut);
        assert_eq!(
            out_of_time.message,
            "the compositor did not answer the apply of the configuration within 10 seconds"
        );
        let ended = Unanswered::CommandEnded.fault("the apply of the configuration");
        assert_eq!(ended.kind, FaultKind::TimedOut);
        assert!(ended.to_string().contains("when the command was ended"));
        assert_eq!(Unanswered::OutOfTime.label(), "out_of_time");
        assert_eq!(Unanswered::CommandEnded.label(), "command_ended");
    }

    #[test]
    fn a_round_trip_nobody_answered_is_a_record_and_leaves_the_answer_standing() {
        let mut state = new_client(SET);
        unsettled_record(&mut state, 2, Purpose::Restore, Unanswered::OutOfTime);
        let record = state.records.last().unwrap();
        assert_eq!(record.member, "round_trip_unanswered");
        assert_eq!(record.mechanism_id, "set-wlr-output");
        assert_eq!(
            record.field("configuration").and_then(Native::as_u64),
            Some(2)
        );
        assert_eq!(
            record.field("purpose").and_then(Native::as_str),
            Some("restore")
        );
        assert_eq!(
            record.field("ended_by").and_then(Native::as_str),
            Some("out_of_time")
        );
        assert_eq!(
            record.field("wait_ms").and_then(Native::as_u64),
            Some(10_000)
        );
    }

    #[test]
    fn a_restore_is_judged_by_its_answer_and_by_what_the_head_then_reads_as() {
        use crate::fault::FaultKind;

        let took = |settled| {
            Ok(Submitted {
                answer: Answer::Succeeded,
                settled,
            })
        };
        assert!(restore_outcome(took(Settled::EventsRead), true).is_ok());
        // The state is back, so a round trip nobody answered takes nothing
        // from it.
        assert!(restore_outcome(took(Settled::Unanswered(Unanswered::OutOfTime)), true).is_ok());

        // Answered `succeeded`, and the events that would show the restored
        // state were never read: A timeout, and not a claim that the output
        // was left changed.
        let unread =
            restore_outcome(took(Settled::Unanswered(Unanswered::OutOfTime)), false).unwrap_err();
        assert_eq!(unread.kind, FaultKind::TimedOut);
        let text = unread.to_string();
        assert!(
            text.contains("answered the restoring configuration with `succeeded`"),
            "{text}"
        );
        assert!(text.contains("was not read again"), "{text}");
        assert!(!text.contains("could not be put back"), "{text}");
        let ended = restore_outcome(took(Settled::Unanswered(Unanswered::CommandEnded)), false)
            .unwrap_err();
        assert_eq!(ended.kind, FaultKind::TimedOut);
        assert!(ended.to_string().contains("when the command was ended"));

        // Events read, and the head is not what it was: That is a failure.
        let changed = restore_outcome(took(Settled::EventsRead), false).unwrap_err();
        assert_eq!(changed.kind, FaultKind::Failed);
        assert!(changed.to_string().contains("could not be put back"));

        let refused = restore_outcome(
            Ok(Submitted {
                answer: Answer::Failed,
                settled: Settled::EventsRead,
            }),
            true,
        )
        .unwrap_err();
        assert!(refused.to_string().contains("`failed`"));

        // No answer at all: What the head reads as decides the wording, and
        // the kind is the wait's.
        let fault = || Err(Unanswered::OutOfTime.fault("the restore of the configuration"));
        let back = restore_outcome(fault(), true).unwrap_err();
        assert_eq!(back.kind, FaultKind::TimedOut);
        assert!(back.to_string().contains("reads as it was before"));
        let not_back = restore_outcome(fault(), false).unwrap_err();
        assert_eq!(not_back.kind, FaultKind::Failed);
    }

    #[test]
    fn the_wait_that_bounds_an_answer_bounds_the_round_trips_after_it() {
        // What `settle` asks of the wait on each turn: The one wait a
        // configuration began with, so an answer that took nine seconds
        // leaves the round trip one.
        let window = RequestedWindow::default();
        let mut wait = AnswerWait::begin(&window, Purpose::Apply);
        let began = Instant::now();
        assert_eq!(wait.over(began + ANSWER_WAIT / 2), None);
        assert_eq!(
            wait.over(began + ANSWER_WAIT + Duration::from_millis(1)),
            Some(Unanswered::OutOfTime)
        );
        // A command that is ended ends the round trip of a test or an apply
        // at once, and leaves a restore its shorter wait.
        window.cut_short(CutShortBy::Terminated);
        assert_eq!(
            AnswerWait::begin(&window, Purpose::Apply).over(began),
            Some(Unanswered::CommandEnded)
        );
        let mut restore = AnswerWait::begin(&window, Purpose::Restore);
        assert_eq!(restore.over(began), None);
        assert_eq!(
            restore.over(began + RESTORE_WAIT_WHEN_CUT + Duration::from_millis(1)),
            Some(Unanswered::CommandEnded)
        );
    }

    fn mode(id: u64, width: i32, height: i32, refresh: i32, preferred: bool) -> Mode {
        Mode {
            id,
            width,
            height,
            refresh,
            preferred,
        }
    }

    fn head() -> Head {
        Head {
            id: 5,
            name: Some("DP-1".to_owned()),
            enabled: Some(true),
            modes: vec![
                mode(10, 2560, 1440, 143_912, false),
                mode(11, 2560, 1440, 59_951, true),
                mode(12, 1920, 1080, 60_000, false),
                mode(13, 1920, 1080, 119_880, false),
            ],
            current_mode: Some(11),
            position: Some((0, 0)),
            transform: Some(0),
            scale: Some(1.0),
            finished: false,
        }
    }

    #[test]
    fn a_mode_is_read_with_or_without_a_refresh_rate() {
        assert_eq!(
            parse_mode("1920x1080"),
            Ok(ModeAsked {
                width: 1920,
                height: 1080,
                refresh: None
            })
        );
        assert_eq!(
            parse_mode("2560X1440@59.951").unwrap().refresh,
            Some(59_951)
        );
        assert_eq!(parse_mode("1280x720@60Hz").unwrap().refresh, Some(60_000));
        for bad in [
            "1920",
            "x1080",
            "1920x",
            "0x0",
            "1920x1080@",
            "1920x1080@0",
            "axb",
        ] {
            assert!(parse_mode(bad).is_err(), "{bad}");
        }
        assert_eq!(parse_transform("flipped_90"), Ok(5));
        assert!(parse_transform("sideways").unwrap_err().contains("normal"));
    }

    #[test]
    fn the_mode_nearest_the_rate_asked_for_is_found_and_none_is_made_up() {
        let head = head();
        let find = |text: &str| {
            head.find_mode(parse_mode(text).unwrap())
                .map(|mode| mode.id)
        };
        // 60 means the mode of 59.951, as a person writes it.
        assert_eq!(find("2560x1440@60"), Some(11));
        assert_eq!(find("2560x1440@144"), Some(10));
        // With no rate, the preferred mode of that size, or the fastest.
        assert_eq!(find("2560x1440"), Some(11));
        assert_eq!(find("1920x1080"), Some(13));
        assert_eq!(find("1920x1080@75"), None);
        assert_eq!(find("800x600"), None);
    }

    #[test]
    fn restoring_is_setting_what_the_head_had_and_is_checked_against_it() {
        let before = head();
        let saved = before.settings_now();
        assert_eq!(saved.mode, Some(11));
        assert!(before.is_as(&saved));

        let mut changed = before.clone();
        changed.current_mode = Some(12);
        changed.scale = Some(2.0);
        assert!(!changed.is_as(&saved));
        changed.current_mode = Some(11);
        assert!(!changed.is_as(&saved), "the scale is still another");
        changed.scale = Some(1.000_01);
        assert!(changed.is_as(&saved));
        // What the settings do not name is not compared.
        assert!(changed.is_as(&Settings::default()));
    }

    #[test]
    fn a_plan_names_a_mode_the_head_has_or_says_which_it_has() {
        let plan = |mode: &str| SetPlan {
            output: None,
            mode: Some(parse_mode(mode).unwrap()),
            scale: Some(1.5),
            transform: None,
            test_only: true,
            hold: Duration::ZERO,
        };
        let settings = settings_of(&plan("1920x1080@60"), &head()).unwrap();
        assert_eq!(settings.mode, Some(12));
        assert_eq!(settings.scale, Some(1.5));
        assert_eq!(settings.position, None);
        let fault = settings_of(&plan("640x480"), &head()).unwrap_err();
        assert_eq!(fault.kind, crate::fault::FaultKind::NotAvailable);
        assert!(
            fault.message.contains("2560x1440@59.951"),
            "{}",
            fault.message
        );
    }

    #[test]
    fn an_output_is_found_by_the_name_its_head_sent() {
        let mut gone = head();
        gone.id = 6;
        gone.name = Some("HDMI-A-1".to_owned());
        gone.finished = true;
        let heads = Heads {
            known: vec![head(), gone],
            serial: Some(3),
            dones: 1,
        };
        assert_eq!(heads.by_name("DP-1").unwrap().id, 5);
        let fault = heads.by_name("HDMI-A-1").unwrap_err();
        assert!(fault.message.contains("DP-1"), "{}", fault.message);
        assert_eq!(heads.first_enabled().unwrap().id, 5);
        assert!(Heads::default().first_enabled().is_err());
    }

    #[test]
    fn a_heads_state_is_recorded_with_its_mode_spelled_out() {
        let fields = Native::Map(head().state_fields());
        assert_eq!(fields.get("name").and_then(Native::as_str), Some("DP-1"));
        assert_eq!(
            fields.at(&["mode", "width"]).and_then(Native::as_u64),
            Some(2560)
        );
        assert_eq!(
            fields.at(&["mode", "refresh"]).and_then(Native::as_u64),
            Some(59_951)
        );
        assert_eq!(
            fields.at(&["transform", "name"]).and_then(Native::as_str),
            Some("normal")
        );
        let unnamed = Head::default();
        let fields = Native::Map(unnamed.state_fields());
        assert!(fields.get("name").unwrap().why_not_read().is_some());
        assert!(matches!(fields.get("mode"), Some(Native::Null)));
    }

    #[test]
    fn only_a_change_that_is_applied_is_a_side_effect() {
        let plan = |test_only| SetPlan {
            output: None,
            mode: None,
            scale: Some(2.0),
            transform: None,
            test_only,
            hold: Duration::ZERO,
        };
        let testing = driver(plan(true), Arc::default());
        assert!(!testing.descriptor().gates.side_effects);
        let applying = driver(plan(false), Arc::default());
        assert!(applying.descriptor().gates.side_effects);
        assert_eq!(applying.descriptor().mechanism_id, "set-wlr-output");
        let watching = dissector(Duration::ZERO, Arc::default());
        assert_eq!(watching.descriptor().gates, Gates::NONE);
        assert_eq!(watching.descriptor().mechanism_id, "wlr-output-management");
    }
}
