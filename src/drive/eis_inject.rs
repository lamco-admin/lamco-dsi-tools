//! Injection through libei, by way of the `RemoteDesktop` portal.
//!
//! Everything here reaches the focused window of a live desktop. Only `dsido`
//! calls it.
//!
//! A compositor hands out several devices: `GNOME` gives a keyboard, a
//! relative pointer and an absolute pointer for each monitor. A step goes to
//! a resumed device that has the interface the step needs, so the wait for
//! devices ends when every interface the action needs is there, and not at
//! the first device that happens to be resumed.
//!
//! A touch goes through `ei_touchscreen`, and only where a device announces
//! it. The session selects the touchscreen and the seat is asked for the
//! capability only for an action that touches, so every other action opens
//! the session it always opened. A session that was not granted the
//! touchscreen, or among whose devices none announced the interface, ends as
//! not available with which of the two it was. One finger is sent: Several at
//! once are not in the vocabulary.
//!
//! The keys sent are kernel key codes. The compositor's keymap decides what
//! they produce, and the device announces that keymap as a file descriptor,
//! which is recorded as announced and is not read.

use std::time::Duration;

use futures::StreamExt;
use reis::ei;
use reis::event::{Device, DeviceCapability, EiEvent};

use super::injection::{self, EIS, Injection, Sent};
use super::vocabulary::{ActionArgs, Extent, Step};
use crate::cli::{DialogArgs, PersistArgs};
use crate::dissect::input::eis;
use crate::dissect::protocols::portal;
use crate::dissector::{Descriptor, Dissector, FellShort};
use crate::record::{Initiative, Kind, Native, Record};
use crate::timing::{self, ClockSource, Stamp};
use crate::transport::Fault;
use crate::transport::portal_session::{self, DialogWait};
use crate::transport::remote_desktop::{self, Devices, EisSession};
use crate::transport::restore_token::Persistence;

#[derive(clap::Parser)]
pub(crate) struct EisInjectArgs {
    #[command(flatten)]
    pub action: ActionArgs,

    #[command(flatten)]
    pub settle: TouchSettleArgs,

    #[command(flatten)]
    pub dialog: DialogArgs,

    #[command(flatten)]
    pub persist: PersistArgs,
}

/// How long a touchscreen device is given before the first touch step.
#[derive(clap::Args, Debug, Clone)]
pub(crate) struct TouchSettleArgs {
    /// For a touch, unless --wait-witness is given: How long the touchscreen device is given after it starts emulating before the first touch step, in milliseconds (at most 5000)
    #[arg(long, default_value_t = TOUCH_SETTLE_MS, value_parser = clap::value_parser!(u64).range(0..=MAX_TOUCH_SETTLE_MS))]
    pub settle_ms: u64,
}

impl TouchSettleArgs {
    /// The settle as the injector takes it.
    pub(crate) fn ready(&self) -> TouchReady {
        TouchReady::Settle(Duration::from_millis(self.settle_ms))
    }
}

/// How long the touchscreen device is given before the first touch step
/// unless the line says otherwise. A compositor gives its seat the touch
/// capability a little after the device is resumed (5.3 ms on GNOME Shell
/// 48.7, 2026-11-28), and a touch sent before that reaches no window.
pub(crate) const TOUCH_SETTLE_MS: u64 = 200;

const MAX_TOUCH_SETTLE_MS: u64 = 5_000;

/// What the injector does between the touchscreen device being there and
/// the first touch step, so that the step is requested only once the
/// compositor can deliver it: Wait until a witness's note says its seat has
/// touch and it holds a `wl_touch`, or, with no witness to ask, settle.
#[derive(Clone)]
pub(crate) enum TouchReady {
    Witness(injection::WitnessTouch),
    Settle(Duration),
}

/// Arguments for `eis replay`: The capture whose action is sent again.
#[derive(clap::Parser)]
pub(crate) struct EisReplayArgs {
    /// The capture `dsido <route> inject --out` wrote, whose action is sent again
    pub capture: std::path::PathBuf,

    #[command(flatten)]
    pub settle: TouchSettleArgs,

    #[command(flatten)]
    pub dialog: DialogArgs,

    #[command(flatten)]
    pub persist: PersistArgs,
}

/// How long the compositor is given to resume the devices the action needs.
const DEVICE_WAIT: Duration = Duration::from_secs(10);

/// What libei calls one wheel notch in `scroll_discrete`.
const DISCRETE_NOTCH: i32 = 120;

/// An interface of a libei device that a step is sent through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Interface {
    Keyboard,
    Button,
    PointerAbsolute,
    Pointer,
    Scroll,
    Touchscreen,
}

impl Interface {
    fn name(self) -> &'static str {
        match self {
            Self::Touchscreen => "touchscreen",
            Self::Keyboard => "keyboard",
            Self::Button => "button",
            Self::PointerAbsolute => "pointer_absolute",
            Self::Pointer => "pointer",
            Self::Scroll => "scroll",
        }
    }

    fn of(step: Step) -> Option<Self> {
        match step {
            Step::Key { .. } => Some(Self::Keyboard),
            Step::Button { .. } => Some(Self::Button),
            Step::MotionAbsolute { .. } => Some(Self::PointerAbsolute),
            Step::Motion { .. } => Some(Self::Pointer),
            Step::Scroll { .. } => Some(Self::Scroll),
            Step::TouchDown { .. } | Step::TouchMotion { .. } | Step::TouchUp { .. } => {
                Some(Self::Touchscreen)
            }
            // libei works the modifier state out from the keys.
            Step::Modifiers { .. } | Step::Pause { .. } => None,
        }
    }

    fn is_on(self, device: &Device) -> bool {
        match self {
            Self::Keyboard => device.interface::<ei::Keyboard>().is_some(),
            Self::Button => device.interface::<ei::Button>().is_some(),
            Self::PointerAbsolute => device.interface::<ei::PointerAbsolute>().is_some(),
            Self::Pointer => device.interface::<ei::Pointer>().is_some(),
            Self::Scroll => device.interface::<ei::Scroll>().is_some(),
            Self::Touchscreen => device.interface::<ei::Touchscreen>().is_some(),
        }
    }
}

