//! Injection as a Wayland client, through the virtual devices of wlroots
//! compositors: `zwp_virtual_keyboard_manager_v1` for keys and
//! `zwlr_virtual_pointer_manager_v1` for the pointer.
//!
//! Everything here reaches the focused window of a live desktop. Only `dsido`
//! calls it.
//!
//! A virtual keyboard has no keymap until its client gives it one, and a key
//! sent before that means nothing. `dsido` uploads the US layout
//! (`vocabulary::US_KEYMAP`), or the layout named with `--layout` by the same
//! include names, which the compositor compiles, so the key codes
//! of the shared table produce what the table says whatever layout the
//! desktop's own keyboards use. The upload is recorded with its text. The
//! compositor does not track the modifier state of a virtual keyboard from
//! its keys either: The client says it, which is the `modifiers` step.
//!
//! Neither protocol has an event, so a compositor that refuses a request says
//! so only as a protocol error. A round trip after the devices are created
//! and another after the last step bring one back if there is one.

use std::io::Write;
use std::os::fd::AsFd;
use std::time::Duration;

use wayland_client::backend::WaylandError;
use wayland_client::globals::GlobalListContents;
use wayland_client::protocol::wl_pointer;
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Dispatch, DispatchError, Proxy, QueueHandle, delegate_noop};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1,
    zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
};

use super::injection::{self, Injection, Sent, WLR};
use super::layout_tables;
use super::vocabulary::{self, ActionArgs, Step};
use crate::dissector::{Descriptor, Dissector, FellShort};
use crate::record::{Initiative, Kind, Native, Record};
use crate::timing::{self, ClockSource, Stamp};
use crate::transport::{Fault, wayland};

#[derive(clap::Parser)]
pub(crate) struct WlrInjectArgs {
    #[command(flatten)]
    pub action: ActionArgs,

    /// The keyboard layout to upload and to type a text on, as an XKB layout or layout,variant (us, gb, de, fr; default: us)
    #[arg(long, value_name = "LAYOUT[,VARIANT]")]
    pub layout: Option<String>,
}

/// Arguments for `wlr replay`: The capture whose action is sent again.
#[derive(clap::Parser)]
pub(crate) struct WlrReplayArgs {
    /// The capture `dsido <route> inject --out` wrote, whose action is sent again
    pub capture: std::path::PathBuf,
}

const KEYBOARD_MANAGER: &str = "zwp_virtual_keyboard_manager_v1";
const POINTER_MANAGER: &str = "zwlr_virtual_pointer_manager_v1";

/// `wl_keyboard.keymap_format.xkb_v1`.
const KEYMAP_FORMAT_XKB_V1: u32 = 1;

/// The `unauthorized` error of `zwp_virtual_keyboard_manager_v1`.
const KEYBOARD_UNAUTHORIZED: u32 = 0;

/// What one notch of a wheel is as an axis value, the figure libinput gives a
/// wheel click and compositors pass on.
const AXIS_VALUE_PER_NOTCH: f64 = 15.0;

/// The client holds no state: Neither protocol sends an event.
struct VirtualInput;

delegate_noop!(VirtualInput: ignore WlSeat);
delegate_noop!(VirtualInput: ZwpVirtualKeyboardManagerV1);
delegate_noop!(VirtualInput: ZwpVirtualKeyboardV1);
delegate_noop!(VirtualInput: ZwlrVirtualPointerManagerV1);
delegate_noop!(VirtualInput: ZwlrVirtualPointerV1);

