//! `dsido-uinput`: The helper that creates a uinput device and writes input
//! events to it.
//!
//! It is the only program of the toolkit that opens `/dev/uinput`, and so the
//! only one that may need more rights than the logged-in user has. `dsido`
//! starts it and never takes those rights itself. It is small on purpose:
//! One request in, one device, the steps, and out.
//!
//! How privilege is checked. The right this helper needs is exactly one, to
//! open `/dev/uinput` for writing, and the kernel decides it. So the helper
//! reports who it runs as and what the node's owner and mode are, and then
//! tries the open. A refusal is reported as a refusal, with those facts and
//! with what would grant the right. The helper never changes a permission,
//! never loads a kernel module, and never asks for a password: Whoever starts
//! it decides what it runs as.
//!
//! A touch gets a device of its own kind: A touchscreen as the kernel's
//! multitouch protocol B describes one (`Documentation/input/multi-touch-protocol.rst`),
//! with a slot for each touch point, a tracking id, the two position axes,
//! `BTN_TOUCH` and the property `INPUT_PROP_DIRECT`. An action is one kind of
//! thing, so such a device has nothing of a keyboard or a pointer.
//!
//! What was looked at after a drag was not seen on Sway 1.9 (2026-11-28),
//! right after a tap through a device of the same making that was, and what
//! the code showed of each:
//!
//! - **The frames.** Each step is one `emit` of the `evdev` crate (0.13.2),
//!   which writes the step's events and then a `SYN_REPORT` (its
//!   `uinput.rs`). So every step is a frame of its own.
//! - **The pacing.** A drag was never one burst: The plan holds a pause
//!   after the finger goes down and after each motion, which this helper
//!   sleeps through. The pause between motions is now the user's to set
//!   (`--step-ms`).
//! - **Tracking ids and slots.** Each run of the helper makes a new device
//!   and a new `Contacts`, so the first contact of every device is tracking
//!   id 0 in slot 0, and nothing of an earlier run is carried over by this
//!   helper. That the kernel keeps a device's slots with the device and
//!   makes every slot of a new one empty is how its multitouch code is
//!   remembered (`input_mt_init_slots`); the kernel's source is not on the
//!   development machine and was not read. What a compositor keeps of a
//!   device that went away is not something this helper can read.
//! - **The ranges.** The two position axes go from 0 to the extent less one.
//!   libinput 1.28.1 holds the message `kernel bug: device has min == max on
//!   %s` (read from the library file on the development machine; its source
//!   and its documentation are not on it), so an extent of 1 would make an
//!   axis it turns away, and a touch is now refused for one.
//! - **The resolution.** The axes were made with a resolution of 0. The
//!   same library holds `kernel has only x or y resolution, not both` and
//!   `no resolution or size hints, assuming a size of %dx%dmm`, and nothing
//!   that says a device without one is turned away; the tap that was seen
//!   went through such a device. Whether a touchscreen without a resolution
//!   is treated otherwise than one with it could not be verified here. The
//!   axes now have one ([`TOUCH_UNITS_PER_MM`], in the units a millimeter
//!   `linux/input.h` gives for the resolution of a main axis), so that the
//!   device has a size as a real touchscreen has.
//! - **`ABS_X` and `ABS_Y`.** This device has the multitouch axes and not
//!   the two single-touch ones, which a touchscreen may have beside them.
//!   Whether a reader needs them could not be verified here; the tap that
//!   was seen says libinput on that machine did not.
//! - **The times.** The device was given `--settle-ms` before the first
//!   step, 500 ms unless said otherwise, and a fixed 100 ms after the last
//!   before it was removed. The time after is now the user's to set too
//!   (`--settle-after-ms`), and the last report holds when the first and the
//!   last frame were written and when the device was let go. The settle is
//!   a report of its own (`settled`), and a step's `requested` is read after
//!   it and after any go-ahead, so that no step's figure holds either.
//!
//! None of these explains the drag by itself. What does is in the witness:
//! It asked for `wl_touch` once and kept it when the tap's device went away
//! and took the seat's touch capability with it (see `dissect/input/witness`).
//!
//! What it refuses outright. Running with an effective user or group other
//! than its real one, which is what a set-user-ID installation gives: It is
//! not written to be trusted with rights its caller lacks through the file
//! system. A request that is not the shared vocabulary, or goes past the
//! bounds in `drive::kernel_protocol`.

use std::io::{BufRead, Write};
use std::path::Path;
use std::time::Duration;

use evdev::uinput::VirtualDevice;
use evdev::{
    AbsInfo, AbsoluteAxisCode, AttributeSet, EventType, InputEvent, KeyCode, PropType,
    RelativeAxisCode, UinputAbsSetup,
};

use crate::drive::kernel_protocol::{self as protocol, DEVICE_NAME, Report, Request, UINPUT_NODE};
use crate::drive::vocabulary::{BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, Step};
use crate::timing::monotonic_now_ns;
use crate::transport::host;

/// The highest key code of an ordinary keyboard. A device that has all of
/// them is what udev and libinput take for a keyboard.
const LAST_KEYBOARD_KEY: u16 = 248;