/// The interfaces a plan's steps need, each once, in the order first needed.
fn interfaces_needed(steps: &[Step]) -> Vec<Interface> {
    let mut needed = Vec::new();
    for interface in steps.iter().filter_map(|step| Interface::of(*step)) {
        if !needed.contains(&interface) {
            needed.push(interface);
        }
    }
    needed
}

/// The interfaces among `needed` that no resumed device has.
fn still_missing(needed: &[Interface], resumed: &[Device]) -> Vec<Interface> {
    needed
        .iter()
        .copied()
        .filter(|interface| !resumed.iter().any(|device| interface.is_on(device)))
        .collect()
}

/// One step of opening the connection, as a record of this route.
fn phase_record(phase: &portal_session::Phase) -> Record {
    portal::step_record(EIS.mechanism(), phase)
}

/// A region of a libei device, as far as a position is set against it: Its
/// place and size in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Area {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

impl Area {
    fn holds(&self, (x, y): (f64, f64)) -> bool {
        let within = |at: f64, from: u32, length: u32| {
            at >= f64::from(from) && at < f64::from(from) + f64::from(length)
        };
        within(x, self.x, self.width) && within(y, self.y, self.height)
    }
}

fn areas_of(device: &Device) -> Vec<Area> {
    device
        .regions()
        .iter()
        .map(|region| Area {
            x: region.x,
            y: region.y,
            width: region.width,
            height: region.height,
        })
        .collect()
}

/// The smallest area that holds every region, or nothing for a device with
/// no region or with none that has a size.
fn bounds_of(areas: &[Area]) -> Option<Area> {
    let sized = || {
        areas
            .iter()
            .filter(|area| area.width > 0 && area.height > 0)
    };
    let left = sized().map(|area| area.x).min()?;
    let top = sized().map(|area| area.y).min()?;
    let right = sized()
        .map(|area| area.x.saturating_add(area.width))
        .max()?;
    let bottom = sized()
        .map(|area| area.y.saturating_add(area.height))
        .max()?;
    Some(Area {
        x: left,
        y: top,
        width: right - left,
        height: bottom - top,
    })
}

/// How a position was sent when the extent is the bounding box itself.
const AS_GIVEN: &str = "sent as given: The extent is the bounding box of the device's regions";
/// How it was sent when the two differ.
const ONTO_BOUNDS: &str = "scaled from the extent onto the bounding box of the device's regions";
/// How it was sent on a device that announced no region. The words on a
/// position outside the regions are those of `ei_touchscreen.down` in the
/// protocol as the `reis` crate (0.6.1) carries it.
const NO_REGION: &str = "sent as given: The device announced no region with a size, and the \
                         protocol's text has a touch outside the device's regions discarded";

/// Where a touch at a position of the extent is sent on a device, and
/// whether that is in one of its regions.
///
/// libei's absolute devices take positions in logical pixels inside their
/// regions, and a touch that goes down outside every region is discarded
/// with its later motions (the text of `ei_touchscreen.down`). `--at` is a
/// position in `--extent`, which need not be the size of anything on the
/// desktop. So the extent is laid over the bounding box of the device's
/// regions: A position keeps its share of the way across, and a line that
/// names the layout's own size as its extent sends what it names.
#[derive(Debug, Clone, PartialEq)]
struct Placed {
    sent: (f64, f64),
    /// The region the sent position is in, by its place in the device's
    /// list. Nothing when it is in none.
    region: Option<usize>,
    how: &'static str,
}

fn place((x, y): (u32, u32), extent: Extent, areas: &[Area]) -> Placed {
    let Some(bounds) = bounds_of(areas) else {
        return Placed {
            sent: (f64::from(x), f64::from(y)),
            region: None,
            how: NO_REGION,
        };
    };
    let same = (bounds.x, bounds.y) == (0, 0)
        && (bounds.width, bounds.height) == (extent.width, extent.height);
    let across = |at: u32, of: u32, from: u32, length: u32| {
        f64::from(from) + f64::from(at) * f64::from(length) / f64::from(of.max(1))
    };
    let sent = if same {
        (f64::from(x), f64::from(y))
    } else {
        (
            across(x, extent.width, bounds.x, bounds.width),
            across(y, extent.height, bounds.y, bounds.height),
        )
    };
    Placed {
        sent,
        region: areas.iter().position(|area| area.holds(sent)),
        how: if same { AS_GIVEN } else { ONTO_BOUNDS },
    }
}

impl Placed {
    /// What the route adds to the step's record.
    fn fields(&self) -> Vec<(String, Native)> {
        vec![
            ("sent_x".to_owned(), Native::F64(self.sent.0)),
            ("sent_y".to_owned(), Native::F64(self.sent.1)),
            ("in_region".to_owned(), Native::Bool(self.region.is_some())),
            (
                "region".to_owned(),
                self.region
                    .map_or(Native::Null, |index| Native::U64(index as u64)),
            ),
            ("placed".to_owned(), Native::Str(self.how.to_owned())),
        ]
    }
}