impl Dispatch<WlRegistry, GlobalListContents> for VirtualInput {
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

/// A manager the instrument bound, with the version it got.
fn bound_record(interface: &str, version: u32, arrival_ns: u64) -> Record {
    Record::observed_at(
        WLR.mechanism(),
        "global_bound",
        Kind::Op {
            initiative: Initiative::ProtocolPush,
        },
        Native::Map(vec![
            ("interface".to_owned(), Native::Str(interface.to_owned())),
            ("version".to_owned(), Native::U32(version)),
        ]),
        arrival_ns,
    )
}

/// The symbols of the keymap an injection uploads: Those of the layout it
/// names, or of the US layout.
fn symbols_of(injection: &Injection) -> (&'static str, &'static str) {
    let table = injection.layout.unwrap_or(&layout_tables::US);
    (table.name, table.symbols)
}

/// The keymap the instrument uploaded: Its own, by name and in full.
fn keymap_record(layout: &str, text: &str, size: u32, arrival_ns: u64) -> Record {
    injection::keymap_record(
        &WLR,
        vec![
            (
                "whose".to_owned(),
                Native::Str(
                    "uploaded by the instrument to its virtual keyboard, and compiled by the \
                     compositor"
                        .to_owned(),
                ),
            ),
            (
                "layout".to_owned(),
                Native::Str(vocabulary::keymap_name(layout)),
            ),
            (
                "format".to_owned(),
                Native::Map(vec![
                    ("raw".to_owned(), Native::U32(KEYMAP_FORMAT_XKB_V1)),
                    ("name".to_owned(), Native::Str("xkb_v1".to_owned())),
                ]),
            ),
            ("size".to_owned(), Native::U32(size)),
            ("text".to_owned(), Native::Str(text.to_owned())),
        ],
        arrival_ns,
    )
}

/// A dispatch error as a fault. A protocol error names the object it was
/// raised on, which is how a refusal is told from a breakage.
fn fault_of_dispatch(error: &DispatchError, doing: &str) -> Fault {
    let DispatchError::Backend(WaylandError::Protocol(raised)) = error else {
        return Fault::failed(format!("{doing}: {error}"));
    };
    if raised.object_interface == KEYBOARD_MANAGER && raised.code == KEYBOARD_UNAUTHORIZED {
        return Fault::refused(format!(
            "{doing}: The compositor answered `unauthorized` to creating a virtual keyboard, \
             which is how it refuses a client it does not let inject keys"
        ));
    }
    Fault::failed(format!(
        "{doing}: The compositor raised protocol error {} on {}: {}",
        raised.code, raised.object_interface, raised.message
    ))
}

fn broken(doing: &str) -> impl Fn(WaylandError) -> Fault + '_ {
    move |error| Fault::failed(format!("{doing}: {error}"))
}

/// The virtual keyboard, with its keymap uploaded. The file behind the keymap
/// is kept until the compositor has read it.
struct Keyboard {
    device: ZwpVirtualKeyboardV1,
    _keymap: std::fs::File,
}

fn create_keyboard(
    display: &wayland::Session<VirtualInput>,
    seat: &WlSeat,
    (layout, symbols): (&str, &str),
    records: &mut Vec<Record>,
) -> Result<Keyboard, Fault> {
    let manager: ZwpVirtualKeyboardManagerV1 = display.bind(1..=1, ())?;
    records.push(bound_record(
        KEYBOARD_MANAGER,
        manager.version(),
        timing::monotonic_now_ns(),
    ));
    let device = manager.create_virtual_keyboard(seat, &display.handle(), ());

    // A keymap travels as a file the receiver maps, and is a string that
    // ends in a zero byte, which its size counts.
    let unwritable = |error: std::io::Error| {
        Fault::failed(format!(
            "writing the keymap to a file for the compositor: {error}"
        ))
    };
    let text = vocabulary::keymap_text(symbols);
    let mut keymap = tempfile::tempfile().map_err(unwritable)?;
    keymap
        .write_all(text.as_bytes())
        .and_then(|()| keymap.write_all(&[0]))
        .and_then(|()| keymap.flush())
        .map_err(unwritable)?;
    let size = text.len() as u32 + 1;
    device.keymap(KEYMAP_FORMAT_XKB_V1, keymap.as_fd(), size);
    records.push(keymap_record(
        layout,
        &text,
        size,
        timing::monotonic_now_ns(),
    ));
    Ok(Keyboard {
        device,
        _keymap: keymap,
    })
}

fn create_pointer(
    display: &wayland::Session<VirtualInput>,
    seat: &WlSeat,
    records: &mut Vec<Record>,
) -> Result<ZwlrVirtualPointerV1, Fault> {
    let manager: ZwlrVirtualPointerManagerV1 = display.bind(1..=2, ())?;
    records.push(bound_record(
        POINTER_MANAGER,
        manager.version(),
        timing::monotonic_now_ns(),
    ));
    Ok(manager.create_virtual_pointer(Some(seat), &display.handle(), ()))
}