/// The resolution the two position axes of the touch device are made with,
/// in units a millimeter. A unit is one position of the extent, so at 4 an
/// extent of 1920 by 1080 is a surface of 480 by 270 mm, about 100 positions
/// an inch, which is what a monitor of that many pixels is.
const TOUCH_UNITS_PER_MM: i32 = 4;

const USAGE: &str = "dsido-uinput: The uinput helper of dsido.\n\n\
    It takes no arguments. It reads one request from standard input, creates one uinput device,\n\
    writes the request's steps to it and removes it, reporting each as a line of JSON on\n\
    standard output. A request may ask it to wait after the settle for the line `go` on\n\
    standard input before the first step. Start it through `dsido kernel inject`.\n\n\
    It needs the right to open /dev/uinput for writing and checks nothing else. It changes no\n\
    permission, loads no kernel module, and refuses to run set-user-ID.\n\n\
    Exit codes: 0 done, 1 failed, 2 not a request it takes, 3 refused, 4 no uinput here.\n";

fn emit(report: &Report) {
    // A reader that has gone away leaves nobody to tell.
    if let Ok(line) = serde_json::to_string(report) {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
    }
}

/// Who the helper runs as and what the node is, as the first report.
fn privilege(ids: &host::ProcessIds, node: Option<host::Ownership>) -> Report {
    Report::Privilege {
        real_uid: ids.real_uid,
        effective_uid: ids.effective_uid,
        real_gid: ids.real_gid,
        effective_gid: ids.effective_gid,
        node: UINPUT_NODE.to_owned(),
        node_present: node.is_some(),
        node_mode: node.map(|n| n.mode),
        node_uid: node.map(|n| n.uid),
        node_gid: node.map(|n| n.gid),
    }
}

/// Why the helper will not go on as the user it runs as, when it will not.
fn refusal_before_opening(ids: &host::ProcessIds) -> Option<Report> {
    if ids.real_uid != ids.effective_uid || ids.real_gid != ids.effective_gid {
        return Some(Report::Refused {
            message: format!(
                "this helper is running set-user-ID or set-group-ID (real user {}, effective \
                 user {}; real group {}, effective group {}) and does not run that way. Start \
                 it as the user that may open {UINPUT_NODE}",
                ids.real_uid, ids.effective_uid, ids.real_gid, ids.effective_gid
            ),
        });
    }
    None
}

/// The open of the node going wrong, as the report that ends the helper.
fn open_failed(
    error: &std::io::Error,
    ids: &host::ProcessIds,
    node: Option<host::Ownership>,
) -> Report {
    match error.kind() {
        std::io::ErrorKind::PermissionDenied => {
            let owned = node.map_or_else(
                || "its owner and mode were not read".to_owned(),
                |n| {
                    format!(
                        "it belongs to user {} and group {} with mode {:04o}",
                        n.uid, n.gid, n.mode
                    )
                },
            );
            Report::Refused {
                message: format!(
                    "user {} may not open {UINPUT_NODE} for writing: {owned}. Start the helper \
                     as a user that may (root, or a member of the node's group when the mode \
                     lets the group write). The helper changes no permission",
                    ids.effective_uid
                ),
            }
        }
        std::io::ErrorKind::NotFound => not_available(),
        _ => Report::Failed {
            message: format!("opening {UINPUT_NODE}: {error}"),
        },
    }
}

fn not_available() -> Report {
    Report::NotAvailable {
        message: format!(
            "{UINPUT_NODE} does not exist: The kernel's uinput module is not loaded or is not \
             built. The helper loads no module"
        ),
    }
}

/// One thing a device has to be able to do, in the kernel's terms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Need {
    Keyboard,
    Buttons,
    Relative,
    Wheel,
    Absolute,
    /// A touchscreen with multitouch slots.
    Touch,
}

/// `BTN_TOUCH` of `linux/input-event-codes.h`: A finger is on the surface.
const BTN_TOUCH: u16 = 0x14a;

/// The highest tracking id the device declares. Each contact gets the next
/// one, and a request holds far fewer contacts than this.
const LAST_TRACKING_ID: i32 = 65_535;

/// What a set of steps needs of the device.
#[derive(Debug, Default, PartialEq, Eq)]
struct Needs(std::collections::BTreeSet<Need>);

fn needs_of(steps: &[Step]) -> Needs {
    let mut needs = Needs::default();
    for step in steps {
        let need = match step {
            Step::Key { .. } => Need::Keyboard,
            Step::Button { .. } => Need::Buttons,
            Step::Motion { .. } => Need::Relative,
            Step::Scroll { .. } => Need::Wheel,
            Step::MotionAbsolute { .. } => Need::Absolute,
            Step::TouchDown { .. } | Step::TouchMotion { .. } | Step::TouchUp { .. } => Need::Touch,
            Step::Modifiers { .. } | Step::Pause { .. } => continue,
        };
        needs.0.insert(need);
    }
    needs
}

impl Needs {
    fn has(&self, need: Need) -> bool {
        self.0.contains(&need)
    }

    /// A device that moves or scrolls has the buttons too: A pointer with no
    /// button is not taken for a pointer.
    fn pointer(&self) -> bool {
        [Need::Buttons, Need::Relative, Need::Wheel, Need::Absolute]
            .iter()
            .any(|need| self.has(*need))
    }