/// A device a step is sent through: What it is called, what it is, and the
/// regions an absolute position is in.
fn device_record(device: &Device, interface: Interface, arrival_ns: u64) -> Record {
    let mut fields = vec![(
        "used_for".to_owned(),
        Native::Str(interface.name().to_owned()),
    )];
    if let Some(name) = device.name() {
        fields.push(("name".to_owned(), Native::Str(name.to_owned())));
    }
    fields.push((
        "device_type".to_owned(),
        Native::Str(format!("{:?}", device.device_type())),
    ));
    if matches!(
        interface,
        Interface::PointerAbsolute | Interface::Touchscreen
    ) {
        let regions = device
            .regions()
            .iter()
            .map(|region| {
                Native::Map(vec![
                    ("x".to_owned(), Native::U32(region.x)),
                    ("y".to_owned(), Native::U32(region.y)),
                    ("width".to_owned(), Native::U32(region.width)),
                    ("height".to_owned(), Native::U32(region.height)),
                    ("scale".to_owned(), Native::F64(f64::from(region.scale))),
                ])
            })
            .collect();
        fields.push(("regions".to_owned(), Native::List(regions)));
        // What a touch's position is laid over, or nothing for a device
        // that announced no region.
        fields.push((
            "regions_bounds".to_owned(),
            bounds_of(&areas_of(device)).map_or(Native::Null, |bounds| {
                Native::Map(vec![
                    ("x".to_owned(), Native::U32(bounds.x)),
                    ("y".to_owned(), Native::U32(bounds.y)),
                    ("width".to_owned(), Native::U32(bounds.width)),
                    ("height".to_owned(), Native::U32(bounds.height)),
                ])
            }),
        ));
    }
    Record::observed_at(
        EIS.mechanism(),
        "device_used",
        Kind::Snapshot,
        Native::Map(fields),
        arrival_ns,
    )
}

/// The most bytes of an announced keymap that are read. A compiled keymap
/// is some tens of kilobytes of text; one larger than this is not read.
const KEYMAP_MOST: u32 = 1 << 20;

/// What was read of an announced keymap: Its SHA-256, and the name its own
/// text gives its symbols.
#[derive(Debug, Clone, PartialEq, Eq)]
struct KeymapRead {
    sha256: String,
    symbols: Option<String>,
}

/// The name a keymap's text gives its symbols, which is the include names it
/// was made from where its compositor kept them: `xkb_symbols "pc+de+inet(evdev)"`.
/// It is read from the text and needs no XKB library; a keymap that names
/// its symbols otherwise, or not at all, tells no layout.
fn symbols_named(keymap: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(keymap);
    let after = text.split_once("xkb_symbols")?.1.trim_start();
    let named = after.strip_prefix('"')?.split_once('"')?.0;
    (!named.is_empty()).then(|| named.to_owned())
}

/// The bytes a keymap announces, hashed and looked at for the symbols' name.
fn read_keymap(bytes: &[u8]) -> KeymapRead {
    KeymapRead {
        sha256: crate::fingerprint::sha256_hex(bytes),
        symbols: symbols_named(bytes),
    }
}

/// Read an announced keymap through its descriptor, which is duplicated for
/// the read and closed after it.
fn keymap_bytes(fd: &std::os::fd::OwnedFd, size: u32) -> Result<Vec<u8>, String> {
    use std::os::unix::fs::FileExt;

    if size > KEYMAP_MOST {
        return Err(format!(
            "the keymap is {size} bytes, and no more than {KEYMAP_MOST} are read"
        ));
    }
    let file = std::fs::File::from(
        fd.try_clone()
            .map_err(|error| format!("duplicating the keymap's descriptor: {error}"))?,
    );
    let mut bytes = vec![0u8; size as usize];
    file.read_exact_at(&mut bytes, 0)
        .map_err(|error| format!("reading the keymap's file: {error}"))?;
    Ok(bytes)
}

/// The fields of a keymap that was read, or of one that was not.
fn keymap_read_fields(read: &Result<KeymapRead, String>) -> Vec<(String, Native)> {
    match read {
        Ok(read) => vec![
            ("sha256".to_owned(), Native::Str(read.sha256.clone())),
            (
                "symbols".to_owned(),
                read.symbols.clone().map_or_else(
                    || {
                        Native::not_read(
                            "the keymap's text names no symbols by which a layout could be told",
                        )
                    },
                    Native::Str,
                ),
            ),
            (
                "layout".to_owned(),
                match &read.symbols {
                    Some(symbols) => Native::Str(format!(
                        "as the keymap names its symbols: {symbols}. The keys sent are those of \
                         a US layout, and on another layout the text that appears differs"
                    )),
                    None => Native::not_read(
                        "the keymap was read and hashed, and its text names no symbols; telling \
                         a layout from its keys would need an XKB library. The keys sent are \
                         those of a US layout",
                    ),
                },
            ),
        ],
        Err(why) => vec![
            ("sha256".to_owned(), Native::not_read(why.clone())),
            (
                "layout".to_owned(),
                Native::not_read(format!(
                    "the keymap was not read ({why}); the keys sent are those of a US layout, \
                     and on another layout the text that appears differs"
                )),
            ),
        ],
    }
}

/// Whose keymap decides what the keys produce: The compositor's. The device
/// announces it as a file descriptor with a size. The file is read to be
/// hashed and to find the name its text gives its symbols, and nothing of
/// it is kept but those two.
fn keymap_record(keyboard: &Device, arrival_ns: u64) -> Record {
    let mut fields = vec![(
        "whose".to_owned(),
        Native::Str("the compositor's, as the libei keyboard device announces it".to_owned()),
    )];
    if let Some(keymap) = keyboard.keymap() {
        fields.push(("announced".to_owned(), Native::Bool(true)));
        fields.push((
            "format".to_owned(),
            Native::Str(format!("{:?}", keymap.type_)),
        ));
        fields.push(("size".to_owned(), Native::U32(keymap.size)));
        let read = keymap_bytes(&keymap.fd, keymap.size).map(|bytes| read_keymap(&bytes));
        fields.extend(keymap_read_fields(&read));
    } else {
        fields.push(("announced".to_owned(), Native::Bool(false)));
        fields.push((
            "layout".to_owned(),
            Native::not_read(
                "the device announced no keymap; the keys sent are those of a US layout, and on \
                 another layout the text that appears differs",
            ),
        ));
    }
    injection::keymap_record(&EIS, fields, arrival_ns)
}

/// The capabilities the instrument binds on a seat: The five it always
/// bound, and the touchscreen with them for an action that touches.
fn capabilities_bound(touch: bool) -> Vec<&'static str> {
    let mut bound = vec![
        "pointer",
        "pointer_absolute",
        "keyboard",
        "button",
        "scroll",
    ];
    if touch {
        bound.push("touchscreen");
    }
    bound
}