/// Write one step's requests. What the route adds to the step's record comes
/// back, or nothing when the device the step needs was not created, which
/// the plan rules out.
fn request(
    step: Step,
    time_ms: u32,
    extent: vocabulary::Extent,
    keyboard: Option<&Keyboard>,
    pointer: Option<&ZwlrVirtualPointerV1>,
) -> Option<Vec<(String, Native)>> {
    let mut native = vec![("time_ms".to_owned(), Native::U32(time_ms))];
    match step {
        Step::Key { code, pressed } => {
            keyboard?.device.key(time_ms, code, u32::from(pressed));
        }
        Step::Modifiers { depressed } => {
            keyboard?.device.modifiers(depressed, 0, 0, 0);
            // The request carries no time.
            native.clear();
        }
        Step::Button { code, pressed } => {
            let state = if pressed {
                wl_pointer::ButtonState::Pressed
            } else {
                wl_pointer::ButtonState::Released
            };
            let pointer = pointer?;
            pointer.button(time_ms, code, state);
            pointer.frame();
        }
        Step::MotionAbsolute { x, y } => {
            let pointer = pointer?;
            pointer.motion_absolute(time_ms, x, y, extent.width, extent.height);
            pointer.frame();
        }
        Step::Motion { dx, dy } => {
            let pointer = pointer?;
            pointer.motion(time_ms, f64::from(dx), f64::from(dy));
            pointer.frame();
        }
        Step::Scroll {
            horizontal,
            notches,
        } => {
            let axis = if horizontal {
                wl_pointer::Axis::HorizontalScroll
            } else {
                wl_pointer::Axis::VerticalScroll
            };
            let value = f64::from(notches) * AXIS_VALUE_PER_NOTCH;
            let pointer = pointer?;
            pointer.axis_source(wl_pointer::AxisSource::Wheel);
            pointer.axis_discrete(time_ms, axis, value, notches);
            pointer.frame();
            native.push(("axis_value".to_owned(), Native::F64(value)));
            native.push(("axis_source".to_owned(), Native::Str("wheel".to_owned())));
        }
        // A pause sends nothing. Neither does a touch: The route has no
        // protocol for one, and an action that touches is refused before
        // anything is opened.
        Step::Pause { .. }
        | Step::TouchDown { .. }
        | Step::TouchMotion { .. }
        | Step::TouchUp { .. } => return None,
    }
    Some(native)
}

/// Take the virtual devices away again, once the compositor has read the
/// steps.
fn destroy_devices(
    conn: &wayland_client::Connection,
    keyboard: Option<&Keyboard>,
    pointer: Option<&ZwlrVirtualPointerV1>,
) -> Result<(), Fault> {
    if let Some(keyboard) = keyboard {
        keyboard.device.destroy();
    }
    if let Some(pointer) = pointer {
        pointer.destroy();
    }
    conn.flush()
        .map_err(broken("writing to the Wayland display"))?;
    Ok(())
}

/// Why a touch does not go through this route. It is how the route is made
/// and says nothing of the compositor.
fn no_touch_protocol() -> Fault {
    Fault::not_available(
        "the wlroots route has no touch protocol: Its two protocols create a virtual keyboard \
         (virtual-keyboard-unstable-v1) and a virtual pointer (wlr-virtual-pointer-unstable-v1), \
         and neither has a request that sends a touch. Nothing was opened and nothing was sent. \
         A touch goes through `dsido eis inject` or `dsido kernel inject`",
    )
}