    /// The capabilities by the names the report gives them.
    fn names(&self) -> Vec<String> {
        [
            (self.has(Need::Keyboard), "keys 1 to 248"),
            (self.pointer(), "buttons left, right and middle"),
            (self.has(Need::Relative), "REL_X and REL_Y"),
            (self.has(Need::Wheel), "REL_WHEEL and REL_HWHEEL"),
            (self.has(Need::Absolute), "ABS_X and ABS_Y"),
            (
                self.has(Need::Touch),
                "multitouch slots (type B): ABS_MT_SLOT, ABS_MT_TRACKING_ID, ABS_MT_POSITION_X \
                 and ABS_MT_POSITION_Y, with BTN_TOUCH and INPUT_PROP_DIRECT",
            ),
        ]
        .into_iter()
        .filter(|(needed, _)| *needed)
        .map(|(_, name)| name.to_owned())
        .collect()
    }
}

/// The highest value of an axis that holds positions in an extent of `size`.
fn highest(size: u32) -> i32 {
    // The bounds were checked: An extent is at most 65535.
    i32::try_from(size.saturating_sub(1)).unwrap_or(i32::MAX)
}

/// The absolute axes a device for these needs is made with, each with its
/// range and resolution. It is what the device is built from and what the
/// report says of it, so the two cannot differ.
fn axes_of(needs: &Needs, request: &Request) -> Vec<(AbsoluteAxisCode, protocol::Axis)> {
    let made_with = |code: AbsoluteAxisCode, name: &str, maximum: i32, resolution: i32| {
        (
            code,
            protocol::Axis {
                name: name.to_owned(),
                minimum: 0,
                maximum,
                resolution,
            },
        )
    };
    let (width, height) = (
        highest(request.extent.width),
        highest(request.extent.height),
    );
    let mut axes = Vec::new();
    if needs.has(Need::Absolute) {
        axes.push(made_with(AbsoluteAxisCode::ABS_X, "ABS_X", width, 0));
        axes.push(made_with(AbsoluteAxisCode::ABS_Y, "ABS_Y", height, 0));
    }
    if needs.has(Need::Touch) {
        // A touchscreen as the kernel's multitouch protocol B describes one:
        // A slot for each contact, a tracking id that says which contact a
        // slot holds, and the position of each.
        let last_slot = i32::try_from(protocol::MAX_TOUCH_ID).unwrap_or(0);
        axes.push(made_with(
            AbsoluteAxisCode::ABS_MT_SLOT,
            "ABS_MT_SLOT",
            last_slot,
            0,
        ));
        axes.push(made_with(
            AbsoluteAxisCode::ABS_MT_TRACKING_ID,
            "ABS_MT_TRACKING_ID",
            LAST_TRACKING_ID,
            0,
        ));
        axes.push(made_with(
            AbsoluteAxisCode::ABS_MT_POSITION_X,
            "ABS_MT_POSITION_X",
            width,
            TOUCH_UNITS_PER_MM,
        ));
        axes.push(made_with(
            AbsoluteAxisCode::ABS_MT_POSITION_Y,
            "ABS_MT_POSITION_Y",
            height,
            TOUCH_UNITS_PER_MM,
        ));
    }
    axes
}

fn build(needs: &Needs, request: &Request) -> std::io::Result<VirtualDevice> {
    let mut keys = AttributeSet::<KeyCode>::new();
    if needs.has(Need::Keyboard) {
        for code in 1..=LAST_KEYBOARD_KEY {
            keys.insert(KeyCode(code));
        }
    }
    if needs.pointer() {
        for code in [BTN_LEFT, BTN_RIGHT, BTN_MIDDLE] {
            keys.insert(KeyCode(code as u16));
        }
    }
    if needs.has(Need::Touch) {
        keys.insert(KeyCode(BTN_TOUCH));
    }
    // A code the request names past those is added, so that it is not
    // dropped by the kernel without a word.
    for step in &request.steps {
        if let Step::Key { code, .. } | Step::Button { code, .. } = step {
            keys.insert(KeyCode(*code as u16));
        }
    }
    let mut builder = VirtualDevice::builder()?
        .name(DEVICE_NAME)
        .with_keys(&keys)?;
    let mut axes = AttributeSet::<RelativeAxisCode>::new();
    if needs.has(Need::Relative) {
        axes.insert(RelativeAxisCode::REL_X);
        axes.insert(RelativeAxisCode::REL_Y);
    }
    if needs.has(Need::Wheel) {
        axes.insert(RelativeAxisCode::REL_WHEEL);
        axes.insert(RelativeAxisCode::REL_HWHEEL);
    }
    if needs.has(Need::Relative) || needs.has(Need::Wheel) {
        builder = builder.with_relative_axes(&axes)?;
    }
    for (code, axis) in axes_of(needs, request) {
        builder = builder.with_absolute_axis(&UinputAbsSetup::new(
            code,
            AbsInfo::new(0, axis.minimum, axis.maximum, 0, 0, axis.resolution),
        ))?;
    }
    if needs.has(Need::Touch) {
        // `INPUT_PROP_DIRECT` says the surface is the screen, which is what
        // tells a touchscreen from a touchpad.
        let mut properties = AttributeSet::<PropType>::new();
        properties.insert(PropType::DIRECT);
        builder = builder.with_properties(&properties)?;
    }
    builder.build()
}