/// The instrument binding the seat's capabilities, which is what makes the
/// compositor announce devices.
fn seat_bound_record(arrival_ns: u64, touch: bool) -> Record {
    let bound = capabilities_bound(touch)
        .iter()
        .map(|name| Native::Str((*name).to_owned()))
        .collect();
    let mut record = Record::observed_at(
        EIS.mechanism(),
        "seat_bound",
        Kind::Op {
            initiative: Initiative::ProtocolPush,
        },
        Native::Map(vec![("bound_capabilities".to_owned(), Native::List(bound))]),
        arrival_ns,
    );
    "requested".clone_into(&mut record.stamps[0].role);
    record
}

fn names_of(interfaces: &[Interface]) -> String {
    interfaces
        .iter()
        .map(|interface| interface.name())
        .collect::<Vec<_>>()
        .join(", ")
}

/// What one event of the wait changes: The set of resumed devices, or the
/// wait itself when the connection is over.
fn after_event(
    event: Option<Result<EiEvent, reis::Error>>,
    (connection, touch): (&reis::event::Connection, bool),
    resumed: &mut Vec<Device>,
    records: &mut Vec<Record>,
) -> Result<(), Fault> {
    match event {
        Some(Ok(EiEvent::SeatAdded(added))) => {
            let always = DeviceCapability::Pointer
                | DeviceCapability::PointerAbsolute
                | DeviceCapability::Keyboard
                | DeviceCapability::Button
                | DeviceCapability::Scroll;
            // The touchscreen is bound only for an action that touches, so
            // that every other action asks the seat for what it always did.
            added.seat.bind_capabilities(if touch {
                always | DeviceCapability::Touch
            } else {
                always
            });
            flush(connection)?;
            records.push(seat_bound_record(timing::monotonic_now_ns(), touch));
            Ok(())
        }
        Some(Ok(EiEvent::DeviceAdded(added))) => {
            // A device of version 3 is resumed only after the client has
            // answered its `done`, so the wait would otherwise run out.
            let Some(sent) = remote_desktop::answer_done(&added.device, connection) else {
                return Ok(());
            };
            records.push(eis::ready_sent_record(
                EIS.mechanism(),
                &sent,
                added.device.name(),
                None,
            ));
            match sent.write_error {
                Some(error) => Err(Fault::failed(format!(
                    "writing to the libei connection: {error}"
                ))),
                None => Ok(()),
            }
        }
        Some(Ok(EiEvent::DeviceResumed(now))) => {
            if !resumed.contains(&now.device) {
                resumed.push(now.device.clone());
            }
            Ok(())
        }
        Some(Ok(EiEvent::DevicePaused(paused))) => {
            resumed.retain(|device| *device != paused.device);
            Ok(())
        }
        Some(Ok(EiEvent::Disconnected(gone))) => Err(Fault::failed(format!(
            "the compositor disconnected before the devices were ready: {:?} {:?}",
            gone.reason, gone.explanation
        ))),
        Some(Ok(_)) => Ok(()),
        Some(Err(error)) => Err(Fault::failed(format!("the libei connection: {error}"))),
        None => Err(Fault::failed(
            "the libei connection ended before the devices were ready",
        )),
    }
}

/// Wait until a resumed device has every interface in `needed`.
async fn wait_for_devices<Closed>(
    needed: &[Interface],
    connection: &reis::event::Connection,
    events: &mut reis::tokio::EiConvertEventStream,
    session_closed: &mut Option<Closed>,
    records: &mut Vec<Record>,
) -> Result<Vec<Device>, Fault>
where
    Closed: futures::Stream<Item = String> + Unpin,
{
    let mut resumed: Vec<Device> = Vec::new();
    let touch = needed.contains(&Interface::Touchscreen);
    let limit = tokio::time::sleep(DEVICE_WAIT);
    tokio::pin!(limit);
    loop {
        let missing = still_missing(needed, &resumed);
        if missing.is_empty() {
            return Ok(resumed);
        }
        tokio::select! {
            biased;
            () = &mut limit => return Err(devices_not_there(&missing, &resumed)),
            details = portal_session::next_closed(session_closed) => {
                return Err(Fault::failed(format!(
                    "the portal session closed before the devices were ready: {details}"
                )));
            }
            event = events.next() => {
                after_event(event, (connection, touch), &mut resumed, records)?;
            }
        }
    }
}

/// The interfaces a device has, of those this route sends through.
fn interfaces_of(device: &Device) -> Vec<&'static str> {
    [
        Interface::Keyboard,
        Interface::Button,
        Interface::PointerAbsolute,
        Interface::Pointer,
        Interface::Scroll,
        Interface::Touchscreen,
    ]
    .into_iter()
    .filter(|interface| interface.is_on(device))
    .map(Interface::name)
    .collect()
}

/// Why the wait for devices ended with interfaces missing. A touchscreen
/// that none of the devices that came announced is not there, which is an
/// answer about the session and no failure of it. Any other interface
/// missing, and no device having come at all, is the wait having run out.
fn devices_not_there(missing: &[Interface], resumed: &[Device]) -> Fault {
    if missing != [Interface::Touchscreen] || resumed.is_empty() {
        return Fault::timed_out(format!(
            "no resumed libei device had these interfaces within {} seconds: {}",
            DEVICE_WAIT.as_secs(),
            names_of(missing)
        ));
    }
    let came: Vec<String> = resumed
        .iter()
        .map(|device| {
            format!(
                "{} ({})",
                device.name().unwrap_or("unnamed"),
                interfaces_of(device).join(", ")
            )
        })
        .collect();
    no_touchscreen_among(&came)
}

/// The fault of a session whose devices came and held no touchscreen: The
/// session was asked for one, the seat was asked for the capability, and
/// the devices that were resumed are named with what each has.
fn no_touchscreen_among(came: &[String]) -> Fault {
    Fault::not_available(format!(
        "no libei device announced the touchscreen interface (ei_touchscreen) within {} seconds, \
         so no touch was sent. The session selected the touchscreen and the seat was asked for \
         the capability; the devices that were resumed: {}",
        DEVICE_WAIT.as_secs(),
        came.join("; ")
    ))
}