/// Create the devices the plan needs, send its steps and wait for the
/// compositor to have read them.
///
/// This blocks on the display socket. Call it from a blocking task.
///
/// Each record is added to `records` as it is made, so that what was sent
/// before a step went wrong is kept.
fn inject(injection: &Injection, records: &mut Vec<Record>) -> Result<(), Fault> {
    if injection::touches(&injection.plan) {
        // What was asked for is on record, and nothing is opened for it.
        records.push(injection::action_record(
            &WLR,
            injection,
            timing::monotonic_now_ns(),
        ));
        return Err(no_touch_protocol());
    }
    let mut display = wayland::connect::<VirtualInput>()?;
    let mut state = VirtualInput;
    records.push(injection::action_record(
        &WLR,
        injection,
        timing::monotonic_now_ns(),
    ));

    let steps = &injection.plan.steps;
    let needs_keyboard = injection::presses_keys(&injection.plan);
    let needs_pointer = steps.iter().any(|step| {
        matches!(
            step,
            Step::Button { .. }
                | Step::MotionAbsolute { .. }
                | Step::Motion { .. }
                | Step::Scroll { .. }
        )
    });
    let seat: WlSeat = display.bind(1..=9, ())?;
    let keyboard = needs_keyboard
        .then(|| create_keyboard(&display, &seat, symbols_of(injection), records))
        .transpose()?;
    let pointer = needs_pointer
        .then(|| create_pointer(&display, &seat, records))
        .transpose()?;
    // A compositor that refuses the keyboard, or cannot compile the keymap,
    // says so here and not at the first key.
    let unanswered = display.roundtrip_within_or(
        &mut state,
        "creating the virtual devices",
        || false,
        |e| fault_of_dispatch(e, "creating the virtual devices"),
    )?;
    if let Some(unanswered) = unanswered {
        records.push(unanswered.record(WLR.mechanism(), timing::monotonic_now_ns()));
        return Err(unanswered.fault());
    }

    let mut seq = 0u64;
    for step in steps {
        if let Step::Pause { ms } = step {
            std::thread::sleep(Duration::from_millis(*ms));
            continue;
        }
        let requested_ns = timing::monotonic_now_ns();
        // The protocols take a time in milliseconds with no fixed start, as
        // `wl_pointer` and `wl_keyboard` events carry one. The instrument's
        // clock is what is sent, cut to the 32 bits the field has.
        let time_ms = (requested_ns / 1_000_000) as u32;
        let Some(native) = request(
            *step,
            time_ms,
            injection.extent,
            keyboard.as_ref(),
            pointer.as_ref(),
        ) else {
            continue;
        };
        display
            .conn
            .flush()
            .map_err(broken("writing to the Wayland display"))?;
        let carries_time = !matches!(step, Step::Modifiers { .. });
        let written = Sent {
            step: *step,
            seq,
            requested_ns,
            written_ns: timing::monotonic_now_ns(),
            protocol: carries_time.then(|| Stamp {
                clock: ClockSource::ClientMonotonic,
                value_ns: u64::from(time_ms) * 1_000_000,
                role: "time".to_owned(),
            }),
            native,
        };
        records.extend(injection::step_record(&WLR, &written, injection.extent));
        seq += 1;
    }

    // The requests are read when this comes back, and an error one of them
    // raised comes back with it.
    let unanswered = display.roundtrip_within_or(
        &mut state,
        "the steps that were sent",
        || false,
        |e| fault_of_dispatch(e, "sending the steps"),
    )?;
    if let Some(unanswered) = unanswered {
        records.push(unanswered.record(WLR.mechanism(), timing::monotonic_now_ns()));
        return Err(steps_not_shown_read(&unanswered));
    }
    destroy_devices(&display.conn, keyboard.as_ref(), pointer.as_ref())
}

/// The fault of the round trip after the steps going unanswered. The steps
/// were written, and their records stand: What is missing is the answer that
/// shows the compositor read them, and any error one of them raised.
fn steps_not_shown_read(unanswered: &wayland::round_trip::Unanswered) -> Fault {
    let fault = unanswered.fault();
    Fault {
        message: format!(
            "{}. The steps were written, and nothing shows that the compositor read them",
            fault.message
        ),
        ..fault
    }
}

struct WlrInjector {
    descriptor: Descriptor,
    injection: Injection,
}

#[async_trait::async_trait(?Send)]
impl Dissector for WlrInjector {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        let injection = self.injection.clone();
        tokio::task::spawn_blocking(move || {
            let mut records = Vec::new();
            match inject(&injection, &mut records) {
                Ok(()) => Ok(records),
                Err(fault) => Err(FellShort::after(records, fault)),
            }
        })
        .await
        .map_err(|e| Fault::failed(format!("the injection task did not finish: {e}")))?
    }
}

/// The injector of the wlroots route.
pub(crate) fn injector(injection: Injection) -> Box<dyn Dissector> {
    Box::new(WlrInjector {
        descriptor: WLR.descriptor(),
        injection,
    })
}

#[cfg(test)]
mod tests {
    use wayland_client::backend::protocol::ProtocolError;

    use super::*;
    use crate::transport::FaultKind;

    fn protocol_error(interface: &str, code: u32) -> DispatchError {
        DispatchError::Backend(WaylandError::Protocol(ProtocolError {
            code,
            object_id: 7,
            object_interface: interface.to_owned(),
            message: "said the compositor".to_owned(),
        }))
    }