/// The contacts of a multitouch device as the steps go by: Which touch
/// points are down, and the tracking id the next contact gets.
#[derive(Debug, Default)]
struct Contacts {
    down: std::collections::BTreeSet<u32>,
    next_tracking_id: i32,
}

impl Contacts {
    /// The events one step of a touch is written as, in the kernel's
    /// multitouch protocol B: The slot is chosen, and then what changed in
    /// it. A slot is a touch point's number. `BTN_TOUCH` goes down with the
    /// first contact and up with the last. Nothing for a step that is no
    /// touch.
    fn events_of(&mut self, step: Step) -> Vec<InputEvent> {
        let absolute = |axis: AbsoluteAxisCode, value: i32| {
            InputEvent::new(EventType::ABSOLUTE.0, axis.0, value)
        };
        let number = |value: u32| i32::try_from(value).unwrap_or(i32::MAX);
        let touching = |down: bool| InputEvent::new(EventType::KEY.0, BTN_TOUCH, i32::from(down));
        match step {
            Step::TouchDown { id, x, y } => {
                let tracking_id = self.next_tracking_id;
                self.next_tracking_id = (tracking_id + 1) % (LAST_TRACKING_ID + 1);
                let first = self.down.is_empty();
                self.down.insert(id);
                let mut events = vec![
                    absolute(AbsoluteAxisCode::ABS_MT_SLOT, number(id)),
                    absolute(AbsoluteAxisCode::ABS_MT_TRACKING_ID, tracking_id),
                    absolute(AbsoluteAxisCode::ABS_MT_POSITION_X, number(x)),
                    absolute(AbsoluteAxisCode::ABS_MT_POSITION_Y, number(y)),
                ];
                if first {
                    events.push(touching(true));
                }
                events
            }
            Step::TouchMotion { id, x, y } => vec![
                absolute(AbsoluteAxisCode::ABS_MT_SLOT, number(id)),
                absolute(AbsoluteAxisCode::ABS_MT_POSITION_X, number(x)),
                absolute(AbsoluteAxisCode::ABS_MT_POSITION_Y, number(y)),
            ],
            Step::TouchUp { id } => {
                self.down.remove(&id);
                // A tracking id of -1 is the protocol's "this slot is
                // empty".
                let mut events = vec![
                    absolute(AbsoluteAxisCode::ABS_MT_SLOT, number(id)),
                    absolute(AbsoluteAxisCode::ABS_MT_TRACKING_ID, -1),
                ];
                if self.down.is_empty() {
                    events.push(touching(false));
                }
                events
            }
            _ => Vec::new(),
        }
    }
}

/// The events one step is written as. The kernel's `SYN_REPORT` follows them.
fn events_of(step: Step) -> Vec<InputEvent> {
    // The bounds were checked: A code is at most 0x2ff, a position at most
    // 65535.
    let event = |kind: EventType, code: u16, value: i32| InputEvent::new(kind.0, code, value);
    let position = |value: u32| i32::try_from(value).unwrap_or(i32::MAX);
    match step {
        Step::Key { code, pressed } | Step::Button { code, pressed } => {
            vec![event(EventType::KEY, code as u16, i32::from(pressed))]
        }
        Step::Motion { dx, dy } => vec![
            event(EventType::RELATIVE, RelativeAxisCode::REL_X.0, dx),
            event(EventType::RELATIVE, RelativeAxisCode::REL_Y.0, dy),
        ],
        Step::MotionAbsolute { x, y } => vec![
            event(EventType::ABSOLUTE, AbsoluteAxisCode::ABS_X.0, position(x)),
            event(EventType::ABSOLUTE, AbsoluteAxisCode::ABS_Y.0, position(y)),
        ],
        // The kernel counts a wheel turned away from the user as positive,
        // which scrolls up. The vocabulary counts down as positive.
        Step::Scroll {
            horizontal: false,
            notches,
        } => vec![event(
            EventType::RELATIVE,
            RelativeAxisCode::REL_WHEEL.0,
            notches.saturating_neg(),
        )],
        Step::Scroll {
            horizontal: true,
            notches,
        } => vec![event(
            EventType::RELATIVE,
            RelativeAxisCode::REL_HWHEEL.0,
            notches,
        )],
        // The kernel has no modifier state: A receiver works it out from the
        // keys. A touch is written by `Contacts`, which knows what is down.
        Step::Modifiers { .. }
        | Step::Pause { .. }
        | Step::TouchDown { .. }
        | Step::TouchMotion { .. }
        | Step::TouchUp { .. } => Vec::new(),
    }
}

fn read_request() -> Result<Request, Report> {
    read_request_from(std::io::stdin().lock())
}

/// The request, from one line of at most `MAX_REQUEST_BYTES`. The read stops
/// one byte past the limit, so a longer line is refused without being held.
fn read_request_from(input: impl BufRead) -> Result<Request, Report> {
    let mut line = String::new();
    input
        .take(protocol::MAX_REQUEST_BYTES as u64 + 1)
        .read_line(&mut line)
        .map_err(|error| Report::Usage {
            message: format!("reading the request from standard input: {error}"),
        })?;
    if line.len() > protocol::MAX_REQUEST_BYTES {
        return Err(Report::Usage {
            message: format!(
                "the request is longer than the limit of {} bytes",
                protocol::MAX_REQUEST_BYTES
            ),
        });
    }
    let request: Request = serde_json::from_str(line.trim()).map_err(|error| Report::Usage {
        message: format!("standard input did not hold a request: {error}"),
    })?;
    protocol::validate(&request).map_err(|message| Report::Usage { message })?;
    Ok(request)
}