/// What the portal's `Start` granted of what the session selected, as a
/// record, for a session that selected the touchscreen.
fn devices_granted_record(selected: u32, granted: u32, arrival_ns: u64) -> Record {
    Record::observed_at(
        EIS.mechanism(),
        "devices_granted",
        Kind::Snapshot,
        Native::Map(vec![
            (
                "selected".to_owned(),
                Native::bitmask(selected, portal::DEVICE_TYPES),
            ),
            (
                "granted".to_owned(),
                Native::bitmask(granted, portal::DEVICE_TYPES),
            ),
        ]),
        arrival_ns,
    )
}

/// Why no touch can go through a session whose `Start` did not grant the
/// touchscreen.
fn touchscreen_not_granted(granted: u32) -> Fault {
    Fault::not_available(format!(
        "the portal's Start answered with the device types {granted} (keyboard 1, pointer 2, \
         touchscreen 4), which do not hold the touchscreen the session selected, so no touch \
         was sent: The desktop does not offer a touchscreen to a remote desktop session, or it \
         was not granted in the dialog"
    ))
}

fn flush(connection: &reis::event::Connection) -> Result<(), Fault> {
    connection
        .flush()
        .map_err(|error| Fault::failed(format!("writing to the libei connection: {error}")))
}

/// Write one step's request to its device. What the route adds to the step's
/// record comes back, or nothing when the step is not a libei request.
fn request(step: Step, device: &Device, extent: Extent) -> Option<Vec<(String, Native)>> {
    match step {
        Step::Key { code, pressed } => {
            let state = if pressed {
                ei::keyboard::KeyState::Press
            } else {
                ei::keyboard::KeyState::Released
            };
            device.interface::<ei::Keyboard>()?.key(code, state);
            Some(Vec::new())
        }
        Step::Button { code, pressed } => {
            let state = if pressed {
                ei::button::ButtonState::Press
            } else {
                ei::button::ButtonState::Released
            };
            device.interface::<ei::Button>()?.button(code, state);
            Some(Vec::new())
        }
        Step::MotionAbsolute { x, y } => {
            device
                .interface::<ei::PointerAbsolute>()?
                .motion_absolute(x as f32, y as f32);
            Some(Vec::new())
        }
        Step::Motion { dx, dy } => {
            device
                .interface::<ei::Pointer>()?
                .motion_relative(dx as f32, dy as f32);
            Some(Vec::new())
        }
        Step::Scroll {
            horizontal,
            notches,
        } => {
            let discrete = notches.saturating_mul(DISCRETE_NOTCH);
            let (x, y) = if horizontal {
                (discrete, 0)
            } else {
                (0, discrete)
            };
            device.interface::<ei::Scroll>()?.scroll_discrete(x, y);
            Some(vec![
                ("discrete_x".to_owned(), Native::I32(x)),
                ("discrete_y".to_owned(), Native::I32(y)),
            ])
        }
        // A touch outside the device's regions is discarded, so its
        // position is laid over them, and the record says where it went.
        Step::TouchDown { id, x, y } => {
            let placed = place((x, y), extent, &areas_of(device));
            device.interface::<ei::Touchscreen>()?.down(
                id,
                placed.sent.0 as f32,
                placed.sent.1 as f32,
            );
            Some(placed.fields())
        }
        Step::TouchMotion { id, x, y } => {
            let placed = place((x, y), extent, &areas_of(device));
            device.interface::<ei::Touchscreen>()?.motion(
                id,
                placed.sent.0 as f32,
                placed.sent.1 as f32,
            );
            Some(placed.fields())
        }
        Step::TouchUp { id } => {
            device.interface::<ei::Touchscreen>()?.up(id);
            Some(Vec::new())
        }
        Step::Modifiers { .. } | Step::Pause { .. } => None,
    }
}

/// Make the compositor ready for the first touch step, and say how as a
/// record whose stamps are its own.
async fn ready_for_touch(ready: &TouchReady) -> Record {
    match ready {
        TouchReady::Witness(wait) => {
            let waited =
                injection::wait_for_touch(wait, crate::transport::machine::witnesses_announced)
                    .await;
            injection::touch_wait_record(&EIS, &waited)
        }
        TouchReady::Settle(settle) => {
            let began_ns = timing::monotonic_now_ns();
            tokio::time::sleep(*settle).await;
            injection::settle_record(
                &EIS,
                u64::try_from(settle.as_millis()).unwrap_or(u64::MAX),
                (began_ns, timing::monotonic_now_ns()),
            )
        }
    }
}

/// Send the plan's steps through the resumed devices, one frame for each.
///
/// Before the first touch step the compositor is made ready for it
/// ([`ready_for_touch`]), after the touchscreen device has started
/// emulating and before the step is requested, so that the step's figures
/// hold none of it.
async fn send_steps(
    injection: &Injection,
    connection: &reis::event::Connection,
    (resumed, ready): (&[Device], &TouchReady),
    records: &mut Vec<Record>,
) -> Result<(), Fault> {
    let serial = connection.serial();
    let mut emulating: Vec<Device> = Vec::new();
    let mut touch_readied = false;
    let mut seq = 0u64;
    for step in &injection.plan.steps {
        if let Step::Pause { ms } = step {
            tokio::time::sleep(Duration::from_millis(*ms)).await;
            continue;
        }
        let Some(interface) = Interface::of(*step) else {
            continue;
        };
        let device = resumed
            .iter()
            .find(|device| interface.is_on(device))
            .ok_or_else(|| Fault::failed("a device that was resumed is no longer there"))?;
        if !emulating.contains(device) {
            device
                .device()
                .start_emulating(serial, emulating.len() as u32 + 1);
            emulating.push(device.clone());
            records.push(device_record(device, interface, timing::monotonic_now_ns()));
            if interface == Interface::Keyboard {
                records.push(keymap_record(device, timing::monotonic_now_ns()));
            }
        }
        if interface == Interface::Touchscreen && !touch_readied {
            touch_readied = true;
            records.push(ready_for_touch(ready).await);
        }

        let requested_ns = timing::monotonic_now_ns();
        // libei frame timestamps are `CLOCK_MONOTONIC` in microseconds.
        let frame_us = requested_ns / 1_000;
        let Some(native) = request(*step, device, injection.extent) else {
            continue;
        };
        device.device().frame(serial, frame_us);
        flush(connection)?;
        let sent = Sent {
            step: *step,
            seq,
            requested_ns,
            written_ns: timing::monotonic_now_ns(),
            protocol: Some(Stamp {
                clock: ClockSource::ClientMonotonic,
                value_ns: frame_us * 1_000,
                role: "frame_timestamp".to_owned(),
            }),
            native,
        };
        records.extend(injection::step_record(&EIS, &sent, injection.extent));
        seq += 1;
    }
    for device in &emulating {
        device.device().stop_emulating(serial);
    }
    flush(connection)
}