    #[test]
    fn steps_whose_round_trip_went_unanswered_are_written_and_not_shown_read() {
        use crate::transport::wayland::round_trip::{EndedBy, Unanswered};

        let unanswered = Unanswered {
            purpose: "the steps that were sent",
            ended_by: EndedBy::OutOfTime,
            wait: Duration::from_secs(10),
        };
        let fault = steps_not_shown_read(&unanswered);
        assert_eq!(fault.kind, FaultKind::TimedOut);
        assert_eq!(
            fault.message,
            "the compositor did not answer the round trip for the steps that were sent within \
             10 seconds. The steps were written, and nothing shows that the compositor read them"
        );
        let record = unanswered.record(WLR.mechanism(), 7);
        assert_eq!(record.mechanism_id, "inject-wlr");
        assert_eq!(record.member, "round_trip_unanswered");
    }

    #[test]
    fn an_unauthorized_keyboard_is_a_refusal_and_any_other_error_a_failure() {
        let refused = fault_of_dispatch(&protocol_error(KEYBOARD_MANAGER, 0), "creating");
        assert_eq!(refused.kind, FaultKind::Refused);
        assert!(refused.message.contains("unauthorized"));

        let other = fault_of_dispatch(&protocol_error(POINTER_MANAGER, 0), "sending");
        assert_eq!(other.kind, FaultKind::Failed);
        assert!(other.message.contains(POINTER_MANAGER));
        assert!(other.message.contains("said the compositor"));

        let another_code = fault_of_dispatch(&protocol_error(KEYBOARD_MANAGER, 3), "creating");
        assert_eq!(another_code.kind, FaultKind::Failed);
    }

    #[test]
    fn the_keymap_record_names_whose_it_is_and_holds_the_text_that_was_uploaded() {
        let record = keymap_record("us", vocabulary::US_KEYMAP, 200, 5);
        assert_eq!(record.member, "keymap");
        assert_eq!(record.mechanism_id, "inject-wlr");
        assert!(
            record
                .field("whose")
                .and_then(Native::as_str)
                .unwrap()
                .starts_with("uploaded by the instrument")
        );
        assert_eq!(
            record.field("layout").and_then(Native::as_str),
            Some("rules evdev, model pc105, layout us")
        );
        assert_eq!(
            record
                .payload
                .at(&["format", "name"])
                .and_then(Native::as_str),
            Some("xkb_v1")
        );
        assert_eq!(
            record.field("text").and_then(Native::as_str),
            Some(vocabulary::US_KEYMAP)
        );
    }

    #[test]
    fn a_step_whose_device_was_not_created_sends_nothing() {
        let extent = vocabulary::Extent {
            width: 10,
            height: 10,
        };
        let key = Step::Key {
            code: 30,
            pressed: true,
        };
        assert!(request(key, 1, extent, None, None).is_none());
        assert!(request(Step::Pause { ms: 1 }, 1, extent, None, None).is_none());
    }

    #[test]
    fn the_route_changes_the_machine_and_asks_nobody() {
        let gates = WLR.descriptor().gates;
        assert!(gates.side_effects);
        assert!(!gates.permission_dialog && !gates.needs_privilege);
    }

    #[test]
    fn a_touch_is_refused_before_anything_is_opened_and_says_the_route_has_none() {
        use crate::drive::vocabulary::{Action, Point, Touch};

        let tap = Injection::of(
            Action::Touch(Touch::Tap {
                at: Point { x: 10, y: 20 },
            }),
            vocabulary::Extent {
                width: 1920,
                height: 1080,
            },
        );
        let mut records = Vec::new();
        // No display is connected to: The refusal comes first.
        let refused = inject(&tap, &mut records).unwrap_err();
        assert_eq!(refused.kind, FaultKind::NotAvailable);
        assert!(refused.message.contains("no touch protocol"), "{refused}");
        assert!(refused.message.contains("dsido kernel inject"), "{refused}");
        // What was asked for is on record all the same.
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].member, "action");
        assert_eq!(
            records[0].field("action").and_then(Native::as_str),
            Some("touch")
        );
        let extent = vocabulary::Extent {
            width: 1,
            height: 1,
        };
        assert!(request(Step::TouchUp { id: 0 }, 1, extent, None, None).is_none());
    }
}