/// When the frames of a run were written: The first, the last, and how many.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Written {
    first_ns: Option<u64>,
    last_ns: Option<u64>,
    frames: u64,
}

impl Written {
    fn frame(&mut self, written_ns: u64) {
        self.first_ns.get_or_insert(written_ns);
        self.last_ns = Some(written_ns);
        self.frames += 1;
    }
}

fn write_steps(
    device: &mut VirtualDevice,
    request: &Request,
    written: &mut Written,
) -> Result<(), Report> {
    let mut seq = 0u64;
    let mut contacts = Contacts::default();
    for step in &request.steps {
        if let Step::Pause { ms } = step {
            std::thread::sleep(Duration::from_millis(*ms));
            continue;
        }
        let mut events = events_of(*step);
        events.extend(contacts.events_of(*step));
        if events.is_empty() {
            continue;
        }
        let requested_ns = monotonic_now_ns();
        device.emit(&events).map_err(|error| Report::Failed {
            message: format!("writing step {seq} to the device: {error}"),
        })?;
        let written_ns = monotonic_now_ns();
        written.frame(written_ns);
        emit(&Report::Step {
            seq,
            step: *step,
            requested_ns,
            written_ns,
        });
        seq += 1;
    }
    Ok(())
}

/// Wait for `dsido`'s go-ahead to write the first step. Anything but the
/// line it writes calls the steps off: `dsido` ends its input without one
/// when the command is ended, and a `dsido` that is gone has ended it too.
fn go_ahead_read() -> Result<(), Report> {
    let mut line = String::new();
    let read = std::io::stdin().lock().read_line(&mut line);
    if read.is_ok() && line.trim() == protocol::GO_AHEAD {
        return Ok(());
    }
    Err(Report::Failed {
        message: "dsido did not give the go-ahead for the first step, so none was written"
            .to_owned(),
    })
}

/// Everything the helper does, up to the report that ends it early.
fn serve() -> Result<(), Report> {
    let ids = host::own_ids().map_err(|fault| Report::Failed {
        message: format!("reading who this helper runs as: {fault}"),
    })?;
    let node = host::ownership(Path::new(UINPUT_NODE)).map_err(|fault| Report::Failed {
        message: fault.to_string(),
    })?;
    emit(&privilege(&ids, node));
    if let Some(refused) = refusal_before_opening(&ids) {
        return Err(refused);
    }
    if node.is_none() {
        return Err(not_available());
    }
    let request = read_request()?;

    let needs = needs_of(&request.steps);
    let requested_ns = monotonic_now_ns();
    let mut device = build(&needs, &request).map_err(|error| open_failed(&error, &ids, node))?;
    let created_ns = monotonic_now_ns();
    let syspath = device.get_syspath().ok();
    let devnode = device
        .enumerate_dev_nodes_blocking()
        .ok()
        .and_then(|mut nodes| nodes.next())
        .and_then(Result::ok);
    emit(&Report::DeviceCreated(Box::new(protocol::MadeDevice {
        name: DEVICE_NAME.to_owned(),
        syspath: syspath.map(|path| path.display().to_string()),
        devnode: devnode.map(|path| path.display().to_string()),
        capabilities: needs.names(),
        axes: axes_of(&needs, &request)
            .into_iter()
            .map(|(_, axis)| axis)
            .collect(),
        requested_ns,
        created_ns,
    })));

    let settle_started_ns = monotonic_now_ns();
    std::thread::sleep(Duration::from_millis(request.settle_ms));
    emit(&Report::Settled {
        settle_ms: request.settle_ms,
        started_ns: settle_started_ns,
        ended_ns: monotonic_now_ns(),
    });
    let mut written = Written::default();
    let outcome = if request.go_ahead {
        go_ahead_read()
    } else {
        Ok(())
    }
    .and_then(|()| write_steps(&mut device, &request, &mut written));
    // A reader takes the last frame only when it next reads the device, and
    // a device that is gone by then has taken its unread events with it.
    std::thread::sleep(Duration::from_millis(request.settle_after_ms));
    let destroy_requested_ns = monotonic_now_ns();
    drop(device);
    emit(&Report::DeviceDestroyed {
        at_ns: monotonic_now_ns(),
        first_event_ns: written.first_ns,
        last_event_ns: written.last_ns,
        destroy_requested_ns: Some(destroy_requested_ns),
        frames_written: written.frames,
    });
    outcome
}