/// Open the connection, wait for the devices, send the steps and end the
/// session.
///
/// A session that falls short after it was opened keeps what was recorded
/// until then: The portal's steps, the action, and each step already sent.
async fn inject(
    injection: &Injection,
    (dialog, persistence): (&DialogWait, &Persistence),
    ready: &TouchReady,
) -> Result<Vec<Record>, FellShort> {
    // The touchscreen is selected only for an action that touches.
    let touch = injection::touches(&injection.plan);
    let devices = if touch {
        Devices::WithTouchscreen
    } else {
        Devices::KeyboardAndPointer
    };
    let EisSession {
        connection,
        mut events,
        portal_session,
        issued,
        devices_granted,
        frontend,
        phases,
        ..
    } = remote_desktop::open("dsido", dialog, persistence, devices)
        .await
        .map_err(|unopened| {
            let issued = unopened.issued.clone();
            let mut short =
                portal::fell_short_opening(EIS.mechanism(), "remote_desktop_version", unopened);
            portal::add_persistence_records(
                EIS.mechanism(),
                &mut short.records,
                (devices, persistence),
                issued.as_ref(),
            );
            short
        })?;

    let mut records = vec![portal::found_before_record(EIS.mechanism(), &frontend)];
    records.extend(phases.iter().map(phase_record));
    portal::add_persistence_records(
        EIS.mechanism(),
        &mut records,
        (devices, persistence),
        Some(&issued),
    );
    if touch {
        records.push(devices_granted_record(
            devices.bits(),
            devices_granted,
            timing::monotonic_now_ns(),
        ));
    }
    records.push(injection::action_record(
        &EIS,
        injection,
        timing::monotonic_now_ns(),
    ));

    // Without the subscription the wait below still sees the socket end; it
    // only cannot say that the portal ended the session.
    let mut session_closed = match portal_session::closed_signal(&portal_session).await {
        Ok(signals) => Some(Box::pin(signals)),
        Err(fault) => {
            tracing::warn!("the portal session's Closed signal is not being watched: {fault}");
            None
        }
    };
    let needed = interfaces_needed(&injection.plan.steps);
    // A session that was not granted the touchscreen has no device to wait
    // for, and says so at once.
    let waited = if touch && devices_granted & remote_desktop::TOUCHSCREEN == 0 {
        Err(touchscreen_not_granted(devices_granted))
    } else {
        wait_for_devices(
            &needed,
            &connection,
            &mut events,
            &mut session_closed,
            &mut records,
        )
        .await
    };
    drop(session_closed);
    let outcome = match waited {
        Ok(resumed) => send_steps(injection, &connection, (&resumed, ready), &mut records).await,
        Err(fault) => Err(fault),
    };

    // Dropping the session object closes nothing, so the session is ended
    // here whether the steps were sent or not.
    if let Err(fault) = remote_desktop::close(&portal_session).await {
        tracing::warn!("{fault}; the session stays open until this program exits");
    }
    match outcome {
        Ok(()) => Ok(records),
        Err(fault) => Err(FellShort::after(records, fault)),
    }
}

struct EisInjector {
    descriptor: Descriptor,
    injection: Injection,
    dialog: DialogWait,
    persistence: Persistence,
    ready: TouchReady,
}

#[async_trait::async_trait(?Send)]
impl Dissector for EisInjector {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    async fn observe(&mut self) -> Result<Vec<Record>, FellShort> {
        inject(
            &self.injection,
            (&self.dialog, &self.persistence),
            &self.ready,
        )
        .await
    }
}

/// The injector of the libei route. `ready` is how the compositor is made
/// ready for a touch, and goes unused for any other action.
pub(crate) fn injector(
    injection: Injection,
    (dialog, persistence): (DialogWait, Persistence),
    ready: TouchReady,
) -> Box<dyn Dissector> {
    Box::new(EisInjector {
        descriptor: EIS.descriptor(),
        injection,
        dialog,
        persistence,
        ready,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_wait_answers_a_device_of_version_three_and_then_sees_it_resumed() {
        let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        let server = std::thread::spawn(move || eis::served::until_the_client_leaves(theirs));
        ours.set_nonblocking(true).unwrap();
        let context = ei::Context::new(ours).unwrap();
        let (connection, mut events) = context
            .handshake_tokio("dsido-test", ei::handshake::ContextType::Sender)
            .await
            .unwrap();

        let mut records = Vec::new();
        let mut never_closed: Option<futures::stream::Pending<String>> = None;
        // The server resumes the device only after its `ready`, so the wait
        // ends here only if the instrument sent one.
        let resumed = tokio::time::timeout(
            Duration::from_secs(10),
            wait_for_devices(
                &[Interface::Keyboard],
                &connection,
                &mut events,
                &mut never_closed,
                &mut records,
            ),
        )
        .await
        .expect("no device was resumed within ten seconds")
        .unwrap();
        assert_eq!(resumed.len(), 1);

        let members: Vec<&str> = records.iter().map(|r| r.member.as_str()).collect();
        assert_eq!(members, ["seat_bound", "device_ready_sent"]);
        let ready = &records[1];
        assert_eq!(ready.mechanism_id, "inject-eis");
        assert_eq!(
            ready.field("ei_device_version").and_then(Native::as_u64),
            Some(3)
        );
        assert_eq!(
            ready.field("name").and_then(Native::as_str),
            Some("virtual keyboard")
        );
        let roles: Vec<&str> = ready.stamps.iter().map(|s| s.role.as_str()).collect();
        assert_eq!(roles, ["requested", "sent"]);

        drop(events);
        drop(connection);
        drop(context);
        assert_eq!(server.join().unwrap(), ["bind", "ready"]);
    }
    use crate::drive::vocabulary::{self, Action, ButtonChoice, Point};

    #[test]
    fn an_action_needs_only_the_interfaces_its_steps_go_through() {
        let click = vocabulary::plan(&Action::Click {
            button: ButtonChoice::Left,
            at: Some(Point { x: 1, y: 2 }),
        });
        assert_eq!(
            interfaces_needed(&click.steps),
            [Interface::PointerAbsolute, Interface::Button]
        );
        let in_place = vocabulary::plan(&Action::Click {
            button: ButtonChoice::Left,
            at: None,
        });
        assert_eq!(interfaces_needed(&in_place.steps), [Interface::Button]);

        // Shift is a key: The modifier state is not a libei request.
        let text = vocabulary::plan(&Action::Text("A".to_owned()));
        assert_eq!(interfaces_needed(&text.steps), [Interface::Keyboard]);
        let scroll = vocabulary::plan(&Action::Scroll { dx: 1, dy: -1 });
        assert_eq!(interfaces_needed(&scroll.steps), [Interface::Scroll]);
        let relative = vocabulary::plan(&Action::MoveBy { dx: 1, dy: 1 });
        assert_eq!(interfaces_needed(&relative.steps), [Interface::Pointer]);
    }

    #[test]
    fn with_no_device_resumed_every_needed_interface_is_missing() {
        let needed = [Interface::Keyboard, Interface::Scroll];
        assert_eq!(still_missing(&needed, &[]), needed);
        assert_eq!(still_missing(&[], &[]), []);
        assert_eq!(names_of(&needed), "keyboard, scroll");
    }

    #[test]
    fn the_route_is_gated_as_a_dialog_with_side_effects() {
        let descriptor = EIS.descriptor();
        assert_eq!(descriptor.mechanism_id, "inject-eis");
        assert_eq!(descriptor.function, "input");
        assert!(descriptor.gates.permission_dialog && descriptor.gates.side_effects);
        assert!(!descriptor.gates.needs_privilege);
    }
    #[test]
    fn an_announced_keymap_is_hashed_and_its_layout_told_only_by_the_name_of_its_symbols() {
        let named = b"xkb_keymap {\nxkb_keycodes \"evdev+aliases(qwertz)\" { };\n\
                      xkb_symbols \"pc+de+inet(evdev)\" {\n};\n};\0";
        let read = read_keymap(named);
        assert_eq!(read.symbols.as_deref(), Some("pc+de+inet(evdev)"));
        assert_eq!(read.sha256, crate::fingerprint::sha256_hex(named));
        let fields = Native::Map(keymap_read_fields(&Ok(read)));
        assert_eq!(
            fields.get("symbols").and_then(Native::as_str),
            Some("pc+de+inet(evdev)")
        );
        let layout = fields.get("layout").and_then(Native::as_str).unwrap();
        assert!(layout.starts_with("as the keymap names its symbols: pc+de+inet(evdev)"));
        assert!(layout.contains("those of a US layout"), "{layout}");

        // A keymap whose symbols have no name tells no layout, and none is
        // guessed from its keys.
        let unnamed = read_keymap(b"xkb_keymap { xkb_symbols { key <AD01> { [ a, A ] }; }; };");
        assert_eq!(unnamed.symbols, None);
        let fields = Native::Map(keymap_read_fields(&Ok(unnamed)));
        assert!(fields.get("sha256").and_then(Native::as_str).is_some());
        assert!(
            fields
                .get("layout")
                .and_then(Native::why_not_read)
                .unwrap()
                .contains("would need an XKB library")
        );
        assert_eq!(symbols_named(b"not a keymap"), None);

        // A keymap that could not be read says why in both places.
        let unread = Native::Map(keymap_read_fields(&Err("too large".to_owned())));
        assert_eq!(
            unread.get("sha256").and_then(Native::why_not_read),
            Some("too large")
        );
        assert!(
            unread
                .get("layout")
                .and_then(Native::why_not_read)
                .unwrap()
                .contains("was not read (too large)")
        );
    }

    #[test]
    fn a_keymap_is_read_through_its_descriptor_up_to_a_stated_size() {
        // A file beside the test's own program, which is somewhere a test
        // may always write, and which this build can make with no crate of
        // another feature.
        let path = std::env::current_exe()
            .unwrap()
            .with_file_name(format!("keymap-{}.xkb", std::process::id()));
        std::fs::write(
            &path,
            b"xkb_keymap { xkb_symbols \"pc+fr+inet(evdev)\" { }; };\0",
        )
        .unwrap();
        let fd = std::os::fd::OwnedFd::from(std::fs::File::open(&path).unwrap());
        std::fs::remove_file(&path).unwrap();
        let bytes = keymap_bytes(&fd, 52).unwrap();
        assert_eq!(
            read_keymap(&bytes).symbols.as_deref(),
            Some("pc+fr+inet(evdev)")
        );
        // The descriptor is still the device's after the read.
        assert!(keymap_bytes(&fd, 10).is_ok());
        assert!(
            keymap_bytes(&fd, KEYMAP_MOST + 1)
                .unwrap_err()
                .contains("no more than")
        );
        assert!(
            keymap_bytes(&fd, 4096)
                .unwrap_err()
                .contains("reading the keymap's file")
        );
    }

    const FULL_HD: Extent = Extent {
        width: 1920,
        height: 1080,
    };

    fn area(x: u32, y: u32, width: u32, height: u32) -> Area {
        Area {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn a_touch_is_laid_over_the_devices_regions_and_keeps_its_share_of_the_way() {
        // One output of 1280 by 800, and the extent the line did not name.
        let one = [area(0, 0, 1280, 800)];
        let placed = place((960, 540), FULL_HD, &one);
        assert_eq!(placed.sent, (640.0, 400.0));
        assert_eq!(placed.region, Some(0));
        assert_eq!(placed.how, ONTO_BOUNDS);
        // The far corner of the extent is inside the region, not on its
        // edge, which is outside.
        let corner = place((1919, 1079), FULL_HD, &one);
        assert!(
            corner.sent.0 < 1280.0 && corner.sent.1 < 800.0,
            "{corner:?}"
        );
        assert_eq!(corner.region, Some(0));
        // A position that was inside the extent and outside the region as
        // given, which the protocol has discarded, is inside it as sent.
        assert!(!one[0].holds((1500.0, 900.0)));
        assert_eq!(place((1500, 900), FULL_HD, &one).region, Some(0));

        // An extent that is the layout's own size sends what the line names.
        let same = place((640, 400), FULL_HD, &[area(0, 0, 1920, 1080)]);
        assert_eq!((same.sent, same.how), ((640.0, 400.0), AS_GIVEN));
    }

    #[test]
    fn two_regions_are_one_layout_and_a_gap_between_them_is_in_no_region() {
        // Two outputs side by side, the second lower: The bounding box is
        // 3200 by 1280, with nothing in its lower left corner.
        let two = [area(0, 0, 1920, 1080), area(1920, 200, 1280, 1080)];
        assert_eq!(bounds_of(&two), Some(area(0, 0, 3200, 1280)));
        let extent = Extent {
            width: 3200,
            height: 1280,
        };
        // The extent is the bounding box: Positions are the layout's own.
        let second = place((2000, 300), extent, &two);
        assert_eq!((second.region, second.how), (Some(1), AS_GIVEN));
        let gap = place((100, 1200), extent, &two);
        assert_eq!(gap.region, None);
        let fields = gap.fields();
        assert!(matches!(fields[2], (ref key, Native::Bool(false)) if key == "in_region"));
        assert!(matches!(fields[3], (ref key, Native::Null) if key == "region"));

        // A layout that does not begin at the origin.
        let offset = [area(100, 50, 800, 600)];
        let placed = place((960, 540), FULL_HD, &offset);
        assert_eq!(placed.sent, (500.0, 350.0));
        assert_eq!(placed.region, Some(0));
    }

    #[test]
    fn a_device_with_no_region_is_sent_the_position_as_given_and_says_it_is_in_none() {
        for none in [Vec::new(), vec![area(0, 0, 0, 0)]] {
            let placed = place((640, 400), FULL_HD, &none);
            assert_eq!(placed.sent, (640.0, 400.0));
            assert_eq!(placed.region, None);
            assert!(placed.how.contains("no region"), "{}", placed.how);
        }
        let fields = place((640, 400), FULL_HD, &[]).fields();
        let keys: Vec<&str> = fields.iter().map(|(key, _)| key.as_str()).collect();
        assert_eq!(keys, ["sent_x", "sent_y", "in_region", "region", "placed"]);
    }

    #[test]
    fn a_touch_goes_through_the_touchscreen_interface_and_asks_the_seat_for_it() {
        use crate::drive::vocabulary::Touch;

        let tap = vocabulary::plan(&Action::Touch(Touch::Tap {
            at: Point { x: 1, y: 2 },
        }));
        assert_eq!(interfaces_needed(&tap.steps), [Interface::Touchscreen]);
        assert_eq!(Interface::Touchscreen.name(), "touchscreen");
        // The seat is asked for the touchscreen only for an action that
        // touches: Every other action binds the five it always bound.
        assert_eq!(
            capabilities_bound(false),
            [
                "pointer",
                "pointer_absolute",
                "keyboard",
                "button",
                "scroll"
            ]
        );
        assert_eq!(capabilities_bound(true).last(), Some(&"touchscreen"));
        let bound = seat_bound_record(5, true);
        assert_eq!(
            bound
                .field("bound_capabilities")
                .and_then(Native::as_list)
                .map(<[Native]>::len),
            Some(6)
        );
    }

    #[test]
    fn a_session_with_no_touchscreen_is_not_available_and_says_which_way() {
        use crate::fault::FaultKind;

        // The portal granted the keyboard and the pointer only.
        let narrowed = touchscreen_not_granted(3);
        assert_eq!(narrowed.kind, FaultKind::NotAvailable);
        assert!(narrowed.message.contains("device types 3"), "{narrowed}");
        let granted = devices_granted_record(7, 3, 9);
        assert_eq!(granted.member, "devices_granted");
        assert_eq!(
            granted
                .payload
                .at(&["selected", "raw"])
                .and_then(Native::as_u64),
            Some(7)
        );
        assert_eq!(
            granted
                .payload
                .at(&["granted", "names"])
                .and_then(Native::as_list)
                .map(<[Native]>::len),
            Some(2)
        );

        // It was granted, devices came, and none announced the interface.
        let none = no_touchscreen_among(&["virtual keyboard (keyboard)".to_owned()]);
        assert_eq!(none.kind, FaultKind::NotAvailable);
        assert!(none.message.contains("ei_touchscreen"), "{none}");
        assert!(
            none.message
                .contains("resumed: virtual keyboard (keyboard)"),
            "{none}"
        );
        // No device having come at all is the wait having run out, as it
        // is for any other interface.
        let nothing = devices_not_there(&[Interface::Touchscreen], &[]);
        assert_eq!(nothing.kind, FaultKind::TimedOut);
        let late = devices_not_there(&[Interface::Keyboard, Interface::Touchscreen], &[]);
        assert_eq!(late.kind, FaultKind::TimedOut);
        assert!(late.message.contains("keyboard, touchscreen"), "{late}");
    }
}