/// The helper's whole run. It ends the process with the exit code its last
/// report stands for.
pub fn run() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match arguments.first().map(String::as_str) {
        None => {}
        Some("--help" | "-h") => {
            print!("{USAGE}");
            return;
        }
        Some("--version" | "-V") => {
            println!("dsido-uinput {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        Some(other) => {
            eprintln!("dsido-uinput takes no arguments, and got `{other}`. See --help.");
            std::process::exit(protocol::EXIT_USAGE);
        }
    }
    if let Err(ended) = serve() {
        emit(&ended);
        if let Report::Refused { message }
        | Report::NotAvailable { message }
        | Report::Failed { message }
        | Report::Usage { message } = &ended
        {
            eprintln!("dsido-uinput: {message}");
        }
        std::process::exit(ended.exit_code().unwrap_or(protocol::EXIT_FAILED));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drive::vocabulary::Extent;

    #[test]
    fn a_request_longer_than_the_limit_is_refused_before_it_is_parsed() {
        let line = "x".repeat(protocol::MAX_REQUEST_BYTES + 1);
        let Err(Report::Usage { message }) = read_request_from(line.as_bytes()) else {
            panic!("a request over the limit was read");
        };
        assert!(message.contains("longer than the limit"), "{message}");
    }

    #[test]
    fn a_line_within_the_limit_is_parsed_and_refused_for_what_it_holds() {
        let line = format!("{}\n", "x".repeat(protocol::MAX_REQUEST_BYTES - 1));
        let Err(Report::Usage { message }) = read_request_from(line.as_bytes()) else {
            panic!("a line that is no request was read as one");
        };
        assert!(message.contains("did not hold a request"), "{message}");
    }

    fn user(real: u32, effective: u32) -> host::ProcessIds {
        host::ProcessIds {
            real_uid: real,
            effective_uid: effective,
            real_gid: 1000,
            effective_gid: 1000,
            groups: vec![1000],
        }
    }

    const ROOT_ONLY: host::Ownership = host::Ownership {
        mode: 0o600,
        uid: 0,
        gid: 0,
    };

    #[test]
    fn a_set_user_id_run_is_refused_before_anything_is_opened() {
        let Some(Report::Refused { message }) = refusal_before_opening(&user(1000, 0)) else {
            panic!("a refusal");
        };
        assert!(message.contains("set-user-ID"), "{message}");
        assert!(
            message.contains("real user 1000, effective user 0"),
            "{message}"
        );
        // An ordinary run, as the user or as root, is not refused here.
        assert_eq!(refusal_before_opening(&user(1000, 1000)), None);
        assert_eq!(refusal_before_opening(&user(0, 0)), None);

        let mut group = user(1000, 1000);
        group.effective_gid = 995;
        assert!(matches!(
            refusal_before_opening(&group),
            Some(Report::Refused { .. })
        ));
    }

    #[test]
    fn a_node_the_user_may_not_open_is_a_refusal_that_says_who_and_what() {
        let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        let Report::Refused { message } = open_failed(&denied, &user(1000, 1000), Some(ROOT_ONLY))
        else {
            panic!("a refusal");
        };
        assert!(
            message.contains("user 1000 may not open /dev/uinput"),
            "{message}"
        );
        assert!(
            message.contains("user 0 and group 0 with mode 0600"),
            "{message}"
        );
        assert!(message.contains("changes no permission"), "{message}");
        assert_eq!(
            open_failed(&denied, &user(1000, 1000), Some(ROOT_ONLY)).exit_code(),
            Some(protocol::EXIT_REFUSED)
        );

        let gone = std::io::Error::from(std::io::ErrorKind::NotFound);
        let Report::NotAvailable { message } = open_failed(&gone, &user(0, 0), None) else {
            panic!("not available");
        };
        assert!(message.contains("loads no module"), "{message}");

        let other = std::io::Error::from(std::io::ErrorKind::InvalidInput);
        assert!(matches!(
            open_failed(&other, &user(0, 0), Some(ROOT_ONLY)),
            Report::Failed { .. }
        ));
    }

    #[test]
    fn the_first_report_says_who_runs_and_what_the_node_is() {
        let Report::Privilege {
            real_uid,
            effective_uid,
            node,
            node_present,
            node_mode,
            node_gid,
            ..
        } = privilege(&user(1000, 1000), Some(ROOT_ONLY))
        else {
            panic!("the privilege report");
        };
        assert_eq!((real_uid, effective_uid), (1000, 1000));
        assert_eq!(node, "/dev/uinput");
        assert!(node_present);
        assert_eq!((node_mode, node_gid), (Some(0o600), Some(0)));

        let Report::Privilege {
            node_present,
            node_mode,
            ..
        } = privilege(&user(0, 0), None)
        else {
            panic!("the privilege report");
        };
        assert!(!node_present);
        assert_eq!(node_mode, None);
    }

    #[test]
    fn a_device_has_only_what_the_steps_need() {
        let typing = needs_of(&[Step::Key {
            code: 30,
            pressed: true,
        }]);
        assert!(typing.has(Need::Keyboard) && !typing.pointer());
        assert_eq!(typing.names(), ["keys 1 to 248"]);

        let moving = needs_of(&[Step::MotionAbsolute { x: 1, y: 1 }]);
        assert!(
            moving.has(Need::Absolute)
                && !moving.has(Need::Relative)
                && !moving.has(Need::Keyboard)
        );
        // A pointer has its buttons whether or not one is pressed.
        assert_eq!(
            moving.names(),
            ["buttons left, right and middle", "ABS_X and ABS_Y"]
        );
        let wheel = needs_of(&[Step::Scroll {
            horizontal: true,
            notches: 1,
        }]);
        assert!(wheel.has(Need::Wheel) && wheel.pointer() && !wheel.has(Need::Relative));
        assert_eq!(needs_of(&[Step::Pause { ms: 1 }]), Needs::default());
    }

    #[test]
    fn a_step_is_the_kernels_events_and_the_wheel_is_turned_the_kernels_way() {
        let key = events_of(Step::Key {
            code: 30,
            pressed: true,
        });
        assert_eq!(key.len(), 1);
        assert_eq!(
            (key[0].event_type(), key[0].code(), key[0].value()),
            (EventType::KEY, 30, 1)
        );
        let released = events_of(Step::Button {
            code: BTN_LEFT,
            pressed: false,
        });
        assert_eq!((released[0].code(), released[0].value()), (0x110, 0));

        let moved = events_of(Step::Motion { dx: -4, dy: 9 });
        assert_eq!(
            moved.iter().map(InputEvent::value).collect::<Vec<_>>(),
            [-4, 9]
        );
        let placed = events_of(Step::MotionAbsolute { x: 640, y: 400 });
        assert_eq!(placed[0].event_type(), EventType::ABSOLUTE);
        assert_eq!((placed[0].value(), placed[1].value()), (640, 400));

        // Down is positive in the vocabulary and negative for REL_WHEEL.
        let down = events_of(Step::Scroll {
            horizontal: false,
            notches: 3,
        });
        assert_eq!(
            (down[0].code(), down[0].value()),
            (RelativeAxisCode::REL_WHEEL.0, -3)
        );
        let right = events_of(Step::Scroll {
            horizontal: true,
            notches: 2,
        });
        assert_eq!(
            (right[0].code(), right[0].value()),
            (RelativeAxisCode::REL_HWHEEL.0, 2)
        );
        assert_eq!(
            events_of(Step::Modifiers { depressed: 1 }),
            Vec::<InputEvent>::new()
        );
    }

    #[test]
    fn the_usage_text_says_what_the_helper_will_not_do() {
        assert!(USAGE.contains("changes no"));
        assert!(USAGE.contains("loads no kernel module"));
        assert!(USAGE.contains("set-user-ID"));
        let request = Request {
            protocol: protocol::PROTOCOL.to_owned(),
            steps: Vec::new(),
            extent: Extent {
                width: 1,
                height: 1,
            },
            settle_ms: 0,
            settle_after_ms: 0,
            go_ahead: false,
        };
        assert_eq!(protocol::validate(&request), Ok(()));
    }

    fn asked(steps: Vec<Step>, width: u32, height: u32) -> Request {
        Request {
            protocol: protocol::PROTOCOL.to_owned(),
            steps,
            extent: Extent { width, height },
            settle_ms: 0,
            settle_after_ms: 0,
            go_ahead: false,
        }
    }

    #[test]
    fn the_touch_devices_position_axes_have_a_range_and_a_resolution() {
        let request = asked(
            vec![
                Step::TouchDown { id: 0, x: 5, y: 6 },
                Step::TouchUp { id: 0 },
            ],
            1920,
            1080,
        );
        let axes: Vec<protocol::Axis> = axes_of(&needs_of(&request.steps), &request)
            .into_iter()
            .map(|(_, axis)| axis)
            .collect();
        let named: Vec<&str> = axes.iter().map(|axis| axis.name.as_str()).collect();
        assert_eq!(
            named,
            [
                "ABS_MT_SLOT",
                "ABS_MT_TRACKING_ID",
                "ABS_MT_POSITION_X",
                "ABS_MT_POSITION_Y"
            ]
        );
        let (x, y) = (&axes[2], &axes[3]);
        assert_eq!((x.minimum, x.maximum), (0, 1919));
        assert_eq!((y.minimum, y.maximum), (0, 1079));
        // Both or neither: A reader calls one resolution without the other a
        // kernel bug.
        assert_eq!((x.resolution, y.resolution), (4, 4));
        assert!(axes.iter().all(|axis| axis.maximum > axis.minimum));
        // The slots are the ten touch points of the exchange.
        assert_eq!((axes[0].maximum, axes[0].resolution), (9, 0));

        // An absolute pointer keeps the axes it had.
        let moving = asked(vec![Step::MotionAbsolute { x: 1, y: 1 }], 800, 600);
        let axes = axes_of(&needs_of(&moving.steps), &moving);
        assert_eq!(axes.len(), 2);
        assert_eq!((axes[0].1.maximum, axes[1].1.maximum), (799, 599));
        assert_eq!(axes[0].1.resolution, 0);
        // A device with no absolute step has no absolute axis.
        let typing = asked(
            vec![Step::Key {
                code: 30,
                pressed: true,
            }],
            800,
            600,
        );
        assert_eq!(axes_of(&needs_of(&typing.steps), &typing), []);
    }

    #[test]
    fn the_first_and_the_last_frame_written_are_kept_with_their_count() {
        let mut written = Written::default();
        assert_eq!(written, Written::default());
        written.frame(100);
        assert_eq!((written.first_ns, written.last_ns), (Some(100), Some(100)));
        written.frame(140);
        written.frame(190);
        assert_eq!(
            written,
            Written {
                first_ns: Some(100),
                last_ns: Some(190),
                frames: 3
            }
        );
    }

    #[test]
    fn every_device_begins_its_contacts_anew() {
        // Each run of the helper has a `Contacts` of its own, as it has a
        // device of its own: The first contact is tracking id 0 in slot 0
        // whatever an earlier run sent.
        let down = Step::TouchDown { id: 0, x: 1, y: 1 };
        let mut earlier = Contacts::default();
        earlier.events_of(down);
        earlier.events_of(Step::TouchUp { id: 0 });
        let first_of_next = written(&Contacts::default().events_of(down));
        assert_eq!(first_of_next[0], (ABS, SLOT, 0));
        assert_eq!(first_of_next[1], (ABS, TRACKING, 0));
    }

    /// An event as its type, code and value.
    fn written(events: &[InputEvent]) -> Vec<(u16, u16, i32)> {
        events
            .iter()
            .map(|event| (event.event_type().0, event.code(), event.value()))
            .collect()
    }

    const ABS: u16 = EventType::ABSOLUTE.0;
    const SLOT: u16 = AbsoluteAxisCode::ABS_MT_SLOT.0;
    const TRACKING: u16 = AbsoluteAxisCode::ABS_MT_TRACKING_ID.0;
    const X: u16 = AbsoluteAxisCode::ABS_MT_POSITION_X.0;
    const Y: u16 = AbsoluteAxisCode::ABS_MT_POSITION_Y.0;

    #[test]
    fn a_touch_needs_a_multitouch_device_and_nothing_of_a_pointer() {
        let tap = [
            Step::TouchDown { id: 0, x: 5, y: 6 },
            Step::Pause { ms: 30 },
            Step::TouchUp { id: 0 },
        ];
        let needs = needs_of(&tap);
        assert!(needs.has(Need::Touch));
        assert!(!needs.pointer() && !needs.has(Need::Keyboard) && !needs.has(Need::Absolute));
        let names = needs.names();
        assert_eq!(names.len(), 1);
        for word in [
            "ABS_MT_SLOT",
            "ABS_MT_TRACKING_ID",
            "ABS_MT_POSITION_X",
            "ABS_MT_POSITION_Y",
            "BTN_TOUCH",
            "INPUT_PROP_DIRECT",
        ] {
            assert!(names[0].contains(word), "{word}: {}", names[0]);
        }
        // The codes are the kernel's (linux/input-event-codes.h).
        assert_eq!((SLOT, TRACKING, X, Y), (0x2f, 0x39, 0x35, 0x36));
        assert_eq!(BTN_TOUCH, 0x14a);
        assert_eq!(PropType::DIRECT.0, 0x01);
    }

    #[test]
    fn a_touch_is_written_in_the_kernels_multitouch_protocol_b() {
        let mut contacts = Contacts::default();
        let key = EventType::KEY.0;
        assert_eq!(
            written(&contacts.events_of(Step::TouchDown {
                id: 0,
                x: 640,
                y: 400
            })),
            [
                (ABS, SLOT, 0),
                (ABS, TRACKING, 0),
                (ABS, X, 640),
                (ABS, Y, 400),
                (key, BTN_TOUCH, 1),
            ]
        );
        assert_eq!(
            written(&contacts.events_of(Step::TouchMotion {
                id: 0,
                x: 700,
                y: 410
            })),
            [(ABS, SLOT, 0), (ABS, X, 700), (ABS, Y, 410)]
        );
        // The slot is emptied with a tracking id of -1, and the last finger
        // up lets BTN_TOUCH go.
        assert_eq!(
            written(&contacts.events_of(Step::TouchUp { id: 0 })),
            [(ABS, SLOT, 0), (ABS, TRACKING, -1), (key, BTN_TOUCH, 0)]
        );
        // The next contact has a tracking id of its own.
        let again = written(&contacts.events_of(Step::TouchDown { id: 0, x: 1, y: 2 }));
        assert_eq!(again[1], (ABS, TRACKING, 1));
    }

    #[test]
    fn two_fingers_have_a_slot_each_and_the_button_follows_the_first_and_the_last() {
        let mut contacts = Contacts::default();
        let key = EventType::KEY.0;
        let first = written(&contacts.events_of(Step::TouchDown { id: 0, x: 1, y: 1 }));
        assert!(first.contains(&(key, BTN_TOUCH, 1)));
        let second = written(&contacts.events_of(Step::TouchDown { id: 1, x: 9, y: 9 }));
        assert_eq!(second[0], (ABS, SLOT, 1));
        assert!(!second.iter().any(|event| event.0 == key));
        let one_up = written(&contacts.events_of(Step::TouchUp { id: 0 }));
        assert!(!one_up.iter().any(|event| event.0 == key));
        let both_up = written(&contacts.events_of(Step::TouchUp { id: 1 }));
        assert!(both_up.contains(&(key, BTN_TOUCH, 0)));
        // A step that is no touch writes nothing here, and a touch nothing
        // through the plain table.
        assert_eq!(
            written(&contacts.events_of(Step::Key {
                code: 30,
                pressed: true
            })),
            []
        );
        assert_eq!(written(&events_of(Step::TouchUp { id: 0 })), []);
    }
}
